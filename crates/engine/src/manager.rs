//! The download manager: owns every download, runs the queue, the scheduler,
//! speed measurement and persistence. The UI only talks to this type.

use crate::sync::{LockOk, RwOk};
use crate::http::SendOrdered;
use crate::config::{parse_hhmm, AfterDone, QueueDef, Settings, MAIN_QUEUE};
use crate::{clip, clipserve};
use crate::filename;
use crate::hls::{self, HlsJob};
use crate::http::{self, build_client_with, Progress, ProxyConfig, Shared};
use crate::http_download::{self, Cancelled, HttpJob, SegTable};
use crate::limiter::SpeedLimiter;
use crate::model::*;
use crate::mux;
use crate::ytdlp;
use crate::torrent;
use crate::bt;
use crate::segments;
use crate::store;
use crate::system;
use anyhow::anyhow;
use chrono::{Datelike, Timelike, Utc};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;

struct Entry {
    rec: DownloadRecord,
    segs: SegTable,
    /// Dash downloads only: segment table of the audio stream
    audio_segs: SegTable,
    /// this download's own speed limit (on top of the global one)
    limiter: Arc<SpeedLimiter>,
    progress: Arc<Progress>,
    /// `Some` while a task is working on this download
    task: Option<CancellationToken>,
    speed: SpeedMeter,
    /// bytes counted for the download quota so far
    quota_prev: u64,
    /// when the running time was last counted into `active_secs` (runtime)
    active_mark: Option<Instant>,
}

/// Things that happened, for sounds and messages in the app.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Completed(DownloadId),
    Failed(DownloadId),
    QueueStarted(u64),
    QueueDone(u64),
    /// Options > Connection > download limit reached; downloads were stopped
    QuotaReached,
    /// the queue wants this finished file opened
    OpenFile(DownloadId),
}

/// What the Statistics window shows, kept in `stats.json` next to the
/// list: counted at every download's end, so taking a download off the
/// list does not take it out of the numbers. Never leaves this computer.
#[derive(serde::Serialize, serde::Deserialize, Default, Clone)]
pub(crate) struct BucketStats {
    pub bytes: u64,
    pub done: u32,
    pub failed: u32,
    pub active_secs: u64,
}

#[derive(serde::Serialize, serde::Deserialize, Default, Clone)]
struct Stats {
    hosts: BTreeMap<String, BucketStats>,
    categories: BTreeMap<String, BucketStats>,
}

impl Stats {
    fn record(&mut self, host: &str, category: &str, bytes: u64, active_secs: u64, finished: bool) {
        for (map, key) in [(&mut self.hosts, host), (&mut self.categories, category)] {
            let e = map.entry(key.to_string()).or_default();
            e.bytes += bytes;
            e.active_secs += active_secs;
            if finished {
                e.done += 1;
            } else {
                e.failed += 1;
            }
        }
    }
    fn rows(map: &BTreeMap<String, BucketStats>) -> Vec<crate::model::StatsRow> {
        let mut v: Vec<crate::model::StatsRow> = map
            .iter()
            .map(|(name, s)| crate::model::StatsRow {
                name: name.clone(),
                bytes: s.bytes,
                done: s.done,
                failed: s.failed,
                active_secs: s.active_secs,
            })
            .collect();
        v.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
        v
    }
    fn view(&self) -> crate::model::StatsView {
        let hosts = Self::rows(&self.hosts);
        let total = |f: &dyn Fn(&BucketStats) -> u64| self.hosts.values().map(f).sum::<u64>();
        crate::model::StatsView {
            total_bytes: total(&|s| s.bytes),
            done: total(&|s| s.done as u64) as u32,
            failed: total(&|s| s.failed as u64) as u32,
            active_secs: total(&|s| s.active_secs),
            hosts,
            categories: Self::rows(&self.categories),
        }
    }
}

#[derive(Default)]
struct SpeedMeter {
    /// (time, bytes) samples of the last ~2 seconds
    samples: std::collections::VecDeque<(Instant, u64)>,
    value: f64,
    /// the speed over the last ~10 seconds: the time left follows it, so it
    /// stays steady (and still shows when the speed drops for a moment)
    steady: f64,
}

struct Inner {
    entries: BTreeMap<DownloadId, Entry>,
    /// a queue file that failed waits a little before it is tried again
    retry_waiting: bool,
    next_id: DownloadId,
    dirty: bool,
    last_save: Instant,
    sched_minute: Option<(u32, u32, u32)>,
    completed: Vec<DownloadId>,
    exit_requested: bool,
    when_all_done: AfterDone,
    /// "when done" actions of downloads / queues that already finished,
    /// waiting for everything else to finish too (a download's own
    /// "turn off when done" must not cut the others off)
    pending_done: Vec<AfterDone>,
    all_done_seen_active: bool,
    events: Vec<Event>,
    /// shut down / sleep / hibernate waiting for the countdown window
    power_request: Option<AfterDone>,
    /// (time, bytes) of the download quota window
    quota_log: VecDeque<(Instant, u64)>,
    /// stopped because of the quota; started again when it allows
    quota_paused: Vec<DownloadId>,
    quota_blocked: bool,
    /// queues started (by hand or by their schedule) whose "when done" is armed
    queue_armed: HashSet<u64>,
    /// Statistics (see `Stats`): counted at every download's end
    stats: Stats,
}

pub struct Manager {
    inner: Mutex<Inner>,
    settings: RwLock<Settings>,
    shared: Arc<Shared>,
    proxy: Mutex<ProxyConfig>,
    rt: Handle,
    data_dir: PathBuf,
    /// the hidden torrent program (started when the first torrent runs)
    torrents: Arc<bt::Torrents>,
    /// downloads whose link stopped working: the next start gets a new link
    /// and goes on only when it is the same file (size, ranges)
    relink: Mutex<HashSet<DownloadId>>,
    /// what running torrents show in their window (files, people, pieces)
    torrent_live: Mutex<HashMap<DownloadId, TorrentLive>>,
    /// the computer is woken for the next scheduled start (when, the timer)
    waker: Mutex<Option<(i64, system::Waker)>>,
    /// the limit the downloads have now (the speed limit, or none while
    /// nobody uses the computer)
    limit_now: std::sync::atomic::AtomicU64,
    ticks: std::sync::atomic::AtomicU64,
    /// the aria2 RPC server task (Some while it listens)
    aria2_task: Mutex<Option<tokio::task::AbortHandle>>,
}

/// What a running torrent shows in its window.
#[derive(Debug, Clone, Default)]
pub struct TorrentLive {
    pub files: Vec<torrent::FileState>,
    pub peers: Vec<torrent::Peer>,
    pub trackers: Vec<String>,
    /// which parts of it are here: (from, to, here), 0..1
    pub pieces: Vec<(f32, f32, bool)>,
    pub uploaded: u64,
}

/// A minute without the mouse or the keyboard: nobody uses the computer.
const IDLE_AFTER: u64 = 60;

/// The limit for all downloads now: the speed limit of Options, or none
/// while nobody uses the computer (when Options say so).
fn limit_for(s: &Settings, idle: Option<u64>) -> u64 {
    if s.limit_only_active && idle.is_some_and(|i| i >= IDLE_AFTER) {
        0
    } else {
        s.effective_limit()
    }
}

/// Default place for settings.json and downloads.json
/// (%APPDATA%\Ezoo\EzooDownload\data on Windows). The list and settings of
/// the earlier "SwiftGet" name are carried over the first time.
pub fn default_data_dir() -> PathBuf {
    let dir = directories::ProjectDirs::from("com", "Ezoo", "EzooDownload")
        .map(|p| p.data_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("ezoo-data"));
    if !dir.exists() {
        if let Some(old) = directories::ProjectDirs::from("com", "SwiftGet", "SwiftGet").map(|p| p.data_dir().to_path_buf()) {
            if old.exists() {
                let _ = std::fs::create_dir_all(&dir);
                for f in ["settings.json", "downloads.json"] {
                    let _ = std::fs::copy(old.join(f), dir.join(f));
                }
            }
        }
    }
    dir
}

/// The new link of a download whose old link stopped working gives the same
/// file: as big as before, a web page it is not, and it takes part requests.
fn same_file(p: &ProbeResult, size: Option<u64>) -> anyhow::Result<()> {
    if p.is_web_page() || !p.resumable || size.is_none() || p.total_size != size {
        anyhow::bail!(
            "the new link is not the same file ({} instead of {}) - nothing was written; use \"Refresh download address\"",
            p.total_size.map(|n| n.to_string()).unwrap_or_else(|| "unknown size".into()),
            size.map(|n| n.to_string()).unwrap_or_else(|| "unknown".into())
        );
    }
    Ok(())
}

impl Manager {
    pub fn new(rt: Handle, data_dir: PathBuf) -> anyhow::Result<Arc<Manager>> {
        std::fs::create_dir_all(&data_dir)?;
        let mut settings = Settings::load(&data_dir.join("settings.json"));
        if settings.aria2_on && settings.aria2_secret.as_deref().is_none_or(|s| s.trim().is_empty()) {
            settings.aria2_secret = Some(crate::secret::random_token());
            let _ = settings.save(&data_dir.join("settings.json"));
        }
        ytdlp::set_mp3_kbps(settings.mp3_kbps);
        // sites with a proxy of their own (Connection > Site rules)
        crate::http::set_site_rules(settings.server_limits.clone());
        let stats: Stats = store::read_json_kept(&data_dir.join("stats.json")).unwrap_or_default();
        // sites that allowed only a few connections ("too many requests")
        if let Ok(text) = std::fs::read_to_string(data_dir.join("server-limits.json")) {
            // {"site": [connections, when]}
            if let Ok(map) = serde_json::from_str(&text) {
                http_download::set_learned(map);
            }
        }
        settings.create_folders();
        let proxy = ProxyConfig::from_settings(&settings);
        // a broken manual proxy must not keep the app from starting
        let client = build_client_with(&proxy).or_else(|_| build_client_with(&ProxyConfig { mode: 1, ..Default::default() }))?;
        let shared = Arc::new(Shared::new(client, SpeedLimiter::new(settings.effective_limit())));

        let mut entries = BTreeMap::new();
        let mut next_id = 1;
        for mut rec in store::load_downloads(&data_dir.join("downloads.json")) {
            if !matches!(rec.status, Status::Completed | Status::Failed | Status::Paused) {
                rec.status = Status::Paused;
            }
            let progress = Arc::new(Progress::default());
            let bytes = if rec.kind != DownloadKind::Hls && !rec.segments.is_empty() {
                segments::downloaded(&rec.segments) + segments::downloaded(&rec.audio_segments)
            } else {
                rec.downloaded
            };
            progress.bytes.store(bytes, Ordering::Relaxed);
            progress.parts_total.store(rec.parts_total, Ordering::Relaxed);
            progress.parts_done.store(rec.parts_done, Ordering::Relaxed);
            next_id = next_id.max(rec.id + 1);
            entries.insert(
                rec.id,
                Entry {
                    segs: Arc::new(Mutex::new(rec.segments.clone())),
                    audio_segs: Arc::new(Mutex::new(rec.audio_segments.clone())),
                    limiter: Arc::new(SpeedLimiter::new(rec.speed_limit_kb.unwrap_or(0) * 1024)),
                    rec,
                    progress,
                    task: None,
                    speed: SpeedMeter::default(),
                    quota_prev: 0,
                    active_mark: None,
                },
            );
        }
        let startup_queues: Vec<u64> =
            settings.queues.iter().filter(|q| q.schedule.on_startup).map(|q| q.id).collect();

        let mgr = Arc::new(Manager {
            inner: Mutex::new(Inner {
                entries,
                next_id,
                dirty: false,
                last_save: Instant::now(),
                sched_minute: None,
                completed: Vec::new(),
                exit_requested: false,
                when_all_done: AfterDone::Nothing,
                pending_done: Vec::new(),
                all_done_seen_active: false,
                events: Vec::new(),
                power_request: None,
                quota_log: VecDeque::new(),
                quota_paused: Vec::new(),
                quota_blocked: false,
                retry_waiting: false,
                queue_armed: HashSet::new(),
                stats,
            }),
            settings: RwLock::new(settings),
            shared,
            proxy: Mutex::new(proxy),
            rt: rt.clone(),
            torrents: Arc::new(bt::Torrents::new(&data_dir.join("torrents"))),
            data_dir,
            relink: Mutex::new(HashSet::new()),
            waker: Mutex::new(None),
            torrent_live: Mutex::new(HashMap::new()),
            limit_now: std::sync::atomic::AtomicU64::new(u64::MAX),
            ticks: std::sync::atomic::AtomicU64::new(0),
            aria2_task: Mutex::new(None),
        });
        mgr.restart_aria2();

        for q in startup_queues {
            mgr.start_queue(q);
        }
        let m = mgr.clone();
        rt.spawn(async move {
            let mut every = tokio::time::interval(Duration::from_millis(200));
            loop {
                every.tick().await;
                m.tick();
            }
        });
        Ok(mgr)
    }

    // ---------------------------------------------------------------- settings

    pub fn settings(&self) -> Settings {
        self.settings.read_ok().clone()
    }

    pub fn set_settings(self: &Arc<Self>, mut s: Settings) -> anyhow::Result<()> {
        let aria2_was = {
            let cur = self.settings.read_ok();
            (cur.aria2_on, cur.aria2_port, cur.aria2_secret.clone())
        };
        if s.aria2_on && s.aria2_secret.as_deref().is_none_or(|x| x.trim().is_empty()) {
            s.aria2_secret = Some(crate::secret::random_token());
        }
        let before = self.settings.read_ok().connections();
        if s.connections() != before {
            // Options > connections: every download that is not finished takes
            // the new number, a running one at once (no restart)
            let mut inner = self.inner.lock_ok();
            for e in inner.entries.values_mut() {
                if e.rec.status == Status::Completed || e.rec.kind == DownloadKind::Torrent {
                    continue;
                }
                let n = s.connections_for(&e.rec.url, s.connections());
                e.rec.connections = n;
                e.progress.want_connections.store(n, Ordering::Relaxed);
                // the user's own number: not raised again by itself
                e.progress.lowered_at.store(0, Ordering::Relaxed);
            }
            inner.dirty = true;
        }
        let limit = limit_for(&s, system::idle_secs());
        self.limit_now.store(limit, Ordering::Relaxed);
        self.shared.limiter.set_rate(limit);
        ytdlp::set_mp3_kbps(s.mp3_kbps);
        let proxy = ProxyConfig::from_settings(&s);
        if *self.proxy.lock_ok() != proxy {
            self.shared.set_client(build_client_with(&proxy)?);
            *self.proxy.lock_ok() = proxy;
        }
        crate::http::set_site_rules(s.server_limits.clone());
        let aria2_now = (s.aria2_on, s.aria2_port, s.aria2_secret.clone());
        s.save(&self.data_dir.join("settings.json"))?;
        s.create_folders();
        *self.settings.write_ok() = s;
        if aria2_now != aria2_was {
            self.restart_aria2();
        }
        self.pump();
        Ok(())
    }

    /// (Re)start the aria2 RPC server from the settings now in force:
    /// stop the old one, listen again when it is on.
    fn restart_aria2(self: &Arc<Self>) {
        if let Some(h) = self.aria2_task.lock_ok().take() {
            h.abort();
        }
        let s = self.settings();
        if s.aria2_on {
            let secret = s.aria2_secret.clone().unwrap_or_default();
            let port = if s.aria2_port == 0 { 6800 } else { s.aria2_port };
            *self.aria2_task.lock_ok() = Some(crate::aria2::spawn(self.clone(), port, secret));
        }
    }

    /// Add a download and give its aria2 GID (its id, in hex).
    pub fn add_gid(self: &Arc<Self>, req: NewDownload) -> String {
        format!("{:016x}", self.add(req))
    }

    /// A .torrent received as bytes (aria2.addTorrent): kept in our own
    /// folder, then added like a torrent file from the disk.
    pub fn add_torrent_bytes(self: &Arc<Self>, bytes: &[u8]) -> anyhow::Result<String> {
        let dir = self.data_dir.join("torrents").join("from-aria2");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{}.torrent", crate::secret::random_token()));
        std::fs::write(&path, bytes)?;
        Ok(self.add_gid(NewDownload {
            url: path.to_string_lossy().into_owned(),
            start: true,
            ..Default::default()
        }))
    }

    pub fn runtime(&self) -> &Handle {
        &self.rt
    }

    // ---------------------------------------------------------------- actions

    /// Look at a URL without downloading it (for the "add" dialog).
    pub async fn probe(&self, url: &str, headers: &RequestHeaders) -> anyhow::Result<ProbeResult> {
        let (ua, headers) = {
            let s = self.settings.read_ok();
            (s.user_agent.clone(), with_site_rule(&s, url, &with_login(&s, url, headers)))
        };
        if crate::ftp::is_ftp(url) {
            return ftp_probe(url, &headers).await;
        }
        http::probe(&self.shared.client(), url, &headers, &ua).await
    }

    /// The HTTP client (with the proxy settings), for the site grabber.
    /// A .torrent file from a web address (a link clicked in the browser):
    /// fetched at once and kept in our data folder, so the torrent window can
    /// show what it shares. Never more than a few MB, and only a real
    /// torrent file is kept.
    pub async fn fetch_torrent_file(&self, url: &str, headers: &RequestHeaders) -> anyhow::Result<PathBuf> {
        const MAX: usize = 16 << 20;
        let ua = self.settings().user_agent.clone();
        let mut resp = http::request(&self.client(), url, headers, &ua).send_ordered().await?.error_for_status()?;
        if resp.content_length().is_some_and(|n| n > MAX as u64) {
            anyhow::bail!("too big for a .torrent file");
        }
        let mut data = Vec::new();
        while let Some(chunk) = resp.chunk().await? {
            data.extend_from_slice(&chunk);
            if data.len() > MAX {
                anyhow::bail!("too big for a .torrent file");
            }
        }
        let info = torrent::parse_torrent(&data)?;
        let dir = self.data_dir.join("torrents").join("from-browser");
        std::fs::create_dir_all(&dir)?;
        // a name of our own: never a path from the server
        let stem: String = info.name.chars().filter(|c| c.is_alphanumeric() || " -_.()[]".contains(*c)).take(80).collect();
        let stem = if stem.trim().is_empty() { "download".to_string() } else { stem.trim().to_string() };
        let path = dir.join(filename::unique_name(&dir, &format!("{stem}.torrent")));
        std::fs::write(&path, &data)?;
        Ok(path)
    }

    pub fn client(&self) -> reqwest::Client {
        self.shared.client()
    }

