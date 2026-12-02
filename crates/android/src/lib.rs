//! Ezoo Download for Android: the same download engine as the Windows
//! program, called by the app (Kotlin) through JNI.
//!
//! The app's `com.ezoo.download.engine.Engine` object declares these
//! functions (`external fun`). Lists come back as JSON text.

mod adblock;

use jni::objects::{JObject, JString};
use jni::sys::{jboolean, jdouble, jint, jlong, jlongArray, jstring, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;
use serde_json::json;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use swiftget_engine::ytdlp::{self, YtInfo};
use swiftget_engine::{Clip, Manager, NewDownload, RequestHeaders};

struct Engine {
    _rt: tokio::runtime::Runtime,
    mgr: Arc<Manager>,
}

static ENGINE: OnceLock<Engine> = OnceLock::new();

fn mgr() -> Option<&'static Arc<Manager>> {
    ENGINE.get().map(|e| &e.mgr)
}

fn text(env: &mut JNIEnv, s: &JString) -> Option<String> {
    if s.is_null() {
        return None;
    }
    env.get_string(s).ok().map(String::from).filter(|s| !s.trim().is_empty())
}

fn jtext(env: &mut JNIEnv, s: &str) -> jstring {
    env.new_string(s).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

/// Starts the engine once: `data_dir` keeps the list and the settings (the
/// app's own folder), `download_dir` gets the files, each kind in its
/// folder (Download/Ezoo/Video, /Music, ...).
fn init(data_dir: PathBuf, download_dir: PathBuf, native_dir: Option<PathBuf>) -> anyhow::Result<()> {
    if ENGINE.get().is_some() {
        return Ok(());
    }
    // the app's own ffmpeg (joins a video's picture and sound, makes MP3):
    // a program packed as libffmpeg.so, so Android lets it run
    if let Some(ff) = native_dir.map(|d| d.join("libffmpeg.so")).filter(|f| f.is_file()) {
        std::env::set_var("EZOO_FFMPEG", ff);
    }
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().thread_name("ezoo").build()?;
    let marker = data_dir.join("android-folder");
    let mgr = Manager::new(rt.handle().clone(), data_dir)?;
    let mut s = mgr.settings();
    // the first start: Download/Ezoo, each kind in its folder. Afterwards
    // the user's own choice (the app's settings) stays
    let first = !marker.exists() && s.download_dir != download_dir;
    if first || !s.download_dir.is_absolute() {
        s.download_dir = download_dir;
        s.category_folders = true;
        // a phone: fewer connections at a time than a computer
        s.connections = s.connections.min(16);
        mgr.set_settings(s)?;
    }
    let _ = std::fs::write(&marker, b"1");
    let _ = ENGINE.set(Engine { _rt: rt, mgr });
    Ok(())
}

#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_init<'l>(
    mut env: JNIEnv<'l>,
    _this: JObject<'l>,
    data_dir: JString<'l>,
    download_dir: JString<'l>,
    native_dir: JString<'l>,
) -> jstring {
    let (Some(data), Some(dl)) = (text(&mut env, &data_dir), text(&mut env, &download_dir)) else {
        return jtext(&mut env, "no folder was given");
    };
    let native = text(&mut env, &native_dir).map(PathBuf::from);
    match init(PathBuf::from(data), PathBuf::from(dl), native) {
        Ok(()) => std::ptr::null_mut(),
        Err(e) => jtext(&mut env, &format!("{e:#}")),
    }
}

/// A new download of `url`, started at once. The name comes from the
/// server when `file_name` is empty. Returns its number (0: not started).
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_add<'l>(
    mut env: JNIEnv<'l>,
    _this: JObject<'l>,
    url: JString<'l>,
    file_name: JString<'l>,
    referer: JString<'l>,
    cookies: JString<'l>,
    user_agent: JString<'l>,
    connections: jint,
    save_dir: JString<'l>,
    start: jboolean,
) -> jlong {
    let Some(m) = mgr() else { return 0 };
    let Some(url) = text(&mut env, &url) else { return 0 };
    let headers = RequestHeaders {
        referer: text(&mut env, &referer),
        cookies: text(&mut env, &cookies),
        user_agent: text(&mut env, &user_agent),
        ..Default::default()
    };
    let req = NewDownload {
        url: url.trim().to_string(),
        file_name: text(&mut env, &file_name),
        headers,
        connections: (connections > 0).then_some(connections as u32),
        save_dir: text(&mut env, &save_dir).map(PathBuf::from),
        start: start != JNI_FALSE,
        ..Default::default()
    };
    m.add(req) as jlong
}

