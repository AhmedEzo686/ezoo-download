//! New versions of Ezoo Download from GitHub, always on: right after the
//! program opens it looks for a newer release; when there is one it is
//! downloaded, checked (signature of the release + SHA-256) and installed silently, and the program
//! starts again by itself. While the program stays open it looks again every
//! few hours (then it waits until no download is running).
//! Help > Check for updates does the same at once in a window of its own
//! "checking…", "this is the newest version", or the download of
//! the new one with its progress, then its setup runs in front of the user.

use swiftget_engine::sync::LockOk;
use crate::i18n::{t, tf};
use crate::message;
use crate::{open_window, Ctx, Ui, UpdateDialog};
use slint::ComponentHandle;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use swiftget_engine::{selfupdate, Manager, Status};

/// one check / download at a time (automatic or from the menu)
static BUSY: AtomicBool = AtomicBool::new(false);

fn update_dir() -> PathBuf {
    swiftget_engine::default_data_dir().join("update")
}

fn downloading(mgr: &Manager) -> bool {
    mgr.snapshot()
        .iter()
        .any(|v| matches!(v.status, Status::Connecting | Status::Downloading | Status::Assembling))
}

fn apply_as(setup: PathBuf, sha256: String, visible: bool) {
    match selfupdate::run_installer(&setup, &sha256, visible) {
        Ok(()) => {
            let _ = slint::quit_event_loop();
        }
        Err(e) => message(&tf("Could not start the update:\n\n{}", &[&format!("{e:#}")])),
    }
}

/// The page of the newest release, where the Mac version is downloaded.
pub fn release_page() -> String {
    format!("https://github.com/{}/releases/latest", selfupdate::REPO)
}

/// The update window as "version X is available" with a Download button
/// (macOS: the program can't install a new version of itself there yet).
fn show_available(d: &UpdateDialog, version: &str) {
    d.set_state(5);
    d.set_heading(tf("Version {} is available", &[&version]).into());
    d.set_detail(t("Download the new version from its release page.").into());
    d.set_progress(-1.0);
}

pub fn spawn(ctx: &Ctx, updater: slint::Weak<UpdateDialog>) {
    // macOS: no installer to run, so a newer version is shown (once a
    // start, then every few hours while the program stays open)
    if cfg!(target_os = "macos") {
        let client = ctx.mgr.client();
        ctx.rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            loop {
                if let Ok(Some(rel)) = selfupdate::check(&client).await {
                    let _ = updater.upgrade_in_event_loop(move |d| {
                        show_available(&d, &rel.version);
                        open_window!(d);
                    });
                    return;
                }
                tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
            }
        });
        return;
    }
    let _ = updater;
    // leftovers of an update that is installed now
    if let Ok(rd) = std::fs::read_dir(update_dir()) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.contains(&format!("-{}.", selfupdate::current())) || name.ends_with(".download") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    if let Ok(t) = std::fs::read_to_string(update_dir().join("tries.txt")) {
        let v = t.split(' ').next().unwrap_or_default().to_string();
        if !selfupdate::is_newer(&v, selfupdate::current()) {
            // that version (or a newer one) is what runs now
            let _ = std::fs::remove_file(update_dir().join("tries.txt"));
        }
    }
    if !selfupdate::installed() {
        return; // a portable copy: there is no installation to update
    }
    let mgr = ctx.mgr.clone();
    ctx.rt.spawn(async move {
        // first check as soon as the program is open
        tokio::time::sleep(Duration::from_secs(3)).await;
        let mut first = true;
        loop {
            if !BUSY.swap(true, Ordering::SeqCst) {
                let started = round(&mgr, first).await;
                BUSY.store(false, Ordering::SeqCst);
                if started {
                    return;
                }
            }
            first = false;
            tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
        }
    });
}

/// How many times the setup of `version` was started already (it closes
/// the program and should open the new version again; when the program
/// opens as the old version again, that setup did not get through).
fn tries_of(version: &str) -> u32 {
    std::fs::read_to_string(update_dir().join("tries.txt"))
        .ok()
        .and_then(|t| {
            let (v, n) = t.trim().split_once(' ')?;
            (v == version).then(|| n.parse().ok()).flatten()
        })
        .unwrap_or(0)
}

fn count_try(version: &str) {
    let n = tries_of(version) + 1;
    let _ = std::fs::create_dir_all(update_dir());
    let _ = std::fs::write(update_dir().join("tries.txt"), format!("{version} {n}"));
}