    pub fn add(self: &Arc<Self>, mut req: NewDownload) -> DownloadId {
        // an FTP address with its login in it: the login is kept apart (and
        // encrypted), the address without it
        if crate::ftp::is_ftp(&req.url) {
            if let Some(login) = crate::ftp::Site::login_in(&req.url) {
                if req.headers.auth.is_none() {
                    req.headers.auth = Some(login);
                }
                req.url = crate::ftp::Site::without_password(&req.url);
            }
        }
        let settings = self.settings();
        let probe = req.probe.clone();
        let auto_name = req.file_name.as_deref().map(|s| s.trim().is_empty()).unwrap_or(true) && req.probe.is_none();
        let wanted = req
            .file_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(filename::sanitize)
            .or_else(|| probe.as_ref().map(|p| p.file_name.clone()))
            .or_else(|| filename::from_url(&req.url).map(|n| filename::sanitize(&n)))
            .unwrap_or_else(|| "download".into());
        // torrents: the name they share under, the category of their biggest file
        let is_torrent = torrent::is_torrent_source(&req.url);
        let torrent_info = (is_torrent && !torrent::is_magnet(&req.url))
            .then(|| std::fs::read(&req.url).ok().and_then(|d| torrent::parse_torrent(&d).ok()))
            .flatten();
        let wanted = if is_torrent && req.file_name.as_deref().map(|s| s.trim().is_empty()).unwrap_or(true) {
            torrent_info
                .as_ref()
                .map(|i| i.name.clone())
                .or_else(|| torrent::magnet_name(&req.url))
                .map(|n| filename::sanitize(&n))
                .unwrap_or_else(|| "torrent".into())
        } else {
            wanted
        };
        let category = match torrent_info.as_ref().and_then(|i| i.files.iter().max_by_key(|f| f.size)) {
            Some(big) => settings.category_of(&big.path, ""),
            None => settings.category_of(&wanted, &req.url),
        };
        let queue_folder = req
            .queue
            .and_then(|q| settings.queue(q))
            .and_then(|q| q.folder.clone())
            .filter(|d| !d.as_os_str().is_empty());
        let dir = req
            .save_dir
            .clone()
            .filter(|d| !d.as_os_str().is_empty())
            .or(queue_folder)
            .unwrap_or_else(|| settings.dir_for(&category));
        let _ = std::fs::create_dir_all(&dir);

        let audio_url = req.audio_url.clone().filter(|u| !u.trim().is_empty());
        let kind = if is_torrent {
            DownloadKind::Torrent
        } else if audio_url.is_some() {
            DownloadKind::Dash
        } else {
            probe.as_ref().map(|p| p.kind).unwrap_or_else(|| {
            if req.url.to_ascii_lowercase().split('?').next().unwrap_or("").ends_with(".m3u8") {
                DownloadKind::Hls
            } else {
                DownloadKind::Http
            }
        })
        };

        // a part of a video: its name says which part
        let clip = req.clip.filter(|_| !is_torrent);
        let wanted = match &clip {
            Some(c) => DownloadRecord::clip_name(&wanted, c),
            None => wanted,
        };
        let mut inner = self.inner.lock_ok();
        // a torrent keeps its own name: that is the folder / file it makes
        // "Replace it": the same name (the file there goes once this one is
        // complete), unless another unfinished download takes that name
        let replace = req.replace && !is_torrent && !name_in_use(&inner, &dir, &wanted);
        let file_name = if is_torrent || replace { wanted.clone() } else { free_name(&inner, &dir, &wanted) };
        let id = inner.next_id;
        inner.next_id += 1;
        // our own copy of the .torrent file (the one given may be deleted)
        let mut url = req.url.clone();
        if is_torrent && !torrent::is_magnet(&url) {
            let keep = self.data_dir.join("torrents").join(format!("{id}.torrent"));
            if std::fs::create_dir_all(keep.parent().unwrap_or(&self.data_dir)).is_ok() && std::fs::copy(&url, &keep).is_ok() {
                url = keep.to_string_lossy().into_owned();
            }
        }
        let early = req.early;
        let mirrors = clean_mirrors(&req.mirrors, &url);
        let rec = DownloadRecord {
            id,
            url,
            final_url: probe.as_ref().map(|p| p.final_url.clone()),
            file_name,
            save_dir: dir,
            kind,
            // for Dash the real total (video + audio) is known once it starts
            total_size: match kind {
                DownloadKind::Dash => None,
                DownloadKind::Torrent => torrent_info.as_ref().map(|i| i.total),
                _ => probe.as_ref().and_then(|p| p.total_size),
            },
            resumable: probe.as_ref().map(|p| p.resumable).unwrap_or(false),
            segments: Vec::new(),
            audio_url,
            audio_segments: Vec::new(),
            video_size: None,
            source_page: req.source_page.clone(),
            source_key: req.source_key.clone(),
            queue: req.queue,
            auto_name,
            description: req.description.clone().filter(|d| !d.trim().is_empty()),
            group: req.group,
            speed_limit_kb: None,
            on_complete: AfterDone::Nothing,
            downloaded: 0,
            active_secs: 0,
            parts_total: 0,
            parts_done: 0,
            status: if req.start { Status::Queued } else { Status::Paused },
            error: None,
            headers: req.headers,
            connections: req.connections.unwrap_or(settings.connections()).clamp(1, 64),
            category,
            added_at: Utc::now(),
            finished_at: None,
            temp_dir: settings
                .temp_dir
                .clone()
                .filter(|t| !t.as_os_str().is_empty() && std::fs::create_dir_all(t).is_ok()),
            queue_pos: id,
            last_try: None,
            server_time: probe.as_ref().and_then(|p| p.last_modified),
            etag: probe.as_ref().and_then(|p| p.etag.clone()),
            retry_count: 0,
            pick_quality: req.pick_quality.clone(),
            work_stem: None,
            torrent_select: req.torrent_select.clone().filter(|s| !s.trim().is_empty()),
            torrent_files: Vec::new(),
            torrent_trackers: Vec::new(),
            torrent_first_last: false,
            torrent_recheck: false,
            clip,
            checksum: req
                .checksum
                .as_deref()
                .and_then(crate::checksum::Expected::parse)
                // a digest the server sent is of the bytes it sent: when
                // those are decoded after the download, it would not match
                .or_else(|| {
                    probe.as_ref().and_then(|p| {
                        crate::http::encoding_to_decode(p.content_encoding.as_deref(), &p.file_name, p.content_type.as_deref())
                            .is_none()
                            .then(|| p.digest.as_deref())
                            .flatten()
                    }).and_then(crate::checksum::Expected::parse)
                })
                .map(|e| e.text()),
            content_encoding: probe.as_ref().and_then(|p| {
                crate::http::encoding_to_decode(p.content_encoding.as_deref(), &p.file_name, p.content_type.as_deref())
            }),
            mirrors,
            replace_file: replace,
            subs: req.subs.clone().filter(|s| !s.trim().is_empty()),
        };
        let mut rec = rec;
        if early {
            // parts get a fixed name in a fixed folder: name and folder can still change
            rec.work_stem = Some(format!(".ezoo-{id}"));
            if rec.temp_dir.is_none() {
                rec.temp_dir = Some(rec.save_dir.clone());
            }
            rec.auto_name = false;
        }
        inner.entries.insert(
            id,
            Entry {
                rec,
                segs: Arc::new(Mutex::new(Vec::new())),
                audio_segs: Arc::new(Mutex::new(Vec::new())),
                limiter: Arc::new(SpeedLimiter::new(0)),
                progress: Arc::new(Progress::default()),
                task: None,
                speed: SpeedMeter::default(),
                quota_prev: 0,
                active_mark: None,
            },
        );
        inner.dirty = true;
        drop(inner);
        self.pump();
        id
    }

    /// Resume / start one download (it waits in the queue if too many run).
    pub fn start(self: &Arc<Self>, id: DownloadId) {
        {
            let mut inner = self.inner.lock_ok();
            if let Some(e) = inner.entries.get_mut(&id) {
                if matches!(e.rec.status, Status::Paused | Status::Failed) {
                    e.rec.status = Status::Queued;
                    e.rec.error = None;
                }
            }
            inner.dirty = true;
        }
        self.pump();
    }

    pub fn pause(&self, id: DownloadId) {
        let mut inner = self.inner.lock_ok();
        if let Some(e) = inner.entries.get_mut(&id) {
            if e.rec.status.is_running() || e.rec.status == Status::Queued {
                e.rec.status = Status::Paused;
            }
            if let Some(t) = &e.task {
                t.cancel();
            }
        }
        inner.dirty = true;
    }

    pub fn start_all(self: &Arc<Self>) {
        {
            let mut inner = self.inner.lock_ok();
            for e in inner.entries.values_mut() {
                if matches!(e.rec.status, Status::Paused | Status::Failed) {
                    e.rec.status = Status::Queued;
                    e.rec.error = None;
                }
            }
            inner.dirty = true;
        }
        self.pump();
    }

    pub fn pause_all(&self) {
        let mut inner = self.inner.lock_ok();
        for e in inner.entries.values_mut() {
            if e.rec.status.is_running() || e.rec.status == Status::Queued {
                e.rec.status = Status::Paused;
            }
            if let Some(t) = &e.task {
                t.cancel();
            }
        }
        inner.dirty = true;
    }