/// The address is in the list already (its number, else 0).
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_find<'l>(
    mut env: JNIEnv<'l>,
    _this: JObject<'l>,
    url: JString<'l>,
) -> jlong {
    let Some(m) = mgr() else { return 0 };
    let Some(url) = text(&mut env, &url) else { return 0 };
    m.find_url(url.trim()).map(|id| id as jlong).unwrap_or(0)
}

#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_start(_env: JNIEnv, _this: JObject, id: jlong) {
    if let Some(m) = mgr() {
        m.start(id as u64);
    }
}

#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_pause(_env: JNIEnv, _this: JObject, id: jlong) {
    if let Some(m) = mgr() {
        m.pause(id as u64);
    }
}

#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_restart(_env: JNIEnv, _this: JObject, id: jlong) {
    if let Some(m) = mgr() {
        m.restart(id as u64);
    }
}

#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_remove(
    _env: JNIEnv,
    _this: JObject,
    id: jlong,
    delete_file: jboolean,
) {
    if let Some(m) = mgr() {
        m.remove(id as u64, delete_file != JNI_FALSE);
    }
}

#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_startAll(_env: JNIEnv, _this: JObject) {
    if let Some(m) = mgr() {
        m.start_all();
    }
}

#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_pauseAll(_env: JNIEnv, _this: JObject) {
    if let Some(m) = mgr() {
        m.pause_all();
    }
}

/// Something is downloading now (the app keeps its service running).
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_busy(_env: JNIEnv, _this: JObject) -> jboolean {
    let busy = mgr().is_some_and(|m| {
        m.snapshot().iter().any(|d| d.status.is_running() || d.status == swiftget_engine::Status::Queued)
    });
    if busy {
        JNI_TRUE
    } else {
        JNI_FALSE
    }
}

/// Every download, newest first, as JSON.
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_list<'l>(mut env: JNIEnv<'l>, _this: JObject<'l>) -> jstring {
    let Some(m) = mgr() else { return jtext(&mut env, "[]") };
    let mut all = m.snapshot();
    all.sort_by(|a, b| b.added_at.cmp(&a.added_at));
    let items: Vec<_> = all
        .iter()
        .map(|d| {
            json!({
                "id": d.id,
                "name": d.file_name,
                "path": d.save_path,
                "category": d.category,
                "kind": format!("{:?}", d.kind),
                "status": format!("{:?}", d.status),
                "error": d.error,
                "total": d.total_size,
                "done": d.downloaded,
                "speed": d.speed as u64,
                "eta": d.eta_secs,
                "url": d.url,
                "waiting": d.waiting,
                "connections": d.active_connections,
                "added": d.added_at.timestamp_millis(),
                "fraction": d.progress(),
            })
        })
        .collect();
    let s = serde_json::to_string(&items).unwrap_or_else(|_| "[]".into());
    jtext(&mut env, &s)
}

/// The downloads finished since the last call (for their notification).
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_takeCompleted<'l>(
    env: JNIEnv<'l>,
    _this: JObject<'l>,
) -> jlongArray {
    let ids: Vec<jlong> = mgr().map(|m| m.take_completed().into_iter().map(|i| i as jlong).collect()).unwrap_or_default();
    match env.new_long_array(ids.len() as i32) {
        Ok(arr) => {
            let _ = env.set_long_array_region(&arr, 0, &ids);
            arr.into_raw()
        }
        Err(_) => std::ptr::null_mut(),
    }
}

/// The list is written to the disk (the app goes away).
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_shutdown(_env: JNIEnv, _this: JObject) {
    if let Some(m) = mgr() {
        m.shutdown();
    }
}

