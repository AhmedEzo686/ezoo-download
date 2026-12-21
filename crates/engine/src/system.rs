//! Windows bits: free disk space, file system type, shut down / sleep /
//! hibernate, file dates and the virus checker.

use crate::config::AfterDone;
use std::path::Path;

/// Free bytes on the disk that holds `dir` (None when unknown).
pub fn free_space(dir: &Path) -> Option<u64> {
    imp::free_space(dir)
}

/// "NTFS", "FAT32", "exFAT"... of the disk that holds `dir`.
pub fn file_system(dir: &Path) -> Option<String> {
    imp::file_system(dir)
}

/// Is there room for `needed` more bytes in `dir`? Returns a message if not.
pub fn check_room(dir: &Path, needed: u64, total: Option<u64>) -> Result<(), String> {
    let dir = existing_parent(dir);
    if let Some(free) = free_space(&dir) {
        // keep a little air for the file system
        if needed > 0 && free < needed.saturating_add(16 * 1024 * 1024) {
            return Err(format!(
                "Not enough free space on the disk {}: the file needs {} more, only {} free.",
                disk_name(&dir),
                crate::fmt_size(needed),
                crate::fmt_size(free)
            ));
        }
    }
    if let Some(total) = total {
        if total >= 4 * 1024 * 1024 * 1024 {
            if let Some(fs) = file_system(&dir) {
                if fs.eq_ignore_ascii_case("FAT32") || fs.eq_ignore_ascii_case("FAT") {
                    return Err(format!(
                        "This disk uses {fs}, which can't hold files bigger than 4 GB. Save the file to an NTFS or exFAT disk."
                    ));
                }
            }
        }
    }
    Ok(())
}

/// "C:" for C:\\Users\\x\\Downloads, else the folder itself.
pub fn disk_name(dir: &Path) -> String {
    match dir.components().next() {
        Some(std::path::Component::Prefix(p)) => p.as_os_str().to_string_lossy().into_owned(),
        _ => dir.display().to_string(),
    }
}

fn existing_parent(dir: &Path) -> std::path::PathBuf {
    let mut d = dir.to_path_buf();
    while !d.exists() {
        match d.parent() {
            Some(p) if p != d => d = p.to_path_buf(),
            _ => break,
        }
    }
    d
}

/// Give a finished file the server's date.
pub fn set_file_time(path: &Path, t: chrono::DateTime<chrono::Utc>) {
    let ft = filetime::FileTime::from_unix_time(t.timestamp(), 0);
    let _ = filetime::set_file_mtime(path, ft);
}

/// Run the virus checker on a finished file: `args` with "[File]" replaced.
/// A program that comes with Windows, by its full path (System32), so a file
/// with the same name somewhere else is never started instead.
pub fn windows_tool(name: &str) -> std::path::PathBuf {
    #[cfg(windows)]
    {
        let root = std::env::var_os("SystemRoot")
            .or_else(|| std::env::var_os("windir"))
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
        if name.eq_ignore_ascii_case("explorer.exe") {
            return root.join(name);
        }
        root.join("System32").join(name)
    }
    #[cfg(not(windows))]
    {
        std::path::PathBuf::from(name)
    }
}

/// The address without a user name / password and without the "#..." part,
/// for the "downloaded from" note of a file. None when it is not a web address.
fn plain_web_url(u: &str) -> Option<String> {
    let mut url = url::Url::parse(u.trim()).ok()?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return None;
    }
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.set_fragment(None);
    Some(url.to_string())
}

/// What Windows keeps in `<file>:Zone.Identifier` for a file from the
/// internet (the "Mark of the Web", as browsers write it).
pub fn zone_identifier(host_url: &str, referrer: Option<&str>) -> String {
    let mut out = String::from("[ZoneTransfer]\r\nZoneId=3\r\n");
    if let Some(r) = referrer.and_then(plain_web_url) {
        out.push_str(&format!("ReferrerUrl={r}\r\n"));
    }
    if let Some(h) = plain_web_url(host_url) {
        out.push_str(&format!("HostUrl={h}\r\n"));
    }
    out
}