    /// Remove from the list. Partial data is always deleted; the finished
    /// file only when `delete_file` is true.
    pub fn remove(self: &Arc<Self>, id: DownloadId, delete_file: bool) {
        let entry = {
            let mut inner = self.inner.lock_ok();
            inner.dirty = true;
            inner.entries.remove(&id)
        };
        let Some(entry) = entry else { return };
        if let Some(t) = &entry.task {
            t.cancel();
        }
        let rec = entry.rec;
        let data_dir = self.data_dir.clone();
        let me = self.clone();
        self.torrent_live.lock_ok().remove(&id);
        let hash = (rec.kind == DownloadKind::Torrent).then(|| bt::hash_of(&rec.url)).flatten();
        // the finished file as it is now: only that file is deleted (a new
        // download of the same name may put its own file there meanwhile)
        let file_then = (delete_file && rec.status == Status::Completed && rec.kind != DownloadKind::Torrent)
            .then(|| file_identity(&rec.target_path()))
            .flatten();
        self.rt.spawn(async move {
            // a torrent is let go of (it stops sharing, its files are closed)
            if let Some(h) = hash {
                me.torrents.forget(&h).await;
            }
            // give running connections a moment to close their file handles
            tokio::time::sleep(Duration::from_millis(800)).await;
            // (a torrent's last round may have filled it again meanwhile)
            me.torrent_live.lock_ok().remove(&id);
            for _ in 0..5 {
                let mut ok = remove_temp_files(&rec, &me.paths_in_use());
                if delete_file && rec.status == Status::Completed && rec.kind == DownloadKind::Torrent {
                    ok &= remove_torrent_data(&rec);
                } else if let Some(then) = &file_then {
                    let target = rec.target_path();
                    // still the same file, and no download of the list uses its place
                    if file_identity(&target).as_ref() == Some(then) && !me.paths_in_use().contains(&target) {
                        ok &= std::fs::remove_file(&target).is_ok();
                    }
                }
                // our copy of its .torrent file
                if rec.kind == DownloadKind::Torrent && rec.url.ends_with(".torrent") && Path::new(&rec.url).starts_with(&data_dir) {
                    let _ = std::fs::remove_file(&rec.url);
                }
                if ok {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        });
    }

    /// Remove many downloads from the list at once (files stay on the disk,
    /// unfinished parts are cleaned up): one lock, one background clean-up.
    pub fn remove_many(self: &Arc<Self>, ids: &[DownloadId]) {
        let gone: Vec<Entry> = {
            let mut inner = self.inner.lock_ok();
            inner.dirty = true;
            ids.iter().filter_map(|id| inner.entries.remove(id)).collect()
        };
        if gone.is_empty() {
            return;
        }
        let mut recs = Vec::with_capacity(gone.len());
        let mut hashes = Vec::new();
        for e in gone {
            if let Some(t) = &e.task {
                t.cancel();
            }
            self.torrent_live.lock_ok().remove(&e.rec.id);
            if e.rec.kind == DownloadKind::Torrent {
                hashes.extend(bt::hash_of(&e.rec.url));
            }
            if e.rec.status != Status::Completed {
                recs.push(e.rec);
            }
        }
        if recs.is_empty() && hashes.is_empty() {
            return;
        }
        let me = self.clone();
        self.rt.spawn(async move {
            for h in hashes {
                me.torrents.forget(&h).await;
            }
            tokio::time::sleep(Duration::from_millis(800)).await;
            for _ in 0..5 {
                let mut left = Vec::new();
                let in_use = me.paths_in_use();
                for rec in recs {
                    if !remove_temp_files(&rec, &in_use) {
                        left.push(rec);
                    }
                }
                if left.is_empty() {
                    break;
                }
                recs = left;
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        });
    }

    /// Take a download back completely: stop it and delete everything it
    /// wrote (parts, temporary files and the finished file), as if it had
    /// never started. Used when "Download File Info" is cancelled.
    pub fn discard(self: &Arc<Self>, id: DownloadId) {
        let entry = {
            let mut inner = self.inner.lock_ok();
            inner.dirty = true;
            inner.entries.remove(&id)
        };
        let Some(entry) = entry else { return };
        if let Some(t) = &entry.task {
            t.cancel();
        }
        let rec = entry.rec;
        let me = self.clone();
        self.rt.spawn(async move {
            tokio::time::sleep(Duration::from_millis(800)).await;
            // the file got its name when it was added (a free one), so
            // whatever is there now was written by this download
            for _ in 0..8 {
                let in_use = me.paths_in_use();
                let mut ok = remove_temp_files(&rec, &in_use);
                let target = rec.target_path();
                if target.exists() && !in_use.contains(&target) {
                    ok &= std::fs::remove_file(&target).is_ok();
                }
                if ok {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        });
    }

    /// Move / rename a finished file ("Save as" for downloads that are done).
    /// `replace`: the user agreed to replace a file of that name there.
    pub fn move_file(&self, id: DownloadId, new_path: &Path, replace: bool) -> anyhow::Result<()> {
        // the list is not held while the file moves: a copy to another disk
        // can take minutes and everything else must go on meanwhile
        let from = {
            let inner = self.inner.lock_ok();
            let e = inner.entries.get(&id).ok_or_else(|| anyhow!("download not found"))?;
            if e.rec.status != Status::Completed {
                anyhow::bail!("only finished downloads can be moved");
            }
            e.rec.target_path()
        };
        if from == new_path {
            return Ok(());
        }
        // a file of that name there already is replaced only when the user said so
        if new_path.exists() && !replace {
            anyhow::bail!("a file with this name is already in that folder: {}", new_path.display());
        }
        if let Some(dir) = new_path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        if let Err(e) = std::fs::rename(&from, new_path) {
            if !from.exists() {
                return Err(e.into());
            }
            // another drive: a copy under a passing name first, then the real
            // name, and only then the old file goes
            let tmp = new_path.with_file_name(format!(
                ".{}.ezoo-move",
                new_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            ));
            let copied = std::fs::copy(&from, &tmp).and_then(|n| {
                let same = std::fs::metadata(&from).map(|m| m.len() == n).unwrap_or(false);
                if same {
                    Ok(())
                } else {
                    Err(std::io::Error::other("the copy is not complete"))
                }
            });
            if let Err(e) = copied.and_then(|_| {
                if new_path.exists() && !replace {
                    return Err(std::io::Error::other("a file with this name appeared in that folder"));
                }
                std::fs::rename(&tmp, new_path)
            }) {
                let _ = std::fs::remove_file(&tmp);
                return Err(anyhow!("the file could not be moved: {e}"));
            }
            let _ = std::fs::remove_file(&from);
        }
        let mut inner = self.inner.lock_ok();
        if let Some(e) = inner.entries.get_mut(&id) {
            e.rec.save_dir = new_path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
            if let Some(n) = new_path.file_name() {
                e.rec.file_name = n.to_string_lossy().into_owned();
            }
            e.rec.category = self.settings.read_ok().category_of(&e.rec.file_name, &e.rec.url);
        }
        inner.dirty = true;
        Ok(())
    }

    /// Put every download back into the category its file type says
    /// (after categories were added, changed or deleted).
    pub fn recategorize(&self) {
        let s = self.settings();
        let names = s.category_names();
        let mut inner = self.inner.lock_ok();
        for e in inner.entries.values_mut() {
            let wanted = s.category_of(&e.rec.file_name, &e.rec.url);
            if !names.contains(&e.rec.category) || wanted != "General" {
                e.rec.category = wanted;
            }
        }
        inner.dirty = true;
    }

    /// "Refresh download address": continue an unfinished download from a
    /// new link (the old one expired).
    pub fn set_url(self: &Arc<Self>, id: DownloadId, url: &str, headers: Option<RequestHeaders>) {
        let mut inner = self.inner.lock_ok();
        if let Some(e) = inner.entries.get_mut(&id) {
            if let Some(t) = &e.task {
                t.cancel();
            }
            e.rec.url = url.to_string();
            e.rec.final_url = None;
            if let Some(h) = headers {
                let auth = e.rec.headers.auth.clone();
                e.rec.headers = h;
                if e.rec.headers.auth.is_none() {
                    e.rec.headers.auth = auth;
                }
            }
            if e.rec.status == Status::Failed {
                e.rec.status = Status::Paused;
                e.rec.error = None;
            }
        }
        inner.dirty = true;
    }

    /// Changes from the File Properties window.
    pub fn update_details(&self, id: DownloadId, d: DetailsEdit) -> anyhow::Result<()> {
        let mut inner = self.inner.lock_ok();
        let e = inner.entries.get_mut(&id).ok_or_else(|| anyhow!("download not found"))?;
        if let Some(u) = d.url.filter(|u| !u.trim().is_empty() && *u != e.rec.url) {
            if e.rec.status == Status::Completed {
                anyhow::bail!("the address of a finished download can't be changed");
            }
            e.rec.url = u.trim().to_string();
            e.rec.final_url = None;
        }
        e.rec.headers.referer = d.referer.filter(|r| !r.trim().is_empty());
        e.rec.description = d.description.filter(|r| !r.trim().is_empty());
        if let Some(c) = d.checksum {
            e.rec.checksum = crate::checksum::Expected::parse(&c).map(|x| x.text());
        }
        e.rec.headers.auth = d.auth.filter(|(u, _)| !u.trim().is_empty());
        if let Some(mirrors) = &d.mirrors {
            let own = e.rec.url.clone();
            e.rec.mirrors = clean_mirrors(mirrors, &own);
        }
        inner.dirty = true;
        Ok(())
    }

    /// Unfinished download: save to another folder / name (nothing written yet,
    /// or the temporary file moves along).
    pub fn change_target(&self, id: DownloadId, dir: &Path, name: &str) -> anyhow::Result<()> {
        let mut inner = self.inner.lock_ok();
        let e = inner.entries.get_mut(&id).ok_or_else(|| anyhow!("download not found"))?;
        if e.task.is_some() {
            anyhow::bail!("stop the download first");
        }
        if e.rec.status == Status::Completed {
            anyhow::bail!("use Move / Rename for finished files");
        }
        let old = e.rec.clone();
        std::fs::create_dir_all(dir)?;
        e.rec.save_dir = dir.to_path_buf();
        e.rec.file_name = filename::sanitize(name);
        e.rec.auto_name = false;
        for (from, to) in old.temp_paths().into_iter().zip(e.rec.temp_paths()) {
            if from.exists() && from != to && std::fs::rename(&from, &to).is_err() {
                e.rec.save_dir = old.save_dir.clone();
                e.rec.file_name = old.file_name.clone();
                anyhow::bail!("could not move the partly downloaded data");
            }
        }
        inner.dirty = true;
        Ok(())
    }

    /// The "Download File Info" window was confirmed for a download that
    /// already started in the background: give it the final folder, name,
    /// note and login. Works while it downloads.
    /// What a running torrent's window shows.
    pub fn torrent_live(&self, id: DownloadId) -> Option<TorrentLive> {
        self.torrent_live.lock_ok().get(&id).cloned()
    }

    /// The torrent's files to get ("1,3"; None: all), while it runs too.
    pub fn set_torrent_files(&self, id: DownloadId, select: Option<String>) {
        self.update(id, move |r| r.torrent_select = select.filter(|s| !s.trim().is_empty()));
    }

    /// A tracker the user adds to a torrent (refused: not a tracker address).
    pub fn add_torrent_tracker(&self, id: DownloadId, tracker: &str) -> bool {
        let t = tracker.trim().to_string();
        if !torrent::is_tracker(&t) {
            return false;
        }
        self.update(id, move |r| {
            if !r.torrent_trackers.contains(&t) && r.torrent_trackers.len() < 100 {
                r.torrent_trackers.push(t);
            }
        });
        true
    }

    /// "First and last pieces first" of this torrent.
    pub fn torrent_first_last(&self, id: DownloadId) -> bool {
        self.inner.lock_ok().entries.get(&id).map(|e| e.rec.torrent_first_last).unwrap_or(false)
    }

    /// The first and last pieces of each file first (a video plays sooner).
    pub fn set_torrent_first_last(&self, id: DownloadId, on: bool) {
        self.update(id, move |r| r.torrent_first_last = on);
    }

    /// Check every piece on the disk again (stopped, checked, then on).
    pub fn recheck_torrent(self: &Arc<Self>, id: DownloadId) {
        self.update(id, |r| r.torrent_recheck = true);
        self.pause(id);
        self.start(id);
    }

    /// The torrent's magnet link (to give to someone).
    pub fn magnet_link(&self, id: DownloadId) -> Option<String> {
        let url = {
            let inner = self.inner.lock_ok();
            inner.entries.get(&id).filter(|e| e.rec.kind == DownloadKind::Torrent).map(|e| e.rec.url.clone())?
        };
        if torrent::is_magnet(&url) {
            return Some(url);
        }
        torrent::magnet_of(&std::fs::read(&url).ok()?)
    }

    /// The checksum the finished file must have (None: none of the user's).
    pub fn set_checksum(&self, id: DownloadId, checksum: Option<String>) {
        self.update(id, move |r| {
            if checksum.is_some() {
                r.checksum = checksum;
            }
        });
    }

    /// The file already at the download's place is to be replaced by it
    /// once it is complete ("Replace it"; call before `retarget`).
    pub fn set_replace(&self, id: DownloadId, replace: bool) {
        self.update(id, move |x| x.replace_file = replace);
    }

    pub fn retarget(
        self: &Arc<Self>,
        id: DownloadId,
        dir: &Path,
        name: &str,
        description: Option<String>,
        auth: Option<(String, String)>,
    ) -> anyhow::Result<()> {
        let mut moves: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut first_dir = None;
        let mut first_stem = String::new();
        let (done, running) = {
            let mut inner = self.inner.lock_ok();
            let e = inner.entries.get_mut(&id).ok_or_else(|| anyhow!("download not found"))?;
            e.rec.description = description.filter(|d| !d.trim().is_empty());
            if auth.is_some() || e.rec.headers.auth.is_some() {
                e.rec.headers.auth = auth.filter(|(u, _)| !u.trim().is_empty());
            }
            let done = e.rec.status == Status::Completed;
            if !done {
                let name = filename::sanitize(name);
                if dir != e.rec.save_dir || name != e.rec.file_name {
                    std::fs::create_dir_all(dir)?;
                    // it may be downloading already (in the folder first
                    // chosen): its temporary files go with it to the new
                    // folder (they stayed behind: the first folder's disk
                    // had to have room for all of it, and the file was
                    // copied over at the end), unless the user has a
                    // temporary folder of their own
                    let before = e.rec.temp_paths();
                    let own_temp = e.rec.temp_dir.as_ref().is_some_and(|t| !t.as_os_str().is_empty() && *t != e.rec.save_dir);
                    first_dir = Some(e.rec.work_dir());
                    first_stem = e.rec.temp_stem();
                    e.rec.save_dir = dir.to_path_buf();
                    e.rec.file_name = name;
                    e.rec.category = self.settings.read_ok().category_of(&e.rec.file_name, &e.rec.url);
                    if e.rec.work_stem.is_some() && !own_temp {
                        e.rec.temp_dir = Some(dir.to_path_buf());
                    }
                    let after = e.rec.temp_paths();
                    if e.rec.kind != DownloadKind::Torrent {
                        moves = before.into_iter().zip(after).filter(|(a, b)| a != b && a.exists()).collect();
                    }
                }
            }
            inner.dirty = true;
            (done, inner.entries.get(&id).map(|e| e.task.is_some()).unwrap_or(false))
        };
        // finished already (small file): move the file itself (over a file
        // of that name only when the user said to replace it)
        if done {
            let target = dir.join(filename::sanitize(name));
            let current = self.get(id).map(|v| v.save_path).unwrap_or_default();
            let replace = self.inner.lock_ok().entries.get(&id).is_some_and(|e| e.rec.replace_file);
            if target != current {
                self.move_file(id, &target, replace)?;
            }
            self.update(id, |x| x.replace_file = false);
            return Ok(());
        }
        if moves.is_empty() {
            return Ok(());
        }
        // the files are closed first: it stops for a moment
        if running {
            if let Some(t) = self.inner.lock_ok().entries.get(&id).and_then(|e| e.task.clone()) {
                t.cancel();
            }
            for _ in 0..250 {
                if self.inner.lock_ok().entries.get(&id).map(|e| e.task.is_none()).unwrap_or(true) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        let mut stayed = false;
        for (from, to) in &moves {
            if std::fs::rename(from, to).is_ok() {
                continue;
            }
            // another disk: a small start is copied, a big one stays where it
            // is (copied once, when it is finished)
            let small = from.is_file() && std::fs::metadata(from).map(|m| m.len() <= 512 << 20).unwrap_or(false);
            if small && std::fs::copy(from, to).is_ok() {
                let _ = std::fs::remove_file(from);
            } else {
                let _ = std::fs::remove_file(to);
                stayed = true;
                break;
            }
        }
        if stayed {
            // everything back where it was, the temporary files stay there
            for (from, to) in &moves {
                if to.exists() && !from.exists() {
                    let _ = std::fs::rename(to, from);
                }
            }
            // the same files as before: their folder and their name
            let back = first_dir.clone();
            self.update(id, move |x| {
                x.temp_dir = back;
                x.work_stem = Some(first_stem);
            });
        }
        if running {
            self.start(id);
        }
        Ok(())
    }

    /// Files of a queue in their download order.
    pub fn queue_files(&self, queue: u64) -> Vec<DownloadView> {
        let inner = self.inner.lock_ok();
        let mut v: Vec<DownloadView> =
            inner.entries.values().filter(|e| e.rec.queue == Some(queue)).map(make_view).collect();
        v.sort_by_key(|x| (x.queue_pos, x.id));
        v
    }

    /// Move a file up (-1) or down (+1) inside its queue.
    pub fn move_in_queue(&self, id: DownloadId, delta: i32) {
        let mut inner = self.inner.lock_ok();
        let Some(q) = inner.entries.get(&id).and_then(|e| e.rec.queue) else { return };
        let mut order: Vec<(u64, DownloadId)> = inner
            .entries
            .values()
            .filter(|e| e.rec.queue == Some(q))
            .map(|e| (e.rec.queue_pos, e.rec.id))
            .collect();
        order.sort();
        let Some(i) = order.iter().position(|(_, x)| *x == id) else { return };
        let j = i as i64 + delta as i64;
        if j < 0 || j >= order.len() as i64 {
            return;
        }
        order.swap(i, j as usize);
        // renumber so positions are unique
        for (n, (_, x)) in order.iter().enumerate() {
            if let Some(e) = inner.entries.get_mut(x) {
                e.rec.queue_pos = n as u64 + 1;
            }
        }
        inner.dirty = true;
    }

    /// Sounds, messages: what happened since the last call.
    pub fn take_events(&self) -> Vec<Event> {
        std::mem::take(&mut self.inner.lock_ok().events)
    }

    /// Shut down / sleep / hibernate asked for (the app shows a countdown first).
    /// A new number for downloads added together (a playlist, a batch).
    pub fn new_group(&self) -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let base = Utc::now().timestamp_millis().max(1) as u64;
        base.wrapping_mul(1000) + NEXT.fetch_add(1, Ordering::Relaxed) % 1000
    }

    /// How the downloads added together with others are doing: (all,
    /// finished, failed, still running or waiting).
    pub fn group_state(&self, group: u64) -> (usize, usize, usize, bool) {
        let inner = self.inner.lock_ok();
        let mut s = (0, 0, 0, false);
        for e in inner.entries.values().filter(|e| e.rec.group == Some(group)) {
            s.0 += 1;
            match e.rec.status {
                Status::Completed => s.1 += 1,
                Status::Failed => s.2 += 1,
                _ => {}
            }
            if e.task.is_some() || e.rec.status == Status::Queued {
                s.3 = true;
            }
        }
        s
    }

    /// A download still putting its file together (joining its parts,
    /// converting, checking it, moving it into its folder): its name. The
    /// computer is not shut down while there is one.
    pub fn finishing(&self) -> Option<String> {
        let inner = self.inner.lock_ok();
        inner
            .entries
            .values()
            .find(|e| e.task.is_some() && (e.progress.assembling.load(Ordering::Relaxed) || e.progress.step.load(Ordering::Relaxed) != 0))
            .map(|e| e.rec.file_name.clone())
    }

    pub fn take_power_request(&self) -> Option<AfterDone> {
        self.inner.lock_ok().power_request.take()
    }

    /// Speed limit for one download (None = no limit). Takes effect at once.
    pub fn set_download_limit(&self, id: DownloadId, kb: Option<u64>) {
        let mut inner = self.inner.lock_ok();
        if let Some(e) = inner.entries.get_mut(&id) {
            e.rec.speed_limit_kb = kb.filter(|k| *k > 0);
            e.limiter.set_rate(e.rec.speed_limit_kb.unwrap_or(0) * 1024);
        }
        inner.dirty = true;
    }

    /// What to do when this download finishes (shut down, sleep...).
    pub fn set_on_complete(&self, id: DownloadId, action: AfterDone) {
        let mut inner = self.inner.lock_ok();
        if let Some(e) = inner.entries.get_mut(&id) {
            e.rec.on_complete = action;
        }
        inner.dirty = true;
    }

    /// What to do once every running and waiting download has finished.
    pub fn set_when_all_done(&self, action: AfterDone) {
        let mut inner = self.inner.lock_ok();
        inner.when_all_done = action;
        inner.all_done_seen_active = false;
    }

    pub fn when_all_done(&self) -> AfterDone {
        self.inner.lock_ok().when_all_done
    }

    /// Every address in the list (for "Export").
    pub fn all_urls(&self) -> Vec<String> {
        let inner = self.inner.lock_ok();
        inner
            .entries
            .values()
            .map(|e| e.rec.source_page.clone().unwrap_or_else(|| e.rec.url.clone()))
            .collect()
    }

    /// Is this address already in the list? Returns its id.
    pub fn find_url(&self, url: &str) -> Option<DownloadId> {
        let inner = self.inner.lock_ok();
        inner
            .entries
            .values()
            .find(|e| e.rec.url == url || e.rec.source_page.as_deref() == Some(url))
            .map(|e| e.rec.id)
    }

    pub fn remove_completed(&self) {
        let mut inner = self.inner.lock_ok();
        inner.entries.retain(|_, e| e.rec.status != Status::Completed);
        inner.dirty = true;
    }

    /// Finished downloads whose file is gone (folder still there): how many
    /// entries the list would lose. Checked when asked, never in the
    /// background (a folder on a sleeping drive must not look "missing").
    pub fn missing_count(&self) -> usize {
        self.inner.lock_ok().entries.values().filter(|e| e.rec.file_missing()).count()
    }

    /// Take the finished downloads whose file is gone off the list.
    /// Entries only: no file is ever deleted here.
    pub fn remove_missing(&self) {
        let mut inner = self.inner.lock_ok();
        inner.entries.retain(|_, e| !e.rec.file_missing());
        inner.dirty = true;
    }

    /// The Statistics window's numbers (counted at every download's end,
    /// kept in stats.json next to the list, on this computer only).
    pub fn statistics(&self) -> crate::model::StatsView {
        self.inner.lock_ok().stats.view()
    }

    /// Forget every number Statistics counted.
    pub fn reset_statistics(&self) {
        self.inner.lock_ok().stats = Stats::default();
        let _ = store::write_json_atomic(&self.data_dir.join("stats.json"), &Stats::default());
    }

    /// Where a download's .zip lives for listing/extraction: its final
    /// address, the headers that worked, the User-Agent and its size.
    async fn zip_source(&self, rec: &DownloadRecord) -> anyhow::Result<(String, RequestHeaders, String, u64)> {
        let settings = self.settings();
        let p = self.probe(&rec.url, &rec.headers).await?;
        let total = p.total_size.ok_or_else(|| anyhow!("the server did not say the size - its zip cannot be listed"))?;
        let headers = p.headers_used.unwrap_or_else(|| {
            with_site_rule(&settings, &rec.url, &with_login(&settings, &rec.url, &rec.headers))
        });
        Ok((p.final_url, headers, settings.user_agent.clone(), total))
    }

    /// The files inside a downloaded .zip, without downloading more of
    /// it than its list (see `remotezip`).
    pub async fn zip_entries(&self, id: DownloadId) -> anyhow::Result<Vec<crate::remotezip::RemoteEntry>> {
        let rec = {
            let inner = self.inner.lock_ok();
            inner.entries.get(&id).map(|e| e.rec.clone()).ok_or_else(|| anyhow!("download not found"))?
        };
        let (url, headers, ua, total) = self.zip_source(&rec).await?;
        crate::remotezip::list_zip(&self.shared.client(), &url, &headers, &ua, total).await
    }

    /// Unpack the named files of a downloaded .zip into `dest_dir`
    /// (their folders inside it are kept; a name already there is
    /// numbered, never replaced). Returns how many were unpacked.
    pub async fn extract_zip_entries(
        &self,
        id: DownloadId,
        names: &[String],
        dest_dir: &Path,
    ) -> anyhow::Result<usize> {
        let rec = {
            let inner = self.inner.lock_ok();
            inner.entries.get(&id).map(|e| e.rec.clone()).ok_or_else(|| anyhow!("download not found"))?
        };
        let (url, headers, ua, total) = self.zip_source(&rec).await?;
        let client = self.shared.client();
        let entries = crate::remotezip::list_zip(&client, &url, &headers, &ua, total).await?;
        let mut done = 0usize;
        for e in entries.iter().filter(|e| names.iter().any(|n| n == &e.name)) {
            let Some(rel) = crate::unzip::inside(dest_dir, &e.name) else { continue };
            let dest = if rel.exists() {
                let Some(fname) = rel.file_name() else { continue };
                let parent = rel.parent().unwrap_or(dest_dir);
                parent.join(filename::unique_name(parent, &fname.to_string_lossy()))
            } else {
                rel
            };
            crate::remotezip::extract_entry(&client, &url, &headers, &ua, e, &dest, &CancellationToken::new()).await?;
            done += 1;
        }
        Ok(done)
    }

    /// Start a failed/finished download again from zero.
    pub fn restart(self: &Arc<Self>, id: DownloadId) {
        {
            let mut inner = self.inner.lock_ok();
            let Some(e) = inner.entries.get_mut(&id) else { return };
            if e.task.is_some() {
                return;
            }
            let rec = e.rec.clone();
            let in_use = paths_in_use_but(&inner, id);
            remove_temp_files(&rec, &in_use);
            let Some(e) = inner.entries.get_mut(&id) else { return };
            e.segs.lock_ok().clear();
            e.audio_segs.lock_ok().clear();
            e.progress.bytes.store(0, Ordering::Relaxed);
            e.progress.parts_done.store(0, Ordering::Relaxed);
            e.rec.downloaded = 0;
            e.rec.parts_done = 0;
            e.rec.status = Status::Queued;
            e.rec.error = None;
            inner.dirty = true;
        }
        self.pump();
    }

    // ---------------------------------------------------------------- queries

    /// Every download, for the list (without the part tables: the list does
    /// not show them, and copying them several times a second costs).
    pub fn snapshot(&self) -> Vec<DownloadView> {
        let inner = self.inner.lock_ok();
        inner.entries.values().map(|e| view_of(e, false)).collect()
    }

    /// One download (cheap: used many times a second by progress windows).
    /// What can be watched / listened to of a download that is still
    /// running: the part of each file from its start with no gap (players
    /// stop at the first gap). `None`: nothing yet, or a kind that can't be
    /// played before it is done (streams joined at the end, torrents).
    pub fn preview_source(&self, id: DownloadId) -> Option<PreviewSource> {
        let inner = self.inner.lock_ok();
        let e = inner.entries.get(&id)?;
        if e.rec.status == Status::Completed {
            return None;
        }
        match e.rec.kind {
            DownloadKind::Http => {
                let segs = e.segs.lock_ok().clone();
                let ready = if segs.is_empty() { e.progress.bytes.load(Ordering::Relaxed) } else { ready_from_start(&segs) };
                let path = e.rec.part_path();
                (ready > 0 && path.exists()).then_some(PreviewSource::File { path, ready })
            }
            // picture and sound come as two files (YouTube): both are needed
            DownloadKind::Dash => {
                let (video, audio) = (e.rec.video_part_path(), e.rec.audio_part_path());
                let video_ready = ready_from_start(&e.segs.lock_ok());
                let audio_ready = ready_from_start(&e.audio_segs.lock_ok());
                (video_ready > 0 && video.exists()).then(|| PreviewSource::Pair {
                    video,
                    video_ready,
                    audio: (audio_ready > 0 && audio.exists()).then_some(audio),
                    audio_ready,
                })
            }
            DownloadKind::Hls | DownloadKind::Torrent => None,
        }
    }

    pub fn get(&self, id: DownloadId) -> Option<DownloadView> {
        self.inner.lock_ok().entries.get(&id).map(make_view)
    }

    /// Downloads that finished since the last call (for the "complete" popup).
    pub fn take_completed(&self) -> Vec<DownloadId> {
        std::mem::take(&mut self.inner.lock_ok().completed)
    }

    /// The scheduler asked the app to close.
    pub fn take_exit_request(&self) -> bool {
        std::mem::take(&mut self.inner.lock_ok().exit_requested)
    }

    /// Stop everything and write the state to disk (call before exiting).
    pub fn shutdown(&self) {
        let records = {
            let mut inner = self.inner.lock_ok();
            for e in inner.entries.values_mut() {
                if let Some(t) = &e.task {
                    t.cancel();
                }
                if e.rec.status.is_running() || e.rec.status == Status::Queued {
                    e.rec.status = Status::Paused;
                }
            }
            collect_records(&inner)
        };
        let _ = store::save_downloads(&self.data_dir.join("downloads.json"), &records);
    }

    // ---------------------------------------------------------------- internals

    /// Launch waiting downloads while there are free slots: no global limit
    /// unless set in options, and each queue runs its own number of files at
    /// a time (1 = one after another).
    fn pump(self: &Arc<Self>) {
        let settings = self.settings.read_ok().clone();
        let mut launch = Vec::new();
        {
            let mut inner = self.inner.lock_ok();
            if inner.quota_blocked {
                return;
            }
            let mut running = inner.entries.values().filter(|e| e.task.is_some()).count();
            let mut per_queue: HashMap<u64, usize> = HashMap::new();
            for e in inner.entries.values().filter(|e| e.task.is_some()) {
                if let Some(q) = e.rec.queue {
                    *per_queue.entry(q).or_default() += 1;
                }
            }
            // queue files go in their queue order
            let mut order: Vec<(u64, DownloadId)> = inner
                .entries
                .values()
                .filter(|e| e.rec.status == Status::Queued && e.task.is_none())
                .map(|e| (if e.rec.queue.is_some() { e.rec.queue_pos } else { e.rec.id }, e.rec.id))
                .collect();
            order.sort();
            let mut waiting = false;
            for (_, id) in order {
                let Some(e) = inner.entries.get_mut(&id) else { continue };
                // tried again by the queue: not at once (the same trouble,
                // a site that wants a pause), a little later
                if e.rec.retry_count > 0
                    && e.rec.error.as_deref().is_some_and(|x| x.ends_with(TRYING_AGAIN))
                    && e.rec.last_try.is_some_and(|t| Utc::now().signed_duration_since(t) < chrono::Duration::from_std(RETRY_WAIT).unwrap_or_default())
                {
                    waiting = true;
                    continue;
                }
                // its data is all here (only the joining / moving is left,
                // after the program was closed): it does not wait for a free place
                let ready = {
                    let segs = e.segs.lock_ok();
                    let audio = e.audio_segs.lock_ok();
                    e.rec.kind != DownloadKind::Torrent
                        && e.rec.clip.is_none()
                        && !segs.is_empty()
                        && segments::all_finished(&segs)
                        && (e.rec.kind != DownloadKind::Dash || (!audio.is_empty() && segments::all_finished(&audio)))
                };
                if !ready && settings.max_active > 0 && running >= settings.max_active as usize {
                    continue;
                }
                if e.rec.status != Status::Queued || e.task.is_some() {
                    continue;
                }
                if let Some(q) = e.rec.queue {
                    let limit = settings.queue(q).map(|d| d.max_parallel).unwrap_or(1);
                    let now = per_queue.get(&q).copied().unwrap_or(0);
                    if limit > 0 && now >= limit as usize {
                        continue;
                    }
                    *per_queue.entry(q).or_default() += 1;
                }
                let token = CancellationToken::new();
                e.task = Some(token.clone());
                e.rec.status = Status::Connecting;
                e.rec.last_try = Some(Utc::now());
                e.progress.assembling.store(false, Ordering::Relaxed);
                launch.push((id, token));
                running += 1;
            }
            inner.retry_waiting = waiting;
        }
        for (id, token) in launch {
            let m = self.clone();
            self.rt.spawn(async move { m.run_entry(id, token).await });
        }
    }

    // ---------------------------------------------------------------- queues

    /// Start every unfinished download in a queue (they run one after another,
    /// or as many at a time as the queue allows).
    pub fn start_queue(self: &Arc<Self>, queue: u64) {
        {
            let mut inner = self.inner.lock_ok();
            let mut any = false;
            for e in inner.entries.values_mut() {
                if e.rec.queue == Some(queue) && matches!(e.rec.status, Status::Paused | Status::Failed) {
                    e.rec.status = Status::Queued;
                    e.rec.error = None;
                    e.rec.retry_count = 0;
                }
                any |= e.rec.queue == Some(queue) && (e.rec.status == Status::Queued || e.task.is_some());
            }
            if any {
                inner.queue_armed.insert(queue);
                inner.events.push(Event::QueueStarted(queue));
            }
            inner.dirty = true;
        }
        self.pump();
    }

    /// Is any file of this queue running or waiting?
    pub fn queue_running(&self, queue: u64) -> bool {
        let inner = self.inner.lock_ok();
        inner
            .entries
            .values()
            .any(|e| e.rec.queue == Some(queue) && (e.task.is_some() || e.rec.status == Status::Queued))
    }

    pub fn stop_queue(&self, queue: u64) {
        let mut inner = self.inner.lock_ok();
        inner.queue_armed.remove(&queue);
        for e in inner.entries.values_mut() {
            if e.rec.queue != Some(queue) {
                continue;
            }
            if e.rec.status.is_running() || e.rec.status == Status::Queued {
                e.rec.status = Status::Paused;
            }
            if let Some(t) = &e.task {
                t.cancel();
            }
        }
        inner.dirty = true;
    }

    /// Put a download into a queue (None = take it out of any queue).
    pub fn set_queue(self: &Arc<Self>, id: DownloadId, queue: Option<u64>) {
        {
            let mut inner = self.inner.lock_ok();
            let last = inner
                .entries
                .values()
                .filter(|e| queue.is_some() && e.rec.queue == queue)
                .map(|e| e.rec.queue_pos)
                .max()
                .unwrap_or(0);
            if let Some(e) = inner.entries.get_mut(&id) {
                if e.rec.queue != queue {
                    e.rec.queue = queue;
                    // goes to the end of its new queue
                    e.rec.queue_pos = last.max(e.rec.id) + 1;
                }
            }
            inner.dirty = true;
        }
        self.pump();
    }

    /// Create a queue and return its id.
    pub fn add_queue(self: &Arc<Self>, name: &str, max_parallel: u32, folder: Option<PathBuf>) -> anyhow::Result<u64> {
        let mut s = self.settings();
        let id = s.queues.iter().map(|q| q.id).max().unwrap_or(MAIN_QUEUE) + 1;
        s.queues.push(QueueDef::new(id, name.trim(), max_parallel, folder));
        self.set_settings(s)?;
        Ok(id)
    }

    pub fn update_queue(self: &Arc<Self>, def: QueueDef) -> anyhow::Result<()> {
        let mut s = self.settings();
        if let Some(q) = s.queues.iter_mut().find(|q| q.id == def.id) {
            *q = def;
        }
        self.set_settings(s)
    }

    /// Delete a queue; its downloads move to the main queue.
    pub fn delete_queue(self: &Arc<Self>, id: u64) -> anyhow::Result<()> {
        if id == MAIN_QUEUE {
            anyhow::bail!("the main queue can't be deleted");
        }
        {
            let mut inner = self.inner.lock_ok();
            for e in inner.entries.values_mut() {
                if e.rec.queue == Some(id) {
                    e.rec.queue = Some(MAIN_QUEUE);
                }
            }
            inner.dirty = true;
        }
        let mut s = self.settings();
        s.queues.retain(|q| q.id != id);
        self.set_settings(s)
    }

    async fn run_entry(self: Arc<Self>, id: DownloadId, cancel: CancellationToken) {
        let progress = self.inner.lock_ok().entries.get(&id).map(|e| e.progress.clone());
        let mut tries = 0u32;
        // server trouble: tries without anything new downloaded in between
        let mut stuck = 0u32;
        // new links fetched because the old one stopped working
        let mut relinks = 0u32;
        // the bytes when a new link was fetched last: a link that worked a
        // while again starts the count anew (a long download whose link
        // expires every few hours is not given up after 6)
        let mut relink_bytes = 0u64;
        // a download without resume started again from the beginning
        let mut restarts = 0u32;
        let mut last_bytes = progress.as_ref().map(|p| p.bytes.load(Ordering::Relaxed)).unwrap_or(0);
        let result = loop {
            let r = self.run_download(id, cancel.clone()).await;
            match (&r, &progress) {
                // no internet when starting (or the whole transfer broke off):
                // wait in place and try again until it is back or the user stops it
                (Err(e), Some(p)) if !cancel.is_cancelled() && !e.is::<Cancelled>() && http::is_network_error(e) => {
                    tries += 1;
                    p.waiting.store(true, Ordering::Relaxed);
                    tokio::select! {
                        _ = tokio::time::sleep(http::reconnect_delay(tries)) => {}
                        _ = cancel.cancelled() => break Err(Cancelled.into()),
                    }
                }
                // a busy server, a transfer that broke off (big files): it
                // goes on by itself later, from where it was. Given up only
                // when many tries in a row brought nothing new (hours).
                // the link stopped working (expired): a new one, checked before
                // anything more is written; given up after 6 tries
                // (a download that got nothing yet: 2 tries, it may never have worked)
                (Err(e), Some(p))
                    if !cancel.is_cancelled()
                        && !e.is::<Cancelled>()
                        && http::is_link_gone(e)
                        && relinks < if p.bytes.load(Ordering::Relaxed) > 0 { 6 } else { 2 } =>
                {
                    let now = p.bytes.load(Ordering::Relaxed);
                    if relinks > 0 && now > relink_bytes {
                        relinks = 0;
                    }
                    relink_bytes = now;
                    relinks += 1;
                    self.relink.lock_ok().insert(id);
                    let wait = http::relink_delay(relinks);
                    let note = format!("the link stopped working - getting a new one in {} s (try {relinks})", wait.as_secs());
                    self.update(id, move |x| x.error = Some(note));
                    tokio::select! {
                        _ = tokio::time::sleep(wait) => {}
                        _ = cancel.cancelled() => break Err(Cancelled.into()),
                    }
                }
                (Err(e), Some(p)) if !cancel.is_cancelled() && !e.is::<Cancelled>() && http::is_passing_error(e) && self.resumable(id) => {
                    let now = p.bytes.load(Ordering::Relaxed);
                    stuck = if now > last_bytes { 1 } else { stuck + 1 };
                    last_bytes = now;
                    // about an hour of tries that brought nothing
                    if stuck > 60 {
                        break r;
                    }
                    let wait = http::retry_delay(stuck);
                    let note = format!("{e:#} - trying again in {} s", wait.as_secs());
                    self.update(id, move |x| x.error = Some(note));
                    tokio::select! {
                        _ = tokio::time::sleep(wait) => {}
                        _ = cancel.cancelled() => break Err(Cancelled.into()),
                    }
                }
                // a server that can't resume (no byte ranges) had trouble: it
                // starts again from the beginning by itself, a few times
                (Err(e), Some(_)) if !cancel.is_cancelled() && !e.is::<Cancelled>() && http::is_passing_error(e) && restarts < 3 => {
                    restarts += 1;
                    let wait = http::retry_delay(restarts);
                    let note = format!("{e:#} - the server can't resume, starting again in {} s (try {restarts})", wait.as_secs());
                    self.update(id, move |x| x.error = Some(note));
                    tokio::select! {
                        _ = tokio::time::sleep(wait) => {}
                        _ = cancel.cancelled() => break Err(Cancelled.into()),
                    }
                }
                _ => break r,
            }
        };
        if let Some(p) = &progress {
            p.waiting.store(false, Ordering::Relaxed);
        }
        self.relink.lock_ok().remove(&id);
        let mut stats_save: Option<Stats> = None;
        {
            let mut inner = self.inner.lock_ok();
            let mut finished = false;
            let mut failed = false;
            let mut open_file = false;
            let mut mark: Option<(PathBuf, String, Option<String>)> = None;
            let mut action = AfterDone::Nothing;
            let settings = self.settings();
            if let Some(e) = inner.entries.get_mut(&id) {
                e.task = None;
                e.rec.segments = e.segs.lock_ok().clone();
                e.rec.audio_segments = e.audio_segs.lock_ok().clone();
                e.rec.downloaded = e.progress.bytes.load(Ordering::Relaxed);
                e.rec.parts_total = e.progress.parts_total.load(Ordering::Relaxed);
                e.rec.parts_done = e.progress.parts_done.load(Ordering::Relaxed);
                e.progress.assembling.store(false, Ordering::Relaxed);
                match result {
                    Ok(()) => {
                        e.rec.status = Status::Completed;
                        e.rec.error = None;
                        e.rec.finished_at = Some(Utc::now());
                        e.rec.segments.clear();
                        e.rec.audio_segments.clear();
                        if e.rec.total_size.is_none() {
                            e.rec.total_size = Some(e.rec.downloaded);
                        }
                        e.segs.lock_ok().clear();
                        e.audio_segs.lock_ok().clear();
                        finished = true;
                        mark = Some((
                            e.rec.target_path(),
                            e.rec.final_url.clone().unwrap_or_else(|| e.rec.url.clone()),
                            e.rec.headers.referer.clone(),
                        ));
                        action = std::mem::take(&mut e.rec.on_complete);
                        open_file = e.rec.queue.and_then(|q| settings.queue(q)).map(|q| q.open_when_done).unwrap_or(false);
                    }
                    Err(err) if cancel.is_cancelled() || err.is::<Cancelled>() => {
                        if e.rec.status.is_running() {
                            e.rec.status = Status::Paused;
                        }
                    }
                    Err(err) => {
                        // the queue tries a failed file again a few times
                        let retries = e.rec.queue.and_then(|q| settings.queue(q)).map(|q| q.retries).unwrap_or(0);
                        if e.rec.retry_count < retries {
                            e.rec.retry_count += 1;
                            e.rec.status = Status::Queued;
                            e.rec.error = Some(format!("{err:#}{TRYING_AGAIN}"));
                        } else {
                            e.rec.status = Status::Failed;
                            e.rec.error = Some(format!("{err:#}"));
                            failed = true;
                        }
                    }
                }
                // Statistics: counted now, at the end, so taking the
                // download off the list later keeps it in the numbers
                if finished || failed {
                    let (host, category, bytes, secs) = {
                        let r = &e.rec;
                        (
                            http_download::site_of(r.final_url.as_deref().unwrap_or(&r.url))
                                .unwrap_or_else(|| "—".into()),
                            r.category.clone(),
                            r.downloaded,
                            r.active_secs,
                        )
                    };
                    inner.stats.record(&host, &category, bytes, secs, finished);
                    stats_save = Some(inner.stats.clone());
                }
            }
            // subtitles chosen for this very video (the add-in's "With subtitles")
            let own_subs = if finished { inner.entries.get(&id).and_then(|e| e.rec.subs.clone().map(|s| (e.rec.clone(), s))) } else { None };
            if let Some((rec, subs)) = own_subs {
                if let Some(page) = rec.source_page.clone() {
                    let (fmt, langs) = subs.split_once(':').unwrap_or(("srt", subs.as_str()));
                    let codes: Vec<String> = langs.split(',').map(str::to_string).collect();
                    let srt = fmt != "vtt";
                    let (stem, _) = filename::split_ext(&rec.file_name);
                    let (stem, dir) = (stem.to_string(), rec.save_dir.clone());
                    self.rt.spawn_blocking(move || {
                        let _ = ytdlp::fetch_subtitle_tracks(&page, &dir, &stem, &codes, srt);
                    });
                }
            } else if finished && settings.subtitles && !settings.subtitle_langs.trim().is_empty() {
                // a site's video: its subtitles next to it (when there are any)
                if let Some(e) = inner.entries.get(&id) {
                    if let (Some(page), DownloadKind::Dash | DownloadKind::Http | DownloadKind::Hls) = (e.rec.source_page.clone(), e.rec.kind) {
                        let (dir, langs) = (e.rec.save_dir.clone(), settings.subtitle_langs.clone());
                        let (stem, _) = filename::split_ext(&e.rec.file_name);
                        let stem = stem.to_string();
                        if !matches!(filename::extension(&e.rec.file_name).as_str(), "mp3" | "m4a" | "opus" | "ogg") {
                            self.rt.spawn_blocking(move || {
                                let _ = ytdlp::fetch_subtitles(&page, &dir, &stem, &langs);
                            });
                        }
                    }
                }
            }
            if finished {
                // before anything can open it: the file comes from the internet
                if let Some((path, host, referrer)) = &mark {
                    system::mark_from_internet(path, host, referrer.as_deref());
                }
                inner.completed.push(id);
                inner.events.push(Event::Completed(id));
                if open_file {
                    inner.events.push(Event::OpenFile(id));
                }
            }
            if failed {
                inner.events.push(Event::Failed(id));
            }
            inner.dirty = true;
            drop(inner);
            if let Some(st) = &stats_save {
                let _ = store::write_json_atomic(&self.data_dir.join("stats.json"), st);
            }
            if action != AfterDone::Nothing {
                // this download's own "when done" (turn off, exit...):
                // it waits for everything else too, instead of cutting
                // the downloads still running off
                let mut inner = self.inner.lock_ok();
                inner.pending_done.push(action);
                inner.all_done_seen_active = true;
            }
        }
        self.pump();
        self.check_all_done();
    }

    /// It can go on from where it stopped (a later try keeps what it has).
    fn resumable(&self, id: DownloadId) -> bool {
        let inner = self.inner.lock_ok();
        inner.entries.get(&id).map(|e| e.rec.resumable || e.rec.kind != DownloadKind::Http || e.rec.clip.is_some()).unwrap_or(false)
    }

    fn update(&self, id: DownloadId, f: impl FnOnce(&mut DownloadRecord)) {
        let mut inner = self.inner.lock_ok();
        if let Some(e) = inner.entries.get_mut(&id) {
            f(&mut e.rec);
        }
        inner.dirty = true;
    }

    /// The download's mirrors proved to be this very file: each takes
    /// byte ranges, has the same size, and its bytes at the start, the
    /// middle and the end are the very bytes of the download's own
    /// address. Others are left out (and the download goes on without).
    async fn verified_mirrors(&self, rec: &DownloadRecord, settings: &Settings) -> Vec<String> {
        if rec.mirrors.is_empty() || !rec.resumable {
            return Vec::new();
        }
        let Some(total) = rec.total_size.filter(|t| *t > 0) else { return Vec::new() };
        let client = self.shared.client();
        let own = rec.request_url().to_string();
        let ua = &settings.user_agent;
        let win = 64 * 1024u64.min(total);
        let ranges = [(0u64, win), (total / 2 - win / 2, total / 2 - win / 2 + win), (total - win, total)];
        let mut own_samples = Vec::new();
        for &(s, e) in &ranges {
            match fetch_range(&client, &own, &rec.headers, ua, s, e).await {
                Some(b) => own_samples.push(b),
                None => return Vec::new(),
            }
        }
        let mut out = Vec::new();
        for m in &rec.mirrors {
            let bare = RequestHeaders::default();
            let Some(p) = tokio::time::timeout(
                Duration::from_secs(30),
                http::probe(&http::client_for(&client, m), m, &bare, ua),
            )
            .await
            .ok()
            .and_then(Result::ok)
            else { continue };
            if !p.resumable || p.total_size != Some(total) {
                continue;
            }
            let mut same = true;
            for (i, &(s, e)) in ranges.iter().enumerate() {
                match fetch_range(&client, m, &bare, ua, s, e).await {
                    Some(b) if b == own_samples[i] => {}
                    _ => {
                        same = false;
                        break;
                    }
                }
            }
            if same {
                out.push(m.clone());
            }
        }
        out
    }

    async fn run_download(self: &Arc<Self>, id: DownloadId, cancel: CancellationToken) -> anyhow::Result<()> {
        let settings = self.settings();
        let (mut rec, segs, audio_segs, progress, limiter) = {
            let inner = self.inner.lock_ok();
            let e = inner.entries.get(&id).ok_or_else(|| anyhow!("download was removed"))?;
            (e.rec.clone(), e.segs.clone(), e.audio_segs.clone(), e.progress.clone(), e.limiter.clone())
        };
        if let Some(q) = rec.pick_quality.clone() {
            self.resolve_pick(id, &mut rec, &q, &cancel).await?;
        }
        rec.headers = with_site_rule(&settings, &rec.url, &with_login(&settings, &rec.url, &rec.headers));
        rec.connections = settings.connections_for(&rec.url, rec.connections);
        if rec.clip.is_some() && rec.kind != DownloadKind::Torrent {
            return self.run_clip(id, rec, progress, limiter, cancel, &settings).await;
        }
        if rec.kind == DownloadKind::Dash {
            return self.run_dash(id, rec, segs, audio_segs, progress, limiter, cancel, &settings).await;
        }
        if rec.kind == DownloadKind::Torrent {
            return self.run_torrent(id, rec, progress, cancel, &settings).await;
        }
        if crate::ftp::is_ftp(&rec.url) {
            return self.run_ftp(id, rec, segs, progress, limiter, cancel, &settings).await;
        }
        self.refresh_source(id, &mut rec, &cancel).await?;

        // Fresh look at the server every time: links behind redirects often
        // expire, and the file may have changed since we paused.
        let client = self.shared.client();
        // nothing on the disk yet: the answer the look got a moment ago (kept
        // open) is where the file comes from, not a new request
        let fresh = rec.downloaded == 0 && segs.lock_ok().is_empty() && !self.relink.lock_ok().contains(&id);
        let kept = if fresh { http::take_kept(&rec.url) } else { None };
        if kept.is_none() {
            http::drop_kept(&rec.url);
        }
        let (p, mut opening) = match kept {
            Some((p, answer)) => (p, Some(answer)),
            None => {
                let p = tokio::select! {
                    r = http::probe(&client, &rec.url, &rec.headers, &settings.user_agent) => r?,
                    _ = cancel.cancelled() => return Err(Cancelled.into()),
                };
                // the look itself kept its answer: taken too
                let answer = if fresh { http::take_kept(&rec.url).map(|(_, a)| a) } else { http::drop_kept(&rec.url); None };
                (p, answer)
            }
        };
        if p.is_web_page() && rec.downloaded == 0 && segs.lock_ok().is_empty() {
            anyhow::bail!(
                "the address opens a web page, not a file (the link may have expired - use \"Refresh download address\")"
            );
        }
        // a new link after the old one stopped working: only the same file
        // (same size, parts can be asked for) goes on from where it was
        if self.relink.lock_ok().contains(&id) && !segs.lock_ok().is_empty() {
            same_file(&p, rec.total_size)?;
            self.relink.lock_ok().remove(&id);
        }
        {
            let mut table = segs.lock_ok();
            let changed = rec.total_size.is_some() && p.total_size != rec.total_size;
            // the same address now gives another version of the file (its
            // "ETag" or date changed): the parts already there are of the
            // old one, so it starts again rather than mixing the two
            let same_place = rec.final_url.as_deref() == Some(p.final_url.as_str());
            let other_version = !table.is_empty()
                && same_place
                && ((rec.etag.is_some() && p.etag.is_some() && rec.etag != p.etag)
                    || (rec.etag.is_none() && rec.server_time.is_some() && p.last_modified.is_some() && rec.server_time != p.last_modified));
            if changed || other_version || !p.resumable {
                table.clear();
            }
        }
        rec.etag = p.etag.clone().or(rec.etag.take());
        // the encoding to undo after the download (None: kept as sent)
        rec.content_encoding =
            crate::http::encoding_to_decode(p.content_encoding.as_deref(), &p.file_name, p.content_type.as_deref());
        if rec.checksum.is_none() && rec.content_encoding.is_none() {
            // a digest the server sent is of the bytes it sent: when those
            // are decoded after the download, it would not match
            rec.checksum = p.digest.as_deref().and_then(crate::checksum::Expected::parse).map(|e| e.text());
        }
        // the server only took the request without the browser's cookies /
        // referrer: the download asks the same way
        if let Some(h) = &p.headers_used {
            let auth = rec.headers.auth.clone();
            rec.headers = h.clone();
            rec.headers.auth = auth;
        }
        rec.final_url = Some(p.final_url.clone());
        rec.total_size = p.total_size;
        rec.resumable = p.resumable;
        rec.kind = p.kind;
        rec.server_time = p.last_modified.or(rec.server_time);
        rec.connections = settings.connections_for(&p.final_url, rec.connections);
        // where it was to go when this start began (the user may choose
        // another name / folder meanwhile, in "Download File Info")
        let (was_dir, was_name) = (rec.save_dir.clone(), rec.file_name.clone());
        // added without a name (batch, clipboard): use the server's real name
        // and the matching category folder before the first byte is written
        if rec.auto_name && segs.lock_ok().is_empty() && rec.downloaded == 0 && p.file_name != rec.file_name {
            let new_cat = settings.category_of(&p.file_name, &rec.url);
            let dir = if rec.save_dir == settings.dir_for(&rec.category) {
                settings.dir_for(&new_cat)
            } else {
                rec.save_dir.clone()
            };
            let _ = std::fs::create_dir_all(&dir);
            let name = free_name(&self.inner.lock_ok(), &dir, &p.file_name);
            rec.file_name = name;
            rec.save_dir = dir;
            rec.category = new_cat;
        }
        rec.auto_name = false;
        {
            let r = rec.clone();
            self.update(id, move |x| {
                x.final_url = r.final_url;
                x.total_size = r.total_size;
                x.resumable = r.resumable;
                x.kind = r.kind;
                // only when nobody changed them in the meantime
                if x.save_dir == was_dir && x.file_name == was_name {
                    x.file_name = r.file_name;
                    x.save_dir = r.save_dir;
                    x.category = r.category;
                }
                x.auto_name = false;
                x.server_time = r.server_time;
                x.etag = r.etag;
                if x.checksum.is_none() {
                    x.checksum = r.checksum;
                }
                if x.status == Status::Connecting {
                    x.status = Status::Downloading;
                }
            });
        }
        if let Some(total) = rec.total_size {
            let have = segments::downloaded(&segs.lock_ok());
            system::check_room(&rec.work_dir(), total.saturating_sub(have), Some(total)).map_err(|m| anyhow!(m))?;
            if rec.work_dir() != rec.save_dir {
                // the finished file is copied over to the other disk
                system::check_room(&rec.save_dir, total, Some(total)).map_err(|m| anyhow!(m))?;
            }
        }

        let part = rec.part_path();
        match rec.kind {
            DownloadKind::Http => {
                // mirrors proved to be this very file (see `verified_mirrors`)
                let mirrors = self.verified_mirrors(&rec, &settings).await;
                let job = HttpJob {
                    url: rec.request_url().to_string(),
                    mirrors,
                    headers: rec.headers.clone(),
                    user_agent: settings.user_agent.clone(),
                    total_size: rec.total_size,
                    resumable: rec.resumable,
                    part_path: part.clone(),
                    connections: rec.connections,
                    min_split: settings.min_split(),
                    retries: settings.retries,
                    progress_base: 0,
                    max_request: http_download::max_request_for(rec.request_url()),
                    limiter: limiter.clone(),
                    check: http_download::FileCheck::new(rec.etag.clone(), opening.take()),
                };
                http_download::run(self.shared.clone(), job.clone(), segs.clone(), progress.clone(), cancel.clone()).await?;
                // a packed file (RAR, ZIP, 7z...) never has long runs of empty
                // bytes: such a run is a part that never came (the file was
                // "damaged" while other programs got it whole). Those parts
                // are fetched once more; empty again, they are what the
                // server has.
                if let (true, Some(total)) = (rec.resumable && is_packed(&rec.file_name), rec.total_size) {
                    let p2 = part.clone();
                    let holes = tokio::task::spawn_blocking(move || find_holes(&p2)).await.unwrap_or_default();
                    if !holes.is_empty() {
                        let missing: u64 = holes.iter().map(|(a, b)| b - a).sum();
                        eprintln!("{}: {} empty parts ({missing} bytes): fetched again", rec.file_name, holes.len());
                        *segs.lock_ok() = segments_for_holes(total, &holes);
                        progress.bytes.fetch_sub(missing.min(progress.bytes.load(Ordering::Relaxed)), Ordering::Relaxed);
                        http_download::run(self.shared.clone(), job, segs, progress.clone(), cancel.clone()).await?;
                    }
                }
                // the server sent the file compressed (it stored it so and
                // said so): the bytes are all here, undo the encoding now,
                // as a browser does on arrival. Damaged compressed data
                // fails the download; the encoded part file stays.
                if let Some(enc) = rec.content_encoding.clone() {
                    let (p2, c2) = (part.clone(), cancel.clone());
                    let decoded = match tokio::task::spawn_blocking(move || decompress_part(&p2, &enc, &c2)).await {
                        Ok(r) => r?,
                        Err(_) => anyhow::bail!("decoding the file the server sent compressed could not finish"),
                    };
                    rec.total_size = Some(decoded);
                    progress.bytes.store(decoded, Ordering::Relaxed);
                    self.update(id, move |x| x.total_size = Some(decoded));
                    eprintln!("{}: decoded ({})", rec.file_name, rec.content_encoding.as_deref().unwrap_or_default());
                }
                // a finished .zip is tested before it counts as done: a
                // server (or a proxy) that sent wrong bytes leaves a file
                // that only fails when opened. A damaged archive fails
                // the download (the part file stays, resumable), one in a
                // format this program can't read passes untested.
                if filename::extension(&rec.file_name) == "zip" {
                    let p2 = part.clone();
                    match tokio::task::spawn_blocking(move || crate::unzip::verify_zip(&p2)).await {
                        Ok(Ok(true)) => {}
                        Ok(Ok(false)) => eprintln!("{}: archive not tested (a format this program can't read)", rec.file_name),
                        Ok(Err(e)) => return Err(e.context("the downloaded archive is damaged")),
                        Err(_) => return Err(anyhow!("the archive check could not finish")),
                    }
                }
            }
            DownloadKind::Hls => {
                let job = HlsJob {
                    url: rec.request_url().to_string(),
                    headers: rec.headers.clone(),
                    user_agent: settings.user_agent.clone(),
                    output: part.clone(),
                    temp_dir: rec.hls_temp_dir(),
                    connections: rec.connections,
                    retries: settings.retries,
                    limiter: limiter.clone(),
                    clip: None,
                };
                hls::run(self.shared.clone(), job, progress.clone(), cancel.clone()).await?;
            }
            DownloadKind::Dash => unreachable!("handled by run_dash"),
            DownloadKind::Torrent => unreachable!("handled by run_torrent"),
        }
        if rec.source_key.as_deref() == Some(ytdlp::MP3_KEY) {
            // "Audio · MP3": the sound is here, now make the MP3 file
            progress.assembling.store(true, Ordering::Relaxed);
            let (input, tmp) = (part.clone(), part.with_extension("mp3tmp"));
            let t2 = tmp.clone();
            let title = song_title(&rec.file_name);
            let kbps = ytdlp::mp3_kbps();
            // ffmpeg missing: fetched again first
            crate::tools::restore_ffmpeg(&self.client()).await;
            progress.set_step(Some(Step::ToMp3));
            let (p2, c2) = (progress.clone(), cancel.clone());
            let made = tokio::task::spawn_blocking(move || mux::to_mp3_watched(&input, &t2, kbps, Some(&title), &|f| p2.step_at(f), Some(&c2))).await?;
            if made.is_err() {
                progress.set_step(None);
            }
            made?;
            std::fs::rename(&tmp, &part)?;
        }
        if rec.kind == DownloadKind::Hls && filename::extension(&rec.file_name) == "ts" && mux::find_ffmpeg().is_some() {
            // a joined stream: an ordinary MP4 plays everywhere and can be
            // wound forward; if that fails the .ts file stays as it is
            progress.assembling.store(true, Ordering::Relaxed);
            let (input, tmp) = (part.clone(), part.with_extension("mp4tmp"));
            let t2 = tmp.clone();
            // ffmpeg missing: fetched again first
            crate::tools::restore_ffmpeg(&self.client()).await;
            progress.set_step(Some(Step::ToMp4));
            let (p2, c2) = (progress.clone(), cancel.clone());
            let r = tokio::task::spawn_blocking(move || mux::ts_to_mp4(&input, &t2, &|f| p2.step_at(f), Some(&c2))).await;
            if cancel.is_cancelled() {
                progress.set_step(None);
                return Err(Cancelled.into());
            }
            let made = r.map(|r| r.is_ok()).unwrap_or(false);
            if made && std::fs::rename(&tmp, &part).is_ok() {
                let (stem, _) = filename::split_ext(&rec.file_name);
                let mp4 = format!("{stem}.mp4");
                let name = if rec.replace_file { mp4 } else { filename::unique_name(&rec.save_dir, &mp4) };
                self.update(id, move |x| x.file_name = name);
            } else {
                let _ = std::fs::remove_file(&tmp);
            }
        }
        self.finish_file(id, &rec, &progress, &cancel).await
    }

    /// A file on an FTP server: its size and date asked (a changed file is
    /// begun again), then fetched in parts when the server allows.
    #[allow(clippy::too_many_arguments)]
    async fn run_ftp(
        self: &Arc<Self>,
        id: DownloadId,
        mut rec: DownloadRecord,
        segs: SegTable,
        progress: Arc<Progress>,
        limiter: Arc<SpeedLimiter>,
        cancel: CancellationToken,
        settings: &Settings,
    ) -> anyhow::Result<()> {
        let auth = rec.headers.auth.clone();
        let look = tokio::select! {
            r = crate::ftp::look(&rec.url, auth.as_ref()) => r?,
            _ = cancel.cancelled() => return Err(Cancelled.into()),
        };
        {
            let mut table = segs.lock_ok();
            let changed = rec.total_size.is_some() && look.size != rec.total_size;
            let other_version = !table.is_empty() && rec.server_time.is_some() && look.modified.is_some() && rec.server_time != look.modified;
            if changed || other_version || !look.rest {
                table.clear();
            }
        }
        rec.total_size = look.size;
        rec.resumable = look.rest && look.size.is_some();
        rec.server_time = look.modified.or(rec.server_time);
        rec.final_url = Some(rec.url.clone());
        {
            let r = rec.clone();
            self.update(id, move |x| {
                x.total_size = r.total_size;
                x.resumable = r.resumable;
                x.server_time = r.server_time;
                x.final_url = r.final_url;
                if x.status == Status::Connecting {
                    x.status = Status::Downloading;
                }
            });
        }
        if let Some(total) = rec.total_size {
            let have = segments::downloaded(&segs.lock_ok());
            system::check_room(&rec.work_dir(), total.saturating_sub(have), Some(total)).map_err(|m| anyhow!(m))?;
        }
        let job = crate::ftp::FtpJob {
            url: rec.url.clone(),
            auth,
            path: look.path,
            total_size: rec.total_size,
            rest: look.rest,
            part_path: rec.part_path(),
            connections: rec.connections,
            min_split: settings.min_split(),
            retries: settings.retries,
            limiter,
        };
        crate::ftp::run(self.shared.clone(), job, segs, progress.clone(), cancel.clone()).await?;
        self.finish_file(id, &rec, &progress, &cancel).await
    }

    /// "Download a part of a video": only the part is fetched (the parts of
    /// a stream that play then, or what ffmpeg reads of the video through
    /// our own address), then cut on the time asked.
    async fn run_clip(
        self: &Arc<Self>,
        id: DownloadId,
        mut rec: DownloadRecord,
        progress: Arc<Progress>,
        limiter: Arc<SpeedLimiter>,
        cancel: CancellationToken,
        settings: &Settings,
    ) -> anyhow::Result<()> {
        let c = rec.clip.ok_or_else(|| anyhow!("no part chosen"))?;
        self.update(id, |x| {
            if x.status == Status::Connecting {
                x.status = Status::Downloading;
            }
        });
        let mp3 = (rec.source_key.as_deref() == Some(ytdlp::MP3_KEY)).then(|| (ytdlp::mp3_kbps(), song_title(&rec.file_name)));
        let out = clip::Output::for_name(&rec.file_name, mp3);
        let part = rec.part_path();
        let _ = std::fs::create_dir_all(rec.work_dir());
        if rec.kind != DownloadKind::Hls {
            // old links of a video page are asked for again
            self.refresh_source(id, &mut rec, &cancel).await?;
        }
        let src = ClipSource {
            url: rec.request_url().to_string(),
            audio_url: rec.audio_url.clone(),
            headers: rec.headers.clone(),
            hls: rec.kind == DownloadKind::Hls,
        };
        let work = ClipWork {
            joined: rec.video_part_path(),
            parts: rec.hls_temp_dir(),
            connections: rec.connections,
            retries: settings.retries,
            user_agent: settings.user_agent.clone(),
        };
        let result = cut_source(self.shared.clone(), &src, c, &out, &part, &work, limiter, progress.clone(), &cancel).await;
        let done = result?;
        if done == clip::Done::QuickInstead {
            self.update(id, |x| {
                let note = "The exact cut is not possible for this video's kind of picture: it was cut the quick way.";
                x.description = Some(match x.description.take().filter(|d| !d.trim().is_empty()) {
                    Some(d) => format!("{d}\n{note}"),
                    None => note.to_string(),
                });
            });
        }
        progress.assembling.store(false, Ordering::Relaxed);
        self.finish_file(id, &rec, &progress, &cancel).await
    }

    /// The speed limits of all torrents together: the one of every download
    /// (it changes with "only while I use the computer") and the upload one.
    async fn torrent_limits(&self) {
        let up = self.settings.read_ok().torrent_upload_kb.saturating_mul(1024);
        let down = self.limit_now.load(Ordering::Relaxed);
        self.torrents.set_limits(if down == u64::MAX { 0 } else { down }, up).await;
    }

    /// A torrent: librqbit gets it, we watch and show its progress.
    async fn run_torrent(
        self: &Arc<Self>,
        id: DownloadId,
        rec: DownloadRecord,
        progress: Arc<Progress>,
        cancel: CancellationToken,
        settings: &Settings,
    ) -> anyhow::Result<()> {
        let _ = std::fs::create_dir_all(&rec.save_dir);
        let opts = torrent::AddOptions {
            dir: rec.save_dir.clone(),
            select: rec.torrent_select.clone(),
            download_limit_kb: rec.speed_limit_kb.unwrap_or(0),
            check: rec.torrent_recheck,
            first_last: rec.torrent_first_last,
            trackers: rec.torrent_trackers.clone(),
        };
        if rec.torrent_recheck {
            self.update(id, |x| x.torrent_recheck = false);
        }
        // files that were there before: never removed by us
        let existed: HashSet<PathBuf> = rec.torrent_data_paths().into_iter().filter(|p| p.exists()).collect();
        self.torrent_limits().await;
        let gid = tokio::select! {
            r = self.torrents.add(&rec.url, &opts) => r.map_err(|e| {
                // librqbit refuses names with ".." itself
                if format!("{e:#}").contains("path traversal") {
                    anyhow!("this torrent has file names that lead out of its folder: it was stopped")
                } else {
                    e
                }
            })?,
            _ = cancel.cancelled() => return Err(Cancelled.into()),
        };
        self.update(id, |x| {
            if x.status == Status::Connecting {
                x.status = Status::Downloading;
            }
        });
        let mut named = false;
        let mut listed = !rec.torrent_files.is_empty();
        // since when nobody is connected (to say so after a while)
        let mut alone_since = Some(Instant::now());
        let mut said_alone = false;
        // since when people are connected but none of them sends anything
        let mut dry_since: Option<Instant> = None;
        let mut said_dry = false;
        // what was asked last (files, trackers, first / last pieces)
        // (a magnet link's chosen files: given once its file list is here)
        let mut applied = (
            if torrent::is_magnet(&rec.url) && rec.torrent_select.is_some() { Some(String::new()) } else { rec.torrent_select.clone() },
            rec.torrent_trackers.clone(),
            rec.torrent_first_last,
        );
        let mut rounds = 0u64;
        let mut checked_paths = false;
        loop {
            rounds += 1;
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(800)) => {}
                _ = cancel.cancelled() => {
                    self.torrents.remove(&gid).await;
                    return Err(Cancelled.into());
                }
            }
            if rounds.is_multiple_of(5) {
                self.torrent_limits().await;
            }
            let st = match self.torrents.status(&gid).await {
                Ok(st) => st,
                Err(e) => {
                    self.torrents.remove(&gid).await;
                    return Err(e.context("the torrent program stopped"));
                }
            };
            // the chosen files only (the total also counts the pieces they
            // share with files that were left out)
            let files = if st.total > 0 { self.torrents.files(&gid).await.unwrap_or_default() } else { Vec::new() };
            // a magnet link's files (known only now): every one inside the folder
            if !checked_paths && !files.is_empty() {
                checked_paths = true;
                if files.iter().any(|f| !f.path.as_os_str().is_empty() && !torrent::stays_inside(&f.path, &rec.save_dir)) {
                    self.torrents.remove(&gid).await;
                    anyhow::bail!("this torrent has file names that lead out of its folder: it was stopped");
                }
            }
            // the user changed its files, trackers or "first and last pieces"
            let wanted = {
                let inner = self.inner.lock_ok();
                inner.entries.get(&id).map(|e| (e.rec.torrent_select.clone(), e.rec.torrent_trackers.clone(), e.rec.torrent_first_last))
            };
            if let Some(w) = wanted.filter(|w| *w != applied && !files.is_empty()) {
                let live = bt::Live { select: w.0.clone(), trackers: w.1.clone(), first_last: w.2 };
                if self.torrents.change(&gid, &live).await.is_ok() {
                    applied = w;
                }
            }
            // what its window shows
            {
                let peers = if rounds % 3 == 1 { self.torrents.peers(&gid).await.ok() } else { None };
                let mut live = self.torrent_live.lock_ok();
                let l = live.entry(id).or_default();
                l.files = files.clone();
                l.trackers = st.trackers.clone();
                l.pieces = torrent::piece_runs(&st.bitfield, st.pieces, 200);
                l.uploaded = st.upload_total;
                if let Some(p) = peers {
                    l.peers = p;
                }
            }
            let chosen: Vec<&torrent::FileState> = files.iter().filter(|f| f.selected).collect();
            let (total, done) = if chosen.is_empty() {
                (st.total, st.done)
            } else {
                (chosen.iter().map(|f| f.size).sum(), chosen.iter().map(|f| f.done.min(f.size)).sum())
            };
            progress.bytes.store(done, Ordering::Relaxed);
            progress.connections.store(st.connections, Ordering::Relaxed);
            progress.seeders.store(st.seeders, Ordering::Relaxed);
            if st.connections > 0 {
                alone_since = None;
                if said_alone {
                    said_alone = false;
                    self.update(id, |x| x.error = None);
                }
            } else if done < total.max(1) {
                let since = *alone_since.get_or_insert_with(Instant::now);
                if !said_alone && since.elapsed() > Duration::from_secs(90) {
                    said_alone = true;
                    self.update(id, |x| x.error = Some("nobody shares this torrent right now".into()));
                }
            }
            // connected, nothing comes: those people don't have the pieces
            // (or don't give to us); after a while other people are looked
            // for, and the user is told why it waits
            let wanting = total > 0 && done < total && st.status == "active" && !st.seeding;
            if wanting && st.connections > 0 && st.speed == 0 {
                let since = *dry_since.get_or_insert_with(Instant::now);
                if since.elapsed() > TORRENT_DRY {
                    dry_since = Some(Instant::now());
                    if !said_dry {
                        said_dry = true;
                        self.update(id, |x| x.error = Some(TORRENT_DRY_TEXT.into()));
                    }
                    let _ = self.torrents.look_for_others(&gid).await;
                    continue;
                }
            } else if st.speed > 0 {
                dry_since = None;
                if said_dry {
                    said_dry = false;
                    self.update(id, |x| {
                        if x.error.as_deref() == Some(TORRENT_DRY_TEXT) {
                            x.error = None;
                        }
                    });
                }
            }
            if !listed && !chosen.is_empty() {
                // the files it writes, to clean up exactly those later
                let rel: Vec<String> = chosen
                    .iter()
                    .filter_map(|f| f.path.strip_prefix(&rec.save_dir).ok().map(|r| r.to_string_lossy().into_owned()))
                    .filter(|r| !r.is_empty())
                    .collect();
                if !rel.is_empty() {
                    listed = true;
                    self.update(id, move |x| x.torrent_files = rel);
                }
            }
            if total > 0 {
                let name = if named { None } else { st.name.clone().map(|n| filename::sanitize(&n)) };
                named = named || name.is_some();
                self.update(id, move |x| {
                    x.total_size = Some(total);
                    x.resumable = true;
                    if let Some(n) = name {
                        x.file_name = n;
                    }
                });
            }
            let finished = match st.status.as_str() {
                "complete" => true,
                "error" => {
                    let msg = st.error.unwrap_or_else(|| "the torrent could not be downloaded".into());
                    self.torrents.remove(&gid).await;
                    anyhow::bail!("{msg}");
                }
                "removed" => anyhow::bail!("the torrent was stopped"),
                // everything is here and it shares for a while: done for us
                _ => st.seeding && total > 0 && done >= total,
            };
            if finished {
                // the bits of the files that were left out (pieces are shared
                // between files): not wanted, and not the user's own; deleted
                // once the torrent lets go of them
                let leftovers: Vec<PathBuf> = files
                    .iter()
                    .filter(|f| !f.selected && inside(&f.path, &rec.save_dir) && f.path.is_file() && !existed.contains(&f.path))
                    .map(|f| f.path.clone())
                    .collect();
                // it shares for the time (or the ratio) of Options, then it
                // is forgotten (no sharing wanted: forgotten now)
                self.torrents.share_then_forget(&gid, settings.torrent_seed_minutes, settings.torrent_seed_ratio, leftovers);
                return Ok(());
            }
        }
    }

    /// A playlist video added as its page: ask yt-dlp for its links now and
    /// take the wanted quality.
    async fn resolve_pick(
        &self,
        id: DownloadId,
        rec: &mut DownloadRecord,
        quality: &str,
        cancel: &CancellationToken,
    ) -> anyhow::Result<()> {
        let page = rec.source_page.clone().unwrap_or_else(|| rec.url.clone());
        let p2 = page.clone();
        let job = tokio::task::spawn_blocking(move || ytdlp::resolve(&p2, None));
        let info = tokio::select! {
            r = job => r??,
            _ = cancel.cancelled() => return Err(Cancelled.into()),
        };
        let opt = ytdlp::pick_option(&info.options, quality)
            .ok_or_else(|| anyhow!("no downloadable video was found on this page"))?;
        rec.url = opt.video_url.clone();
        rec.final_url = None;
        rec.audio_url = opt.audio_url.clone();
        rec.kind = if opt.audio_url.is_some() { DownloadKind::Dash } else { DownloadKind::Http };
        rec.source_page = Some(page.clone());
        rec.source_key = Some(opt.key.clone());
        ytdlp::apply_headers(&mut rec.headers, &opt.headers);
        // The name shown in the playlist window stays (it is in the user's
        // language); only a list that gave no name takes the video's own
        // title, keeping the "07 - " number of the playlist. The real
        // container decides the extension.
        let (stem, ext) = filename::split_ext(&rec.file_name);
        let stem = playlist_stem(stem, &info.title);
        if !ext.eq_ignore_ascii_case(&opt.ext) || stem != filename::split_ext(&rec.file_name).0 {
            let wanted = filename::sanitize(&format!("{stem}.{}", opt.ext));
            rec.file_name = free_name(&self.inner.lock_ok(), &rec.save_dir, &wanted);
        }
        rec.pick_quality = None;
        rec.category = self.settings.read_ok().category_of(&rec.file_name, &page);
        let r = rec.clone();
        self.update(id, move |x| {
            x.url = r.url;
            x.final_url = None;
            x.audio_url = r.audio_url;
            x.kind = r.kind;
            x.source_page = r.source_page;
            x.source_key = r.source_key;
            x.headers = r.headers;
            x.file_name = r.file_name;
            x.category = r.category;
            x.pick_quality = None;
        });
        Ok(())
    }

    /// YouTube links expire after a few hours. When this download came from a
    /// YouTube page and is being resumed (or waited a while), ask yt-dlp for
    /// fresh links of the same quality. Failure is not fatal: we try the old ones.
    async fn refresh_source(
        &self,
        id: DownloadId,
        rec: &mut DownloadRecord,
        cancel: &CancellationToken,
    ) -> anyhow::Result<()> {
        let (Some(page), Some(key)) = (rec.source_page.clone(), rec.source_key.clone()) else {
            return Ok(());
        };
        let started = !rec.segments.is_empty() || rec.downloaded > 0;
        let old = Utc::now().signed_duration_since(rec.added_at) > chrono::Duration::minutes(30);
        if !started && !old {
            return Ok(());
        }
        let job = tokio::task::spawn_blocking(move || ytdlp::resolve_key(&page, &key));
        let fresh = tokio::select! {
            r = job => r,
            _ = cancel.cancelled() => return Err(Cancelled.into()),
        };
        if let Ok(Ok(opt)) = fresh {
            rec.url = opt.video_url.clone();
            rec.final_url = None;
            rec.audio_url = opt.audio_url.clone();
            ytdlp::apply_headers(&mut rec.headers, &opt.headers);
            let r = rec.clone();
            self.update(id, move |x| {
                x.url = r.url;
                x.final_url = None;
                x.audio_url = r.audio_url;
                x.headers = r.headers;
            });
        }
        Ok(())
    }

    /// `.sgpart` -> real name (pick a new name if that one got taken meanwhile).
    /// To a folder on another disk it is copied, with its own bar.
    async fn finish_file(&self, id: DownloadId, rec: &DownloadRecord, progress: &Arc<Progress>, cancel: &CancellationToken) -> anyhow::Result<()> {
        // name and folder may have changed while it was downloading
        let (save_dir, file_name) = {
            let inner = self.inner.lock_ok();
            inner
                .entries
                .get(&id)
                .map(|e| (e.rec.save_dir.clone(), e.rec.file_name.clone()))
                .unwrap_or_else(|| (rec.save_dir.clone(), rec.file_name.clone()))
        };
        let part = rec.part_path();
        if !part.exists() {
            progress.set_step(None);
            anyhow::bail!(
                "the downloaded data is gone: its temporary file \"{}\" was removed while it downloaded (an antivirus or a cleaning program?)",
                part.display()
            );
        }
        // a "video" of a few bytes: the site gave a page or a list instead
        // of the video (sites that protect their videos); never shown as done
        if let Some(why) = not_the_media(&part, &file_name) {
            progress.set_step(None);
            anyhow::bail!("{why}");
        }
        // the checksum it must have (the user's, or the server's)
        let want = {
            let inner = self.inner.lock_ok();
            inner.entries.get(&id).and_then(|e| e.rec.checksum.clone()).or_else(|| rec.checksum.clone())
        };
        if let Some(want) = want.as_deref().filter(|_| rec.kind == DownloadKind::Http && rec.clip.is_none()).and_then(crate::checksum::Expected::parse) {
            progress.set_step(Some(Step::Check));
            let (p2, pr, c2, w2) = (part.clone(), progress.clone(), cancel.clone(), want.clone());
            let same = tokio::task::spawn_blocking(move || crate::checksum::matches(&p2, &w2, &|f| pr.step_at(f), &|| c2.is_cancelled())).await?;
            progress.set_step(None);
            if cancel.is_cancelled() {
                return Err(Cancelled.into());
            }
            if !same? {
                anyhow::bail!(
                    "the downloaded file is damaged: its checksum ({}) is not the one it should have - download it again",
                    want.algo.name()
                );
            }
        }
        let _ = std::fs::create_dir_all(&save_dir);
        // every byte on the disk before the file is called done (Windows may
        // still hold some in memory: a shutdown right after would lose them)
        let p2 = part.clone();
        tokio::task::spawn_blocking(move || std::fs::OpenOptions::new().write(true).open(&p2).and_then(|f| f.sync_all())).await?.ok();
        let replace = self.inner.lock_ok().entries.get(&id).map(|e| e.rec.replace_file).unwrap_or(rec.replace_file);
        let (p2, d2, n2) = (part.clone(), save_dir.clone(), file_name.clone());
        let (target, moved) = tokio::task::spawn_blocking(move || move_into_place(&p2, &d2, &n2, replace)).await?;
        if let Some(name) = target.file_name().and_then(|n| n.to_str()).filter(|n| *n != file_name) {
            let name = name.to_string();
            self.update(id, move |x| x.file_name = name);
        }
        if replace {
            self.update(id, |x| x.replace_file = false);
        }
        if !moved {
            // temporary folder on another disk: copied (its own bar), then removed
            progress.set_step(Some(Step::Move));
            let (from, to, p2, c2) = (part.clone(), target.clone(), progress.clone(), cancel.clone());
            let copied = tokio::task::spawn_blocking(move || copy_watched(&from, &to, &|f| p2.step_at(f), &c2)).await?;
            if let Err(e) = copied {
                let _ = std::fs::remove_file(&target);
                progress.set_step(None);
                return Err(e);
            }
            let t2 = target.clone();
            tokio::task::spawn_blocking(move || std::fs::OpenOptions::new().write(true).open(&t2).and_then(|f| f.sync_all())).await?.ok();
            let _ = std::fs::remove_file(&part);
        }
        progress.set_step(None);
        let settings = self.settings();
        if settings.set_file_date {
            if let Some(t) = rec.server_time {
                system::set_file_time(&target, t);
            }
        }
        if settings.virus_scan {
            system::virus_scan(&settings.virus_program, &settings.virus_args, &target);
        }
        Ok(())
    }

    /// YouTube style download: video-only + audio-only streams, each with
    /// many connections, then merged by ffmpeg into one file.
    #[allow(clippy::too_many_arguments)]
    async fn run_dash(
        self: &Arc<Self>,
        id: DownloadId,
        mut rec: DownloadRecord,
        segs: SegTable,
        audio_segs: SegTable,
        progress: Arc<Progress>,
        limiter: Arc<SpeedLimiter>,
        cancel: CancellationToken,
        settings: &Settings,
    ) -> anyhow::Result<()> {
        let audio_url = rec
            .audio_url
            .clone()
            .ok_or_else(|| anyhow!("this download has no audio stream"))?;
        let finished = |t: &SegTable| {
            let t = t.lock_ok();
            !t.is_empty() && segments::all_finished(&t)
        };
        // both parts already on disk (e.g. ffmpeg was missing last time):
        // skip the network completely, the links may have expired by now
        let both_done = finished(&segs)
            && finished(&audio_segs)
            && rec.video_part_path().exists()
            && rec.audio_part_path().exists();

        if !both_done {
            self.refresh_source(id, &mut rec, &cancel).await?;
            let audio_url = rec.audio_url.clone().unwrap_or(audio_url);
            let ua = settings.user_agent.clone();
            let client = self.shared.client();
            let probes = async {
                tokio::try_join!(
                    http::probe(&client, &rec.url, &rec.headers, &ua),
                    http::probe(&client, &audio_url, &rec.headers, &ua),
                )
            };
            let (vp, ap) = tokio::select! {
                r = probes => r?,
                _ = cancel.cancelled() => return Err(Cancelled.into()),
            };
            let old_audio = rec.total_size.zip(rec.video_size).map(|(t, v)| t.saturating_sub(v));
            if self.relink.lock_ok().contains(&id) {
                if !segs.lock_ok().is_empty() {
                    same_file(&vp, rec.video_size)?;
                }
                if !audio_segs.lock_ok().is_empty() {
                    same_file(&ap, old_audio)?;
                }
                self.relink.lock_ok().remove(&id);
            }
            if vp.total_size != rec.video_size || !vp.resumable {
                segs.lock_ok().clear();
            }
            if ap.total_size != old_audio || !ap.resumable {
                audio_segs.lock_ok().clear();
            }
            rec.video_size = vp.total_size;
            rec.total_size = vp.total_size.zip(ap.total_size).map(|(v, a)| v + a);
            rec.resumable = vp.resumable && ap.resumable;
            rec.final_url = Some(vp.final_url.clone());
            if let Some(total) = rec.total_size {
                let have = segments::downloaded(&segs.lock_ok()) + segments::downloaded(&audio_segs.lock_ok());
                // video + audio parts, then the merged file next to them
                system::check_room(&rec.work_dir(), (total * 2).saturating_sub(have), Some(total)).map_err(|m| anyhow!(m))?;
            }
            {
                let r = rec.clone();
                self.update(id, move |x| {
                    x.final_url = r.final_url;
                    x.total_size = r.total_size;
                    x.video_size = r.video_size;
                    x.resumable = r.resumable;
                    if x.status == Status::Connecting {
                        x.status = Status::Downloading;
                    }
                });
            }

            let video_job = HttpJob {
                url: vp.final_url.clone(),
                mirrors: Vec::new(),
                headers: rec.headers.clone(),
                user_agent: ua.clone(),
                total_size: vp.total_size,
                resumable: vp.resumable,
                part_path: rec.video_part_path(),
                connections: rec.connections,
                min_split: settings.min_split(),
                retries: settings.retries,
                progress_base: 0,
                max_request: http_download::max_request_for(&vp.final_url),
                limiter: limiter.clone(),
                check: Default::default(),
            };
            http_download::run(self.shared.clone(), video_job.clone(), segs.clone(), progress.clone(), cancel.clone())
                .await?;
            let video_bytes = vp.total_size.unwrap_or_else(|| progress.bytes.load(Ordering::Relaxed));
            let audio_job = HttpJob {
                url: ap.final_url.clone(),
                total_size: ap.total_size,
                resumable: ap.resumable,
                part_path: rec.audio_part_path(),
                progress_base: video_bytes,
                max_request: http_download::max_request_for(&ap.final_url),
                ..video_job
            };
            http_download::run(self.shared.clone(), audio_job, audio_segs.clone(), progress.clone(), cancel.clone())
                .await?;
        } else {
            self.update(id, |x| {
                if x.status == Status::Connecting {
                    x.status = Status::Downloading;
                }
            });
        }

        // merge
        progress.assembling.store(true, Ordering::Relaxed);
        let (video, audio, output, name) = (
            rec.video_part_path(),
            rec.audio_part_path(),
            rec.part_path(),
            rec.file_name.clone(),
        );
        // ffmpeg missing: fetched again first
        crate::tools::restore_ffmpeg(&self.client()).await;
        progress.set_step(Some(Step::Join));
        let (p2, c2) = (progress.clone(), cancel.clone());
        let joined = tokio::task::spawn_blocking(move || mux::merge(&video, &audio, &output, &name, &|f| p2.step_at(f), Some(&c2))).await?;
        if joined.is_err() {
            progress.set_step(None);
        }
        joined?;
        let _ = std::fs::remove_file(rec.video_part_path());
        let _ = std::fs::remove_file(rec.audio_part_path());
        self.finish_file(id, &rec, &progress, &cancel).await
    }

    /// Once a second: the limit for "only while the computer is used".
    fn follow_use(&self) {
        let s = self.settings.read_ok();
        if !s.limit_only_active || !s.speed_limit_on {
            return;
        }
        let limit = limit_for(&s, system::idle_secs());
        drop(s);
        if self.limit_now.swap(limit, Ordering::Relaxed) != limit {
            self.shared.limiter.set_rate(limit);
        }
    }

    /// The computer is woken for the next start of a queue that asks for it
    /// (a minute before it). Set again when the time changes.
    fn arm_wake(&self, queues: &[QueueDef]) {
        let now = chrono::Local::now();
        let next = queues
            .iter()
            .filter(|q| q.schedule.wake)
            .filter_map(|q| q.schedule.next_start(now))
            .min()
            .map(|t| t.with_timezone(&Utc) - chrono::Duration::seconds(60));
        let mut w = self.waker.lock_ok();
        match next {
            None => *w = None,
            Some(t) if w.as_ref().map(|(at, _)| *at) != Some(t.timestamp()) => {
                *w = system::Waker::at(t).map(|h| (t.timestamp(), h));
            }
            Some(_) => {}
        }
    }

    fn tick(self: &Arc<Self>) {
        if self.ticks.fetch_add(1, Ordering::Relaxed).is_multiple_of(5) {
            self.follow_use();
        }
        // a queue file waits to be tried again: its time may have come
        let again = self.inner.lock_ok().retry_waiting;
        if again {
            self.pump();
        }
        let to_save = {
            let mut inner = self.inner.lock_ok();
            let now = Instant::now();
            let mut any_running = false;
            let mut fresh_bytes = 0u64;
            for e in inner.entries.values_mut() {
                let bytes = e.progress.bytes.load(Ordering::Relaxed);
                if e.task.is_some() && bytes > e.quota_prev {
                    fresh_bytes += bytes - e.quota_prev;
                }
                e.quota_prev = bytes;
                let m = &mut e.speed;
                if e.task.is_none() {
                    m.samples.clear();
                    m.value = 0.0;
                    m.steady = 0.0;
                    e.active_mark = None;
                    continue;
                }
                any_running = true;
                // seconds actually spent downloading (the 200 ms tick, so
                // count whole seconds and keep the remainder in the mark)
                match e.active_mark {
                    Some(mark) => {
                        let whole = now.duration_since(mark).as_secs();
                        if whole > 0 {
                            e.rec.active_secs += whole;
                            e.active_mark = Some(mark + Duration::from_secs(whole));
                        }
                    }
                    None => e.active_mark = Some(now),
                }
                // a restart/resume can make the counter jump back: start over
                if m.samples.back().map(|(_, b)| bytes < *b).unwrap_or(false) {
                    m.samples.clear();
                }
                m.samples.push_back((now, bytes));
                while m.samples.len() > 2 && now.duration_since(m.samples[0].0) > Duration::from_millis(2000) {
                    m.samples.pop_front();
                }
                if let (Some(first), Some(last)) = (m.samples.front(), m.samples.back()) {
                    let dt = last.0.duration_since(first.0).as_secs_f64();
                    if dt > 0.15 {
                        let rate = (last.1 - first.1) as f64 / dt;
                        // light smoothing on top of the 2 s window
                        m.value = if m.value == 0.0 { rate } else { m.value * 0.5 + rate * 0.5 };
                        m.steady = if m.steady == 0.0 { rate } else { m.steady * 0.98 + rate * 0.02 };
                    }
                }
            }
            self.track_quota(&mut inner, now, fresh_bytes);
            // changes to the list: after 3 s; only progress of running
            // downloads: every 10 s (resume works from there anyway)
            let since = now.duration_since(inner.last_save);
            let due = (inner.dirty && since > Duration::from_secs(3)) || (any_running && since > Duration::from_secs(10));
            if due {
                inner.dirty = false;
                inner.last_save = now;
                Some(collect_records(&inner))
            } else {
                None
            }
        };
        if let Some(map) = http_download::take_learned_changes() {
            if let Ok(text) = serde_json::to_string_pretty(&map) {
                let _ = std::fs::write(self.data_dir.join("server-limits.json"), text);
            }
        }
        if let Some(records) = to_save {
            let _ = store::save_downloads(&self.data_dir.join("downloads.json"), &records);
        }
        self.pump();
        self.check_schedule();
        self.check_all_done();
    }

    /// Options > Connection > "Download no more than X MB every Y hours".
    fn track_quota(&self, inner: &mut Inner, now: Instant, fresh: u64) {
        let s = self.settings.read_ok();
        if !s.quota_on || s.quota_mb == 0 {
            inner.quota_log.clear();
            if inner.quota_blocked {
                inner.quota_blocked = false;
            }
            return;
        }
        let window = Duration::from_secs(s.quota_hours.max(1) as u64 * 3600);
        let limit = s.quota_mb * 1024 * 1024;
        drop(s);
        if fresh > 0 {
            match inner.quota_log.back_mut() {
                // one entry per minute is enough
                Some((t, b)) if now.duration_since(*t) < Duration::from_secs(60) => *b += fresh,
                _ => inner.quota_log.push_back((now, fresh)),
            }
        }
        while inner.quota_log.front().map(|(t, _)| now.duration_since(*t) > window).unwrap_or(false) {
            inner.quota_log.pop_front();
        }
        let used: u64 = inner.quota_log.iter().map(|(_, b)| *b).sum();
        if used >= limit && !inner.quota_blocked {
            inner.quota_blocked = true;
            let mut stopped = Vec::new();
            for e in inner.entries.values_mut() {
                if e.task.is_some() || e.rec.status == Status::Queued {
                    if let Some(t) = &e.task {
                        t.cancel();
                    }
                    e.rec.status = Status::Paused;
                    e.rec.error = Some("download limit reached (Options > Connection)".into());
                    stopped.push(e.rec.id);
                }
            }
            inner.quota_paused.extend(stopped);
            inner.events.push(Event::QuotaReached);
            inner.dirty = true;
        } else if used < limit && inner.quota_blocked {
            inner.quota_blocked = false;
            for id in std::mem::take(&mut inner.quota_paused) {
                if let Some(e) = inner.entries.get_mut(&id) {
                    if e.rec.status == Status::Paused {
                        e.rec.status = Status::Queued;
                        e.rec.error = None;
                    }
                }
            }
            inner.dirty = true;
        }
    }

    /// Bytes downloaded inside the current quota window (for Options).
    pub fn quota_used(&self) -> u64 {
        self.inner.lock_ok().quota_log.iter().map(|(_, b)| *b).sum()
    }

    /// "When all downloads finish" and the "when done" actions downloads
    /// and queues already finished left waiting: fire once everything
    /// that was running or waiting is done.
    fn check_all_done(self: &Arc<Self>) {
        let actions: Vec<AfterDone> = {
            let mut inner = self.inner.lock_ok();
            if inner.when_all_done == AfterDone::Nothing && inner.pending_done.is_empty() {
                return;
            }
            let busy = inner
                .entries
                .values()
                .any(|e| e.task.is_some() || e.rec.status == Status::Queued);
            if busy {
                inner.all_done_seen_active = true;
                return;
            }
            if !inner.all_done_seen_active {
                return;
            }
            inner.all_done_seen_active = false;
            let mut v = vec![std::mem::take(&mut inner.when_all_done)];
            v.extend(std::mem::take(&mut inner.pending_done));
            v.into_iter().filter(|a| *a != AfterDone::Nothing).collect()
        };
        for action in actions {
            self.after_done(action);
        }
    }

    /// Every queue's own schedule (start / stop times, days, once on a date),
    /// and its "when done" action once all its files are finished.
    fn check_schedule(self: &Arc<Self>) {
        let queues = self.settings.read_ok().queues.clone();
        let now = chrono::Local::now();
        let key = (now.ordinal(), now.hour(), now.minute());
        let day = now.weekday().num_days_from_monday() as usize;
        let today = now.format("%Y-%m-%d").to_string();
        let new_minute = {
            let mut inner = self.inner.lock_ok();
            if inner.sched_minute == Some(key) {
                false
            } else {
                inner.sched_minute = Some(key);
                true
            }
        };
        if new_minute {
            self.arm_wake(&queues);
            let hm = Some((now.hour(), now.minute()));
            for q in &queues {
                let sc = &q.schedule;
                let day_ok = if sc.once { sc.once_date.trim() == today } else { sc.days[day] };
                if sc.start_enabled && day_ok && parse_hhmm(&sc.start_time) == hm {
                    self.start_queue(q.id);
                }
                if sc.stop_enabled && parse_hhmm(&sc.stop_time) == hm {
                    self.stop_queue(q.id);
                }
            }
        }
        // queues that finished all their files
        let mut done = Vec::new();
        {
            let mut inner = self.inner.lock_ok();
            let armed: Vec<u64> = inner.queue_armed.iter().copied().collect();
            for q in armed {
                let busy = inner
                    .entries
                    .values()
                    .any(|e| e.rec.queue == Some(q) && (e.task.is_some() || e.rec.status == Status::Queued));
                if !busy {
                    inner.queue_armed.remove(&q);
                    inner.events.push(Event::QueueDone(q));
                    done.push(q);
                }
            }
        }
        for q in done {
            if let Some(def) = queues.iter().find(|d| d.id == q) {
                if def.after_done != AfterDone::Nothing {
                    // a queue's "when done" waits for the downloads
                    // outside the queue too (see `check_all_done`)
                    let mut inner = self.inner.lock_ok();
                    inner.pending_done.push(def.after_done);
                    inner.all_done_seen_active = true;
                }
            }
        }
    }

    /// Exit at once; shut down / sleep / hibernate go through the app's
    /// countdown window (it calls `system::power` when the time is up).
    fn after_done(&self, action: AfterDone) {
        match action {
            AfterDone::Nothing => {}
            AfterDone::Exit => self.inner.lock_ok().exit_requested = true,
            AfterDone::Sleep | AfterDone::Shutdown | AfterDone::Hibernate => {
                self.inner.lock_ok().power_request = Some(action);
            }
        }
    }
}

/// The name an MP3 file shows: its file name without the quality part.
fn song_title(file_name: &str) -> String {
    let (stem, _) = filename::split_ext(file_name);
    let t = stem.trim();
    match t.rfind(" [") {
        Some(i) if t.ends_with(']') => t[..i].trim().to_string(),
        _ => t.to_string(),
    }
}

/// Bytes from the start of a file with no gap.
fn ready_from_start(segs: &[segments::Segment]) -> u64 {
    let mut ready = 0u64;
    let mut sorted: Vec<_> = segs.iter().map(|s| (s.start, s.pos)).collect();
    sorted.sort();
    for (start, pos) in sorted {
        if start > ready {
            break;
        }
        ready = ready.max(pos);
    }
    ready
}

/// What a running download offers to play (see `Manager::preview_source`).
#[derive(Debug, Clone, PartialEq)]
pub enum PreviewSource {
    /// one file that grows
    File { path: PathBuf, ready: u64 },
    /// a picture file and a sound file (no sound yet: `audio` is `None`)
    Pair { video: PathBuf, video_ready: u64, audio: Option<PathBuf>, audio_ready: u64 },
}

/// `path` is in `dir` (or below it), with no ".." that could lead out.
fn inside(path: &Path, dir: &Path) -> bool {
    path.starts_with(dir)
        && path != dir
        && !path.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::CurDir))
}

/// The files of a torrent, then its folders if they are empty now.
fn remove_torrent_data(rec: &DownloadRecord) -> bool {
    let mut ok = true;
    // only inside its own folder: a strange name can't reach anything else
    let files: Vec<PathBuf> = rec.torrent_data_paths().into_iter().filter(|f| inside(f, &rec.save_dir)).collect();
    for f in &files {
        if f.is_file() {
            ok &= std::fs::remove_file(f).is_ok();
        }
    }
    let top = rec.target_path();
    if !inside(&top, &rec.save_dir) {
        return ok;
    }
    let mut dirs: Vec<PathBuf> = files.iter().filter_map(|f| f.parent().map(Path::to_path_buf)).filter(|d| d.starts_with(&top)).collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    dirs.dedup();
    for d in dirs.iter().chain(std::iter::once(&top)) {
        let _ = std::fs::remove_dir(d); // only when empty
    }
    ok
}

/// Delete every temporary file of a download. Returns false if something
/// could not be removed (still open), so the caller can retry.
/// Every file another download of the list uses (its temporary files and
/// its file), but those of `except`.
fn paths_in_use_but(inner: &Inner, except: DownloadId) -> HashSet<PathBuf> {
    let mut set = HashSet::new();
    for e in inner.entries.values().filter(|e| e.rec.id != except) {
        if e.rec.kind != DownloadKind::Torrent {
            set.extend(e.rec.temp_paths());
        }
        set.insert(e.rec.target_path());
    }
    set
}

impl Manager {
    /// Every file a download of the list uses now.
    fn paths_in_use(&self) -> HashSet<PathBuf> {
        paths_in_use_but(&self.inner.lock_ok(), DownloadId::MAX)
    }
}

/// Size and time of change of a file: a different file at the same place
/// (made later) has others.
fn file_identity(p: &Path) -> Option<(u64, Option<std::time::SystemTime>)> {
    let m = std::fs::metadata(p).ok().filter(|m| m.is_file())?;
    Some((m.len(), m.modified().ok()))
}

/// The temporary files of `rec` go, never one that a download still in
/// the list uses (a download removed while a new one of the same file
/// started took that one's file away: it went on into nothing).
fn remove_temp_files(rec: &DownloadRecord, in_use: &HashSet<PathBuf>) -> bool {
    let mut ok = true;
    if rec.kind == DownloadKind::Torrent && rec.status != Status::Completed {
        // what an unfinished torrent got so far is its partial data
        ok &= remove_torrent_data(rec);
    }
    for p in rec.temp_paths().into_iter().filter(|p| !in_use.contains(p)) {
        if p.is_dir() {
            ok &= std::fs::remove_dir_all(&p).is_ok();
        } else if p.exists() {
            ok &= std::fs::remove_file(&p).is_ok();
        }
    }
    ok
}

fn make_view(e: &Entry) -> DownloadView {
    view_of(e, true)
}

fn view_of(e: &Entry, with_parts: bool) -> DownloadView {
    let bytes = e.progress.bytes.load(Ordering::Relaxed);
    let mut status = e.rec.status;
    if status == Status::Downloading && e.progress.assembling.load(Ordering::Relaxed) {
        status = Status::Assembling;
    }
    let downloaded = if status == Status::Completed {
        e.rec.total_size.unwrap_or(bytes.max(e.rec.downloaded))
    } else {
        bytes
    };
    let speed = if status.is_running() { e.speed.value } else { 0.0 };
    // the time left: from the steady speed (the speed of this very moment
    // jumps, and a short stop made it disappear)
    let steady = if status.is_running() { e.speed.steady } else { 0.0 };
    let pace = if steady > 1.0 { steady } else { speed };
    let eta_secs = match e.rec.total_size {
        Some(t) if pace > 1.0 => Some((t.saturating_sub(downloaded) as f64 / pace) as u64),
        _ => None,
    };
    let segments = if status == Status::Completed || !with_parts {
        Vec::new()
    } else {
        e.segs.lock_ok().iter().map(|s| (s.start, s.pos, s.end, s.active)).collect()
    };
    DownloadView {
        id: e.rec.id,
        url: e.rec.url.clone(),
        file_name: e.rec.file_name.clone(),
        save_path: e.rec.target_path(),
        category: e.rec.category.clone(),
        kind: e.rec.kind,
        status,
        error: e.rec.error.clone(),
        total_size: e.rec.total_size,
        downloaded,
        active_secs: e.rec.active_secs,
        file_missing: e.rec.file_missing(),
        speed,
        eta_secs,
        active_connections: e.progress.connections.load(Ordering::Relaxed),
        seeders: e.progress.seeders.load(Ordering::Relaxed),
        waiting: status.is_running()
            && e.progress.waiting.load(Ordering::Relaxed)
            && e.progress.connections.load(Ordering::Relaxed) == 0,
        resumable: e.rec.resumable,
        parts_total: e.progress.parts_total.load(Ordering::Relaxed),
        parts_done: e.progress.parts_done.load(Ordering::Relaxed),
        segments,
        queue: e.rec.queue,
        finished_at: e.rec.finished_at,
        description: e.rec.description.clone(),
        group: e.rec.group,
        checksum: e.rec.checksum.clone(),
        speed_limit_kb: e.rec.speed_limit_kb,
        on_complete: e.rec.on_complete,
        added_at: e.rec.added_at,
        last_try: e.rec.last_try,
        headers: e.rec.headers.clone(),
        parent_page: e.rec.source_page.clone().or_else(|| e.rec.headers.referer.clone()),
        queue_pos: e.rec.queue_pos,
        source_key: e.rec.source_key.clone(),
        step: Step::from_code(e.progress.step.load(Ordering::Relaxed))
            .filter(|_| status.is_running())
            .map(|st| (st, e.progress.step_done.load(Ordering::Relaxed) as f32 / 1000.0)),
        mirrors: e.rec.mirrors.clone(),
    }
}

/// Bytes `start..end` (end exclusive) of a file, asked with one ranged
/// request; None when the server will not give exactly those.
async fn fetch_range(
    client: &reqwest::Client,
    url: &str,
    headers: &RequestHeaders,
    ua: &str,
    start: u64,
    end: u64,
) -> Option<Vec<u8>> {
    if end <= start {
        return Some(Vec::new());
    }
    let rb = http::request(&http::client_for(client, url), url, headers, ua)
        .header(reqwest::header::RANGE, format!("bytes={start}-{}", end - 1));
    let resp = tokio::time::timeout(Duration::from_secs(20), rb.send_ordered()).await.ok()?.ok()?;
    if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT && !(resp.status() == reqwest::StatusCode::OK && start == 0) {
        return None;
    }
    let body = tokio::time::timeout(Duration::from_secs(20), resp.bytes()).await.ok()?.ok()?;
    (body.len() as u64 == end - start).then(|| body.to_vec())
}

/// Undo a `Content-Encoding` on a downloaded file, in place (through a
/// temporary name): the decoded bytes replace the encoded ones and their
/// count is returned. Damaged compressed data is an error and the encoded
/// file stays as it was.
fn decompress_part(part: &Path, encoding: &str, cancel: &CancellationToken) -> anyhow::Result<u64> {
    use anyhow::Context as _;
    use std::io::Read;
    let file = std::fs::File::open(part)?;
    let mut reader: Box<dyn Read + Send> = Box::new(file);
    for tok in encoding.split(',').map(|t| t.trim()).filter(|t| !t.is_empty()).rev() {
        reader = match tok {
            "gzip" => Box::new(flate2::read::MultiGzDecoder::new(reader)),
            "deflate" => Box::new(flate2::read::ZlibDecoder::new(reader)),
            "br" => Box::new(brotli::Decompressor::new(reader, 64 * 1024)),
            "zstd" => Box::new(zstd::stream::read::Decoder::new(reader)?),
            other => anyhow::bail!("unknown content encoding: {other}"),
        };
    }
    let tmp = part.with_extension("sgdecoded");
    let body = (|reader: &mut dyn Read| -> anyhow::Result<u64> {
        use std::io::Write;
        let mut out = std::fs::File::create(&tmp)?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut done = 0u64;
        loop {
            if cancel.is_cancelled() {
                drop(out);
                return Err(Cancelled.into());
            }
            let n = reader.read(&mut buf).context("could not decode the file the server sent compressed")?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            done += n as u64;
        }
        out.flush()?;
        Ok(done)
    })(&mut reader);
    let done = match body {
        Ok(d) => d,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            // damaged compressed data, not a network failure: no retry
            // brings different bytes (and the io error's kind alone would
            // read as one: UnexpectedEof is in the network list)
            return Err(anyhow::Error::new(crate::http::DecodeFailed)
                .context(format!("could not decode the file the server sent compressed: {e}")));
        }
    };
    std::fs::remove_file(part)?;
    std::fs::rename(&tmp, part)?;
    Ok(done)
}

/// Copy `from` to `to` (another disk), telling how far it is; stops at once
/// when `cancel` fires.
fn copy_watched(from: &Path, to: &Path, on: &dyn Fn(f64), cancel: &CancellationToken) -> anyhow::Result<()> {
    use std::io::{Read, Write};
    let total = std::fs::metadata(from)?.len().max(1);
    let mut src = std::fs::File::open(from)?;
    let mut dst = std::io::BufWriter::with_capacity(4 << 20, std::fs::File::create(to)?);
    let mut buf = vec![0u8; 4 << 20];
    let mut done = 0u64;
    loop {
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n])?;
        done += n as u64;
        on(done as f64 / total as f64);
    }
    dst.flush()?;
    Ok(())
}