/// What a link gives, asked of its server: a file (its name, size and the
/// folder it goes to) or a web page (a video page: yt-dlp's work). JSON.
/// Called off the app's main thread: it waits for the server.
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_probe<'l>(
    mut env: JNIEnv<'l>,
    _this: JObject<'l>,
    url: JString<'l>,
) -> jstring {
    let Some(m) = mgr() else { return jtext(&mut env, r#"{"error":"the engine is not running"}"#) };
    let Some(url) = text(&mut env, &url) else { return jtext(&mut env, r#"{"error":"no link"}"#) };
    let headers = RequestHeaders::default();
    let r = m.runtime().block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(40), m.probe(url.trim(), &headers)).await
    });
    let out = match r {
        Ok(Ok(p)) => {
            let s = m.settings();
            json!({
                "page": p.is_web_page(),
                "name": p.file_name,
                "size": p.total_size,
                "category": s.category_of(&p.file_name, &url),
            })
        }
        Ok(Err(e)) => json!({ "error": format!("{e:#}") }),
        Err(_) => json!({ "error": "the server did not answer" }),
    };
    jtext(&mut env, &out.to_string())
}

/// The kind (folder) of a file name: "Video", "Music", ...
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_categoryOf<'l>(
    mut env: JNIEnv<'l>,
    _this: JObject<'l>,
    name: JString<'l>,
) -> jstring {
    let name = text(&mut env, &name).unwrap_or_default();
    let cat = match mgr() {
        Some(m) => m.settings().category_of(&name, ""),
        None => swiftget_engine::category::category_for(&name).to_string(),
    };
    jtext(&mut env, &cat)
}

/// The last pages looked at by yt-dlp, with their qualities.
static VIDEOS: Mutex<Vec<(String, YtInfo)>> = Mutex::new(Vec::new());

