//! A file must come whole and from one version: a file changed on the server
//! during a pause, servers that name each copy their own way, links that
//! work for one request only, pages that lead on to the file, and a site's
//! "not a robot" check.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use swiftget_engine::http::{self, build_client_with, probe, ProxyConfig, Progress, Shared};
use swiftget_engine::http_download::{self, FileCheck, HttpJob};
use swiftget_engine::limiter::SpeedLimiter;
use swiftget_engine::RequestHeaders;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

/// What the test server was asked.
#[derive(Debug, Clone, Default)]
struct Asked {
    method: String,
    body: String,
    path: String,
    range: Option<(usize, Option<usize>)>,
    if_range: Option<String>,
    cookie: String,
    user_agent: String,
    x_rule: String,
}

/// What it answers: status line and headers (without length), body.
type Answer = (String, Vec<String>, Vec<u8>);

/// A server whose answers `handler` makes, sent slowly enough to pause in.
async fn serve(handler: Arc<dyn Fn(&Asked) -> Answer + Send + Sync>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            let handler = handler.clone();
            tokio::spawn(async move {
                let (r, mut w) = sock.into_split();
                let mut r = BufReader::new(r);
                let mut asked = Asked::default();
                let mut first = true;
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).await.unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    if first {
                        asked.method = line.split_whitespace().next().unwrap_or("").to_string();
                        asked.path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
                        first = false;
                        continue;
                    }
                    let l = line.trim_end().to_string();
                    let lower = l.to_ascii_lowercase();
                    if let Some(v) = lower.strip_prefix("range: bytes=") {
                        let (a, b) = v.split_once('-').unwrap();
                        asked.range = Some((a.parse().unwrap(), b.parse().ok()));
                    } else if lower.starts_with("if-range:") {
                        asked.if_range = Some(l[9..].trim().to_string());
                    } else if lower.starts_with("cookie:") {
                        asked.cookie = l[7..].trim().to_string();
                    } else if lower.starts_with("user-agent:") {
                        asked.user_agent = l[11..].trim().to_string();
                    } else if lower.starts_with("x-rule:") {
                        asked.x_rule = l[7..].trim().to_string();
                    } else if let Some(n) = lower.strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap_or(0);
                    }
                }
                if length > 0 {
                    let mut body = vec![0u8; length];
                    let _ = tokio::io::AsyncReadExt::read_exact(&mut r, &mut body).await;
                    asked.body = String::from_utf8_lossy(&body).into_owned();
                }
                let (status, headers, body) = handler(&asked);
                let mut head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
                for h in headers {
                    head.push_str(&h);
                    head.push_str("\r\n");
                }
                head.push_str("\r\n");
                if w.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                for chunk in body.chunks(16 * 1024) {
                    if w.write_all(chunk).await.is_err() {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
            });
        }
    });
    port
}

/// `data` the way a server with ranges sends it (`etag`: its version name).
fn ranged(data: &[u8], asked: &Asked, etag: Option<&str>) -> Answer {
    let mut headers = vec!["Accept-Ranges: bytes".to_string()];
    if let Some(e) = etag {
        headers.push(format!("ETag: {e}"));
    }
    // "If-Range" of another version: the whole (new) file
    let stale = matches!((&asked.if_range, etag), (Some(theirs), Some(ours)) if theirs != ours);
    match asked.range {
        Some((a, b)) if !stale && a < data.len() => {
            let b = b.unwrap_or(data.len() - 1).min(data.len() - 1);
            headers.push(format!("Content-Range: bytes {a}-{b}/{}", data.len()));
            ("206 Partial Content".into(), headers, data[a..=b].to_vec())
        }
        _ => ("200 OK".into(), headers, data.to_vec()),
    }
}

fn bytes(len: usize, seed: usize) -> Vec<u8> {
    (0..len).map(|i| ((i * 31 + seed * 7) % 251) as u8).collect()
}

/// A one-entry stored .zip of `body`, made by hand.
fn stored_zip(name: &str, body: &[u8]) -> Vec<u8> {
    let crc = crc32fast::hash(body);
    let mut out = Vec::new();
    out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    out.extend_from_slice(&[20, 0, 0, 0]);
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(body);
    let dir_at = out.len() as u32;
    out.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    out.extend_from_slice(&[20, 0, 20, 0]);
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(&[0; 12]);
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(name.as_bytes());
    let dir_size = out.len() as u32 - dir_at;
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&dir_size.to_le_bytes());
    out.extend_from_slice(&dir_at.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out
}

fn job(url: &str, size: usize, part: &std::path::Path, connections: u32, check: FileCheck) -> HttpJob {
    HttpJob {
        url: url.to_string(),
        mirrors: Vec::new(),
        headers: RequestHeaders::default(),
        user_agent: "test".into(),
        total_size: Some(size as u64),
        resumable: true,
        part_path: part.to_path_buf(),
        connections,
        min_split: 64 * 1024,
        retries: 2,
        progress_base: 0,
        max_request: None,
        limiter: Arc::new(SpeedLimiter::new(0)),
        check,
    }
}

fn shared() -> Arc<Shared> {
    Arc::new(Shared::new(build_client_with(&ProxyConfig::default()).unwrap(), SpeedLimiter::new(0)))
}

fn temp(name: &str, port: u16) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ezoo-same-{name}-{port}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("f.part")
}

/// Run `j` until a quarter is there, then stop (a pause).
async fn run_a_quarter(j: &HttpJob, segs: &http_download::SegTable, size: usize) {
    let progress = Arc::new(Progress::default());
    let cancel = CancellationToken::new();
    let (c2, p2) = (cancel.clone(), progress.clone());
    tokio::spawn(async move {
        while p2.bytes.load(Ordering::Relaxed) < size as u64 / 4 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        c2.cancel();
    });
    assert!(http_download::run(shared(), j.clone(), segs.clone(), progress, cancel).await.is_err());
}