/// Where a part of a video comes from.
#[derive(Debug, Clone)]
pub struct ClipSource {
    pub url: String,
    /// the sound apart (video pages)
    pub audio_url: Option<String>,
    pub headers: RequestHeaders,
    /// a stream (.m3u8): its parts are fetched, not read by ffmpeg
    pub hls: bool,
}

/// Where the work of a cut goes (streams).
struct ClipWork {
    joined: PathBuf,
    parts: PathBuf,
    connections: u32,
    retries: u32,
    user_agent: String,
}

/// Only `c` of `src` into `output` (see `run_clip`).
#[allow(clippy::too_many_arguments)]
async fn cut_source(
    shared: Arc<Shared>,
    src: &ClipSource,
    c: Clip,
    out: &clip::Output,
    output: &Path,
    work: &ClipWork,
    limiter: Arc<SpeedLimiter>,
    progress: Arc<Progress>,
    cancel: &CancellationToken,
) -> anyhow::Result<clip::Done> {
    // ffmpeg missing: fetched again first
    crate::tools::restore_ffmpeg(&shared.client()).await;
    let ffmpeg = mux::find_ffmpeg().ok_or_else(|| anyhow!("{}", mux::MISSING))?;
    let mut tickets = Vec::new();
    // a stream behind an address that does not say so (".m3u8")
    let mut hls = src.hls;
    if !hls && src.audio_url.is_none() {
        let client = shared.client();
        let p = tokio::select! {
            r = http::probe(&client, &src.url, &src.headers, &work.user_agent) => r.ok(),
            _ = cancel.cancelled() => return Err(Cancelled.into()),
        };
        hls = p.map(|p| p.kind == DownloadKind::Hls).unwrap_or(false);
    }
    let (inputs, from) = if hls {
        let job = HlsJob {
            url: src.url.clone(),
            headers: src.headers.clone(),
            user_agent: work.user_agent.clone(),
            output: work.joined.clone(),
            temp_dir: work.parts.clone(),
            connections: work.connections,
            retries: work.retries,
            limiter,
            clip: Some((c.start, c.end)),
        };
        let first_at = hls::run(shared.clone(), job, progress.clone(), cancel.clone()).await?;
        progress.assembling.store(true, Ordering::Relaxed);
        progress.set_step(Some(Step::Cut));
        (vec![work.joined.to_string_lossy().into_owned()], (c.start - first_at).max(0.0))
    } else {
        let mut inputs = Vec::new();
        for url in std::iter::once(src.url.clone()).chain(src.audio_url.clone()) {
            let s = clipserve::Source { url, headers: src.headers.clone(), user_agent: work.user_agent.clone() };
            let t = clipserve::open(shared.clone(), s, progress.clone()).await?;
            inputs.push(t.url.clone());
            tickets.push(t);
        }
        progress.parts_total.store(1000, Ordering::Relaxed);
        progress.parts_done.store(0, Ordering::Relaxed);
        progress.connections.store(inputs.len() as u32, Ordering::Relaxed);
        (inputs, c.start)
    };
    let remote = !hls;
    let p2 = progress.clone();
    let result = clip::cut(
        &ffmpeg,
        &inputs,
        from,
        c.len(),
        c.exact,
        out,
        output,
        move |f| {
            if remote {
                p2.parts_done.store((f * 1000.0) as u32, Ordering::Relaxed);
            } else {
                p2.step_at(f);
            }
        },
        cancel,
    )
    .await;
    drop(tickets);
    progress.connections.store(0, Ordering::Relaxed);
    progress.set_step(None);
    if hls && result.is_ok() {
        let _ = std::fs::remove_file(&work.joined);
    }
    result
}