/// yt-dlp's answer for a page (its JSON, from the app's Python) made into
/// the qualities to pick from, as the Windows program shows them. JSON:
/// {title, site, options: [{key, label, sub, ext, size, audio}]} or {error}.
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_videoOptions<'l>(
    mut env: JNIEnv<'l>,
    _this: JObject<'l>,
    page: JString<'l>,
    info: JString<'l>,
) -> jstring {
    let page = text(&mut env, &page).unwrap_or_default();
    let full: serde_json::Value = match text(&mut env, &info).map(|t| serde_json::from_str(&t)) {
        Some(Ok(v)) => v,
        _ => return jtext(&mut env, r#"{"error":"no answer from the video page"}"#),
    };
    let info = ytdlp::build_options(&full);
    if info.options.is_empty() {
        return jtext(&mut env, r#"{"error":"no downloadable video was found on this page"}"#);
    }
    let options: Vec<_> = info
        .options
        .iter()
        .map(|o| {
            json!({
                "key": o.key,
                "label": o.label,
                "sub": o.sub,
                "ext": o.ext,
                "size": o.size,
                "audio": o.key.starts_with("audio|"),
            })
        })
        .collect();
    // how long it plays (for "Download a part")
    let duration = info.options.iter().map(|o| o.duration).max().unwrap_or(0);
    let duration = if duration > 0 { duration } else { full.get("duration").and_then(|d| d.as_f64()).map(|d| d as u64).unwrap_or(0) };
    let out = json!({ "title": info.title, "site": info.site, "options": options, "duration": duration });
    let mut list = VIDEOS.lock().unwrap_or_else(|p| p.into_inner());
    list.retain(|(p, _)| p != &page);
    list.push((page, info));
    if list.len() > 20 {
        list.remove(0);
    }
    jtext(&mut env, &out.to_string())
}

/// Download one quality of a page looked at by `videoOptions`: its number.
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_addVideo<'l>(
    mut env: JNIEnv<'l>,
    _this: JObject<'l>,
    page: JString<'l>,
    key: JString<'l>,
    title: JString<'l>,
    save_dir: JString<'l>,
    start: jboolean,
    clip_from: jdouble,
    clip_to: jdouble,
) -> jlong {
    let Some(m) = mgr() else { return 0 };
    let (Some(page), Some(key)) = (text(&mut env, &page), text(&mut env, &key)) else { return 0 };
    // "Download a part": from / to in seconds (below 0: the whole video)
    let clip = if clip_from >= 0.0 && clip_to > clip_from { Clip::new(clip_from, clip_to, false) } else { None };
    let title = text(&mut env, &title);
    let save_dir = text(&mut env, &save_dir).map(PathBuf::from);
    let found = {
        let list = VIDEOS.lock().unwrap_or_else(|p| p.into_inner());
        list.iter()
            .find(|(p, _)| p == &page)
            .and_then(|(_, i)| Some((i.options.iter().find(|o| o.key == key)?.clone(), i.title.clone())))
    };
    let Some((opt, page_title)) = found else { return 0 };
    let title = title.unwrap_or(page_title);
    let title = if title.trim().is_empty() { "video".to_string() } else { title };
    let mut headers = RequestHeaders::default();
    ytdlp::apply_headers(&mut headers, &opt.headers);
    let req = NewDownload {
        url: opt.video_url.clone(),
        file_name: Some(format!("{}.{}", title.trim(), opt.ext)),
        headers,
        audio_url: opt.audio_url.clone(),
        source_page: Some(page),
        source_key: Some(opt.key.clone()),
        save_dir,
        start: start != JNI_FALSE,
        clip,
        ..Default::default()
    };
    m.add(req) as jlong
}

// ------------------------------------------------------------ ad blocking
// (com.ezoo.download.engine.AdBlock)

/// Fetch the filter lists (all of them) into `dir`. JSON {ok, failed}.
/// Slow: off the main thread.
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_AdBlock_update<'l>(
    mut env: JNIEnv<'l>,
    _this: JObject<'l>,
    dir: JString<'l>,
) -> jstring {
    let Some(dir) = text(&mut env, &dir) else { return jtext(&mut env, "{}") };
    let Some(m) = mgr() else { return jtext(&mut env, r#"{"ok":0,"failed":0}"#) };
    let client = m.client();
    let (ok, failed) = m.runtime().block_on(adblock::update(&client, std::path::Path::new(&dir)));
    jtext(&mut env, &json!({ "ok": ok, "failed": failed }).to_string())
}

/// Build the blocker of these groups ("ads,privacy,cookies"): lists read.
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_AdBlock_load<'l>(
    mut env: JNIEnv<'l>,
    _this: JObject<'l>,
    dir: JString<'l>,
    groups: JString<'l>,
) -> jint {
    let Some(dir) = text(&mut env, &dir) else { return 0 };
    let groups: Vec<String> = text(&mut env, &groups)
        .unwrap_or_default()
        .split(',')
        .map(|g| g.trim().to_string())
        .filter(|g| !g.is_empty())
        .collect();
    if groups.is_empty() {
        adblock::unload();
        return 0;
    }
    adblock::load(std::path::Path::new(&dir), &groups) as jint
}

/// When the lists were last fetched (seconds since 1970; 0: never).
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_AdBlock_listsTime<'l>(
    mut env: JNIEnv<'l>,
    _this: JObject<'l>,
    dir: JString<'l>,
) -> jlong {
    let Some(dir) = text(&mut env, &dir) else { return 0 };
    adblock::lists_time(std::path::Path::new(&dir)) as jlong
}

/// A request of a page: "" let it go, "B" block it, "R<data:...>" answer
/// with this stand-in.
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_AdBlock_check<'l>(
    mut env: JNIEnv<'l>,
    _this: JObject<'l>,
    url: JString<'l>,
    source: JString<'l>,
    kind: JString<'l>,
) -> jstring {
    let url = text(&mut env, &url).unwrap_or_default();
    let source = text(&mut env, &source).unwrap_or_default();
    let kind = text(&mut env, &kind).unwrap_or_else(|| "other".into());
    let r = adblock::check(&url, &source, &kind);
    jtext(&mut env, &r)
}

/// What a page gets at its start (JSON: css, script, generichide).
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_AdBlock_cosmetic<'l>(
    mut env: JNIEnv<'l>,
    _this: JObject<'l>,
    url: JString<'l>,
) -> jstring {
    let url = text(&mut env, &url).unwrap_or_default();
    let r = adblock::cosmetic(&url).to_string();
    jtext(&mut env, &r)
}

/// The generic hiding for the classes and ids of a page (CSS). The lists
/// come space-separated.
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_AdBlock_generic<'l>(
    mut env: JNIEnv<'l>,
    _this: JObject<'l>,
    url: JString<'l>,
    classes: JString<'l>,
    ids: JString<'l>,
) -> jstring {
    let url = text(&mut env, &url).unwrap_or_default();
    let split = |s: Option<String>| -> Vec<String> {
        s.unwrap_or_default().split_whitespace().take(5000).map(str::to_string).collect()
    };
    let classes = split(text(&mut env, &classes));
    let ids = split(text(&mut env, &ids));
    let r = adblock::generic(&url, &classes, &ids);
    jtext(&mut env, &r)
}

