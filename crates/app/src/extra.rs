//! Smaller windows: Columns, Category properties, Find, File Properties,
//! Duplicate link, shut down countdown, Tip of the day, Refresh download
//! address, and Export / Import of the list.

use crate::open_window;
use crate::*;
use swiftget_engine::config::{CategoryDef, ALL_COLUMNS, DEFAULT_COLUMNS};
use swiftget_engine::ef2::{self, Ef2Item};
use swiftget_engine::DetailsEdit;
use crate::i18n::{t, tf};

// ---------------------------------------------------------------- columns

pub(crate) fn open_columns(ui: &Ui) {
    let Some(d) = ui.columns.upgrade() else { return };
    d.set_cols(cols_from(&ui.ctx.mgr.settings()));
    open_window!(d);
}

/// View > Statistics: what was downloaded, counted at every download's
/// end and kept in stats.json (this computer only).
pub(crate) fn open_statistics(ui: &Ui) {
    let Some(d) = ui.stats.upgrade() else { return };
    fill_statistics(ui, &d);
    open_window!(d);
}

/// A finished download's zip: list its files (from the server again,
/// only its list) and extract the ticked ones beside it.
pub(crate) fn open_zip(ui: &Ui, id: u64) {
    let Some(d) = ui.zip_dlg.upgrade() else { return };
    let Some(v) = ui.ctx.mgr.get(id) else { return };
    ui.zip_id.set(Some(id));
    d.set_file_name(v.file_name.clone().into());
    d.set_dest(v.save_path.parent().map(|p| p.display().to_string()).unwrap_or_default().into());
    d.set_rows(ModelRc::new(VecModel::from(Vec::<ZipRow>::new())));
    d.set_message(t("Getting the file list…").into());
    open_window!(d);
    let mgr = ui.ctx.mgr.clone();
    let rt = mgr.runtime().clone();
    let w = d.as_weak();
    rt.spawn(async move {
        match mgr.zip_entries(id).await {
            Ok(entries) => {
                let rows: Vec<ZipRow> = entries
                    .iter()
                    .map(|e| ZipRow { name: e.name.clone().into(), size: fmt_size(e.size).into(), checked: true })
                    .collect();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(d) = w.upgrade() {
                        d.set_rows(ModelRc::new(VecModel::from(rows)));
                        d.set_message(SharedString::new());
                    }
                });
            }
            Err(e) => {
                let text = format!("{e:#}");
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(d) = w.upgrade() {
                        d.set_message(crate::err_text(&text).into());
                    }
                });
            }
        }
    });
}

fn fill_statistics(ui: &Ui, d: &StatisticsDialog) {
    let st = ui.ctx.mgr.statistics();
    d.set_totals(
        tf(
            "Downloaded: {} · Done: {} · Failed: {} · Time downloading: {}",
            &[&fmt_size(st.total_bytes), &st.done, &st.failed, &fmt_duration(st.active_secs)],
        )
        .into(),
    );
    let rows = |rows: &[swiftget_engine::StatsRow]| -> Vec<PairRow> {
        rows.iter()
            .map(|r| PairRow {
                a: r.name.clone().into(),
                b: fmt_size(r.bytes).into(),
                c: format!("{} / {}", r.done, r.failed).into(),
            })
            .collect()
    };
    d.set_host_rows(ModelRc::new(VecModel::from(rows(&st.hosts))));
    d.set_category_rows(ModelRc::new(VecModel::from(rows(&st.categories))));
}

fn cols_to_list(c: &Cols) -> Vec<String> {
    let flags = [c.q, c.size, c.status, c.eta, c.speed, c.last, c.desc, c.added, c.saveto, c.referer, c.parent, c.duration, c.avgspeed];
    ALL_COLUMNS.iter().zip(flags).filter(|(_, on)| *on).map(|(k, _)| k.to_string()).collect()
}

// ---------------------------------------------------------------- categories

pub(crate) fn open_category(ui: &Ui, name: Option<String>) {
    let Some(d) = ui.category.upgrade() else { return };
    let s = ui.ctx.mgr.settings();
    *ui.editing_category.borrow_mut() = name.clone();
    d.set_message(SharedString::new());
    match name.as_deref() {
        None => {
            d.set_is_new(true);
            d.set_builtin(false);
            d.set_name(SharedString::new());
            d.set_exts(SharedString::new());
            d.set_sites(SharedString::new());
            d.set_folder(SharedString::new());
        }
        Some("General") => {
            d.set_is_new(false);
            d.set_builtin(true);
            d.set_name("General".into());
            d.set_exts("(every other file type)".into());
            d.set_sites(SharedString::new());
            d.set_folder(s.category_dirs.get("General").map(|p| p.display().to_string()).unwrap_or_default().into());
        }
        Some(n) => {
            let Some(c) = s.categories.iter().find(|c| c.name == n) else { return };
            d.set_is_new(false);
            d.set_builtin(c.builtin);
            d.set_name(c.name.clone().into());
            d.set_exts(c.exts.join(" ").into());
            d.set_sites(c.sites.join(" ").into());
            d.set_folder(s.category_dirs.get(n).map(|p| p.display().to_string()).unwrap_or_default().into());
        }
    }
    open_window!(d);
}