impl Manager {
    /// The file list of a magnet link (a .torrent file of it), fetched from
    /// the people who share it; `then` gets the file.
    pub fn magnet_files(self: &Arc<Self>, magnet: String, then: impl FnOnce(Result<PathBuf, String>) + Send + 'static) {
        let me = self.clone();
        self.rt.spawn(async move {
            let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
            let dir = me.data_dir.join("torrents").join(format!("list-{n}"));
            let r = me.torrents.metadata(&magnet, &dir, Duration::from_secs(90)).await;
            // the .torrent goes next to the folder (the folder goes)
            let r = r.and_then(|p| {
                let kept = me.data_dir.join("torrents").join(format!("list-{n}.torrent"));
                std::fs::rename(&p, &kept)?;
                Ok(kept)
            });
            let _ = std::fs::remove_dir_all(&dir);
            then(r.map_err(|e| format!("{e:#}")));
        });
    }

    /// "Preview" of a part before it is downloaded: the part, cut the quick
    /// way into a file of its own (only the part is fetched), for a player.
    /// `then` gets the file. The returned token stops it.
    pub fn preview_part(
        self: &Arc<Self>,
        src: ClipSource,
        c: Clip,
        sound_only: bool,
        then: impl FnOnce(Result<PathBuf, String>) + Send + 'static,
    ) -> CancellationToken {
        let cancel = CancellationToken::new();
        let token = cancel.clone();
        let me = self.clone();
        self.rt.spawn(async move {
            let dir = me.data_dir.join("preview");
            // one preview at a time: the last ones go
            let _ = std::fs::remove_dir_all(&dir);
            let _ = std::fs::create_dir_all(&dir);
            let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
            let (out, ext) = if sound_only { (clip::Output::Mp3(128, None), "mp3") } else { (clip::Output::Video, "mp4") };
            let output = dir.join(format!("part-{n}.{ext}"));
            let settings = me.settings();
            let work = ClipWork {
                joined: dir.join("joined.tmp"),
                parts: dir.join("parts"),
                connections: settings.connections().clamp(1, 8),
                retries: settings.retries,
                user_agent: settings.user_agent.clone(),
            };
            let quick = Clip { exact: false, ..c };
            let r = cut_source(
                me.shared.clone(),
                &src,
                quick,
                &out,
                &output,
                &work,
                Arc::new(SpeedLimiter::new(0)),
                Arc::new(Progress::default()),
                &cancel,
            )
            .await;
            let _ = std::fs::remove_dir_all(dir.join("parts"));
            then(r.map(|_| output).map_err(|e| format!("{e:#}")));
        });
        token
    }
}