/// The file changed on the server during a pause (same size, other bytes,
/// no version name): the bytes before each part are compared, and the
/// download stops instead of mixing the two.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_changed_without_a_version_name_is_caught() {
    let size = 2 * 1024 * 1024;
    let current = Arc::new(Mutex::new(bytes(size, 1)));
    let c = current.clone();
    let port = serve(Arc::new(move |a: &Asked| ranged(&c.lock().unwrap(), a, None))).await;
    let url = format!("http://127.0.0.1:{port}/f.bin");
    let part = temp("plain", port);
    let j = job(&url, size, &part, 4, FileCheck::default());
    let segs: http_download::SegTable = Arc::new(Mutex::new(Vec::new()));
    run_a_quarter(&j, &segs, size).await;
    *current.lock().unwrap() = bytes(size, 2);
    let e = http_download::run(shared(), j, segs, Arc::new(Progress::default()), CancellationToken::new()).await.unwrap_err();
    assert!(format!("{e:#}").contains("changed since"), "{e:#}");
    let _ = std::fs::remove_dir_all(part.parent().unwrap());
}

/// The same with a version name: the server sends the whole new file to
/// "If-Range" of the old one, and the download stops.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_version_is_caught_by_its_name() {
    let size = 2 * 1024 * 1024;
    let current = Arc::new(Mutex::new((bytes(size, 1), "\"v1\"")));
    let c = current.clone();
    let port = serve(Arc::new(move |a: &Asked| {
        let (d, e) = c.lock().unwrap().clone();
        ranged(&d, a, Some(e))
    }))
    .await;
    let url = format!("http://127.0.0.1:{port}/f.bin");
    let part = temp("named", port);
    let j = job(&url, size, &part, 4, FileCheck::new(Some("\"v1\"".into()), None));
    let segs: http_download::SegTable = Arc::new(Mutex::new(Vec::new()));
    run_a_quarter(&j, &segs, size).await;
    *current.lock().unwrap() = (bytes(size + 1000, 2), "\"v2\"");
    let e = http_download::run(shared(), j, segs, Arc::new(Progress::default()), CancellationToken::new()).await.unwrap_err();
    assert!(format!("{e:#}").contains("changed since"), "{e:#}");
    let _ = std::fs::remove_dir_all(part.parent().unwrap());
}

/// Servers of one site that name the same file each their own way: the name
/// is let go, and the file comes whole and right.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn each_server_naming_the_file_its_own_way_is_fine() {
    let size = 2 * 1024 * 1024;
    let data = Arc::new(bytes(size, 3));
    let n = Arc::new(AtomicU32::new(0));
    let (d, n2) = (data.clone(), n.clone());
    let port = serve(Arc::new(move |a: &Asked| {
        let tag = format!("\"node{}\"", n2.fetch_add(1, Ordering::Relaxed));
        ranged(&d, a, Some(&tag))
    }))
    .await;
    let url = format!("http://127.0.0.1:{port}/f.bin");
    let part = temp("nodes", port);
    let j = job(&url, size, &part, 4, FileCheck::new(Some("\"node0\"".into()), None));
    let segs: http_download::SegTable = Arc::new(Mutex::new(Vec::new()));
    run_a_quarter(&j, &segs, size).await;
    http_download::run(shared(), j, segs, Arc::new(Progress::default()), CancellationToken::new()).await.unwrap();
    assert!(std::fs::read(&part).unwrap() == *data);
    let _ = std::fs::remove_dir_all(part.parent().unwrap());
}

/// A link that works for one request only: the look keeps its answer, a
/// second look asks nothing, and the download reads the file from it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_link_for_one_request_is_not_spent_by_the_look() {
    let size = 600 * 1024;
    let data = Arc::new(bytes(size, 4));
    let asked = Arc::new(AtomicU32::new(0));
    let (d, a2) = (data.clone(), asked.clone());
    let port = serve(Arc::new(move |a: &Asked| {
        if a2.fetch_add(1, Ordering::Relaxed) == 0 {
            ranged(&d, a, None)
        } else {
            ("403 Forbidden".into(), vec![], vec![])
        }
    }))
    .await;
    let url = format!("http://127.0.0.1:{port}/once.bin");
    let s = shared();
    let p = probe(&s.client(), &url, &RequestHeaders::default(), "test").await.unwrap();
    assert_eq!(p.total_size, Some(size as u64));
    // the window looks again: the kept answer says it
    let again = probe(&s.client(), &url, &RequestHeaders::default(), "test").await.unwrap();
    assert_eq!(again.total_size, Some(size as u64));
    assert_eq!(asked.load(Ordering::Relaxed), 1, "asked once only");
    let (_, answer) = http::take_kept(&url).expect("kept");
    let part = temp("once", port);
    let j = job(&url, size, &part, 1, FileCheck::new(None, Some(answer)));
    http_download::run(s, j, Arc::new(Mutex::new(Vec::new())), Arc::new(Progress::default()), CancellationToken::new()).await.unwrap();
    assert!(std::fs::read(&part).unwrap() == *data);
    assert_eq!(asked.load(Ordering::Relaxed), 1, "the download asked nothing more");
    let _ = std::fs::remove_dir_all(part.parent().unwrap());
}