fn save_category(ui: &Ui) {
    let Some(d) = ui.category.upgrade() else { return };
    let mut s = ui.ctx.mgr.settings();
    let editing = ui.editing_category.borrow().clone();
    let name = d.get_name().trim().to_string();
    if name.is_empty() {
        d.set_message(t("Give the category a name").into());
        return;
    }
    let taken = name.eq_ignore_ascii_case("General")
        || s.categories.iter().any(|c| c.name.eq_ignore_ascii_case(&name) && Some(&c.name) != editing.as_ref());
    if taken && editing.as_deref() != Some("General") {
        d.set_message(t("A category with this name already exists").into());
        return;
    }
    let exts: Vec<String> = d
        .get_exts()
        .split(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .map(|e| e.trim().trim_start_matches("*.").trim_start_matches('.').to_lowercase())
        .filter(|e| !e.is_empty() && !e.starts_with('('))
        .collect();
    let sites: Vec<String> = d.get_sites().split_whitespace().map(|x| x.to_lowercase()).collect();
    let folder = d.get_folder().trim().to_string();
    match editing.as_deref() {
        Some("General") => {}
        Some(old) => {
            if let Some(c) = s.categories.iter_mut().find(|c| c.name == old) {
                c.name = name.clone();
                c.exts = exts.clone();
                c.sites = sites;
            }
            // a type belongs to one category only
            for c in s.categories.iter_mut().filter(|c| c.name != name) {
                c.exts.retain(|e| !exts.contains(e));
            }
            if old != name {
                if let Some(p) = s.category_dirs.remove(old) {
                    s.category_dirs.insert(name.clone(), p);
                }
            }
        }
        None => {
            for c in s.categories.iter_mut() {
                c.exts.retain(|e| !exts.contains(e));
            }
            s.categories.push(CategoryDef { name: name.clone(), exts, sites, builtin: false });
        }
    }
    if folder.is_empty() {
        s.category_dirs.remove(&name);
    } else {
        s.category_dirs.insert(name.clone(), PathBuf::from(folder));
    }
    if let Err(e) = ui.ctx.mgr.set_settings(s) {
        d.set_message(format!("{e:#}").into());
        return;
    }
    ui.ctx.mgr.recategorize();
    let _ = d.hide();
    refresh(ui);
}

pub(crate) fn delete_category(ui: &Ui, name: &str) {
    let mut s = ui.ctx.mgr.settings();
    let Some(c) = s.categories.iter().find(|c| c.name == name) else { return };
    if c.builtin || name == "General" {
        message(&t("This category comes with Ezoo Download and can't be deleted (you can change its file types in Properties)."));
        return;
    }
    if !ask(&tf("Delete the category “{}”?\nIts files stay where they are and move to their file type's category.", &[&name])) {
        return;
    }
    s.categories.retain(|c| c.name != name);
    s.category_dirs.remove(name);
    let _ = ui.ctx.mgr.set_settings(s);
    ui.ctx.mgr.recategorize();
    if let Some(m) = ui.ctx.main.upgrade() {
        m.set_view("all".into());
    }
    refresh(ui);
}

// ---------------------------------------------------------------- find

pub(crate) fn open_find(ui: &Ui) {
    if let Some(d) = ui.find.upgrade() {
        d.set_message(SharedString::new());
        open_window!(d);
    }
}

/// Select the next download (after the selected one) that matches.
pub(crate) fn find_next(ui: &Ui) {
    let (Some(d), Some(m)) = (ui.find.upgrade(), ui.ctx.main.upgrade()) else { return };
    let needle = d.get_text().to_string();
    if needle.trim().is_empty() {
        open_find(ui);
        return;
    }
    let case = d.get_match_case();
    let whole = d.get_whole();
    let norm = |s: &str| if case { s.to_string() } else { s.to_lowercase() };
    let needle = norm(needle.trim());
    let hit = |hay: &str| {
        let hay = norm(hay);
        if whole {
            hay == needle
        } else {
            hay.contains(&needle)
        }
    };
    // search in the whole list, in the order shown
    if m.get_view() != "all" && m.get_search().is_empty() {
        m.set_view("all".into());
        refresh(ui);
    }
    let ids: Vec<u64> = (0..ui.rows.row_count()).filter_map(|i| ui.rows.row_data(i)).map(|r| r.id as u64).collect();
    let start = ids.iter().position(|id| *id as i32 == m.get_selected_id()).map(|p| p + 1).unwrap_or(0);
    for k in 0..ids.len() {
        let id = ids[(start + k) % ids.len()];
        let Some(v) = ui.ctx.mgr.get(id) else { continue };
        let found = (d.get_in_name() && hit(&v.file_name))
            || (d.get_in_desc() && hit(v.description.as_deref().unwrap_or("")))
            || (d.get_in_address()
                && (hit(&v.url) || hit(v.referer()) || hit(v.parent_page.as_deref().unwrap_or(""))));
        if found {
            select_single(ui, id);
            d.set_message(tf("Found: {}", &[&v.file_name]).into());
            refresh(ui);
            return;
        }
    }
    d.set_message(t("Not found").into());
}

// ---------------------------------------------------------------- properties

pub(crate) fn open_properties(ui: &Ui, id: u64) {
    let (Some(d), Some(v)) = (ui.props.upgrade(), ui.ctx.mgr.get(id)) else { return };
    ui.props_id.set(Some(id));
    let done = v.status == Status::Completed;
    d.set_file_name(v.file_name.clone().into());
    d.set_kind(kind_for(&v.file_name).into());
    d.set_ext(filename::extension(&v.file_name).to_uppercase().into());
    let ext = filename::extension(&v.file_name).to_uppercase();
    d.set_type_text(
        if ext.is_empty() { t(&v.category) } else { tf("{} file  ·  {}", &[&ext, &t(&v.category)]) }.into(),
    );
    d.set_status(
        match v.status {
            Status::Downloading | Status::Paused if v.total_size.is_some() => {
                format!("{} ({:.1}%)", t(v.status.label()), v.progress() * 100.0)
            }
            s => t(s.label()),
        }
        .into(),
    );
    d.set_size(
        match v.total_size {
            Some(t) => format!("{} ({} bytes)", fmt_size(t), t),
            None => t("Unknown"),
        }
        .into(),
    );
    d.set_added(fmt_time(v.added_at).into());
    d.set_last_try(v.finished_at.or(v.last_try).map(fmt_time).unwrap_or_default().into());
    d.set_result(
        match (&v.error, v.status) {
            (Some(e), _) => crate::err_text(e),
            (None, Status::Completed) => t("The file was downloaded successfully"),
            _ => String::new(),
        }
        .into(),
    );
    d.set_done(done);
    d.set_save_to(v.save_path.display().to_string().into());
    d.set_url(v.url.clone().into());
    d.set_referer(v.referer().to_string().into());
    d.set_description(v.description.clone().unwrap_or_default().into());
    d.set_checksum(v.checksum.clone().unwrap_or_default().into());
    d.set_mirrors(v.mirrors.join("\n").into());
    d.set_use_login(v.headers.auth.is_some());
    d.set_user(v.headers.auth.as_ref().map(|a| a.0.clone()).unwrap_or_default().into());
    d.set_password(v.headers.auth.as_ref().map(|a| a.1.clone()).unwrap_or_default().into());
    d.set_message(SharedString::new());
    open_window!(d);
}

fn save_properties(ui: &Ui) {
    let (Some(d), Some(id)) = (ui.props.upgrade(), ui.props_id.get()) else { return };
    let Some(v) = ui.ctx.mgr.get(id) else { return };
    let auth = (d.get_use_login() && !d.get_user().trim().is_empty())
        .then(|| (d.get_user().trim().to_string(), d.get_password().to_string()));
    let checksum = d.get_checksum().trim().to_string();
    if !checksum.is_empty() && swiftget_engine::checksum::Expected::parse(&checksum).is_none() {
        d.set_message(t("This is not a checksum: paste its MD5, SHA-1, SHA-256, SHA-384 or SHA-512 value").into());
        return;
    }
    let edit = DetailsEdit {
        url: (v.status != Status::Completed).then(|| d.get_url().trim().to_string()),
        referer: Some(d.get_referer().trim().to_string()),
        description: Some(d.get_description().trim().to_string()),
        auth,
        checksum: Some(checksum),
        mirrors: (v.status != Status::Completed).then(|| {
            d.get_mirrors()
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect()
        }),
    };
    if let Err(e) = ui.ctx.mgr.update_details(id, edit) {
        d.set_message(format!("{e:#}").into());
        return;
    }
    let mut target = PathBuf::from(d.get_save_to().trim());
    // a name typed without its extension keeps the file's own
    if let Some(n) = target.file_name().map(|n| crate::with_extension_of(&n.to_string_lossy(), &v.file_name)) {
        target.set_file_name(n);
    }
    if !target.as_os_str().is_empty() && target != v.save_path {
        let result = if v.status == Status::Completed {
            // on its own thread: a move to another disk is a copy
            let mgr = ui.ctx.mgr.clone();
            std::thread::spawn(move || {
                if let Err(e) = mgr.move_file(id, &target, false) {
                    let text = format!("{e:#}");
                    let text = if text.contains("is already in that folder") {
                        crate::i18n::t("A file with this name is already in that folder, so nothing was moved. Choose another name.")
                    } else {
                        text
                    };
                    let _ = slint::invoke_from_event_loop(move || crate::message(&text));
                }
            });
            Ok(())
        } else {
            let dir = target.parent().map(Path::to_path_buf).unwrap_or_default();
            let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if name.is_empty() {
                Err(anyhow::anyhow!("type a file name"))
            } else {
                ui.ctx.mgr.change_target(id, &dir, &name)
            }
        };
        if let Err(e) = result {
            d.set_message(tf("Could not change where it is saved: {}", &[&format!("{e:#}")]).into());
            return;
        }
    }
    let _ = d.hide();
    refresh(ui);
}

// ---------------------------------------------------------------- duplicate link

pub(crate) fn ask_duplicate(ui: &Ui, p: PendingAdd) {
    let Some(d) = ui.dup.upgrade() else { return };
    let v = ui.ctx.mgr.get(p.existing);
    d.set_file_name(v.as_ref().map(|v| v.file_name.clone()).unwrap_or_default().into());
    d.set_existing_status(v.as_ref().map(|v| v.status.label()).unwrap_or("").into());
    d.set_choice(1);
    d.set_remember(false);
    *ui.pending.borrow_mut() = Some(p);
    open_window!(d);
}

// ---------------------------------------------------------------- shut down countdown

const COUNTDOWN: i32 = 30;

pub(crate) fn start_countdown(ui: &Ui, action: AfterDone) {
    let Some(d) = ui.countdown.upgrade() else { return };
    let text = match action {
        AfterDone::Shutdown => "shut down the computer",
        AfterDone::Hibernate => "hibernate the computer",
        _ => "put the computer to sleep",
    };
    d.set_action_text(t(text).into());
    d.set_seconds_total(COUNTDOWN);
    d.set_seconds_left(COUNTDOWN);
    *ui.power.borrow_mut() = Some((action, COUNTDOWN));
    open_window!(d);
}

pub(crate) fn tick_countdown(ui: &Ui) {
    // a file still being put together (joined, checked, moved): the time
    // waits for it, then starts again from the beginning
    let waiting = if ui.power.borrow().is_some() { ui.ctx.mgr.finishing() } else { None };
    let left = {
        let mut p = ui.power.borrow_mut();
        let Some((_, left)) = p.as_mut() else { return };
        if waiting.is_some() {
            *left = COUNTDOWN;
        } else {
            *left -= 1;
        }
        *left
    };
    if let Some(d) = ui.countdown.upgrade() {
        d.set_seconds_left(left.max(0));
        d.set_waiting_text(match &waiting {
            Some(name) => tf("Waiting for \"{}\" to be finished first (its parts are being put together).", &[name]).into(),
            None => SharedString::new(),
        });
    }
    if left <= 0 {
        power_now(ui);
    }
}

fn power_now(ui: &Ui) {
    // ("Now" while a file is still being put together: it waits for it)
    if ui.ctx.mgr.finishing().is_some() {
        if let Some(p) = ui.power.borrow_mut().as_mut() {
            p.1 = 1;
        }
        return;
    }
    let Some((action, _)) = ui.power.borrow_mut().take() else { return };
    if let Some(d) = ui.countdown.upgrade() {
        let _ = d.hide();
    }
    // save the list first: the downloads resume after the restart
    ui.ctx.mgr.shutdown();
    let force = ui.ctx.mgr.settings().force_shutdown;
    swiftget_engine::system::power(action, force);
}

// ---------------------------------------------------------------- tips

/// http:// or https:// with a host: safe to hand to the browser.
pub(crate) fn is_web_address(s: &str) -> bool {
    url::Url::parse(s.trim())
        .map(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty()))
        .unwrap_or(false)
}