/// Editable fields of the File Properties window.
#[derive(Debug, Clone, Default)]
pub struct DetailsEdit {
    pub url: Option<String>,
    pub referer: Option<String>,
    pub description: Option<String>,
    pub auth: Option<(String, String)>,
    /// the checksum the file must have ("": none; None: unchanged)
    pub checksum: Option<String>,
    /// other addresses of the same file (None: unchanged)
    pub mirrors: Option<Vec<String>>,
}

/// Mirror addresses as kept: trimmed, web addresses only, de-duplicated,
/// never the download's own address, at most ten.
fn clean_mirrors(list: &[String], own: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for m in list {
        let m = m.trim();
        if m.is_empty() || m == own || out.iter().any(|x| x == m) {
            continue;
        }
        if !(m.starts_with("http://") || m.starts_with("https://")) {
            continue;
        }
        out.push(m.to_string());
        if out.len() >= 10 {
            break;
        }
    }
    out
}

/// The download's headers plus a saved site login, if it has none of its own.
fn with_login(s: &Settings, url: &str, h: &RequestHeaders) -> RequestHeaders {
    let mut h = h.clone();
    if h.auth.is_none() {
        h.auth = s.login_for(url);
    }
    h
}

/// The download's headers plus its site rule's own User-Agent and extra
/// headers (Options > Connection > Site rules), on top of `with_login`.
fn with_site_rule(s: &Settings, url: &str, h: &RequestHeaders) -> RequestHeaders {
    let mut h = h.clone();
    let Some(rule) = s.rule_for(url) else { return h };
    if let Some(ua) = rule.user_agent.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
        h.user_agent = Some(ua.to_string());
    }
    for (k, v) in &rule.headers {
        let k = k.trim();
        if k.is_empty() {
            continue;
        }
        match h.extra.iter_mut().find(|(ek, _)| ek.eq_ignore_ascii_case(k)) {
            Some(slot) => slot.1 = v.clone(),
            None => h.extra.push((k.to_string(), v.clone())),
        }
    }
    h
}