/// "Your download starts in a moment": a page that leads on to the file
/// (in a meta tag, or the "Refresh" header) with a cookie it sets.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pages_that_lead_on_to_the_file_are_followed() {
    let data = Arc::new(bytes(100 * 1024, 5));
    let d = data.clone();
    let port = serve(Arc::new(move |a: &Asked| match a.path.as_str() {
        "/wait" => (
            "200 OK".into(),
            vec!["Content-Type: text/html; charset=utf-8".into(), "Set-Cookie: ticket=42; Path=/".into()],
            b"<html><head><META HTTP-EQUIV='Refresh' CONTENT='1; URL=/second?a=1&amp;b=2'></head><body>wait</body></html>".to_vec(),
        ),
        "/second?a=1&b=2" => ("200 OK".into(), vec!["Content-Type: text/html".into(), "Refresh: 0; url=/file.zip".into()], b"<html></html>".to_vec()),
        "/file.zip" if a.cookie.contains("ticket=42") => ranged(&d, a, None),
        _ => ("403 Forbidden".into(), vec![], vec![]),
    }))
    .await;
    let url = format!("http://127.0.0.1:{port}/wait");
    let p = probe(&shared().client(), &url, &RequestHeaders::default(), "test").await.unwrap();
    assert!(p.final_url.ends_with("/file.zip"), "{}", p.final_url);
    assert_eq!(p.total_size, Some(data.len() as u64));
    assert!(p.headers_used.unwrap().cookies.unwrap().contains("ticket=42"));
    http::drop_kept(&url);
}

/// A site's "not a robot" check: told as such, not asked again and again.
#[tokio::test]
async fn a_robot_check_is_told() {
    let asked = Arc::new(AtomicU32::new(0));
    let a2 = asked.clone();
    let port = serve(Arc::new(move |_: &Asked| {
        a2.fetch_add(1, Ordering::Relaxed);
        ("403 Forbidden".into(), vec!["cf-mitigated: challenge".into(), "Content-Type: text/html".into()], b"<html>check</html>".to_vec())
    }))
    .await;
    let e = probe(&shared().client(), &format!("http://127.0.0.1:{port}/f.zip"), &RequestHeaders::default(), "test").await.unwrap_err();
    assert!(http::wants_captcha(&e), "{e:#}");
    // every way of asking was tried (with and without a byte range) and
    // every one was challenged before the check was believed
    assert_eq!(asked.load(Ordering::Relaxed), 2);
}

#[test]
fn refresh_values() {
    let base = url::Url::parse("https://a.test/dir/page?x=1").unwrap();
    let (w, u) = http::refresh_target("5; url=next.html", &base).unwrap();
    assert_eq!((w.as_secs(), u.as_str()), (5, "https://a.test/dir/next.html"));
    let (w, u) = http::refresh_target("0;URL='https://b.test/f.zip'", &base).unwrap();
    assert_eq!((w.as_secs(), u.as_str()), (0, "https://b.test/f.zip"));
    // a long wait is cut short; a page reloading itself leads nowhere
    assert_eq!(http::refresh_target("90, /f", &base).unwrap().0.as_secs(), 10);
    assert!(http::refresh_target("3", &base).is_none());
    assert!(http::refresh_target("3; url=page?x=1", &base).is_none());
    assert!(http::refresh_target("1; url=javascript:go()", &base).is_none());
    let page = r#"<meta charset="utf-8"><meta content="2;url=/go" http-equiv="refresh">"#;
    assert_eq!(http::meta_refresh(page, &base).unwrap().1.as_str(), "https://a.test/go");
}