/// What the newest version brings (shown once after an automatic update).
pub(crate) const WHATS_NEW: [&str; 4] = [
    "Ezoo Download now has a version for Windows 7, 8 and 8.1 (32-bit and 64-bit) with everything the program does: its own setup, EzooDownload-Setup-Windows-7-8-8.1.exe.",
    "Fewer antivirus warnings: the program no longer looks at the clipboard every second. Windows tells it when something was copied, and it reads the clipboard only when watching it is turned on.",
    "The add-in works in Firefox 115 too (the last Firefox for Windows 7, 8 and 8.1), and asks once for the sites it needs when Firefox does not give them by itself.",
    "The setup no longer shows an error on its last page on Windows 7, and the setup for Windows 10 and 11 says so when it is opened on an older Windows.",
];

thread_local! {
    static WHATS_NEW_WIN: std::cell::RefCell<Option<WhatsNewDialog>> = const { std::cell::RefCell::new(None) };
}

/// After an update: what is new, in its own window (right to left in
/// Arabic), with a word about supporting the free program.
pub(crate) fn whats_new(ui: &Ui) {
    let Ok(d) = WhatsNewDialog::new() else { return };
    crate::set_theme_of(d.global::<Theme>(), &crate::Look::of(&ui.ctx.mgr.settings()));
    d.set_rtl(crate::i18n::is_arabic());
    d.set_heading(tf("Ezoo Download was updated to version {} by itself.", &[&env!("CARGO_PKG_VERSION")]).into());
    let items: Vec<SharedString> = WHATS_NEW.iter().map(|l| t(l).into()).collect();
    d.set_items(ModelRc::new(VecModel::from(items)));
    d.on_open_link(|u| {
        if u.starts_with("https://") {
            let _ = open::that_detached(u.as_str());
        }
    });
    let w = d.as_weak();
    d.on_close_window(move || {
        if let Some(d) = w.upgrade() {
            let _ = d.hide();
        }
        // let the window go after this click
        slint::Timer::single_shot(std::time::Duration::from_millis(1), || WHATS_NEW_WIN.with(|x| *x.borrow_mut() = None));
    });
    open_window!(d);
    WHATS_NEW_WIN.with(|x| *x.borrow_mut() = Some(d));
}