/// What an FTP server says about the file, as a look at an http address
/// says it.
async fn ftp_probe(url: &str, headers: &RequestHeaders) -> anyhow::Result<ProbeResult> {
    let auth = headers.auth.clone().or_else(|| crate::ftp::Site::login_in(url));
    let look = crate::ftp::look(url, auth.as_ref()).await?;
    Ok(ProbeResult {
        final_url: crate::ftp::Site::without_password(url),
        file_name: crate::ftp::file_name(url),
        total_size: look.size,
        resumable: look.rest && look.size.is_some(),
        content_type: None,
        kind: DownloadKind::Http,
        last_modified: look.modified,
        etag: None,
        headers_used: None,
        digest: None,
        content_encoding: None,
    })
}

/// The finished file put in its place under `name` in `dir`, or a free
/// numbered name: a file that appeared there meanwhile is never replaced.
/// An antivirus or indexer that holds the new file for a moment does not
/// fail the download: it is tried again for a few seconds. (where, moved?)
/// Not moved: another disk (it is copied then).
fn move_into_place(part: &Path, dir: &Path, name: &str, replace: bool) -> (PathBuf, bool) {
    // the name to use: a numbered one when a file has it already, unless
    // the user said that file is to be replaced
    let pick = || if !replace && dir.join(name).exists() { dir.join(filename::unique_name(dir, name)) } else { dir.join(name) };
    let mut wait = 100;
    for _ in 0..12 {
        let target = pick();
        if replace && target.is_file() {
            // the old file goes now that the new one is complete (a file
            // that is read-only or in use stays, and the move below says so)
            let _ = std::fs::remove_file(&target);
        }
        match std::fs::rename(part, &target) {
            Ok(()) => return (target, true),
            // held by another program for a moment (access denied, in use)
            Err(e) if cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33)) && part.exists() => {
                std::thread::sleep(Duration::from_millis(wait));
                wait = (wait * 2).min(1000);
            }
            Err(_) => return (target, false),
        }
    }
    (pick(), false)
}