async fn wait_end(mgr: &Arc<swiftget_engine::Manager>, id: u64) -> swiftget_engine::DownloadView {
    for _ in 0..1500 {
        let v = mgr.get(id).unwrap();
        if matches!(v.status, swiftget_engine::Status::Completed | swiftget_engine::Status::Failed) {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("did not end");
}

/// A checksum the user pasted is checked before the file is done: right, it
/// is done; wrong, the download says the file is damaged. A file of the same
/// name that is already there is never replaced.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_checksum_is_checked_and_nothing_is_replaced() {
    let data = Arc::new(b"abc".repeat(100_000));
    let d = data.clone();
    let port = serve(Arc::new(move |a: &Asked| ranged(&d, a, None))).await;
    let root = std::env::temp_dir().join(format!("ezoo-sum-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("out");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("f.bin"), b"mine").unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let sha = {
        let mut c = ring::digest::Context::new(&ring::digest::SHA256);
        c.update(&data);
        c.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    let add = |checksum: &str| swiftget_engine::NewDownload {
        url: format!("http://127.0.0.1:{port}/f.bin"),
        save_dir: Some(dir.clone()),
        file_name: Some("f.bin".into()),
        start: true,
        checksum: Some(checksum.to_string()),
        ..Default::default()
    };
    let good = wait_end(&mgr, mgr.add(add(&format!("SHA-256: {sha}")))).await;
    assert_eq!(good.status, swiftget_engine::Status::Completed, "{:?}", good.error);
    assert!(std::fs::read(&good.save_path).unwrap() == *data);
    assert_eq!(std::fs::read(dir.join("f.bin")).unwrap(), b"mine", "the file that was there stays");
    let bad = wait_end(&mgr, mgr.add(add("900150983cd24fb0d6963f7d28e17f72"))).await;
    assert_eq!(bad.status, swiftget_engine::Status::Failed);
    assert!(bad.error.unwrap_or_default().contains("damaged"));
    let _ = std::fs::remove_dir_all(&root);
}

/// A download's own "when done" (exit here) waits for the downloads
/// still running: it must not cut them off.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_downloads_when_done_waits_for_the_others() {
    let small = Arc::new(bytes(96 * 1024, 11));
    let big = Arc::new(bytes(1536 * 1024, 12));
    let (s2, b2) = (small.clone(), big.clone());
    let port = serve(Arc::new(move |a: &Asked| match a.path.as_str() {
        "/small.bin" => ranged(&s2, a, None),
        "/big.bin" => ranged(&b2, a, None),
        _ => ("404 Not Found".into(), vec![], vec![]),
    }))
    .await;
    let root = std::env::temp_dir().join(format!("ezoo-when-done-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("out");
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let add = |name: &str| {
        mgr.add(swiftget_engine::NewDownload {
            url: format!("http://127.0.0.1:{port}/{name}"),
            save_dir: Some(dir.clone()),
            file_name: Some(name.to_string()),
            connections: Some(1),
            start: false,
            ..Default::default()
        })
    };
    let first = add("small.bin");
    mgr.set_on_complete(first, swiftget_engine::AfterDone::Exit);
    let second = add("big.bin");
    mgr.start(first);
    mgr.start(second);
    // the small one finishes while the big one is still coming
    for _ in 0..1500 {
        if matches!(mgr.get(first).unwrap().status, swiftget_engine::Status::Completed) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(mgr.get(first).unwrap().status, swiftget_engine::Status::Completed);
    assert_ne!(
        mgr.get(second).unwrap().status,
        swiftget_engine::Status::Completed,
        "the big download must still be running"
    );
    assert!(!mgr.take_exit_request(), "exit must wait for the big download");
    let done = wait_end(&mgr, second).await;
    assert_eq!(done.status, swiftget_engine::Status::Completed, "{:?}", done.error);
    // now everything is done: the exit comes
    let mut exited = false;
    for _ in 0..500 {
        if mgr.take_exit_request() {
            exited = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(exited, "exit after every download finished");
    let _ = std::fs::remove_dir_all(&root);
}

/// A finished download whose file was deleted (its folder still there) is
/// "missing"; its folder gone too (a drive unplugged) is not. Removing the
/// missing takes only the entries off the list.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_finished_download_whose_file_is_gone() {
    let data = Arc::new(bytes(200 * 1024, 21));
    let d = data.clone();
    let port = serve(Arc::new(move |a: &Asked| ranged(&d, a, None))).await;
    let root = std::env::temp_dir().join(format!("ezoo-missing-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("out");
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let add = |name: &str| {
        mgr.add(swiftget_engine::NewDownload {
            url: format!("http://127.0.0.1:{port}/f.bin"),
            save_dir: Some(dir.clone()),
            file_name: Some(name.to_string()),
            start: true,
            ..Default::default()
        })
    };
    let first = wait_end(&mgr, add("one.bin")).await;
    assert_eq!(first.status, swiftget_engine::Status::Completed, "{:?}", first.error);
    assert!(!first.file_missing);
    assert_eq!(mgr.missing_count(), 0);

    std::fs::remove_file(&first.save_path).unwrap();
    assert!(mgr.get(first.id).unwrap().file_missing);
    assert_eq!(mgr.missing_count(), 1);
    mgr.remove_missing();
    assert!(mgr.get(first.id).is_none(), "the entry is off the list");

    let second = wait_end(&mgr, add("two.bin")).await;
    assert_eq!(second.status, swiftget_engine::Status::Completed, "{:?}", second.error);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(mgr.missing_count(), 0, "a gone folder (drive unplugged) is not missing");
    mgr.remove_missing();
    assert!(mgr.get(second.id).is_some(), "still in the list");
    let _ = std::fs::remove_dir_all(&root);
}

/// The download duration counts the time actually downloading: it grows
/// while running, stands still while paused, and grows again after resume.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn active_time_counts_only_while_downloading() {
    let data = Arc::new(bytes(24 * 1024 * 1024, 22));
    let d = data.clone();
    let port = serve(Arc::new(move |a: &Asked| ranged(&d, a, None))).await;
    let root = std::env::temp_dir().join(format!("ezoo-active-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("out");
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let id = mgr.add(swiftget_engine::NewDownload {
        url: format!("http://127.0.0.1:{port}/big.bin"),
        save_dir: Some(dir.clone()),
        file_name: Some("big.bin".into()),
        connections: Some(1),
        start: true,
        ..Default::default()
    });
    // wait until a whole second of downloading has been counted, then pause
    for _ in 0..500 {
        if mgr.get(id).unwrap().active_secs >= 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    mgr.pause(id);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let paused_at = mgr.get(id).unwrap().active_secs;
    assert!(paused_at >= 1, "ran for a second+: {paused_at}");
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let still = mgr.get(id).unwrap().active_secs;
    assert!(still <= paused_at + 1, "paused time does not count: {paused_at} -> {still}");
    mgr.start(id);
    // resumed time counts again (well before this big file completes)
    for _ in 0..500 {
        if mgr.get(id).unwrap().active_secs > paused_at {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(mgr.get(id).unwrap().active_secs > paused_at, "resumed time counts");
    let done = wait_end(&mgr, id).await;
    assert_eq!(done.status, swiftget_engine::Status::Completed, "{:?}", done.error);
    assert!(done.average_speed() > 0.0);
    assert!(std::fs::read(&done.save_path).unwrap() == *data);
    let _ = std::fs::remove_dir_all(&root);
}

/// A downloaded .zip is CRC-tested before it counts as done: a sound one
/// completes, a damaged one fails (its part file kept) instead.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_downloaded_zip_is_tested_before_it_is_done() {
    let good = Arc::new(stored_zip("a.txt", &vec![b'x'; 300_000]));
    let mut bad_bytes = stored_zip("a.txt", &vec![b'y'; 300_000]);
    bad_bytes[100] ^= 0xFF;
    let bad = Arc::new(bad_bytes);
    let (g2, b2) = (good.clone(), bad.clone());
    let port = serve(Arc::new(move |a: &Asked| match a.path.as_str() {
        "/good.zip" => ranged(&g2, a, None),
        "/bad.zip" => ranged(&b2, a, None),
        _ => ("404 Not Found".into(), vec![], vec![]),
    }))
    .await;
    let root = std::env::temp_dir().join(format!("ezoo-zipcheck-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("out");
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let add = |name: &str| {
        mgr.add(swiftget_engine::NewDownload {
            url: format!("http://127.0.0.1:{port}/{name}"),
            save_dir: Some(dir.clone()),
            file_name: Some(name.to_string()),
            start: true,
            ..Default::default()
        })
    };
    let ok = wait_end(&mgr, add("good.zip")).await;
    assert_eq!(ok.status, swiftget_engine::Status::Completed, "{:?}", ok.error);
    assert!(std::fs::read(&ok.save_path).unwrap() == *good);

    let hurt = wait_end(&mgr, add("bad.zip")).await;
    assert_eq!(hurt.status, swiftget_engine::Status::Failed);
    let err = hurt.error.clone().unwrap_or_default();
    assert!(err.contains("damaged"), "{err}");
    assert!(!dir.join("bad.zip").exists(), "no finished file under its name");
    assert!(dir.join("bad.zip.sgpart").exists(), "the part file stays");
    let _ = std::fs::remove_dir_all(&root);
}

/// gzip bytes of `body`, as a server that stores it compressed sends them.
fn gz(body: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(body).unwrap();
    e.finish().unwrap()
}

/// A file sent with `Content-Encoding: gzip`: what arrived compressed is
/// decoded before it is done (as a browser does), a `.tar.gz` stays as it
/// came, and damaged compressed data fails the download.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_sent_compressed_is_decoded() {
    let plain = b"the file itself, not its compressed stream".repeat(4000);
    let packed = Arc::new(gz(&plain));
    let mut hurt = gz(&plain);
    hurt.truncate(hurt.len() / 2);
    let hurt = Arc::new(hurt);
    let (p2, h2) = (packed.clone(), hurt.clone());
    let gzhead = || vec!["Content-Encoding: gzip".to_string()];
    let port = serve(Arc::new(move |a: &Asked| match a.path.as_str() {
        "/f.bin" => ("200 OK".into(), gzhead(), (*p2).clone()),
        "/f.tar.gz" => ("200 OK".into(), gzhead(), (*p2).clone()),
        "/hurt.bin" => ("200 OK".into(), gzhead(), (*h2).clone()),
        _ => ("404 Not Found".into(), vec![], vec![]),
    }))
    .await;
    let root = std::env::temp_dir().join(format!("ezoo-encoding-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("out");
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    // a plain test name: a transparent proxy on some machines decodes
    // answers only to browser-like names, which would hide the encoding
    // this test is about (the manager's own decoding is what is tested)
    {
        let mut s = mgr.settings();
        s.user_agent = "test".into();
        mgr.set_settings(s).unwrap();
    }
    let add = |name: &str| {
        mgr.add(swiftget_engine::NewDownload {
            url: format!("http://127.0.0.1:{port}/{name}"),
            save_dir: Some(dir.clone()),
            file_name: Some(name.to_string()),
            start: true,
            ..Default::default()
        })
    };
    let done = wait_end(&mgr, add("f.bin")).await;
    assert_eq!(done.status, swiftget_engine::Status::Completed, "{:?}", done.error);
    assert_eq!(done.total_size, Some(plain.len() as u64));

    let kept = wait_end(&mgr, add("f.tar.gz")).await;
    assert_eq!(kept.status, swiftget_engine::Status::Completed, "{:?}", kept.error);
    assert_eq!(std::fs::read(&kept.save_path).unwrap(), *packed, "a .tar.gz stays as it came");

    let bad = wait_end(&mgr, add("hurt.bin")).await;
    assert_eq!(bad.status, swiftget_engine::Status::Failed);
    assert!(!dir.join("hurt.bin").exists(), "no finished file under its name");
    let _ = std::fs::remove_dir_all(&root);
}

/// A plain HTTP proxy for tests: records every request line, forwards
/// the request to the origin named in its absolute address, and copies
/// both ways (range requests included, headers untouched).
async fn serve_proxy(seen: Arc<Mutex<Vec<String>>>) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 8192];
                let head_end = loop {
                    match client.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => {
                            buf.extend_from_slice(&chunk[..n]);
                            if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                break p + 4;
                            }
                            if buf.len() > 64 * 1024 {
                                return;
                            }
                        }
                    }
                };
                let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
                let mut lines = head.lines();
                let first = lines.next().unwrap_or_default().to_string();
                seen.lock().unwrap().push(first.clone());
                let mut it = first.split_whitespace();
                let (method, uri, version) = (it.next().unwrap_or("GET"), it.next().unwrap_or("/"), it.next().unwrap_or("HTTP/1.1"));
                let rest = uri.split_once("://").map(|(_, r)| r).unwrap_or(uri);
                let (authority, path) = match rest.split_once('/') {
                    Some((a, p)) => (a.to_string(), format!("/{p}")),
                    None => (rest.to_string(), "/".to_string()),
                };
                let mut origin = match tokio::net::TcpStream::connect(&authority).await {
                    Ok(s) => s,
                    Err(_) => return,
                };
                let mut out = format!("{method} {path} {version}\r\n").into_bytes();
                for l in lines {
                    out.extend_from_slice(l.as_bytes());
                    out.extend_from_slice(b"\r\n");
                }
                out.extend_from_slice(b"\r\n");
                out.extend_from_slice(&buf[head_end..]);
                if origin.write_all(&out).await.is_err() {
                    return;
                }
                let _ = tokio::io::copy_bidirectional(&mut client, &mut origin).await;
            });
        }
    });
    port
}

/// A site rule gives its site its own User-Agent, headers and proxy:
/// the download goes through the proxy, and the origin sees the rule's
/// name and header on it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_site_rule_gives_its_name_headers_and_proxy() {
    let data = Arc::new(bytes(200 * 1024, 31));
    let seen_at_origin: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let (d, seen2) = (data.clone(), seen_at_origin.clone());
    let port = serve(Arc::new(move |a: &Asked| {
        seen2.lock().unwrap().push((a.user_agent.clone(), a.x_rule.clone()));
        ranged(&d, a, None)
    }))
    .await;
    let proxy_seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let proxy_port = serve_proxy(proxy_seen.clone()).await;

    let root = std::env::temp_dir().join(format!("ezoo-siterule-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("out");
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let rule = swiftget_engine::config::ServerLimit {
        host: "localhost".into(),
        connections: 2,
        user_agent: Some("RuleAgent/2".into()),
        headers: vec![("X-Rule".into(), "yes".into())],
        proxy: swiftget_engine::config::SiteProxy::Manual {
            address: format!("127.0.0.1:{proxy_port}"),
            user: String::new(),
            password: None,
        },
    };
    {
        let mut s = mgr.settings();
        // "localhost", not the 127.0.0.1 every other test here uses: the
        // site rules are kept process-wide, and this test must not route
        // the others through its proxy while they run beside it
        s.server_limits = vec![rule.clone()];
        mgr.set_settings(s).unwrap();
        // another test's Manager being made right now would clear the
        // process-wide rules again: put ours back just before starting
        swiftget_engine::http::set_site_rules(vec![rule]);
    }
    let id = mgr.add(swiftget_engine::NewDownload {
        url: format!("http://localhost:{port}/f.bin"),
        save_dir: Some(dir.clone()),
        file_name: Some("f.bin".into()),
        start: true,
        ..Default::default()
    });
    let done = wait_end(&mgr, id).await;
    swiftget_engine::http::set_site_rules(Vec::new());
    assert_eq!(done.status, swiftget_engine::Status::Completed, "{:?}", done.error);
    assert!(std::fs::read(&done.save_path).unwrap() == *data);
    let proxied = proxy_seen.lock().unwrap();
    assert!(proxied.iter().any(|l| l.contains("/f.bin")), "through the proxy: {proxied:?}");
    drop(proxied);
    let at_origin = seen_at_origin.lock().unwrap();
    assert!(
        at_origin.iter().any(|(ua, x)| ua.contains("RuleAgent/2") && x == "yes"),
        "the rule's name and header at the origin: {at_origin:?}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Statistics are counted at every download's end (done and failed), kept
/// after the download leaves the list, saved next to the list, and
/// forgettable with one reset.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn statistics_count_ends_and_survive_the_list() {
    let data = Arc::new(bytes(200 * 1024, 41));
    let d = data.clone();
    let port = serve(Arc::new(move |a: &Asked| match a.path.as_str() {
        "/f.bin" => ranged(&d, a, None),
        _ => ("404 Not Found".into(), vec![], vec![]),
    }))
    .await;
    let root = std::env::temp_dir().join(format!("ezoo-stats-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("out");
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let add = |name: &str| {
        mgr.add(swiftget_engine::NewDownload {
            url: format!("http://127.0.0.1:{port}/{name}"),
            save_dir: Some(dir.clone()),
            file_name: Some(name.to_string()),
            start: true,
            ..Default::default()
        })
    };
    let ok = wait_end(&mgr, add("f.bin")).await;
    assert_eq!(ok.status, swiftget_engine::Status::Completed, "{:?}", ok.error);
    let bad = wait_end(&mgr, add("gone.bin")).await;
    assert_eq!(bad.status, swiftget_engine::Status::Failed);

    let st = mgr.statistics();
    assert_eq!(st.done, 1);
    assert_eq!(st.failed, 1);
    assert_eq!(st.total_bytes, data.len() as u64);
    let host = st.hosts.iter().find(|h| h.name == "127.0.0.1").expect("the site is counted");
    assert_eq!((host.done, host.failed), (1, 1));
    assert!(st.categories.iter().any(|c| c.name == "General" && c.done == 1), "{:?}", st.categories);
    // saved next to the list, readable by a fresh Manager on the same folder
    assert!(root.join("app").join("stats.json").exists());
    let mgr2 = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    assert_eq!(mgr2.statistics().done, 1, "kept on disk");

    // taking the download off the list does not take it out of the numbers
    mgr.remove(ok.id, false);
    assert_eq!(mgr.statistics().done, 1);

    mgr.reset_statistics();
    let cleared = mgr.statistics();
    assert_eq!((cleared.total_bytes, cleared.done, cleared.failed), (0, 0, 0));
    assert!(cleared.hosts.is_empty() && cleared.categories.is_empty());
    let _ = std::fs::remove_dir_all(&root);
}

/// Mirrors: parts come from a second address of the same file once it
/// proved to be the same file. The main server here refuses part-sized
/// requests (it answers the look and the small check ranges only), so
/// the second part can only come from the mirror.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mirrors_supply_the_parts_the_main_address_cannot() {
    let data = Arc::new(bytes(300 * 1024, 51));
    let big_at_main = Arc::new(AtomicU32::new(0));
    let big_at_mirror = Arc::new(AtomicU32::new(0));
    let (d, bm) = (data.clone(), big_at_main.clone());
    let is_big = |a: &Asked| a.range.is_some_and(|(s, e)| e.is_some_and(|e| e - s > 64 * 1024));
    let main_port = serve(Arc::new(move |a: &Asked| {
        if is_big(a) {
            bm.fetch_add(1, Ordering::Relaxed);
            ("500 Internal Server Error".into(), vec![], vec![])
        } else {
            ranged(&d, a, None)
        }
    }))
    .await;
    let (d2, bx) = (data.clone(), big_at_mirror.clone());
    let mirror_port = serve(Arc::new(move |a: &Asked| {
        if a.range.is_some_and(|(s, e)| e.is_some_and(|e| e - s > 64 * 1024)) {
            bx.fetch_add(1, Ordering::Relaxed);
        }
        ranged(&d2, a, None)
    }))
    .await;
    let root = std::env::temp_dir().join(format!("ezoo-mirrors-{main_port}"));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("out");
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    {
        let mut s = mgr.settings();
        // big enough that a finished connection does not steal half of
        // the other part (that try would go to the main address first)
        s.min_split_kb = 128;
        mgr.set_settings(s).unwrap();
    }
    let id = mgr.add(swiftget_engine::NewDownload {
        url: format!("http://127.0.0.1:{main_port}/f.bin"),
        mirrors: vec![format!("http://127.0.0.1:{mirror_port}/f.bin")],
        save_dir: Some(dir.clone()),
        file_name: Some("f.bin".into()),
        connections: Some(2),
        start: true,
        ..Default::default()
    });
    let done = wait_end(&mgr, id).await;
    assert_eq!(done.status, swiftget_engine::Status::Completed, "{:?}", done.error);
    assert!(std::fs::read(&done.save_path).unwrap() == *data);
    assert!(big_at_mirror.load(Ordering::Relaxed) >= 1, "a part came from the mirror");
    // at most the one stolen try: a finished connection splitting the
    // other part tries the main address first, is refused, and the next
    // try goes to the mirror (below, the download completed regardless)
    assert!(big_at_main.load(Ordering::Relaxed) <= 1, "parts were not asked of the refusing place: {}", big_at_main.load(Ordering::Relaxed));
    let _ = std::fs::remove_dir_all(&root);
}

/// A mirror answering with other bytes (same size) is rejected by the
/// check and never supplies a part; a mirror that takes no ranges is
/// rejected too. The download completes from its own address either way.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mirrors_with_other_bytes_or_no_ranges_are_not_used() {
    let data = Arc::new(bytes(300 * 1024, 52));
    let other = Arc::new(bytes(300 * 1024, 53));
    let big_at_other = Arc::new(AtomicU32::new(0));
    let (d, o, bo) = (data.clone(), other.clone(), big_at_other.clone());
    let main_port = serve(Arc::new(move |a: &Asked| ranged(&d, a, None))).await;
    let other_port = serve(Arc::new(move |a: &Asked| {
        if a.range.is_some_and(|(s, e)| e.is_some_and(|e| e - s > 64 * 1024)) {
            bo.fetch_add(1, Ordering::Relaxed);
        }
        ranged(&o, a, None)
    }))
    .await;
    let hits_plain = Arc::new(AtomicU32::new(0));
    let (d2, hp) = (data.clone(), hits_plain.clone());
    let plain_port = serve(Arc::new(move |_a: &Asked| {
        hp.fetch_add(1, Ordering::Relaxed);
        ("200 OK".into(), vec![], (*d2).clone())
    }))
    .await;
    let root = std::env::temp_dir().join(format!("ezoo-mirrors2-{main_port}"));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("out");
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    {
        let mut s = mgr.settings();
        s.min_split_kb = 32;
        mgr.set_settings(s).unwrap();
    }
    let add = |name: &str, mirrors: Vec<String>| {
        mgr.add(swiftget_engine::NewDownload {
            url: format!("http://127.0.0.1:{main_port}/f.bin"),
            mirrors,
            save_dir: Some(dir.clone()),
            file_name: Some(name.to_string()),
            connections: Some(2),
            start: true,
            ..Default::default()
        })
    };
    let done = wait_end(&mgr, add("one.bin", vec![format!("http://127.0.0.1:{other_port}/f.bin")])).await;
    assert_eq!(done.status, swiftget_engine::Status::Completed, "{:?}", done.error);
    assert!(std::fs::read(&done.save_path).unwrap() == *data);
    assert_eq!(big_at_other.load(Ordering::Relaxed), 0, "the wrong mirror supplied nothing");

    let done2 = wait_end(&mgr, add("two.bin", vec![format!("http://127.0.0.1:{plain_port}/f.bin")])).await;
    assert_eq!(done2.status, swiftget_engine::Status::Completed, "{:?}", done2.error);
    assert!(std::fs::read(&done2.save_path).unwrap() == *data);
    assert!(hits_plain.load(Ordering::Relaxed) <= 2, "the rangeless mirror was only looked at: {}", hits_plain.load(Ordering::Relaxed));
    let _ = std::fs::remove_dir_all(&root);
}

/// A downloaded .zip can be listed and partly extracted afterwards,
/// fetching only the wanted file's bytes from the server again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_downloaded_zip_can_be_partly_extracted() {
    let body = vec![b'z'; 50_000];
    let zip = Arc::new(stored_zip("a.txt", &body));
    let d = zip.clone();
    let port = serve(Arc::new(move |a: &Asked| ranged(&d, a, None))).await;
    let root = std::env::temp_dir().join(format!("ezoo-zipx-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("out");
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let id = mgr.add(swiftget_engine::NewDownload {
        url: format!("http://127.0.0.1:{port}/f.zip"),
        save_dir: Some(dir.clone()),
        file_name: Some("f.zip".into()),
        start: true,
        ..Default::default()
    });
    let done = wait_end(&mgr, id).await;
    assert_eq!(done.status, swiftget_engine::Status::Completed, "{:?}", done.error);
    let entries = mgr.zip_entries(id).await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "a.txt");
    assert_eq!(entries[0].size, body.len() as u64);
    let into = root.join("extracted");
    let n = mgr.extract_zip_entries(id, &["a.txt".into()], &into).await.unwrap();
    assert_eq!(n, 1);
    assert_eq!(std::fs::read(into.join("a.txt")).unwrap(), body);
    let _ = std::fs::remove_dir_all(&root);
}

/// One aria2 RPC call over raw HTTP, as AriaNg makes it.
async fn rpc(port: u16, body: serde_json::Value) -> serde_json::Value {
    use tokio::io::AsyncWriteExt;
    // the RPC task binds in the background right after set_settings
    let mut s = None;
    for _ in 0..100 {
        match tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
            Ok(stream) => {
                s = Some(stream);
                break;
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
        }
    }
    let mut s = s.expect("aria2 RPC is listening");
    let text = body.to_string();
    let req = format!(
        "POST /jsonrpc HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        text.len(),
        text
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut raw = String::new();
    let _ = s.read_to_string(&mut raw).await;
    let (_, body) = raw.split_once("\r\n\r\n").expect("an http answer");
    serde_json::from_str(body).unwrap_or(serde_json::Value::Null)
}

/// aria2's RPC: a wrong secret is refused, the right one adds a
/// download that runs like any other and can be followed by its GID.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn aria2_rpc_adds_and_tracks_a_download() {
    let data = Arc::new(bytes(200 * 1024, 61));
    let d = data.clone();
    let port = serve(Arc::new(move |a: &Asked| ranged(&d, a, None))).await;
    let rpc_port = {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let p = l.local_addr().unwrap().port();
        drop(l);
        p
    };
    let root = std::env::temp_dir().join(format!("ezoo-aria2-{port}"));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("out");
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    {
        let mut s = mgr.settings();
        s.aria2_on = true;
        s.aria2_port = rpc_port;
        s.aria2_secret = Some("testsecret".into());
        mgr.set_settings(s).unwrap();
    }
    let url = format!("http://127.0.0.1:{port}/f.bin");
    let call = |method: &str, params: serde_json::Value| {
        serde_json::json!({"jsonrpc": "2.0", "id": "1", "method": method, "params": params})
    };
    // wrong secret refused
    let bad = rpc(
        rpc_port,
        call("aria2.addUri", serde_json::json!(["token:wrong", [url.clone()], {}])),
    )
    .await;
    assert_eq!(bad["error"]["code"], 1, "{bad}");
    // no downloads yet
    let stat = rpc(rpc_port, call("aria2.getGlobalStat", serde_json::json!(["token:testsecret"]))).await;
    assert_eq!(stat["result"]["numActive"], "0", "{stat}");

    let added = rpc(
        rpc_port,
        call(
            "aria2.addUri",
            serde_json::json!(["token:testsecret", [url.clone()], {"dir": dir.display().to_string(), "out": "f.bin"}]),
        ),
    )
    .await;
    let gid = added["result"].as_str().expect("a gid").to_string();
    assert_eq!(gid.len(), 16);

    let mut status = serde_json::Value::Null;
    for _ in 0..750 {
        status = rpc(rpc_port, call("aria2.tellStatus", serde_json::json!(["token:testsecret", gid.clone()]))).await;
        if status["result"]["status"] == "complete" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(status["result"]["status"], "complete", "{status}");
    assert_eq!(status["result"]["completedLength"], data.len().to_string());
    assert_eq!(status["result"]["files"][0]["length"], data.len().to_string());
    assert!(std::fs::read(dir.join("f.bin")).unwrap() == *data);

    let stat = rpc(rpc_port, call("aria2.getGlobalStat", serde_json::json!(["token:testsecret"]))).await;
    assert_eq!(stat["result"]["numStopped"], "1", "{stat}");
    let paused = rpc(rpc_port, call("aria2.pauseAll", serde_json::json!(["token:testsecret"]))).await;
    assert_eq!(paused["result"], "OK");
    {
        let mut s = mgr.settings();
        s.aria2_on = false;
        mgr.set_settings(s).unwrap();
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// A form's download: asked with POST and the form's data, and the file
/// comes in parts on many connections when the server takes ranges.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_form_download_is_posted() {
    let data = Arc::new(bytes(1024 * 1024, 6));
    let d = data.clone();
    let port = serve(Arc::new(move |a: &Asked| {
        if a.method == "POST" && a.body == "id=7&ok=1" {
            ranged(&d, a, None)
        } else {
            ("405 Method Not Allowed".into(), vec![], vec![])
        }
    }))
    .await;
    let url = format!("http://127.0.0.1:{port}/export");
    let h = RequestHeaders { post: Some("aWQ9NyZvaz0x".into()), ..Default::default() };
    let p = probe(&shared().client(), &url, &h, "test").await.unwrap();
    assert!(p.resumable);
    http::drop_kept(&url);
    let part = temp("form", port);
    let mut j = job(&url, data.len(), &part, 4, FileCheck::default());
    j.headers = h;
    http_download::run(shared(), j, Arc::new(Mutex::new(Vec::new())), Arc::new(Progress::default()), CancellationToken::new()).await.unwrap();
    assert!(std::fs::read(&part).unwrap() == *data);
    let _ = std::fs::remove_dir_all(part.parent().unwrap());
}