// ---------------------------------------------------------------- AV1 videos

/// The first video in AV1 (a much smaller file of the same picture, what
/// Facebook and YouTube give in their best qualities): Windows plays its
/// sound but shows no picture without Microsoft's free AV1 extension. Said
/// once, a moment after it finished.
pub(crate) fn av1_tip(ui: &Ui, done: &[u64]) {
    let s = ui.ctx.mgr.settings();
    if s.av1_tip_shown {
        return;
    }
    let av1 = done
        .iter()
        .filter_map(|id| ui.ctx.mgr.get(*id))
        .any(|v| v.source_key.as_deref().is_some_and(|k| k.contains("AV1")) && v.status == Status::Completed);
    if !av1 {
        return;
    }
    let mut s = s;
    s.av1_tip_shown = true;
    let _ = ui.ctx.mgr.set_settings(s);
    slint::Timer::single_shot(std::time::Duration::from_secs(2), move || {
        let text = t("This video is in AV1 (the same picture in a much smaller file). If your player plays only its sound, without the picture, get Microsoft's free \"AV1 Video Extension\" (or play it with VLC).\n\nOpen it in the Microsoft Store now?");
        if crate::ask(&text) {
            let _ = open::that_detached("ms-windows-store://search/?query=AV1%20Video%20Extension");
        }
    });
}