/// Mark a downloaded file as coming from the internet, like browsers do:
/// Windows SmartScreen and Office then warn before it is opened or run; on
/// macOS Gatekeeper checks it (the "com.apple.quarantine" tag Safari and
/// Chrome write). Best effort (a disk without NTFS streams / extended
/// attributes, e.g. FAT32, has no place for it).
pub fn mark_from_internet(file: &Path, host_url: &str, referrer: Option<&str>) {
    #[cfg(windows)]
    {
        let mut stream = file.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        let _ = std::fs::write(std::path::PathBuf::from(stream), zone_identifier(host_url, referrer));
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let _ = (host_url, referrer);
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        // flags 0081: downloaded, not yet opened (what browsers write)
        let value = format!("0081;{secs:08x};Ezoo Download;");
        if let Ok(path) = std::ffi::CString::new(file.as_os_str().as_bytes()) {
            // SAFETY: NUL-terminated path and name, `value` outlives the call
            unsafe {
                libc::setxattr(path.as_ptr(), c"com.apple.quarantine".as_ptr(), value.as_ptr().cast(), value.len(), 0, 0);
            }
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (file, host_url, referrer);
    }
}

pub fn virus_scan(program: &str, args: &str, file: &Path) {
    let program = program.trim().trim_matches('"');
    if program.is_empty() {
        return;
    }
    let file = file.display().to_string();
    let args = if args.contains("[File]") {
        args.replace("[File]", &format!("\"{file}\""))
    } else {
        format!("{args} \"{file}\"")
    };
    let mut cmd = std::process::Command::new(program);
    cmd.args(split_args(&args));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let _ = cmd.spawn();
}

/// Split a command line into arguments ("quoted parts" stay together).
pub fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Shut down, sleep or hibernate now (after the countdown).
pub fn power(action: AfterDone, force: bool) {
    imp::power(action, force)
}

/// Seconds since the mouse or the keyboard was last used (None: unknown).
pub fn idle_secs() -> Option<u64> {
    imp::idle_secs()
}

/// A wake-up of the computer from sleep at a set time, while it is kept.
pub struct Waker(#[allow(dead_code)] imp::WakeHandle);

impl Waker {
    /// Wake the computer at `at` (Windows' "Allow wake timers" must be on).
    pub fn at(at: chrono::DateTime<chrono::Utc>) -> Option<Waker> {
        imp::wake_at(at).map(Waker)
    }
}

#[cfg(windows)]
mod imp {
    use super::AfterDone;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetVolumeInformationW, GetVolumePathNameW};

    fn wide(p: &Path) -> Vec<u16> {
        p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
    }

    pub fn free_space(dir: &Path) -> Option<u64> {
        let w = wide(dir);
        let mut free: u64 = 0;
        let ok = unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
        (ok != 0).then_some(free)
    }

    pub fn file_system(dir: &Path) -> Option<String> {
        let w = wide(dir);
        let mut root = [0u16; 300];
        if unsafe { GetVolumePathNameW(w.as_ptr(), root.as_mut_ptr(), root.len() as u32) } == 0 {
            return None;
        }
        let mut name = [0u16; 64];
        let ok = unsafe {
            GetVolumeInformationW(
                root.as_ptr(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                name.as_mut_ptr(),
                name.len() as u32,
            )
        };
        if ok == 0 {
            return None;
        }
        let len = name.iter().position(|c| *c == 0).unwrap_or(name.len());
        Some(String::from_utf16_lossy(&name[..len]))
    }

    pub fn power(action: AfterDone, force: bool) {
        use std::os::windows::process::CommandExt;
        let run = |args: &[&str]| {
            let _ = std::process::Command::new(super::windows_tool("shutdown.exe"))
                .args(args)
                .creation_flags(0x0800_0000)
                .spawn();
        };
        match action {
            AfterDone::Shutdown => {
                if force {
                    run(&["/s", "/f", "/t", "0"]);
                } else {
                    run(&["/s", "/t", "0"]);
                }
            }
            AfterDone::Hibernate => run(&["/h"]),
            AfterDone::Sleep => unsafe {
                windows_sys::Win32::System::Power::SetSuspendState(0, u8::from(force), 0);
            },
            _ => {}
        }
    }

    pub fn idle_secs() -> Option<u64> {
        use windows_sys::Win32::System::SystemInformation::GetTickCount;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
        let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        // SAFETY: a plain structure of the right size
        if unsafe { GetLastInputInfo(&mut info) } == 0 {
            return None;
        }
        let now = unsafe { GetTickCount() };
        Some(u64::from(now.wrapping_sub(info.dwTime)) / 1000)
    }

    /// A waitable timer that wakes the computer; closed when dropped.
    pub struct WakeHandle(windows_sys::Win32::Foundation::HANDLE);
    // SAFETY: a kernel handle, only closed once (Drop)
    unsafe impl Send for WakeHandle {}
    unsafe impl Sync for WakeHandle {}
    impl Drop for WakeHandle {
        fn drop(&mut self) {
            unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
        }
    }

    pub fn wake_at(at: chrono::DateTime<chrono::Utc>) -> Option<WakeHandle> {
        use windows_sys::Win32::System::Threading::{CreateWaitableTimerW, SetWaitableTimer};
        // 100 ns steps since 1601 (positive: a time of the clock, not a wait)
        let due: i64 = (at.timestamp() + 11_644_473_600) * 10_000_000;
        // SAFETY: no name, no security attributes; the handle is closed by WakeHandle
        let h = unsafe { CreateWaitableTimerW(std::ptr::null(), 1, std::ptr::null()) };
        if h.is_null() {
            return None;
        }
        let handle = WakeHandle(h);
        // the last 1: wake the computer when it comes
        let ok = unsafe { SetWaitableTimer(h, &due, 0, None, std::ptr::null(), 1) };
        (ok != 0).then_some(handle)
    }
}

#[cfg(not(windows))]
mod imp {
    use super::AfterDone;
    use std::path::Path;
    pub fn free_space(_dir: &Path) -> Option<u64> {
        None
    }
    pub fn file_system(_dir: &Path) -> Option<String> {
        None
    }
    pub fn power(action: AfterDone, _force: bool) {
        // macOS: shut down through System Events (open apps may still ask
        // to save); it has no hibernate of the user's choosing, so sleep
        #[cfg(target_os = "macos")]
        {
            let _ = match action {
                AfterDone::Shutdown => std::process::Command::new("/usr/bin/osascript")
                    .args(["-e", "tell application \"System Events\" to shut down"])
                    .spawn(),
                AfterDone::Sleep | AfterDone::Hibernate => std::process::Command::new("/usr/bin/pmset").arg("sleepnow").spawn(),
                _ => return,
            };
        }
        #[cfg(not(target_os = "macos"))]
        let _ = action;
    }
    pub fn idle_secs() -> Option<u64> {
        None
    }
    pub struct WakeHandle;
    pub fn wake_at(_at: chrono::DateTime<chrono::Utc>) -> Option<WakeHandle> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn args() {
        assert_eq!(split_args(r#"/scan "C:\a b\x.zip" -q"#), vec!["/scan", r"C:\a b\x.zip", "-q"]);
        assert_eq!(split_args(""), Vec::<String>::new());
    }

    /// macOS: Gatekeeper's tag is on a downloaded file
    #[cfg(target_os = "macos")]
    #[test]
    fn mac_quarantine_tag() {
        let dir = std::env::temp_dir().join(format!("ezoo-q-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("x.dmg");
        std::fs::write(&f, b"x").unwrap();
        mark_from_internet(&f, "https://example.com/x.dmg", None);
        let out = std::process::Command::new("/usr/bin/xattr").args(["-p", "com.apple.quarantine"]).arg(&f).output().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let v = String::from_utf8_lossy(&out.stdout);
        assert!(v.starts_with("0081;") && v.contains(";Ezoo Download;"), "tag: {v:?}");
    }

    #[test]
    fn mark_of_the_web() {
        let z = zone_identifier("https://user:pw@cdn.example.com/a.exe?x=1#frag", Some("https://example.com/page"));
        assert!(z.starts_with("[ZoneTransfer]\r\nZoneId=3\r\n"));
        assert!(z.contains("HostUrl=https://cdn.example.com/a.exe?x=1\r\n"));
        assert!(z.contains("ReferrerUrl=https://example.com/page\r\n"));
        assert!(!z.contains("pw") && !z.contains("frag"));
        // only web addresses are written down
        let z = zone_identifier("file:///C:/x.exe", Some("javascript:alert(1)"));
        assert_eq!(z, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
}