/// Packed files: their bytes look random, long runs of zero bytes never
/// happen in them.
fn is_packed(file_name: &str) -> bool {
    matches!(
        filename::extension(file_name).as_str(),
        "rar" | "zip" | "7z" | "gz" | "tgz" | "xz" | "txz" | "bz2" | "zst" | "lz" | "lzma" | "cab"
    ) || file_name.to_ascii_lowercase().contains(".part") && file_name.to_ascii_lowercase().ends_with(".rar")
}

/// Runs of at least 64 KiB of zero bytes in the file: [start, end).
fn find_holes(path: &Path) -> Vec<(u64, u64)> {
    const MIN_HOLE: u64 = 64 * 1024;
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(path) else { return Vec::new() };
    let mut buf = vec![0u8; 1 << 20];
    let (mut at, mut run_start): (u64, Option<u64>) = (0, None);
    let mut holes = Vec::new();
    loop {
        let n = match f.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let chunk = &buf[..n];
        // a whole buffer of zeros is checked fast
        if chunk.iter().all(|b| *b == 0) {
            run_start.get_or_insert(at);
        } else {
            for (i, b) in chunk.iter().enumerate() {
                let pos = at + i as u64;
                if *b == 0 {
                    run_start.get_or_insert(pos);
                } else if let Some(s) = run_start.take() {
                    if pos - s >= MIN_HOLE {
                        holes.push((s, pos));
                    }
                }
            }
        }
        at += n as u64;
    }
    if let Some(s) = run_start {
        if at - s >= MIN_HOLE {
            holes.push((s, at));
        }
    }
    holes
}

/// A table where only the holes are left to get.
fn segments_for_holes(total: u64, holes: &[(u64, u64)]) -> Vec<segments::Segment> {
    let mut out = Vec::new();
    let mut at = 0;
    for &(a, b) in holes {
        if a > at {
            out.push(segments::Segment { pos: a, ..segments::Segment::new(at, a) });
        }
        out.push(segments::Segment::new(a, b));
        at = b;
    }
    if at < total {
        out.push(segments::Segment { pos: total, ..segments::Segment::new(at, total) });
    }
    out
}

/// A video or song file that is not one: a small file whose start is a web
/// page or a stream's list of pieces. The reason, for the user.
fn not_the_media(part: &Path, file_name: &str) -> Option<String> {
    let media = matches!(
        filename::extension(file_name).as_str(),
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "flv" | "m4v" | "mp3" | "m4a" | "aac" | "ogg" | "opus" | "wav" | "ts"
    );
    let len = std::fs::metadata(part).ok()?.len();
    if !media || len == 0 || len > 512 * 1024 {
        return None;
    }
    let mut head = vec![0u8; 512.min(len as usize)];
    use std::io::Read;
    std::fs::File::open(part).ok()?.read_exact(&mut head).ok()?;
    let text = String::from_utf8_lossy(&head).trim_start_matches('\u{feff}').trim_start().to_ascii_lowercase();
    if text.starts_with("#extm3u") {
        return Some("the site gave a list of pieces of a video stream, not the video (it cannot be saved as one file this way): play the video on its page and use the add-in's button there".into());
    }
    if text.starts_with("<!doctype") || text.starts_with("<html") || text.starts_with("<?xml") || text.starts_with("{\"") {
        return Some("the site gave a web page, not the video (the site protects its videos, or the link has expired): play the video on its page and use the add-in's button there".into());
    }
    None
}

fn collect_records(inner: &Inner) -> Vec<DownloadRecord> {
    inner
        .entries
        .values()
        .map(|e| {
            let mut r = e.rec.clone();
            if r.status != Status::Completed {
                // only what is surely on the disk (a power cut loses the rest)
                r.segments = segments::as_on_disk(&e.segs.lock_ok());
                r.audio_segments = segments::as_on_disk(&e.audio_segs.lock_ok());
                r.downloaded = e.progress.bytes.load(Ordering::Relaxed);
                r.parts_total = e.progress.parts_total.load(Ordering::Relaxed);
                r.parts_done = e.progress.parts_done.load(Ordering::Relaxed);
            }
            r
        })
        .collect()
}

/// The file name of a playlist video: the name the playlist gave it, or,
/// when it gave none ("video"), its own `title` after the "07 - " number.
fn playlist_stem(current: &str, title: &str) -> String {
    let title = title.trim();
    let digits = current.chars().take_while(|c| c.is_ascii_digit()).count();
    let number = if digits > 0 && current[digits..].starts_with(" - ") { &current[..digits + 3] } else { "" };
    let named = current[number.len()..].trim();
    if title.is_empty() || !(named.is_empty() || named.eq_ignore_ascii_case("video")) {
        return current.to_string();
    }
    format!("{number}{title}")
}

/// Another unfinished download is to be saved as `dir`/`name`.
fn name_in_use(inner: &Inner, dir: &Path, name: &str) -> bool {
    inner
        .entries
        .values()
        .any(|e| e.rec.status != Status::Completed && e.rec.save_dir == dir && e.rec.file_name == name)
}

/// A name that is free on disk and not used by another unfinished download.
fn free_name(inner: &Inner, dir: &Path, wanted: &str) -> String {
    let used = |n: &str| name_in_use(inner, dir, n);
    let first = filename::unique_name(dir, wanted);
    if !used(&first) {
        return first;
    }
    let (stem, ext) = filename::split_ext(wanted);
    for i in 1..10_000 {
        let candidate = if ext.is_empty() {
            format!("{stem} ({i})")
        } else {
            format!("{stem} ({i}).{ext}")
        };
        if !used(&candidate) && filename::unique_name(dir, &candidate) == candidate {
            return candidate;
        }
    }
    first
}

#[cfg(test)]
mod name_tests {
    use super::playlist_stem;

    #[test]
    fn playlist_videos_keep_the_name_of_the_list() {
        // the list showed it in the user's language: that name stays
        assert_eq!(playlist_stem("07 - طريقة عمل الأرز", "How to cook rice"), "07 - طريقة عمل الأرز");
        assert_eq!(playlist_stem("2024 plans", "Plans"), "2024 plans");
        assert_eq!(playlist_stem("07 - Old", "  "), "07 - Old");
        // no name in the list: the video's own
        assert_eq!(playlist_stem("07 - video", "طريقة عمل الأرز"), "07 - طريقة عمل الأرز");
        assert_eq!(playlist_stem("video", "Plans"), "Plans");
    }
}

#[cfg(test)]
mod inside_tests {
    use super::{inside, song_title};
    #[test]
    fn mp3_titles() {
        assert_eq!(song_title("My Song [mp3].mp3"), "My Song");
        assert_eq!(song_title("Live [2024] mix.mp3"), "Live [2024] mix");
        assert_eq!(song_title("plain.mp3"), "plain");
    }
    use std::path::Path;
    #[test]
    fn nothing_outside_the_folder() {
        let d = Path::new("/d/Video");
        assert!(inside(Path::new("/d/Video/pack/a.bin"), d));
        assert!(!inside(Path::new("/d/Video/../x.bin"), d));
        assert!(!inside(Path::new("/d/Video"), d));
        assert!(!inside(Path::new("/d/Other/a.bin"), d));
    }
}

/// How long people may be connected to a torrent without sending anything
/// before others are looked for.
const TORRENT_DRY: Duration = Duration::from_secs(120);
/// What the user sees meanwhile.
pub const TORRENT_DRY_TEXT: &str = "connected to people who send nothing yet: looking for others who have the file";

/// After the error of a queue file that is tried again.
const TRYING_AGAIN: &str = " (trying again)";
/// How long a failed queue file waits before it is tried again.
#[cfg(not(test))]
const RETRY_WAIT: Duration = Duration::from_secs(20);
#[cfg(test)]
const RETRY_WAIT: Duration = Duration::from_millis(300);

#[cfg(test)]
mod media_tests {
    use super::{find_holes, is_packed, not_the_media, segments_for_holes};

    #[test]
    fn empty_parts_of_a_packed_file_are_found() {
        let dir = std::env::temp_dir().join(format!("ezoo-holes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.rar.sgpart");
        let mut data: Vec<u8> = (0..3_000_000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8 | 1).collect();
        for b in &mut data[1_000_123..1_300_000] {
            *b = 0;
        }
        // a few zeros in a row are normal
        for b in &mut data[2_000_000..2_000_100] {
            *b = 0;
        }
        std::fs::write(&p, &data).unwrap();
        assert_eq!(find_holes(&p), vec![(1_000_123, 1_300_000)]);
        assert!(is_packed("big.part01.rar") && is_packed("x.ZIP") && !is_packed("disk.iso"));
        let t = segments_for_holes(3_000_000, &[(1_000_123, 1_300_000)]);
        assert_eq!(super::segments::downloaded(&t), 3_000_000 - (1_300_000 - 1_000_123));
        assert_eq!(t.iter().map(|s| s.end - s.start).sum::<u64>(), 3_000_000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_page_is_not_a_video() {
        let dir = std::env::temp_dir().join(format!("ezoo-notmedia-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.sgpart");
        std::fs::write(&p, b"<!DOCTYPE html><html><body>no</body></html>").unwrap();
        assert!(not_the_media(&p, "film.mp4").unwrap().contains("web page"));
        assert_eq!(not_the_media(&p, "notes.html"), None);
        std::fs::write(&p, b"#EXTM3U\n#EXT-X-VERSION:3\n").unwrap();
        assert!(not_the_media(&p, "film.mp4").unwrap().contains("stream"));
        std::fs::write(&p, [0u8, 0, 0, 0x20, b'f', b't', b'y', b'p']).unwrap();
        assert_eq!(not_the_media(&p, "film.mp4"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod use_tests {
    use super::*;

    #[test]
    fn the_limit_only_while_the_computer_is_used() {
        let mut s = Settings { speed_limit_on: true, speed_limit_kb: 100, ..Default::default() };
        assert_eq!(limit_for(&s, Some(500)), 100 * 1024, "always, unless asked");
        s.limit_only_active = true;
        assert_eq!(limit_for(&s, Some(5)), 100 * 1024, "someone is at the computer");
        assert_eq!(limit_for(&s, Some(IDLE_AFTER)), 0, "nobody: full speed");
        assert_eq!(limit_for(&s, None), 100 * 1024, "not known: the limit");
    }
}