// ---------------------------------------------------------------- support

/// Finished downloads before the word about supporting the program shows.
const SUPPORT_AFTER: u64 = 50;
/// And then not again for a month.
const SUPPORT_EVERY: u64 = 30 * 24 * 3600;

/// Shown now? (`count` downloads finished, last shown at `asked`, 0 = never)
fn support_due(count: u64, asked: u64, now: u64) -> bool {
    count >= SUPPORT_AFTER && (asked == 0 || now.saturating_sub(asked) >= SUPPORT_EVERY)
}

thread_local! {
    static SUPPORT_WIN: std::cell::RefCell<Option<SupportDialog>> = const { std::cell::RefCell::new(None) };
}

/// `n` downloads just finished well: counted, and once it is time the small
/// word about supporting the program shows (a few seconds later, when no
/// other message is open and the main window is on the screen).
pub(crate) fn finished_well(ui: &Ui, n: usize) {
    if n == 0 {
        return;
    }
    let mut s = ui.ctx.mgr.settings();
    s.finished_count = s.finished_count.saturating_add(n as u64);
    let due = support_due(s.finished_count, s.support_asked_at, crate::api::now_secs());
    let _ = ui.ctx.mgr.set_settings(s);
    if due {
        let ui = ui.clone();
        slint::Timer::single_shot(std::time::Duration::from_secs(3), move || ask_support_when_free(ui, 0));
    }
}

fn ask_support_when_free(ui: Ui, tries: u32) {
    let s = ui.ctx.mgr.settings();
    if !support_due(s.finished_count, s.support_asked_at, crate::api::now_secs()) || SUPPORT_WIN.with(|x| x.borrow().is_some()) {
        return;
    }
    let main_shown = ui.ctx.main.upgrade().map(|m| m.window().is_visible() && !m.window().is_minimized()).unwrap_or(false);
    if modal_open() || !main_shown {
        // not over another message, not while the program is next to the
        // clock: the next finished download tries again
        if tries < 40 && main_shown {
            slint::Timer::single_shot(std::time::Duration::from_secs(3), move || ask_support_when_free(ui, tries + 1));
        }
        return;
    }
    let Ok(d) = SupportDialog::new() else { return };
    crate::set_theme_of(d.global::<Theme>(), &crate::Look::of(&s));
    let mut s = s;
    s.support_asked_at = crate::api::now_secs();
    let _ = ui.ctx.mgr.set_settings(s);
    d.on_open_link(|u| {
        if u.starts_with("https://") {
            let _ = open::that_detached(u.as_str());
        }
    });
    let w = d.as_weak();
    d.on_close_window(move || {
        if let Some(d) = w.upgrade() {
            let _ = d.hide();
        }
        slint::Timer::single_shot(std::time::Duration::from_millis(1), || SUPPORT_WIN.with(|x| *x.borrow_mut() = None));
    });
    open_window!(d);
    SUPPORT_WIN.with(|x| *x.borrow_mut() = Some(d));
}