/// The settings the app shows (JSON: dir, categoryFolders, connections, maxActive).
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_settings<'l>(mut env: JNIEnv<'l>, _this: JObject<'l>) -> jstring {
    let Some(m) = mgr() else { return jtext(&mut env, "{}") };
    let s = m.settings();
    let out = json!({
        "dir": s.download_dir,
        "categoryFolders": s.category_folders,
        "connections": s.connections,
        "maxActive": s.max_active,
        // KB/s, 0: no limit
        "speedLimit": if s.speed_limit_on { s.speed_limit_kb } else { 0 },
    });
    jtext(&mut env, &out.to_string())
}

/// Change them (empty dir / 0: as it is). Null when saved, else why not.
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_setSettings<'l>(
    mut env: JNIEnv<'l>,
    _this: JObject<'l>,
    dir: JString<'l>,
    category_folders: jboolean,
    connections: jint,
    max_active: jint,
) -> jstring {
    let Some(m) = mgr() else { return jtext(&mut env, "the engine is not running") };
    let mut s = m.settings();
    if let Some(d) = text(&mut env, &dir) {
        s.download_dir = PathBuf::from(d);
    }
    s.category_folders = category_folders != JNI_FALSE;
    if connections > 0 {
        s.connections = (connections as u32).min(32);
    }
    if max_active >= 0 {
        s.max_active = max_active as u32;
    }
    match m.set_settings(s) {
        Ok(()) => std::ptr::null_mut(),
        Err(e) => jtext(&mut env, &format!("{e:#}")),
    }
}

/// The folder a file of this name goes to with the settings now.
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_folderFor<'l>(
    mut env: JNIEnv<'l>,
    _this: JObject<'l>,
    name: JString<'l>,
) -> jstring {
    let Some(m) = mgr() else { return jtext(&mut env, "") };
    let name = text(&mut env, &name).unwrap_or_default();
    let s = m.settings();
    let dir = s.dir_for(&s.category_of(&name, ""));
    jtext(&mut env, &dir.to_string_lossy())
}

// ------------------------------------------------------------ updates
// The app updates itself like the Windows program: version-android.json of
// the latest release (signed with the same key as version.json), then the
// one APK for every phone, checked by its SHA-256.