/// One check. true = the installer was started.
async fn round(mgr: &Arc<Manager>, at_start: bool) -> bool {
    let client = mgr.client();
    let Ok(Some(rel)) = selfupdate::check(&client).await else {
        return false;
    };
    let Ok(setup) = selfupdate::download(&client, &rel, &update_dir()).await else {
        return false;
    };
    // later checks never cut a running download short; at start the
    // downloads simply go on after the update
    if !at_start {
        while downloading(mgr) {
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    }
    let sha = rel.sha256.clone();
    let tries = tries_of(&rel.version);
    if tries >= 2 {
        // twice started and still the old version here: no more closing the
        // program by itself; Help > Check for updates installs it in front of
        // the user (and shows why it can't)
        crate::note(&format!("update {} did not install after {tries} tries; waiting for the user", rel.version));
        return false;
    }
    count_try(&rel.version);
    let version = rel.version.clone();
    let _ = slint::invoke_from_event_loop(move || {
        crate::note(&format!("installing update {version} (try {})", tries + 1));
        // its small progress window shows: the program closing by itself
        // without it looked like a crash
        apply_as(setup, sha, true)
    });
    true
}

/// What the update window shows: written by the check / download (async
/// side), copied to the window by a timer on the UI thread.
#[derive(Clone, Default)]
struct Shown {
    state: i32,
    heading: String,
    detail: String,
    progress: f32,
    /// downloaded and checked: run this setup (path, sha256)
    install: Option<(PathBuf, String)>,
    done: bool,
}

thread_local! {
    static WINDOW_TIMER: slint::Timer = slint::Timer::default();
}

fn size_text(n: u64) -> String {
    let mb = n as f64 / (1024.0 * 1024.0);
    format!("{mb:.1} MB")
}

/// Help > Check for updates: look now instead of waiting for the next check,
/// in the update window.
pub fn check_now(ui: &Ui) {
    let Some(d) = ui.updater.upgrade() else { return };
    open_window!(d);
    let set = |state: i32, heading: String, detail: String| {
        d.set_state(state);
        d.set_heading(heading.into());
        d.set_detail(detail.into());
        d.set_progress(-1.0);
    };
    if BUSY.swap(true, Ordering::SeqCst) {
        set(0, t("A new version is being prepared. It is installed by itself when it is ready."), String::new());
        return;
    }
    set(0, t("Checking for updates…"), tf("This is version {}.", &[&selfupdate::current()]));
    let shared = Arc::new(std::sync::Mutex::new(Shown { state: 0, progress: -1.0, ..Default::default() }));
    {
        // UI thread: show what the async side wrote
        let (shared, weak) = (shared.clone(), d.as_weak());
        WINDOW_TIMER.with(|timer| {
            timer.start(slint::TimerMode::Repeated, Duration::from_millis(100), move || {
                let now = shared.lock_ok().clone();
                if let Some(d) = weak.upgrade() {
                    if now.state != 0 || !now.heading.is_empty() {
                        d.set_state(now.state);
                        d.set_heading(now.heading.clone().into());
                        d.set_detail(now.detail.clone().into());
                        d.set_progress(now.progress);
                    }
                }
                if let Some((setup, sha)) = shared.lock_ok().install.take() {
                    apply_as(setup, sha, true);
                }
                if now.done {
                    WINDOW_TIMER.with(|t| t.stop());
                }
            });
        });
    }
    let tell = move |shared: &std::sync::Mutex<Shown>, state: i32, heading: String, detail: String, progress: f32| {
        let mut s = shared.lock_ok();
        s.state = state;
        s.heading = heading;
        // a long address in an error has no place to break: the window
        // became wider than the screen
        s.detail = crate::breakable(&detail);
        s.progress = progress;
    };
    let client = ui.ctx.mgr.client();
    ui.ctx.rt.spawn(async move {
        let finish = |shared: &std::sync::Mutex<Shown>| {
            BUSY.store(false, Ordering::SeqCst);
            shared.lock_ok().done = true;
        };
        let rel = match selfupdate::check(&client).await {
            Err(e) => {
                tell(&shared, 4, t("Could not check for updates"), format!("{e:#}"), -1.0);
                return finish(&shared);
            }
            Ok(None) => {
                tell(&shared, 1, t("Ezoo Download is up to date"), tf("Version {} is the newest version.", &[&selfupdate::current()]), -1.0);
                return finish(&shared);
            }
            Ok(Some(rel)) => rel,
        };
        if cfg!(target_os = "macos") {
            tell(&shared, 5, tf("Version {} is available", &[&rel.version]), t("Download the new version from its release page."), -1.0);
            return finish(&shared);
        }
        if !selfupdate::installed() {
            tell(
                &shared,
                4,
                tf("Version {} is available", &[&rel.version]),
                t("This copy was not installed with the setup, so it cannot update itself."),
                -1.0,
            );
            return finish(&shared);
        }
        let heading = tf("Downloading version {}…", &[&rel.version]);
        tell(&shared, 2, heading.clone(), String::new(), -1.0);
        let (s2, h2) = (shared.clone(), heading.clone());
        let progress = move |done: u64, total: Option<u64>| {
            let (detail, p) = match total {
                Some(t) if t > 0 => (format!("{} / {}", size_text(done), size_text(t)), done as f32 / t as f32),
                _ => (size_text(done), -1.0),
            };
            tell(&s2, 2, h2.clone(), detail, p);
        };
        match selfupdate::download_with_progress(&client, &rel, &update_dir(), &progress).await {
            Ok(setup) => {
                tell(
                    &shared,
                    3,
                    tf("Installing version {}…", &[&rel.version]),
                    t("Ezoo Download closes now and opens again when it is installed."),
                    -1.0,
                );
                // a moment to read it, then the setup runs in front of the user
                tokio::time::sleep(Duration::from_millis(1200)).await;
                shared.lock_ok().install = Some((setup, rel.sha256.clone()));
                finish(&shared);
            }
            Err(e) => {
                tell(&shared, 4, t("Could not get the update"), format!("{e:#}"), -1.0);
                finish(&shared);
            }
        }
    });
}