const TIPS: [&str; 14] = [
    "Copy a download link anywhere (Ctrl+C) and Ezoo Download offers to download it.",
    "Play a video on a web page and click \"Download this video\" above it to choose the quality.",
    "Right click a web page in Chrome or Edge and choose \"Download all links with Ezoo Download\" to pick files from the page.",
    "Every download uses up to 32 connections. If a server is slow with many, add it to Options > Connection > Exceptions.",
    "Make a queue (Queues > New queue) and set \"1 file at the same time\" to download files one after another.",
    "The Scheduler can start a queue at night and shut down the computer when everything is finished.",
    "Downloads > When all downloads finish lets you shut down, sleep or hibernate the computer after the last file.",
    "The speed limiter on the toolbar keeps your internet usable for other things while downloading.",
    "Add Batch > \"Address with a pattern\" downloads img001.jpg … img100.jpg from one address with a *.",
    "An old link expired? Right click the download > \"Refresh download address\" and continue from where it stopped.",
    "Right click a category in the sidebar > Properties to change its file types and its own folder.",
    "View > Columns shows more columns, like Date Added, Save To and Referer.",
    "Tasks > Run site grabber collects every image, video or archive of a web site.",
    "Hold Alt while clicking a link in the browser to let the browser download it by itself.",
];

/// The tip at start, once no message box is open (they must not mix).
pub(crate) fn show_tip_when_free(ui: Ui) {
    if modal_open() {
        slint::Timer::single_shot(std::time::Duration::from_millis(700), move || show_tip_when_free(ui));
        return;
    }
    show_tip(&ui, false);
}

pub(crate) fn show_tip(ui: &Ui, from_menu: bool) {
    let Some(d) = ui.tips.upgrade() else { return };
    let mut s = ui.ctx.mgr.settings();
    let i = s.tip_index as usize % TIPS.len();
    d.set_tip(t(TIPS[i]).into());
    d.set_counter(tf("Tip {} of {}", &[&(i + 1), &TIPS.len()]).into());
    d.set_show_on_start(s.show_tips);
    if !from_menu {
        // the next start shows the next tip
        s.tip_index = ((i + 1) % TIPS.len()) as u32;
        let _ = ui.ctx.mgr.set_settings(s);
    }
    open_window!(d);
}

// ---------------------------------------------------------------- refresh download address

pub(crate) fn open_refresh(ui: &Ui, id: u64) {
    let (Some(d), Some(v)) = (ui.refresh_dlg.upgrade(), ui.ctx.mgr.get(id)) else { return };
    if v.status == Status::Completed {
        return;
    }
    ui.ctx.mgr.pause(id);
    ui.refresh_id.set(Some(id));
    d.set_file_name(v.file_name.clone().into());
    d.set_page(v.parent_page.clone().unwrap_or_default().into());
    d.set_waiting(true);
    d.set_new_url(SharedString::new());
    open_window!(d);
}

/// The browser sent a download while we were waiting for a new address.
pub(crate) fn refresh_received(ui: &Ui, id: u64, url: &str, headers: RequestHeaders) {
    ui.refresh_id.set(None);
    if let Some(d) = ui.refresh_dlg.upgrade() {
        let _ = d.hide();
    }
    ui.ctx.mgr.set_url(id, url, Some(headers));
    ui.ctx.mgr.start(id);
    open_progress(ui, id);
    refresh(ui);
}

// ---------------------------------------------------------------- export / import

pub(crate) fn export_list(mgr: &Arc<Manager>, kind: &str) {
    let ef2 = kind == "ef2";
    let Some(path) = crate::winfx::file_box()
        .set_file_name(if ef2 { "ezoo-download-list.ef2" } else { "ezoo-download-links.txt" })
        .add_filter(if ef2 { "Download list" } else { "Text file" }, &[if ef2 { "ef2" } else { "txt" }])
        .save_file()
    else {
        return;
    };
    let text = if ef2 {
        let items: Vec<Ef2Item> = mgr
            .snapshot()
            .into_iter()
            .map(|v| Ef2Item {
                url: v.parent_page.clone().filter(|_| v.kind == DownloadKind::Dash).unwrap_or(v.url.clone()),
                referer: v.headers.referer.clone(),
                cookies: v.headers.cookies.clone(),
                user_agent: v.headers.user_agent.clone(),
                file_name: Some(v.file_name.clone()),
                description: v.description.clone(),
            })
            .collect();
        ef2::write(&items)
    } else {
        mgr.all_urls().join("\r\n")
    };
    if let Err(e) = std::fs::write(&path, text) {
        message(&tf("Could not save the list: {}", &[&e]));
    }
}

pub(crate) fn import_list(ui: &Ui, kind: &str) {
    let ef2 = kind == "ef2";
    let Some(path) = crate::winfx::file_box()
        .add_filter(if ef2 { "Download list" } else { "Text file" }, &[if ef2 { "ef2" } else { "txt" }])
        .pick_file()
    else {
        return;
    };
    let text = match std::fs::read(&path) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) => return message(&tf("Could not read the file: {}", &[&e])),
    };
    let items = ef2::parse(&text);
    if items.is_empty() {
        return message(&t("No download addresses were found in this file."));
    }
    let mut added = 0;
    let group = Some(ui.ctx.mgr.new_group());
    for it in items {
        if ui.ctx.mgr.find_url(&it.url).is_some() {
            continue;
        }
        ui.ctx.mgr.add(NewDownload {
            group,
            url: it.url,
            file_name: it.file_name,
            headers: RequestHeaders {
                referer: it.referer,
                cookies: it.cookies,
                user_agent: it.user_agent,
                ..Default::default()
            },
            description: it.description,
            queue: Some(MAIN_QUEUE),
            start: false,
            ..Default::default()
        });
        added += 1;
    }
    refresh(ui);
    message(&tf(
        "{} download(s) were added to the main download queue.\nStart them with Start Queue, or one by one with Resume.",
        &[&added],
    ));
}