static UPDATE_DONE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static UPDATE_TOTAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A newer version for this phone ("arm64" / "arm32"): JSON {version, url,
/// sha256, sig}, {} when there is none, {error} when it can't be known.
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_updateCheck<'l>(
    mut env: JNIEnv<'l>,
    _this: JObject<'l>,
    abi: JString<'l>,
) -> jstring {
    use swiftget_engine::http::SendOrdered;
    use swiftget_engine::selfupdate;
    let Some(m) = mgr() else { return jtext(&mut env, r#"{"error":"the engine is not running"}"#) };
    let abi = text(&mut env, &abi).unwrap_or_else(|| "arm64".into());
    // one APK for every phone (version-android.json); `abi` is kept for
    // per-processor files if they ever come back
    let _ = abi;
    let url = format!("https://github.com/{}/releases/latest/download/version-android.json", selfupdate::REPO);
    let client = m.client();
    let r: anyhow::Result<Option<selfupdate::Release>> = m.runtime().block_on(async {
        let resp = client
            .get(&url)
            .header(swiftget_engine::reqwest::header::CACHE_CONTROL, "no-cache")
            .timeout(std::time::Duration::from_secs(30))
            // the engine's client follows no redirect by itself, and this
            // address always sends on to the file of the latest release
            .send_ordered()
            .await?;
        // no Android version in the latest release yet
        if resp.status() == swiftget_engine::reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let text = resp.error_for_status()?.text().await?;
        let r: selfupdate::Release = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
        if !selfupdate::is_newer(&r.version, env!("CARGO_PKG_VERSION")) {
            return Ok(None);
        }
        Ok(Some(selfupdate::parse_signed(&text)?))
    });
    let out = match r {
        Ok(Some(r)) => json!({ "version": r.version, "url": r.url, "sha256": r.sha256, "sig": r.sig }),
        Ok(None) => json!({}),
        Err(e) => json!({ "error": format!("{e:#}") }),
    };
    jtext(&mut env, &out.to_string())
}

/// Download the APK of `release` (updateCheck's JSON, checked again) into
/// `dir`: its path, or "!" + why not. Slow: off the main thread.
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_updateDownload<'l>(
    mut env: JNIEnv<'l>,
    _this: JObject<'l>,
    release: JString<'l>,
    dir: JString<'l>,
) -> jstring {
    use std::sync::atomic::Ordering;
    use swiftget_engine::selfupdate;
    let Some(m) = mgr() else { return jtext(&mut env, "!the engine is not running") };
    let (Some(rel), Some(dir)) = (text(&mut env, &release), text(&mut env, &dir)) else {
        return jtext(&mut env, "!nothing to download");
    };
    let r = match selfupdate::parse_signed(&rel) {
        Ok(r) => r,
        Err(e) => return jtext(&mut env, &format!("!{e:#}")),
    };
    // only addresses of our own repository
    if !r.url.starts_with(&format!("https://github.com/{}/", selfupdate::REPO)) {
        return jtext(&mut env, "!the update is not on Ezoo Download's own page");
    }
    UPDATE_DONE.store(0, Ordering::Relaxed);
    UPDATE_TOTAL.store(0, Ordering::Relaxed);
    let client = m.client();
    let progress = |done: u64, total: Option<u64>| {
        UPDATE_DONE.store(done, Ordering::Relaxed);
        UPDATE_TOTAL.store(total.unwrap_or(0), Ordering::Relaxed);
    };
    let res = m.runtime().block_on(selfupdate::download_with_progress(&client, &r, std::path::Path::new(&dir), &progress));
    match res {
        Ok(p) => jtext(&mut env, &p.to_string_lossy()),
        Err(e) => jtext(&mut env, &format!("!{e:#}")),
    }
}

/// How far the update's download is (0..1000; -1 when its size is unknown).
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_updateProgress(_env: JNIEnv, _this: JObject) -> jint {
    use std::sync::atomic::Ordering;
    let (d, t) = (UPDATE_DONE.load(Ordering::Relaxed), UPDATE_TOTAL.load(Ordering::Relaxed));
    if t == 0 {
        -1
    } else {
        (d.saturating_mul(1000) / t).min(1000) as jint
    }
}

/// The speed limit for all downloads (KB/s; 0: none). Null when saved.
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_setSpeedLimit<'l>(mut env: JNIEnv<'l>, _this: JObject<'l>, kb: jint) -> jstring {
    let Some(m) = mgr() else { return jtext(&mut env, "the engine is not running") };
    let mut s = m.settings();
    if kb > 0 {
        s.speed_limit_kb = kb as u64;
        s.speed_limit_on = true;
    } else {
        s.speed_limit_on = false;
    }
    match m.set_settings(s) {
        Ok(()) => std::ptr::null_mut(),
        Err(e) => jtext(&mut env, &format!("{e:#}")),
    }
}

/// A torrent's files (JSON [{index, path, size, done, selected}]); [] until
/// it has its details (a magnet link: a moment after it starts).
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_torrentFiles<'l>(mut env: JNIEnv<'l>, _this: JObject<'l>, id: jlong) -> jstring {
    let Some(m) = mgr() else { return jtext(&mut env, "[]") };
    let files: Vec<serde_json::Value> = m
        .torrent_live(id as u64)
        .map(|l| {
            l.files
                .iter()
                .map(|f| json!({ "index": f.index, "path": f.path.to_string_lossy(), "size": f.size, "done": f.done, "selected": f.selected }))
                .collect()
        })
        .unwrap_or_default();
    jtext(&mut env, &serde_json::Value::Array(files).to_string())
}

/// The torrent's files to get ("1,3"; empty: all), while it runs too.
#[no_mangle]
pub extern "system" fn Java_com_ezoo_download_engine_Engine_torrentSelect<'l>(mut env: JNIEnv<'l>, _this: JObject<'l>, id: jlong, select: JString<'l>) {
    let Some(m) = mgr() else { return };
    let s = text(&mut env, &select);
    m.set_torrent_files(id as u64, s);
}
