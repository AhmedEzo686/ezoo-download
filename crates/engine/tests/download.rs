//! End-to-end: a local HTTP server with Range support, a slow region to force
//! dynamic splitting, then pause + resume. The result must be byte-identical.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use swiftget_engine::http::{build_client, probe, Progress, Shared};
use swiftget_engine::http_download::{self, HttpJob};
use swiftget_engine::limiter::SpeedLimiter;
use swiftget_engine::RequestHeaders;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

fn test_data(len: usize) -> Arc<Vec<u8>> {
    Arc::new((0..len).map(|i| (i * 31 % 251) as u8).collect())
}

async fn serve(data: Arc<Vec<u8>>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (sock, _) = listener.accept().await.unwrap();
            let data = data.clone();
            tokio::spawn(async move {
                let (r, mut w) = sock.into_split();
                let mut r = BufReader::new(r);
                let mut range: Option<(usize, usize)> = None;
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).await.unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    let l = line.to_ascii_lowercase();
                    if let Some(v) = l.strip_prefix("range: bytes=") {
                        let (a, b) = v.trim().split_once('-').unwrap();
                        let a: usize = a.parse().unwrap();
                        let b: usize = if b.is_empty() { data.len() - 1 } else { b.parse().unwrap() };
                        range = Some((a, b.min(data.len() - 1)));
                    }
                }
                let (a, b, head) = match range {
                    Some((a, b)) => (a, b, format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nContent-Disposition: attachment; filename=\"test file.bin\"\r\nConnection: close\r\n\r\n",
                        data.len(), b - a + 1)),
                    None => (0, data.len() - 1, format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", data.len())),
                };
                if w.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                for chunk in data[a..=b].chunks(8192) {
                    if w.write_all(chunk).await.is_err() {
                        return;
                    }
                    // the first part of the file is slow -> other connections split it
                    if a < data.len() / 8 {
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    } else {
                        tokio::time::sleep(Duration::from_millis(1)).await;
                    }
                }
            });
        }
    });
    port
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn segmented_download_with_pause_and_resume() {
    let data = test_data(4 * 1024 * 1024 + 123);
    let port = serve(data.clone()).await;
    let url = format!("http://127.0.0.1:{port}/files/test.bin");
    let shared = Arc::new(Shared::new(build_client().unwrap(), SpeedLimiter::new(0)));

    let p = probe(&shared.client(), &url, &RequestHeaders::default(), "test").await.unwrap();
    assert_eq!(p.total_size, Some(data.len() as u64));
    assert!(p.resumable);
    assert_eq!(p.file_name, "test file.bin");

    let dir = std::env::temp_dir().join(format!("swiftget-test-{port}"));
    std::fs::create_dir_all(&dir).unwrap();
    let part = dir.join("out.sgpart");
    let _ = std::fs::remove_file(&part);
    let job = HttpJob {
        url: url.clone(),
        mirrors: Vec::new(),
        headers: RequestHeaders::default(),
        user_agent: "test".into(),
        total_size: p.total_size,
        resumable: true,
        part_path: part.clone(),
        connections: 8,
        min_split: 64 * 1024,
        retries: 3,
        progress_base: 0,
        max_request: None,
        limiter: Arc::new(SpeedLimiter::new(0)),
        check: Default::default(),
    };
    let segs = Arc::new(Mutex::new(Vec::new()));
    let progress = Arc::new(Progress::default());

    // start, then pause once about a quarter is there
    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    let p2 = progress.clone();
    let quarter = data.len() as u64 / 4;
    tokio::spawn(async move {
        while p2.bytes.load(Ordering::Relaxed) < quarter {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        c2.cancel();
    });
    let first = http_download::run(shared.clone(), job.clone(), segs.clone(), progress.clone(), cancel).await;
    assert!(first.is_err(), "should have been paused");
    let after_pause = progress.bytes.load(Ordering::Relaxed);
    assert!(after_pause > 0 && after_pause < data.len() as u64);

    // resume with the saved segment table
    let saved = segs.lock().unwrap().clone();
    let segs = Arc::new(Mutex::new(saved));
    http_download::run(shared, job, segs.clone(), progress.clone(), CancellationToken::new())
        .await
        .unwrap();

    let out = std::fs::read(&part).unwrap();
    assert_eq!(out.len(), data.len());
    assert!(out == *data, "downloaded bytes differ from the source");
    // how far the file gets split depends on how fast the machine is
    assert!(!segs.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// YouTube style: each connection may only ask for a small piece per request.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn chunked_requests_with_32_connections() {
    let data = test_data(3 * 1024 * 1024 + 7);
    let port = serve(data.clone()).await;
    let url = format!("http://127.0.0.1:{port}/v.bin");
    let shared = Arc::new(Shared::new(build_client().unwrap(), SpeedLimiter::new(0)));
    let dir = std::env::temp_dir().join(format!("swiftget-chunk-{port}"));
    std::fs::create_dir_all(&dir).unwrap();
    let part = dir.join("v.sgpart");
    let job = HttpJob {
        url,
        mirrors: Vec::new(),
        headers: RequestHeaders::default(),
        user_agent: "test".into(),
        total_size: Some(data.len() as u64),
        resumable: true,
        part_path: part.clone(),
        connections: 32,
        min_split: 32 * 1024,
        retries: 3,
        progress_base: 0,
        max_request: Some(40 * 1024),
        limiter: Arc::new(SpeedLimiter::new(0)),
        check: Default::default(),
    };
    let segs = Arc::new(Mutex::new(Vec::new()));
    let progress = Arc::new(Progress::default());
    http_download::run(shared, job, segs, progress.clone(), CancellationToken::new()).await.unwrap();
    let out = std::fs::read(&part).unwrap();
    assert!(out == *data, "chunked download differs from the source");
    assert_eq!(progress.bytes.load(Ordering::Relaxed), data.len() as u64);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Like `serve`, but while `down` is set every connection is dropped at once,
/// and the first answers break off half way: a flaky internet line.
async fn serve_flaky(data: Arc<Vec<u8>>, down: Arc<std::sync::atomic::AtomicBool>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let served = Arc::new(std::sync::atomic::AtomicU32::new(0));
    tokio::spawn(async move {
        loop {
            let (sock, _) = listener.accept().await.unwrap();
            if down.load(Ordering::Relaxed) {
                drop(sock);
                continue;
            }
            let data = data.clone();
            let n = served.fetch_add(1, Ordering::Relaxed);
            tokio::spawn(async move {
                let (r, mut w) = sock.into_split();
                let mut r = BufReader::new(r);
                let mut range: Option<(usize, usize)> = None;
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).await.unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    let l = line.to_ascii_lowercase();
                    if let Some(v) = l.strip_prefix("range: bytes=") {
                        let (a, b) = v.trim().split_once('-').unwrap();
                        let a: usize = a.parse().unwrap();
                        let b: usize = if b.is_empty() { data.len() - 1 } else { b.parse().unwrap() };
                        range = Some((a, b.min(data.len() - 1)));
                    }
                }
                let (a, b) = range.unwrap_or((0, data.len() - 1));
                let head = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    data.len(),
                    b - a + 1
                );
                if w.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                let body = &data[a..=b];
                // the first requests lose the line after half of their part
                let cut = if n < 4 { body.len() / 2 } else { body.len() };
                for chunk in body[..cut].chunks(8192) {
                    if w.write_all(chunk).await.is_err() {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            });
        }
    });
    port
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn waits_through_a_long_outage_and_resumes() {
    let data = test_data(2 * 1024 * 1024 + 99);
    let down = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let port = serve_flaky(data.clone(), down.clone()).await;
    let url = format!("http://127.0.0.1:{port}/f.bin");
    let shared = Arc::new(Shared::new(build_client().unwrap(), SpeedLimiter::new(0)));
    let dir = std::env::temp_dir().join(format!("swiftget-flaky-{port}"));
    std::fs::create_dir_all(&dir).unwrap();
    let part = dir.join("out.sgpart");
    let job = HttpJob {
        url,
        mirrors: Vec::new(),
        headers: RequestHeaders::default(),
        user_agent: "test".into(),
        total_size: Some(data.len() as u64),
        resumable: true,
        part_path: part.clone(),
        connections: 4,
        min_split: 64 * 1024,
        // far fewer than the failures below: a dropped line must not use them up
        retries: 1,
        progress_base: 0,
        max_request: None,
        limiter: Arc::new(SpeedLimiter::new(0)),
        check: Default::default(),
    };
    let segs = Arc::new(Mutex::new(Vec::new()));
    let progress = Arc::new(Progress::default());

    // the line goes down once a bit is there, for longer than the old retries
    let (d2, p2) = (down.clone(), progress.clone());
    let watcher = tokio::spawn(async move {
        while p2.bytes.load(Ordering::Relaxed) < 200_000 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        d2.store(true, Ordering::Relaxed);
        let mut saw_waiting = false;
        for _ in 0..60 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            saw_waiting |= p2.waiting.load(Ordering::Relaxed);
        }
        d2.store(false, Ordering::Relaxed);
        saw_waiting
    });
    http_download::run(shared, job, segs, progress.clone(), CancellationToken::new())
        .await
        .expect("should wait for the connection and finish");
    assert!(watcher.await.unwrap(), "should have shown 'waiting for connection'");
    assert!(!progress.waiting.load(Ordering::Relaxed));
    let out = std::fs::read(&part).unwrap();
    assert!(out == *data, "downloaded bytes differ from the source");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn network_errors_are_told_apart() {
    use swiftget_engine::http::{http_status_of, is_network_error, HttpStatus, NetDrop};
    let drop: anyhow::Error = NetDrop("connection closed early").into();
    assert!(is_network_error(&drop));
    assert!(is_network_error(&drop.context("part 3")));
    let reset: anyhow::Error = std::io::Error::from(std::io::ErrorKind::ConnectionReset).into();
    assert!(is_network_error(&reset));
    let full: anyhow::Error = std::io::Error::from(std::io::ErrorKind::StorageFull).into();
    assert!(!is_network_error(&full));
    let gone: anyhow::Error = HttpStatus(410).into();
    assert!(!is_network_error(&gone));
    assert_eq!(http_status_of(&gone.context("x")), Some(410));
}

/// The folder changed in "Download File Info" while it was already
/// downloading (in the first folder), then stopped and resumed: the file in
/// the new folder must be the whole file, not a nearly empty one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn folder_changed_while_downloading() {
    let data = test_data(3 * 1024 * 1024 + 7);
    let port = serve(data.clone()).await;
    let url = format!("http://127.0.0.1:{port}/files/test.bin");
    let root = std::env::temp_dir().join(format!("ezoo-retarget-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (first, second) = (root.join("first"), root.join("second"));
    std::fs::create_dir_all(&first).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let id = mgr.add(swiftget_engine::NewDownload { url, save_dir: Some(first.clone()), start: true, ..Default::default() });
    // part of it is there
    for _ in 0..400 {
        if mgr.get(id).map(|v| v.downloaded > 256 * 1024).unwrap_or(false) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    mgr.pause(id);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let name = mgr.get(id).unwrap().file_name;
    mgr.retarget(id, &second, &name, None, None).unwrap();
    mgr.start(id);
    let mut status = swiftget_engine::Status::Queued;
    for _ in 0..1500 {
        status = mgr.get(id).unwrap().status;
        if matches!(status, swiftget_engine::Status::Completed | swiftget_engine::Status::Failed) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(status, swiftget_engine::Status::Completed, "{:?}", mgr.get(id).unwrap().error);
    let v = mgr.get(id).unwrap();
    assert!(v.save_path.starts_with(&second), "{:?}", v.save_path);
    let got = std::fs::read(&v.save_path).unwrap();
    assert_eq!(got.len(), data.len());
    assert!(got == *data, "the file in the new folder is not the downloaded file");
    mgr.remove(id, false);
    let _ = std::fs::remove_dir_all(&root);
}

/// The folder changed in "Download File Info" while it was already
/// downloading (in the first folder), then stopped and resumed: the file in
/// the new folder must be the whole file, not a nearly empty one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn folder_changed_while_running() {
    let data = test_data(3 * 1024 * 1024 + 7);
    let port = serve(data.clone()).await;
    let url = format!("http://127.0.0.1:{port}/files/test.bin");
    let root = std::env::temp_dir().join(format!("ezoo-retarget2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (first, second) = (root.join("first"), root.join("second"));
    std::fs::create_dir_all(&first).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let id = mgr.add(swiftget_engine::NewDownload { url, save_dir: Some(first.clone()), start: true, ..Default::default() });
    // part of it is there
    for _ in 0..400 {
        if mgr.get(id).map(|v| v.downloaded > 256 * 1024).unwrap_or(false) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let name = mgr.get(id).unwrap().file_name;
    mgr.retarget(id, &second, &name, None, None).unwrap();
    let mut status = swiftget_engine::Status::Queued;
    for _ in 0..1500 {
        status = mgr.get(id).unwrap().status;
        if matches!(status, swiftget_engine::Status::Completed | swiftget_engine::Status::Failed) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(status, swiftget_engine::Status::Completed, "{:?}", mgr.get(id).unwrap().error);
    let v = mgr.get(id).unwrap();
    assert!(v.save_path.starts_with(&second), "{:?}", v.save_path);
    let got = std::fs::read(&v.save_path).unwrap();
    assert_eq!(got.len(), data.len());
    assert!(got == *data, "the file in the new folder is not the downloaded file");
    mgr.remove(id, false);
    let _ = std::fs::remove_dir_all(&root);
}

/// A web server with a few files by path (Range supported, a bit slow).
async fn serve_files(files: Vec<(&'static str, Arc<Vec<u8>>)>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let files = Arc::new(files);
    tokio::spawn(async move {
        loop {
            let (sock, _) = listener.accept().await.unwrap();
            let files = files.clone();
            tokio::spawn(async move {
                let (r, mut w) = sock.into_split();
                let mut r = BufReader::new(r);
                let mut range: Option<(usize, Option<usize>)> = None;
                let mut path = String::new();
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).await.unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    if path.is_empty() {
                        path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                    }
                    let l = line.to_ascii_lowercase();
                    if let Some(v) = l.strip_prefix("range: bytes=") {
                        let (a, b) = v.trim().split_once('-').unwrap();
                        range = Some((a.parse().unwrap(), b.parse().ok()));
                    }
                }
                let Some((_, data)) = files.iter().find(|(p, _)| *p == path) else {
                    let _ = w.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                    return;
                };
                let (a, b, head) = match range {
                    Some((a, b)) => {
                        let b = b.unwrap_or(data.len() - 1).min(data.len() - 1);
                        (a, b, format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", data.len(), b - a + 1))
                    }
                    None => (0, data.len() - 1, format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", data.len())),
                };
                if w.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                for chunk in data[a..=b].chunks(16384) {
                    if w.write_all(chunk).await.is_err() {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(15)).await;
                }
            });
        }
    });
    port
}

/// Picture and sound in two files (a video site): the folder changed while
/// it downloads. The joined file in the new folder must have both.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn video_and_sound_folder_changed() {
    let (Ok(v), Ok(a)) = (std::fs::read(std::env::var("EZOO_TEST_VIDEO").unwrap_or_default()), std::fs::read(std::env::var("EZOO_TEST_AUDIO").unwrap_or_default())) else {
        return; // test media not given
    };
    let (vlen, alen) = (v.len(), a.len());
    let port = serve_files(vec![("/v.mp4", Arc::new(v)), ("/a.m4a", Arc::new(a))]).await;
    let root = std::env::temp_dir().join(format!("ezoo-retarget-av-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (first, second) = (root.join("first"), root.join("second"));
    std::fs::create_dir_all(&first).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let id = mgr.add(swiftget_engine::NewDownload {
        url: format!("http://127.0.0.1:{port}/v.mp4"),
        audio_url: Some(format!("http://127.0.0.1:{port}/a.m4a")),
        file_name: Some("clip.mp4".into()),
        save_dir: Some(first.clone()),
        early: true,
        start: true,
        ..Default::default()
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_ne!(mgr.get(id).unwrap().status, swiftget_engine::Status::Completed, "too fast for the test");
    mgr.pause(id);
    tokio::time::sleep(Duration::from_millis(300)).await;
    mgr.retarget(id, &second, "my clip.mp4", None, None).unwrap();
    mgr.start(id);
    let mut status = swiftget_engine::Status::Queued;
    for _ in 0..1500 {
        status = mgr.get(id).unwrap().status;
        if matches!(status, swiftget_engine::Status::Completed | swiftget_engine::Status::Failed) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(status, swiftget_engine::Status::Completed, "{:?}", mgr.get(id).unwrap().error);
    let saved = mgr.get(id).unwrap().save_path;
    assert!(saved.starts_with(&second), "{saved:?}");
    let size = std::fs::metadata(&saved).unwrap().len() as usize;
    assert!(size > vlen && size > alen, "joined file is {size} bytes (video {vlen}, sound {alen})");
    mgr.remove(id, false);
    let _ = std::fs::remove_dir_all(&root);
}

/// Options > connections changed while a file downloads: fewer, then more,
/// at once and without a restart; the file is still byte for byte right.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connections_changed_while_downloading() {
    let data = test_data(6 * 1024 * 1024 + 77);
    let port = serve(data.clone()).await;
    let url = format!("http://127.0.0.1:{port}/files/conns.bin");
    let shared = Arc::new(Shared::new(build_client().unwrap(), SpeedLimiter::new(0)));
    let p = probe(&shared.client(), &url, &RequestHeaders::default(), "test").await.unwrap();
    let dir = std::env::temp_dir().join(format!("swiftget-conns-{port}"));
    std::fs::create_dir_all(&dir).unwrap();
    let part = dir.join("out.sgpart");
    let _ = std::fs::remove_file(&part);
    let job = HttpJob {
        url,
        mirrors: Vec::new(),
        headers: RequestHeaders::default(),
        user_agent: "test".into(),
        total_size: p.total_size,
        resumable: true,
        part_path: part.clone(),
        connections: 8,
        min_split: 64 * 1024,
        retries: 3,
        progress_base: 0,
        max_request: None,
        limiter: Arc::new(SpeedLimiter::new(0)),
        check: Default::default(),
    };
    let segs = Arc::new(Mutex::new(Vec::new()));
    let progress = Arc::new(Progress::default());
    let p2 = progress.clone();
    let total = data.len() as u64;
    let changer = tokio::spawn(async move {
        let mut fewest = u32::MAX;
        let mut most = 0;
        // 8 -> 2 at a fifth of the file
        while p2.bytes.load(Ordering::Relaxed) < total / 5 {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        p2.want_connections.store(2, Ordering::Relaxed);
        for _ in 0..300 {
            tokio::time::sleep(Duration::from_millis(5)).await;
            fewest = fewest.min(p2.connections.load(Ordering::Relaxed));
            if p2.bytes.load(Ordering::Relaxed) > total / 2 {
                break;
            }
        }
        // then 16
        p2.want_connections.store(16, Ordering::Relaxed);
        for _ in 0..600 {
            tokio::time::sleep(Duration::from_millis(5)).await;
            most = most.max(p2.connections.load(Ordering::Relaxed));
        }
        (fewest, most)
    });
    http_download::run(shared, job, segs, progress.clone(), CancellationToken::new()).await.unwrap();
    let (fewest, most) = changer.await.unwrap();
    assert!(fewest <= 2, "fewer connections at once: {fewest}");
    assert!(most > 8, "more connections at once: {most}");
    assert_eq!(std::fs::read(&part).unwrap(), *data, "the file is right");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A link that expires: "/get" sends the browser on to "/file?t=N"; after
/// about a third of the file every old token answers 403. The download asks
/// "/get" again, checks that the new link is the same file and goes on.
async fn serve_expiring(data: Arc<Vec<u8>>, wrong_size_once: bool) -> u16 {
    use std::sync::atomic::{AtomicU64, AtomicUsize};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let token = Arc::new(AtomicU64::new(1));
    let sent = Arc::new(AtomicUsize::new(0));
    let wrong = Arc::new(std::sync::atomic::AtomicBool::new(wrong_size_once));
    tokio::spawn(async move {
        loop {
            let (sock, _) = listener.accept().await.unwrap();
            let (data, token, sent, wrong) = (data.clone(), token.clone(), sent.clone(), wrong.clone());
            tokio::spawn(async move {
                let (r, mut w) = sock.into_split();
                let mut r = BufReader::new(r);
                let (mut path, mut range) = (String::new(), None::<(usize, usize)>);
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).await.unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    if path.is_empty() {
                        path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                        let (a, b) = v.trim().split_once('-').unwrap();
                        let a: usize = a.parse().unwrap();
                        let b: usize = if b.is_empty() { data.len() - 1 } else { b.parse().unwrap() };
                        range = Some((a, b.min(data.len() - 1)));
                    }
                }
                if path == "/get" {
                    // a fresh link each time it is asked
                    let t = token.load(Ordering::SeqCst);
                    let head = format!("HTTP/1.1 302 Found\r\nLocation: /file?t={t}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    let _ = w.write_all(head.as_bytes()).await;
                    return;
                }
                let t: u64 = path.rsplit('=').next().and_then(|x| x.parse().ok()).unwrap_or(0);
                if t != token.load(Ordering::SeqCst) {
                    let _ = w.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                    return;
                }
                // the first new link once gives another (smaller) file
                let len = if t == 2 && wrong.swap(false, Ordering::SeqCst) { data.len() / 2 } else { data.len() };
                let (a, b) = range.unwrap_or((0, len - 1));
                let b = b.min(len - 1);
                let head = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{b}/{len}\r\nContent-Length: {}\r\nContent-Disposition: attachment; filename=\"exp.bin\"\r\nConnection: close\r\n\r\n",
                    b - a + 1
                );
                if w.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                for chunk in data[a..=b].chunks(8192) {
                    if t != token.load(Ordering::SeqCst) {
                        return; // expired while sending: the connection drops
                    }
                    if w.write_all(chunk).await.is_err() {
                        return;
                    }
                    // expire once, after a third of the file
                    if sent.fetch_add(chunk.len(), Ordering::SeqCst) + chunk.len() > data.len() / 3 && token.load(Ordering::SeqCst) == 1 {
                        token.store(2, Ordering::SeqCst);
                    }
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
            });
        }
    });
    port
}

async fn run_expiring(wrong_size_once: bool) {
    let data = test_data(3 * 1024 * 1024 + 11);
    let port = serve_expiring(data.clone(), wrong_size_once).await;
    let root = std::env::temp_dir().join(format!("ezoo-expire-{}-{port}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("out");
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let id = mgr.add(swiftget_engine::NewDownload {
        url: format!("http://127.0.0.1:{port}/get"),
        save_dir: Some(dir.clone()),
        start: true,
        ..Default::default()
    });
    let mut status = swiftget_engine::Status::Queued;
    for _ in 0..3000 {
        status = mgr.get(id).unwrap().status;
        if matches!(status, swiftget_engine::Status::Completed | swiftget_engine::Status::Failed) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(status, swiftget_engine::Status::Completed, "{:?}", mgr.get(id).unwrap().error);
    let v = mgr.get(id).unwrap();
    assert!(std::fs::read(&v.save_path).unwrap() == *data, "the file is right after the new link");
    mgr.remove(id, false);
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn expired_link_is_renewed() {
    run_expiring(false).await;
}

/// The first new link gives another file: nothing of it is written, the
/// next one (the right file) is used.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wrong_new_link_is_not_used() {
    run_expiring(true).await;
}

/// A busy server: after a third of the file every request gets "503" for a
/// while, and many answers break off half way. The download must finish by
/// itself (no "Resume" click), and the file must be right.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn busy_server_needs_no_resume_click() {
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
    let data = test_data(4 * 1024 * 1024 + 5);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let sent = Arc::new(AtomicUsize::new(0));
    // when the busy time ends (0 = not busy yet)
    let busy_until = Arc::new(AtomicU64::new(0));
    let was_busy = Arc::new(AtomicBool::new(false));
    let served = Arc::new(AtomicUsize::new(0));
    {
        let (data, sent, busy_until, was_busy, served) = (data.clone(), sent.clone(), busy_until.clone(), was_busy.clone(), served.clone());
        tokio::spawn(async move {
            let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
            loop {
                let (sock, _) = listener.accept().await.unwrap();
                let (data, sent, busy_until, was_busy, served) = (data.clone(), sent.clone(), busy_until.clone(), was_busy.clone(), served.clone());
                tokio::spawn(async move {
                    let (r, mut w) = sock.into_split();
                    let mut r = BufReader::new(r);
                    let mut range: Option<(usize, usize)> = None;
                    loop {
                        let mut line = String::new();
                        if r.read_line(&mut line).await.unwrap_or(0) == 0 || line.trim().is_empty() {
                            break;
                        }
                        if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                            let (a, b) = v.trim().split_once('-').unwrap();
                            let a: usize = a.parse().unwrap();
                            let b: usize = if b.is_empty() { data.len() - 1 } else { b.parse().unwrap() };
                            range = Some((a, b.min(data.len() - 1)));
                        }
                    }
                    let until = busy_until.load(Ordering::SeqCst);
                    if until != 0 && now() < until {
                        let _ = w.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                        return;
                    }
                    let n = served.fetch_add(1, Ordering::SeqCst);
                    let (a, b) = range.unwrap_or((0, data.len() - 1));
                    let head = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nContent-Disposition: attachment; filename=\"busy.bin\"\r\nConnection: close\r\n\r\n",
                        data.len(),
                        b - a + 1
                    );
                    if w.write_all(head.as_bytes()).await.is_err() {
                        return;
                    }
                    let body = &data[a..=b];
                    // every third answer breaks off half way
                    let cut = if n % 3 == 2 { body.len() / 2 } else { body.len() };
                    for chunk in body[..cut].chunks(8192) {
                        if busy_until.load(Ordering::SeqCst) > now() {
                            return; // busy now: the line drops
                        }
                        if w.write_all(chunk).await.is_err() {
                            return;
                        }
                        if sent.fetch_add(chunk.len(), Ordering::SeqCst) + chunk.len() > data.len() / 3 && !was_busy.swap(true, Ordering::SeqCst) {
                            busy_until.store(now() + 20_000, Ordering::SeqCst);
                        }
                        tokio::time::sleep(Duration::from_millis(1)).await;
                    }
                });
            }
        });
    }
    let root = std::env::temp_dir().join(format!("ezoo-busy-{}-{port}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("out");
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let id = mgr.add(swiftget_engine::NewDownload {
        url: format!("http://127.0.0.1:{port}/busy.bin"),
        save_dir: Some(dir.clone()),
        start: true,
        ..Default::default()
    });
    let mut status = swiftget_engine::Status::Queued;
    let mut saw_failed = false;
    for _ in 0..6000 {
        status = mgr.get(id).unwrap().status;
        if status == swiftget_engine::Status::Failed {
            saw_failed = true;
        }
        if status == swiftget_engine::Status::Completed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(was_busy.load(Ordering::SeqCst), "the server was busy for a while");
    assert!(!saw_failed, "it stopped and waited for a click: {:?}", mgr.get(id).unwrap().error);
    assert_eq!(status, swiftget_engine::Status::Completed, "{:?}", mgr.get(id).unwrap().error);
    let v = mgr.get(id).unwrap();
    assert!(std::fs::read(&v.save_path).unwrap() == *data, "the file is right");
    mgr.remove(id, false);
    let _ = std::fs::remove_dir_all(&root);
}

/// A server that takes some requests and never answers them (no headers, or
/// it stops sending): YouTube does this now and then. The download must not
/// sit at 0 waiting for ever: it asks again by itself and finishes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn silent_server_does_not_hold_the_download() {
    use std::sync::atomic::AtomicUsize;
    let data = test_data(3 * 1024 * 1024 + 3);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Arc::new(AtomicUsize::new(0));
    {
        let (data, asked) = (data.clone(), asked.clone());
        tokio::spawn(async move {
            loop {
                let (sock, _) = listener.accept().await.unwrap();
                let (data, asked) = (data.clone(), asked.clone());
                tokio::spawn(async move {
                    let (r, mut w) = sock.into_split();
                    let mut r = BufReader::new(r);
                    let mut range: Option<(usize, usize)> = None;
                    loop {
                        let mut line = String::new();
                        if r.read_line(&mut line).await.unwrap_or(0) == 0 || line.trim().is_empty() {
                            break;
                        }
                        if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                            let (a, b) = v.trim().split_once('-').unwrap();
                            let a: usize = a.parse().unwrap();
                            let b: usize = if b.is_empty() { data.len() - 1 } else { b.parse().unwrap() };
                            range = Some((a, b.min(data.len() - 1)));
                        }
                    }
                    let n = asked.fetch_add(1, Ordering::SeqCst);
                    // the very first request (the size check) and every fourth
                    // one: the connection stays open, nothing is ever sent
                    if n == 0 || n % 4 == 3 {
                        tokio::time::sleep(Duration::from_secs(3600)).await;
                        drop(w);
                        return;
                    }
                    let (a, b) = range.unwrap_or((0, data.len() - 1));
                    let head = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nContent-Disposition: attachment; filename=\"quiet.bin\"\r\nConnection: close\r\n\r\n",
                        data.len(),
                        b - a + 1
                    );
                    if w.write_all(head.as_bytes()).await.is_err() {
                        return;
                    }
                    let body = &data[a..=b];
                    // every fifth answer stops half way and then keeps quiet
                    let quiet_after = if n % 5 == 4 { body.len() / 2 } else { body.len() };
                    for chunk in body[..quiet_after].chunks(8192) {
                        if w.write_all(chunk).await.is_err() {
                            return;
                        }
                        tokio::time::sleep(Duration::from_millis(1)).await;
                    }
                    if quiet_after < body.len() {
                        tokio::time::sleep(Duration::from_secs(3600)).await;
                    }
                });
            }
        });
    }
    let root = std::env::temp_dir().join(format!("ezoo-quiet-{}-{port}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("out");
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let mut s = mgr.settings();
    s.connections = 8;
    mgr.set_settings(s).unwrap();
    let id = mgr.add(swiftget_engine::NewDownload {
        url: format!("http://127.0.0.1:{port}/quiet.bin"),
        save_dir: Some(dir.clone()),
        start: true,
        ..Default::default()
    });
    let mut status = swiftget_engine::Status::Queued;
    let mut saw_failed = false;
    // a little over two minutes at most
    for _ in 0..7000 {
        status = mgr.get(id).unwrap().status;
        saw_failed |= status == swiftget_engine::Status::Failed;
        if status == swiftget_engine::Status::Completed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!saw_failed, "it stopped: {:?}", mgr.get(id).unwrap().error);
    assert_eq!(status, swiftget_engine::Status::Completed, "{:?}", mgr.get(id).unwrap().error);
    let v = mgr.get(id).unwrap();
    assert!(std::fs::read(&v.save_path).unwrap() == *data, "the file is right");
    mgr.remove(id, false);
    let _ = std::fs::remove_dir_all(&root);
}

/// HLS: the list address sends the player on to another folder (relative
/// addresses are relative to that one), and the parts are byte ranges of one
/// file with an init part (#EXT-X-MAP / #EXT-X-BYTERANGE).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn hls_byte_ranges_after_a_redirect() {
    let media = test_data(300_000);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    {
        let media = media.clone();
        tokio::spawn(async move {
            loop {
                let (sock, _) = listener.accept().await.unwrap();
                let media = media.clone();
                tokio::spawn(async move {
                    let (r, mut w) = sock.into_split();
                    let mut r = BufReader::new(r);
                    let (mut path, mut range) = (String::new(), None::<(usize, usize)>);
                    loop {
                        let mut line = String::new();
                        if r.read_line(&mut line).await.unwrap_or(0) == 0 || line.trim().is_empty() {
                            break;
                        }
                        if path.is_empty() {
                            path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                        }
                        if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                            let (a, b) = v.trim().split_once('-').unwrap();
                            range = Some((a.parse().unwrap(), b.parse().unwrap()));
                        }
                    }
                    let send = |status: &str, body: &[u8], extra: String| {
                        let mut v = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n", body.len()).into_bytes();
                        v.extend_from_slice(body);
                        v
                    };
                    let out = match path.as_str() {
                        "/watch/list.m3u8" => send("302 Found", b"", "Location: /cdn/v1/master.m3u8\r\n".into()),
                        "/cdn/v1/master.m3u8" => send("200 OK", b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=900000\nhd/index.m3u8\n", String::new()),
                        "/cdn/v1/hd/index.m3u8" => send(
                            "200 OK",
                            b"#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-MAP:URI=\"all.mp4\",BYTERANGE=\"1000@0\"\n#EXTINF:6,\n#EXT-X-BYTERANGE:99000@1000\nall.mp4\n#EXTINF:6,\n#EXT-X-BYTERANGE:100000\nall.mp4\n#EXTINF:6,\n#EXT-X-BYTERANGE:100000\nall.mp4\n#EXT-X-ENDLIST\n",
                            String::new(),
                        ),
                        "/cdn/v1/hd/all.mp4" => match range {
                            Some((a, b)) => send("206 Partial Content", &media[a..=b], format!("Content-Range: bytes {a}-{b}/{}\r\n", media.len())),
                            None => send("200 OK", &media, String::new()),
                        },
                        _ => send("404 Not Found", b"", String::new()),
                    };
                    let _ = w.write_all(&out).await;
                });
            }
        });
    }
    let dir = std::env::temp_dir().join(format!("ezoo-hls-range-{port}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let job = swiftget_engine::hls::HlsJob {
        url: format!("http://127.0.0.1:{port}/watch/list.m3u8"),
        headers: RequestHeaders::default(),
        user_agent: "test".into(),
        output: dir.join("out.mp4"),
        temp_dir: dir.join("parts"),
        connections: 3,
        retries: 2,
        limiter: Arc::new(SpeedLimiter::new(0)),
        clip: None,
    };
    let shared = Arc::new(Shared::new(build_client().unwrap(), SpeedLimiter::new(0)));
    swiftget_engine::hls::run(shared, job, Arc::new(Progress::default()), CancellationToken::new()).await.unwrap();
    let got = std::fs::read(dir.join("out.mp4")).unwrap();
    assert!(got == *media, "the stream put together is the file ({} of {} bytes)", got.len(), media.len());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server for the version tests: `version` picks the file (and its ETag);
/// `ranges` false = it ignores byte ranges (always the whole file, 200) but
/// still says "Accept-Ranges: bytes".
async fn serve_versions(files: Arc<Vec<Arc<Vec<u8>>>>, version: Arc<std::sync::atomic::AtomicUsize>, ranges: bool) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (sock, _) = listener.accept().await.unwrap();
            let (files, version) = (files.clone(), version.clone());
            tokio::spawn(async move {
                let (r, mut w) = sock.into_split();
                let mut r = BufReader::new(r);
                let mut range: Option<(usize, Option<usize>)> = None;
                loop {
                    let mut line = String::new();
                    if r.read_line(&mut line).await.unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                        let (a, b) = v.trim().split_once('-').unwrap();
                        range = Some((a.parse().unwrap(), b.parse().ok()));
                    }
                }
                let v = version.load(Ordering::SeqCst);
                let data = files[v].clone();
                let (a, b, head) = match range.filter(|_| ranges) {
                    Some((a, b)) => {
                        let b = b.unwrap_or(data.len() - 1).min(data.len() - 1);
                        (a, b, format!(
                            "HTTP/1.1 206 Partial Content\r\nETag: \"v{v}\"\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nContent-Disposition: attachment; filename=\"ver.bin\"\r\nConnection: close\r\n\r\n",
                            data.len(), b - a + 1))
                    }
                    None => (0, data.len() - 1, format!(
                        "HTTP/1.1 200 OK\r\nETag: \"v{v}\"\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nContent-Disposition: attachment; filename=\"ver.bin\"\r\nConnection: close\r\n\r\n",
                        data.len())),
                };
                if w.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                for chunk in data[a..=b].chunks(8192) {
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

/// "Accept-Ranges: bytes", but the range asked for is not honoured (the
/// whole file, HTTP 200): no resume, one connection, and the file is right.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn range_ignored_means_one_connection() {
    let data = test_data(700_000);
    let files = Arc::new(vec![data.clone()]);
    let port = serve_versions(files, Arc::new(std::sync::atomic::AtomicUsize::new(0)), false).await;
    let shared = Shared::new(build_client().unwrap(), SpeedLimiter::new(0));
    let p = probe(&shared.client(), &format!("http://127.0.0.1:{port}/ver.bin"), &RequestHeaders::default(), "test").await.unwrap();
    assert!(!p.resumable, "a range that was not honoured is no resume");
    assert_eq!(p.total_size, Some(data.len() as u64));
    let root = std::env::temp_dir().join(format!("ezoo-norange-{}-{port}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("out")).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let id = mgr.add(swiftget_engine::NewDownload { url: format!("http://127.0.0.1:{port}/ver.bin"), save_dir: Some(root.join("out")), start: true, ..Default::default() });
    let mut status = swiftget_engine::Status::Queued;
    for _ in 0..1500 {
        status = mgr.get(id).unwrap().status;
        if matches!(status, swiftget_engine::Status::Completed | swiftget_engine::Status::Failed) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(status, swiftget_engine::Status::Completed, "{:?}", mgr.get(id).unwrap().error);
    assert!(std::fs::read(mgr.get(id).unwrap().save_path).unwrap() == *data);
    mgr.remove(id, false);
    let _ = std::fs::remove_dir_all(&root);
}

/// The file changed on the server while the download was paused (the same
/// size, another ETag): it starts again, and the file is the new one only
/// (never half old, half new).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn file_changed_on_the_server_starts_again() {
    let old = test_data(2 * 1024 * 1024);
    let new: Arc<Vec<u8>> = Arc::new(old.iter().map(|b| b.wrapping_add(7)).collect());
    let files = Arc::new(vec![old.clone(), new.clone()]);
    let version = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let port = serve_versions(files, version.clone(), true).await;
    let root = std::env::temp_dir().join(format!("ezoo-etag-{}-{port}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("out")).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let id = mgr.add(swiftget_engine::NewDownload { url: format!("http://127.0.0.1:{port}/ver.bin"), save_dir: Some(root.join("out")), start: true, ..Default::default() });
    for _ in 0..500 {
        if mgr.get(id).map(|v| v.downloaded > 300 * 1024).unwrap_or(false) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    mgr.pause(id);
    for _ in 0..200 {
        if mgr.get(id).unwrap().status == swiftget_engine::Status::Paused {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(mgr.get(id).unwrap().downloaded > 0);
    version.store(1, Ordering::SeqCst);
    mgr.start(id);
    let mut status = swiftget_engine::Status::Queued;
    for _ in 0..2000 {
        status = mgr.get(id).unwrap().status;
        if matches!(status, swiftget_engine::Status::Completed | swiftget_engine::Status::Failed) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(status, swiftget_engine::Status::Completed, "{:?}", mgr.get(id).unwrap().error);
    let got = std::fs::read(mgr.get(id).unwrap().save_path).unwrap();
    assert!(got == *new, "the file is the new version only");
    mgr.remove(id, false);
    let _ = std::fs::remove_dir_all(&root);
}

/// A download that failed before it wrote anything is removed, and the same
/// file is added again at once: cleaning up the old one must not take the
/// new one's file away (it went on into nothing and was gone at 100 %).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn removing_an_old_download_leaves_the_new_ones_file() {
    let data: Arc<Vec<u8>> = Arc::new((0..2_000_000u32).map(|i| (i % 251) as u8).collect());
    let port = serve_files(vec![("/big.bin", data.clone())]).await;
    let root = std::env::temp_dir().join(format!("ezoo-same-name-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("dl");
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    // the first try fails at once (nothing answers there)
    let old = mgr.add(swiftget_engine::NewDownload {
        url: "http://127.0.0.1:9/big.bin".into(),
        file_name: Some("big.bin".into()),
        save_dir: Some(dir.clone()),
        start: true,
        ..Default::default()
    });
    for _ in 0..500 {
        if mgr.get(old).map(|v| v.status == swiftget_engine::Status::Failed).unwrap_or(false) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    mgr.remove(old, false);
    let new = mgr.add(swiftget_engine::NewDownload {
        url: format!("http://127.0.0.1:{port}/big.bin"),
        file_name: Some("big.bin".into()),
        save_dir: Some(dir.clone()),
        connections: Some(1),
        start: true,
        ..Default::default()
    });
    assert_eq!(mgr.get(new).unwrap().file_name, "big.bin");
    let mut status = swiftget_engine::Status::Queued;
    for _ in 0..1500 {
        status = mgr.get(new).unwrap().status;
        if matches!(status, swiftget_engine::Status::Completed | swiftget_engine::Status::Failed) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(status, swiftget_engine::Status::Completed, "{:?}", mgr.get(new).unwrap().error);
    assert!(std::fs::read(dir.join("big.bin")).unwrap() == *data);
    let _ = std::fs::remove_dir_all(&root);
}

/// A site that takes only 4 connections at a time and answers "too many
/// requests" (HTTP 429) to the others: the download goes on with fewer
/// connections and finishes, without an error, and the site's next
/// downloads start with that many.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_site_that_allows_fewer_connections() {
    use std::sync::atomic::AtomicUsize;
    let data: Arc<Vec<u8>> = Arc::new((0..6_000_000u32).map(|i| (i % 253) as u8).collect());
    let open = Arc::new(AtomicUsize::new(0));
    let refused = Arc::new(AtomicUsize::new(0));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    {
        let (data, open, refused) = (data.clone(), open.clone(), refused.clone());
        tokio::spawn(async move {
            loop {
                let (sock, _) = listener.accept().await.unwrap();
                let (data, open, refused) = (data.clone(), open.clone(), refused.clone());
                tokio::spawn(async move {
                    let (r, mut w) = sock.into_split();
                    let mut r = BufReader::new(r);
                    let mut range: Option<(usize, Option<usize>)> = None;
                    loop {
                        let mut line = String::new();
                        if r.read_line(&mut line).await.unwrap_or(0) == 0 || line.trim().is_empty() {
                            break;
                        }
                        if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                            let (a, b) = v.trim().split_once('-').unwrap();
                            range = Some((a.parse().unwrap(), b.parse().ok()));
                        }
                    }
                    if open.fetch_add(1, Ordering::SeqCst) >= 4 {
                        open.fetch_sub(1, Ordering::SeqCst);
                        refused.fetch_add(1, Ordering::SeqCst);
                        let _ = w.write_all(b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                        return;
                    }
                    let (a, b) = match range {
                        Some((a, b)) => (a, b.unwrap_or(data.len() - 1).min(data.len() - 1)),
                        None => (0, data.len() - 1),
                    };
                    let head = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len(),
                        b - a + 1
                    );
                    if w.write_all(head.as_bytes()).await.is_ok() {
                        for chunk in data[a..=b].chunks(32768) {
                            if w.write_all(chunk).await.is_err() {
                                break;
                            }
                            tokio::time::sleep(Duration::from_millis(5)).await;
                        }
                    }
                    open.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
    }
    let root = std::env::temp_dir().join(format!("ezoo-429-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let url = format!("http://127.0.0.1:{port}/big.bin");
    let id = mgr.add(swiftget_engine::NewDownload {
        url: url.clone(),
        save_dir: Some(root.join("dl")),
        connections: Some(16),
        start: true,
        ..Default::default()
    });
    let mut errors = std::collections::HashSet::new();
    let mut status = swiftget_engine::Status::Queued;
    for _ in 0..3000 {
        let v = mgr.get(id).unwrap();
        status = v.status;
        if let Some(e) = v.error {
            errors.insert(e);
        }
        if matches!(status, swiftget_engine::Status::Completed | swiftget_engine::Status::Failed) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(status, swiftget_engine::Status::Completed, "{errors:?}");
    assert!(errors.is_empty(), "no error was shown: {errors:?}");
    assert!(refused.load(Ordering::SeqCst) > 0, "the site did refuse some");
    let got = std::fs::read(mgr.get(id).unwrap().save_path).unwrap();
    assert!(got == *data);
    let learned = swiftget_engine::http_download::learned_limit(&url).unwrap();
    assert!(learned <= 8, "the site's next downloads start with fewer: {learned}");
    let _ = std::fs::remove_dir_all(&root);
}

/// A site that takes only 4 connections at a time and answers "forbidden"
/// (HTTP 403, as pixeldrain does) to the others: not an expired link. The
/// download goes on with fewer connections and finishes, without an error.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_site_that_forbids_extra_connections() {
    use std::sync::atomic::AtomicUsize;
    let data: Arc<Vec<u8>> = Arc::new((0..6_000_000u32).map(|i| (i % 253) as u8).collect());
    let open = Arc::new(AtomicUsize::new(0));
    let refused = Arc::new(AtomicUsize::new(0));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    {
        let (data, open, refused) = (data.clone(), open.clone(), refused.clone());
        tokio::spawn(async move {
            loop {
                let (sock, _) = listener.accept().await.unwrap();
                let (data, open, refused) = (data.clone(), open.clone(), refused.clone());
                tokio::spawn(async move {
                    let (r, mut w) = sock.into_split();
                    let mut r = BufReader::new(r);
                    let mut range: Option<(usize, Option<usize>)> = None;
                    loop {
                        let mut line = String::new();
                        if r.read_line(&mut line).await.unwrap_or(0) == 0 || line.trim().is_empty() {
                            break;
                        }
                        if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                            let (a, b) = v.trim().split_once('-').unwrap();
                            range = Some((a.parse().unwrap(), b.parse().ok()));
                        }
                    }
                    if open.fetch_add(1, Ordering::SeqCst) >= 4 {
                        open.fetch_sub(1, Ordering::SeqCst);
                        refused.fetch_add(1, Ordering::SeqCst);
                        let _ = w.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                        return;
                    }
                    let (a, b) = match range {
                        Some((a, b)) => (a, b.unwrap_or(data.len() - 1).min(data.len() - 1)),
                        None => (0, data.len() - 1),
                    };
                    let head = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len(),
                        b - a + 1
                    );
                    if w.write_all(head.as_bytes()).await.is_ok() {
                        for chunk in data[a..=b].chunks(32768) {
                            if w.write_all(chunk).await.is_err() {
                                break;
                            }
                            tokio::time::sleep(Duration::from_millis(5)).await;
                        }
                    }
                    open.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
    }
    let root = std::env::temp_dir().join(format!("ezoo-403-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let url = format!("http://localhost:{port}/big.bin");
    let id = mgr.add(swiftget_engine::NewDownload {
        url: url.clone(),
        save_dir: Some(root.join("dl")),
        connections: Some(16),
        start: true,
        ..Default::default()
    });
    let mut errors = std::collections::HashSet::new();
    let mut status = swiftget_engine::Status::Queued;
    for _ in 0..3000 {
        let v = mgr.get(id).unwrap();
        status = v.status;
        if let Some(e) = v.error {
            errors.insert(e);
        }
        if matches!(status, swiftget_engine::Status::Completed | swiftget_engine::Status::Failed) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(status, swiftget_engine::Status::Completed, "{errors:?}");
    assert!(errors.is_empty(), "no error was shown: {errors:?}");
    assert!(refused.load(Ordering::SeqCst) > 0, "the site did refuse some");
    let got = std::fs::read(mgr.get(id).unwrap().save_path).unwrap();
    assert!(got == *data);
    let learned = swiftget_engine::http_download::learned_limit(&url).unwrap();
    assert!(learned <= 8, "the site's next downloads start with fewer: {learned}");
    let _ = std::fs::remove_dir_all(&root);
}

/// A site that cuts off connections when more than 4 are open (it answers
/// them, then drops them after a little): the download goes on with fewer
/// connections and finishes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_site_that_drops_extra_connections() {
    use std::sync::atomic::AtomicUsize;
    let data: Arc<Vec<u8>> = Arc::new((0..8_000_000u32).map(|i| (i % 249) as u8).collect());
    let open = Arc::new(AtomicUsize::new(0));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    {
        let (data, open) = (data.clone(), open.clone());
        tokio::spawn(async move {
            loop {
                let (sock, _) = listener.accept().await.unwrap();
                let (data, open) = (data.clone(), open.clone());
                tokio::spawn(async move {
                    let (r, mut w) = sock.into_split();
                    let mut r = BufReader::new(r);
                    let mut range: Option<(usize, Option<usize>)> = None;
                    loop {
                        let mut line = String::new();
                        if r.read_line(&mut line).await.unwrap_or(0) == 0 || line.trim().is_empty() {
                            break;
                        }
                        if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                            let (a, b) = v.trim().split_once('-').unwrap();
                            range = Some((a.parse().unwrap(), b.parse().ok()));
                        }
                    }
                    let extra = open.fetch_add(1, Ordering::SeqCst) >= 4;
                    let (a, b) = match range {
                        Some((a, b)) => (a, b.unwrap_or(data.len() - 1).min(data.len() - 1)),
                        None => (0, data.len() - 1),
                    };
                    let head = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len(),
                        b - a + 1
                    );
                    if w.write_all(head.as_bytes()).await.is_ok() {
                        for (n, chunk) in data[a..=b].chunks(32768).enumerate() {
                            // one too many: cut off after a little
                            if extra && n >= 2 {
                                break;
                            }
                            if w.write_all(chunk).await.is_err() {
                                break;
                            }
                            tokio::time::sleep(Duration::from_millis(4)).await;
                        }
                    }
                    open.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
    }
    let root = std::env::temp_dir().join(format!("ezoo-drops-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let id = mgr.add(swiftget_engine::NewDownload {
        url: format!("http://127.0.0.1:{port}/f.bin"),
        save_dir: Some(root.join("dl")),
        connections: Some(16),
        start: true,
        ..Default::default()
    });
    let mut status = swiftget_engine::Status::Queued;
    for _ in 0..4000 {
        status = mgr.get(id).unwrap().status;
        if matches!(status, swiftget_engine::Status::Completed | swiftget_engine::Status::Failed) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(status, swiftget_engine::Status::Completed, "{:?}", mgr.get(id).unwrap().error);
    assert!(std::fs::read(mgr.get(id).unwrap().save_path).unwrap() == *data);
    let _ = std::fs::remove_dir_all(&root);
}

/// The last part goes to a connection that brings almost nothing (the server
/// keeps it alive, so it never times out): the download must not stand at
/// 90-99 % for ever. The trickle happens once; a new connection is fast.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_slow_last_connection_does_not_hold_the_end() {
    let data = test_data(3 * 1024 * 1024);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let trickled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    {
        let data = data.clone();
        tokio::spawn(async move {
            loop {
                let (sock, _) = listener.accept().await.unwrap();
                let (data, trickled) = (data.clone(), trickled.clone());
                tokio::spawn(async move {
                    let (r, mut w) = sock.into_split();
                    let mut r = BufReader::new(r);
                    let mut range = (0usize, data.len() - 1);
                    loop {
                        let mut line = String::new();
                        if r.read_line(&mut line).await.unwrap_or(0) == 0 || line.trim().is_empty() {
                            break;
                        }
                        if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                            let (a, b) = v.trim().split_once('-').unwrap();
                            let b = if b.is_empty() { data.len() - 1 } else { b.parse().unwrap() };
                            range = (a.parse().unwrap(), b.min(data.len() - 1));
                        }
                    }
                    let (a, b) = range;
                    let head = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len(),
                        b - a + 1
                    );
                    if w.write_all(head.as_bytes()).await.is_err() {
                        return;
                    }
                    // the first request for the last part: a trickle
                    let slow = a >= data.len() * 3 / 4 && !trickled.swap(true, Ordering::Relaxed);
                    for chunk in data[a..=b].chunks(if slow { 512 } else { 16384 }) {
                        if w.write_all(chunk).await.is_err() {
                            return;
                        }
                        tokio::time::sleep(Duration::from_millis(if slow { 1000 } else { 2 })).await;
                    }
                });
            }
        });
    }
    let url = format!("http://127.0.0.1:{port}/slow-end.bin");
    let dir = std::env::temp_dir().join(format!("swiftget-slowend-{port}"));
    std::fs::create_dir_all(&dir).unwrap();
    let part = dir.join("out.sgpart");
    let job = HttpJob {
        url,
        mirrors: Vec::new(),
        headers: RequestHeaders::default(),
        user_agent: "test".into(),
        total_size: Some(data.len() as u64),
        resumable: true,
        part_path: part.clone(),
        connections: 4,
        min_split: 256 * 1024,
        retries: 3,
        progress_base: 0,
        max_request: None,
        limiter: Arc::new(SpeedLimiter::new(0)),
        check: Default::default(),
    };
    let shared = Arc::new(Shared::new(build_client().unwrap(), SpeedLimiter::new(0)));
    let started = std::time::Instant::now();
    let (segs, progress) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Progress::default()));
    if std::env::var_os("SLOWEND_DEBUG").is_some() {
        let (segs, progress) = (segs.clone(), progress.clone());
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(4)).await;
                let t: Vec<String> = segs.lock().unwrap().iter().map(|s: &swiftget_engine::segments::Segment| format!("{}..{}..{}{}", s.start, s.pos, s.end, if s.active { "*" } else { "" })).collect();
                eprintln!("{} conns={} {:?}", progress.bytes.load(Ordering::Relaxed), progress.connections.load(Ordering::Relaxed), t);
            }
        });
    }
    let run = http_download::run(shared, job, segs, progress, CancellationToken::new());
    tokio::time::timeout(Duration::from_secs(60), run).await.expect("held at the end").unwrap();
    assert!(started.elapsed() < Duration::from_secs(45), "took {:?}", started.elapsed());
    assert!(std::fs::read(&part).unwrap() == *data);
    let _ = std::fs::remove_dir_all(&dir);
}

/// "Replace it": the old file stays until the new one is complete, then the
/// new one takes its name (no "(1)"). And removing an old finished download
/// "with its file" never deletes a newer file that took the same place.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn replace_keeps_the_old_file_until_the_new_one_is_done() {
    let data: Arc<Vec<u8>> = Arc::new((0..500_000u32).map(|i| (i % 249) as u8).collect());
    let port = serve_files(vec![("/f.bin", data.clone())]).await;
    let root = std::env::temp_dir().join(format!("ezoo-replace-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("dl");
    std::fs::create_dir_all(&dir).unwrap();
    let mgr = swiftget_engine::Manager::new(tokio::runtime::Handle::current(), root.join("app")).unwrap();
    let wait = |id| {
        let mgr = mgr.clone();
        async move {
            for _ in 0..1500 {
                let s = mgr.get(id).unwrap().status;
                if matches!(s, swiftget_engine::Status::Completed | swiftget_engine::Status::Failed) {
                    return s;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            swiftget_engine::Status::Failed
        }
    };
    let first = mgr.add(swiftget_engine::NewDownload {
        url: format!("http://127.0.0.1:{port}/f.bin"),
        file_name: Some("f.bin".into()),
        save_dir: Some(dir.clone()),
        start: true,
        ..Default::default()
    });
    assert_eq!(wait(first).await, swiftget_engine::Status::Completed);
    // the user's own older file of that name
    std::fs::write(dir.join("f.bin"), b"old").unwrap();
    let new = mgr.add(swiftget_engine::NewDownload {
        url: format!("http://127.0.0.1:{port}/f.bin"),
        file_name: Some("f.bin".into()),
        save_dir: Some(dir.clone()),
        replace: true,
        start: false,
        ..Default::default()
    });
    assert_eq!(mgr.get(new).unwrap().file_name, "f.bin");
    assert_eq!(std::fs::read(dir.join("f.bin")).unwrap(), b"old", "not touched before it is complete");
    mgr.start(new);
    assert_eq!(wait(new).await, swiftget_engine::Status::Completed);
    assert_eq!(mgr.get(new).unwrap().file_name, "f.bin");
    assert!(std::fs::read(dir.join("f.bin")).unwrap() == *data);
    // the first download, removed "with its file": its file was replaced
    // since, by the new download's own: it stays
    std::fs::write(dir.join("f.bin"), b"newer and different").unwrap();
    mgr.remove(first, true);
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert!(dir.join("f.bin").exists(), "a newer file at the same place is never deleted");
    let _ = std::fs::remove_dir_all(&root);
}

/// A server that never says the size: it answers without a length and
/// closes. With `more`, the file goes on past what it sent (asked for
/// with a range from there); without, that was the whole file (416).
async fn serve_sizeless(more: bool) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else { return };
            tokio::spawn(async move {
                let (r, mut w) = sock.into_split();
                let mut r = BufReader::new(r);
                let mut range = String::new();
                let mut line = String::new();
                loop {
                    line.clear();
                    if r.read_line(&mut line).await.unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    let l = line.to_ascii_lowercase();
                    if l.starts_with("range:") {
                        range = l;
                    }
                }
                let resp = if range.contains("bytes=5-") {
                    if more {
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 5-10/11\r\nContent-Length: 6\r\nConnection: close\r\n\r\n world".to_string()
                    } else {
                        "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */5\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                    }
                } else {
                    // no length, no range taken: the stream just ends
                    "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nhello".to_string()
                };
                let _ = w.write_all(resp.as_bytes()).await;
            });
        }
    });
    port
}

fn sizeless_job(url: &str, part: &std::path::Path) -> HttpJob {
    HttpJob {
        url: url.to_string(),
        mirrors: Vec::new(),
        headers: RequestHeaders::default(),
        user_agent: "test".into(),
        total_size: None,
        resumable: false,
        part_path: part.to_path_buf(),
        connections: 1,
        min_split: 64 * 1024,
        retries: 2,
        progress_base: 0,
        max_request: None,
        limiter: Arc::new(SpeedLimiter::new(0)),
        check: Default::default(),
    }
}

/// A sizeless answer cut short is a failure, not a complete file: the
/// bytes that arrived stay, and nothing is taken for the delayed rest.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sizeless_answer_cut_short_is_not_complete() {
    let dir = std::env::temp_dir().join(format!("ezoo-sizeless-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let shared = Arc::new(Shared::new(build_client().unwrap(), SpeedLimiter::new(0)));

    // the file goes on past the end of the stream: cut short
    let port = serve_sizeless(true).await;
    let part = dir.join("cut.bin");
    let _ = std::fs::remove_file(&part);
    let e = http_download::run(
        shared.clone(),
        sizeless_job(&format!("http://127.0.0.1:{port}/f.bin"), &part),
        Arc::new(Mutex::new(Vec::new())),
        Arc::new(Progress::default()),
        CancellationToken::new(),
    )
    .await
    .unwrap_err();
    assert!(format!("{e:#}").contains("cut short"), "{e:#}");
    assert_eq!(std::fs::read(&part).unwrap(), b"hello", "what arrived is kept");

    // the stream really was the whole file (416 past its end): complete
    let port = serve_sizeless(false).await;
    let part = dir.join("whole.bin");
    let _ = std::fs::remove_file(&part);
    http_download::run(
        shared,
        sizeless_job(&format!("http://127.0.0.1:{port}/f.bin"), &part),
        Arc::new(Mutex::new(Vec::new())),
        Arc::new(Progress::default()),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(std::fs::read(&part).unwrap(), b"hello");
    let _ = std::fs::remove_dir_all(&dir);
}