// ---------------------------------------------------------------- wiring

pub(crate) fn wire(ui: &Ui) {
    if let Some(d) = ui.columns.upgrade() {
        {
            let ui = ui.clone();
            d.on_save(move || {
                let Some(d) = ui.columns.upgrade() else { return };
                let mut s = ui.ctx.mgr.settings();
                s.columns = cols_to_list(&d.get_cols());
                let _ = ui.ctx.mgr.set_settings(s.clone());
                apply_view_settings(&ui, &s);
                let _ = d.hide();
            });
        }
        {
            let w = d.as_weak();
            d.on_reset(move || {
                if let Some(d) = w.upgrade() {
                    let s = Settings { columns: DEFAULT_COLUMNS.iter().map(|c| c.to_string()).collect(), ..Default::default() };
                    d.set_cols(cols_from(&s));
                }
            });
        }
        {
            let w = d.as_weak();
            d.on_cancel(move || {
                if let Some(d) = w.upgrade() {
                    let _ = d.hide();
                }
            });
        }
    }
    if let Some(d) = ui.zip_dlg.upgrade() {
        {
            let w = d.as_weak();
            d.on_toggle(move |i, checked| {
                if let Some(d) = w.upgrade() {
                    if let Some(m) = d.get_rows().as_any().downcast_ref::<VecModel<ZipRow>>() {
                        if let Some(mut r) = m.row_data(i.max(0) as usize) {
                            r.checked = checked;
                            m.set_row_data(i.max(0) as usize, r);
                        }
                    }
                }
            });
        }
        {
            let ui = ui.clone();
            let w = d.as_weak();
            d.on_extract(move || {
                let Some(d) = w.upgrade() else { return };
                let Some(id) = ui.zip_id.get() else { return };
                let names: Vec<String> = match d.get_rows().as_any().downcast_ref::<VecModel<ZipRow>>() {
                    Some(m) => m.iter().filter(|r| r.checked).map(|r| r.name.to_string()).collect(),
                    None => Vec::new(),
                };
                if names.is_empty() {
                    d.set_message(t("Tick at least one file").into());
                    return;
                }
                let dest = PathBuf::from(d.get_dest().to_string());
                d.set_message(t("Extracting…").into());
                let mgr = ui.ctx.mgr.clone();
                let rt = mgr.runtime().clone();
                let w2 = d.as_weak();
                rt.spawn(async move {
                    let result = mgr.extract_zip_entries(id, &names, &dest).await;
                    let _ = slint::invoke_from_event_loop(move || {
                        let Some(d) = w2.upgrade() else { return };
                        match result {
                            Ok(n) => {
                                let _ = d.hide();
                                message(&tf("Extracted {} files", &[&n]));
                            }
                            Err(e) => d.set_message(crate::err_text(&format!("{e:#}")).into()),
                        }
                    });
                });
            });
        }
        {
            let w = d.as_weak();
            d.on_cancel(move || {
                if let Some(d) = w.upgrade() {
                    let _ = d.hide();
                }
            });
        }
    }
    if let Some(d) = ui.stats.upgrade() {
        {
            let ui = ui.clone();
            let w = d.as_weak();
            d.on_reset(move || {
                let Some(d) = w.upgrade() else { return };
                ui.ctx.mgr.reset_statistics();
                fill_statistics(&ui, &d);
            });
        }
        {
            let w = d.as_weak();
            d.on_cancel(move || {
                if let Some(d) = w.upgrade() {
                    let _ = d.hide();
                }
            });
        }
    }
    if let Some(d) = ui.category.upgrade() {
        {
            let w = d.as_weak();
            d.on_browse(move || {
                let Some(d) = w.upgrade() else { return };
                if let Some(dir) = crate::winfx::file_box().pick_folder() {
                    d.set_folder(dir.display().to_string().into());
                }
            });
        }
        {
            let ui = ui.clone();
            d.on_save(move || save_category(&ui));
        }
        {
            let w = d.as_weak();
            d.on_cancel(move || {
                if let Some(d) = w.upgrade() {
                    let _ = d.hide();
                }
            });
        }
    }
    if let Some(d) = ui.find.upgrade() {
        {
            let ui = ui.clone();
            d.on_find_next(move || find_next(&ui));
        }
        {
            let w = d.as_weak();
            d.on_close_window(move || {
                if let Some(d) = w.upgrade() {
                    let _ = d.hide();
                }
            });
        }
    }
    if let Some(d) = ui.props.upgrade() {
        {
            let w = d.as_weak();
            d.on_browse(move || {
                let Some(d) = w.upgrade() else { return };
                let current = PathBuf::from(d.get_save_to().as_str());
                let mut dlg = crate::winfx::file_box();
                if let Some(dir) = current.parent().filter(|p| p.exists()) {
                    dlg = dlg.set_directory(dir);
                }
                if let Some(name) = current.file_name() {
                    dlg = dlg.set_file_name(name.to_string_lossy());
                }
                if let Some(p) = dlg.save_file() {
                    d.set_save_to(p.display().to_string().into());
                }
            });
        }
        {
            let ui = ui.clone();
            d.on_open_file(move || {
                if let Some(v) = ui.props_id.get().and_then(|id| ui.ctx.mgr.get(id)) {
                    crate::open_download(&v.save_path);
                }
            });
        }
        {
            let ui = ui.clone();
            d.on_save(move || save_properties(&ui));
        }
        {
            let w = d.as_weak();
            d.on_cancel(move || {
                if let Some(d) = w.upgrade() {
                    let _ = d.hide();
                }
            });
        }
    }
    if let Some(d) = ui.dup.upgrade() {
        {
            let ui = ui.clone();
            d.on_ok(move || {
                let Some(d) = ui.dup.upgrade() else { return };
                let choice = d.get_choice().clamp(1, 3) as u32;
                if d.get_remember() {
                    let mut s = ui.ctx.mgr.settings();
                    s.duplicate_action = choice;
                    let _ = ui.ctx.mgr.set_settings(s);
                }
                let _ = d.hide();
                if let Some(p) = ui.pending.borrow_mut().take() {
                    apply_duplicate(&ui, p, choice);
                }
            });
        }
        {
            let ui = ui.clone();
            d.on_cancel(move || {
                ui.pending.borrow_mut().take();
                if let Some(d) = ui.dup.upgrade() {
                    let _ = d.hide();
                }
            });
        }
    }
    if let Some(d) = ui.countdown.upgrade() {
        {
            let ui = ui.clone();
            d.on_now(move || power_now(&ui));
        }
        {
            let ui = ui.clone();
            d.on_stop(move || {
                ui.power.borrow_mut().take();
                if let Some(d) = ui.countdown.upgrade() {
                    let _ = d.hide();
                }
            });
        }
        {
            let ui = ui.clone();
            d.window().on_close_requested(move || {
                ui.power.borrow_mut().take();
                slint::CloseRequestResponse::HideWindow
            });
        }
    }
    if let Some(d) = ui.tips.upgrade() {
        {
            let ui = ui.clone();
            d.on_next(move || {
                let mut s = ui.ctx.mgr.settings();
                s.tip_index = (s.tip_index + 1) % TIPS.len() as u32;
                let _ = ui.ctx.mgr.set_settings(s);
                show_tip(&ui, true);
            });
        }
        {
            let ui = ui.clone();
            d.on_close_window(move || {
                let Some(d) = ui.tips.upgrade() else { return };
                let mut s = ui.ctx.mgr.settings();
                if s.show_tips != d.get_show_on_start() {
                    s.show_tips = d.get_show_on_start();
                    let _ = ui.ctx.mgr.set_settings(s);
                }
                let _ = d.hide();
            });
        }
    }
    if let Some(d) = ui.refresh_dlg.upgrade() {
        {
            let w = d.as_weak();
            d.on_open_page(move || {
                if let Some(d) = w.upgrade() {
                    let page = d.get_page().to_string();
                    // only a web page: the address came from the browser or
                    // a list file and must never start a program
                    if is_web_address(&page) {
                        let _ = open::that_detached(page.trim());
                    }
                }
            });
        }
        {
            let ui = ui.clone();
            d.on_use_url(move || {
                let Some(d) = ui.refresh_dlg.upgrade() else { return };
                let url = d.get_new_url().trim().to_string();
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    return;
                }
                if let Some(id) = ui.refresh_id.get() {
                    refresh_received(&ui, id, &url, ui.ctx.mgr.get(id).map(|v| v.headers).unwrap_or_default());
                }
            });
        }
        {
            let ui = ui.clone();
            d.on_stop_waiting(move || {
                ui.refresh_id.set(None);
                if let Some(d) = ui.refresh_dlg.upgrade() {
                    let _ = d.hide();
                }
            });
        }
        {
            let ui = ui.clone();
            d.window().on_close_requested(move || {
                ui.refresh_id.set(None);
                slint::CloseRequestResponse::HideWindow
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{is_web_address, support_due};

    #[test]
    fn support_word_after_50_then_once_a_month() {
        let day = 24 * 3600;
        let now = 1_800_000_000;
        assert!(!support_due(49, 0, now));
        assert!(support_due(50, 0, now));
        assert!(!support_due(500, now - 29 * day, now), "not again before a month");
        assert!(support_due(500, now - 30 * day, now));
    }

    #[test]
    fn only_web_pages_are_opened() {
        assert!(is_web_address("https://example.com/page"));
        assert!(is_web_address(" http://example.com "));
        for bad in [
            "C:\\Windows\\System32\\calc.exe",
            "\\\\server\\share\\x.exe",
            "file:///C:/x.exe",
            "javascript:alert(1)",
            "ms-settings:",
            "https://",
            "",
        ] {
            assert!(!is_web_address(bad), "{bad}");
        }
    }
}
