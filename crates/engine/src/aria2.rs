//! aria2's JSON-RPC, so the programs made for aria2 (AriaNg, its
//! browser add-ons, NAS dashboards, scripts) can hand their downloads
//! to this program unchanged: `POST /jsonrpc` on 127.0.0.1 only, every
//! call carrying the secret as its first parameter ("token:<secret>").
//! A download added this way is an ordinary download of the Manager
//! (its category, folder, queue and notices apply), and keeps its GID
//! across a restart (the GID is the download's id, in hex).

use crate::manager::Manager;
use crate::model::{DownloadView, NewDownload};
use anyhow::bail;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

struct RpcErr(i64, String);

type RpcResult = Result<Value, RpcErr>;

fn err(code: i64, msg: &str) -> RpcErr {
    RpcErr(code, msg.to_string())
}

fn gid_of(id: u64) -> String {
    format!("{id:016x}")
}

fn id_of(gid: &str) -> Option<u64> {
    u64::from_str_radix(gid.trim(), 16).ok()
}

/// Start the RPC server on 127.0.0.1:`port`. The returned handle stops
/// it (dropping the Manager stops it too: the tasks hold it).
pub fn spawn(mgr: Arc<Manager>, port: u16, secret: String) -> tokio::task::AbortHandle {
    tokio::spawn(async move {
        let listener = match TcpListener::bind(("127.0.0.1", port)).await {
            Ok(l) => l,
            Err(e) => {
                eprintln!("aria2 RPC could not start on port {port}: {e}");
                return;
            }
        };
        loop {
            let Ok((stream, _)) = listener.accept().await else { continue };
            let (mgr, secret) = (mgr.clone(), secret.clone());
            tokio::spawn(async move {
                let _ = handle_conn(stream, &mgr, &secret).await;
            });
        }
    })
    .abort_handle()
}

async fn handle_conn(mut stream: TcpStream, mgr: &Arc<Manager>, secret: &str) -> anyhow::Result<()> {
    // headers first (at most 64 KB), then the body its length announces
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let head_end = loop {
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
        if buf.len() > 64 * 1024 {
            bail!("headers too big");
        }
        match tokio::time::timeout(Duration::from_secs(30), stream.read(&mut chunk)).await {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => return Ok(()),
            Ok(Ok(n)) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or_default().to_string();
    let mut content_length = 0usize;
    for l in lines {
        if let Some(v) = l.to_ascii_lowercase().strip_prefix("content-length:") {
            content_length = v.trim().parse().unwrap_or(0);
        }
    }
    if content_length > 32 * 1024 * 1024 {
        bail!("body too big");
    }
    let mut body = buf[head_end..].to_vec();
    while body.len() < content_length {
        match tokio::time::timeout(Duration::from_secs(30), stream.read(&mut chunk)).await {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
            Ok(Ok(n)) => body.extend_from_slice(&chunk[..n]),
        }
    }
    body.truncate(content_length);
    let method = request_line.split_whitespace().next().unwrap_or("").to_string();
    let reply = if method == "POST" {
        match process_body(&body, mgr, secret) {
            Ok(Some(v)) => serde_json::to_string(&v).unwrap_or_default(),
            Ok(None) => String::new(),
            Err(e) => serde_json::to_string(&error_obj(None, -32603, &format!("{e:#}"))).unwrap_or_default(),
        }
    } else {
        String::new()
    };
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        reply.len(),
        reply
    );
    stream.write_all(resp.as_bytes()).await?;
    Ok(())
}

fn process_body(body: &[u8], mgr: &Arc<Manager>, secret: &str) -> anyhow::Result<Option<Value>> {
    let v: Value = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(_) => return Ok(Some(error_obj(None, -32700, "Parse error"))),
    };
    if let Some(list) = v.as_array() {
        let mut out = Vec::new();
        for call in list {
            if let Some(r) = dispatch(call, mgr, secret) {
                out.push(r);
            }
        }
        return Ok(Some(Value::Array(out)));
    }
    Ok(dispatch(&v, mgr, secret))
}

fn error_obj(id: Option<&Value>, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id.cloned().unwrap_or(Value::Null),
        "error": {"code": code, "message": message},
    })
}

fn dispatch(call: &Value, mgr: &Arc<Manager>, secret: &str) -> Option<Value> {
    let id = call.get("id").cloned();
    let method = call.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = call.get("params").cloned().unwrap_or(Value::Array(vec![]));
    let result = run(method, &params, mgr, secret);
    let is_notification = id.is_none();
    Some(match result {
        Ok(v) => json!({"jsonrpc": "2.0", "id": id.unwrap_or(Value::Null), "result": v}),
        Err(RpcErr(code, msg)) => error_obj(id.as_ref(), code, &msg),
    })
    .filter(|_| !is_notification)
}

/// The parameters after the secret, checked. aria2's secret travels as
/// the first parameter: "token:<secret>".
fn args<'a>(params: &'a Value, secret: &str, out: &mut Vec<&'a Value>) -> Result<(), RpcErr> {
    let Some(list) = params.as_array() else { return Err(err(-32602, "invalid params")) };
    let mut start = 0;
    if !secret.is_empty() {
        let want = format!("token:{secret}");
        match list.first().and_then(|v| v.as_str()) {
            Some(s) if s == want => start = 1,
            _ => return Err(err(1, "Unauthorized")),
        }
    }
    out.extend(list.iter().skip(start));
    Ok(())
}

fn status_of(v: &DownloadView) -> &'static str {
    use crate::model::Status;
    match v.status {
        Status::Downloading | Status::Connecting | Status::Assembling => "active",
        Status::Paused => "paused",
        Status::Queued => "waiting",
        Status::Completed => "complete",
        Status::Failed => "error",
    }
}

fn status_json(v: &DownloadView) -> Value {
    json!({
        "gid": gid_of(v.id),
        "status": status_of(v),
        "totalLength": v.total_size.unwrap_or(v.downloaded).to_string(),
        "completedLength": v.downloaded.to_string(),
        "downloadSpeed": (v.speed as u64).to_string(),
        "uploadSpeed": "0",
        "connections": v.active_connections.to_string(),
        "files": [{
            "index": "1",
            "path": v.save_path.display().to_string(),
            "length": v.total_size.unwrap_or(v.downloaded).to_string(),
            "completedLength": v.downloaded.to_string(),
            "selected": "true",
            "uris": [{"uri": v.url.clone(), "status": "used"}],
        }],
    })
}

fn view_of(mgr: &Manager, gid: &str) -> Result<DownloadView, RpcErr> {
    let Some(id) = id_of(gid) else { return Err(err(-32602, "invalid gid")) };
    mgr.get(id).ok_or_else(|| err(1, "not found"))
}

fn opt_str<'a>(opts: &'a Value, key: &str) -> Option<&'a str> {
    opts.get(key).and_then(|v| v.as_str())
}

fn run(method: &str, params: &Value, mgr: &Arc<Manager>, secret: &str) -> RpcResult {
    let mut a: Vec<&Value> = Vec::new();
    args(params, secret, &mut a)?;
    let arg = |i: usize| a.get(i).map(|v| (*v).clone()).unwrap_or_default();
    match method {
        "aria2.getVersion" => Ok(json!({
            "version": "1.36.0",
            "enabledFeatures": ["BitTorrent", "HTTPS", "GZip", "DHT", "Metalink", "XML-RPC"],
        })),
        "aria2.addUri" => {
            let urls: Vec<String> = arg(0)
                .as_array()
                .map(|l| l.iter().filter_map(|u| u.as_str().map(|s| s.to_string())).collect())
                .unwrap_or_default();
            let Some(url) = urls.first().cloned() else { return Err(err(-32602, "no uri given")) };
            let opts = arg(1);
            let mut headers = crate::model::RequestHeaders::default();
            if let Some(list) = opts.get("header").and_then(|h| h.as_array()) {
                for h in list.iter().filter_map(|h| h.as_str()) {
                    if let Some((k, v)) = h.split_once(':') {
                        headers.extra.push((k.trim().to_string(), v.trim().to_string()));
                    }
                }
            }
            if let Some(r) = opt_str(&opts, "referer") {
                headers.referer = Some(r.to_string());
            }
            if let Some(u) = opt_str(&opts, "user-agent") {
                headers.user_agent = Some(u.to_string());
            }
            let gid = mgr.add_gid(NewDownload {
                url,
                mirrors: urls.into_iter().skip(1).collect(),
                save_dir: opt_str(&opts, "dir").map(std::path::PathBuf::from),
                file_name: opt_str(&opts, "out").map(|s| s.to_string()),
                headers,
                connections: opts
                    .get("max-connection-per-server")
                    .and_then(|v| v.as_str())
                    .and_then(|s| s.parse::<u32>().ok())
                    .map(|n| n.clamp(1, 64)),
                start: true,
                ..Default::default()
            });
            Ok(Value::String(gid))
        }
        "aria2.addTorrent" => {
            let torrent_arg = arg(0);
            let b64 = torrent_arg.as_str().ok_or_else(|| err(-32602, "no torrent given"))?;
            let bytes = base64_decode(b64).ok_or_else(|| err(-32602, "bad torrent data"))?;
            let gid = mgr
                .add_torrent_bytes(&bytes)
                .map_err(|e| err(-32603, &format!("{e:#}")))?;
            Ok(Value::String(gid))
        }
        "aria2.pause" | "aria2.forcePause" => {
            let v = view_of(mgr, arg(0).as_str().unwrap_or(""))?;
            mgr.pause(v.id);
            Ok(Value::String(gid_of(v.id)))
        }
        "aria2.unpause" => {
            let v = view_of(mgr, arg(0).as_str().unwrap_or(""))?;
            mgr.start(v.id);
            Ok(Value::String(gid_of(v.id)))
        }
        "aria2.pauseAll" | "aria2.forcePauseAll" => {
            for v in mgr.snapshot() {
                let _ = v.id;
                if v.status.is_running() {
                    mgr.pause(v.id);
                }
            }
            Ok(Value::String("OK".into()))
        }
        "aria2.unpauseAll" => {
            for v in mgr.snapshot() {
                if matches!(v.status, crate::model::Status::Paused) {
                    mgr.start(v.id);
                }
            }
            Ok(Value::String("OK".into()))
        }
        "aria2.remove" => {
            let v = view_of(mgr, arg(0).as_str().unwrap_or(""))?;
            mgr.pause(v.id);
            mgr.remove(v.id, false);
            Ok(Value::String(gid_of(v.id)))
        }
        "aria2.removeDownloadResult" => {
            let v = view_of(mgr, arg(0).as_str().unwrap_or(""))?;
            if !matches!(v.status, crate::model::Status::Completed | crate::model::Status::Failed) {
                return Err(err(1, "not a finished download"));
            }
            mgr.remove(v.id, false);
            Ok(Value::String("OK".into()))
        }
        "aria2.tellStatus" => Ok(status_json(&view_of(mgr, arg(0).as_str().unwrap_or(""))?)),
        "aria2.tellActive" => Ok(Value::Array(
            mgr.snapshot().iter().filter(|v| v.status.is_running()).map(status_json).collect(),
        )),
        "aria2.tellWaiting" => {
            let off = arg(0).as_u64().unwrap_or(0) as usize;
            let num = arg(1).as_u64().unwrap_or(0) as usize;
            let list: Vec<Value> = mgr
                .snapshot()
                .iter()
                .filter(|v| matches!(v.status, crate::model::Status::Queued | crate::model::Status::Paused))
                .skip(off)
                .take(if num == 0 { usize::MAX } else { num })
                .map(status_json)
                .collect();
            Ok(Value::Array(list))
        }
        "aria2.tellStopped" => {
            let off = arg(0).as_u64().unwrap_or(0) as usize;
            let num = arg(1).as_u64().unwrap_or(0) as usize;
            let list: Vec<Value> = mgr
                .snapshot()
                .iter()
                .filter(|v| matches!(v.status, crate::model::Status::Completed | crate::model::Status::Failed))
                .skip(off)
                .take(if num == 0 { usize::MAX } else { num })
                .map(status_json)
                .collect();
            Ok(Value::Array(list))
        }
        "aria2.getGlobalStat" => {
            let views = mgr.snapshot();
            let speed: u64 = views.iter().map(|v| v.speed as u64).sum();
            let count = |f: &dyn Fn(&DownloadView) -> bool| views.iter().filter(|v| f(v)).count().to_string();
            Ok(json!({
                "downloadSpeed": speed.to_string(),
                "uploadSpeed": "0",
                "numActive": count(&|v: &DownloadView| v.status.is_running()),
                "numWaiting": count(&|v: &DownloadView| matches!(v.status, crate::model::Status::Queued | crate::model::Status::Paused)),
                "numStopped": count(&|v: &DownloadView| matches!(v.status, crate::model::Status::Completed | crate::model::Status::Failed)),
                "numStoppedTotal": count(&|v: &DownloadView| matches!(v.status, crate::model::Status::Completed | crate::model::Status::Failed)),
            }))
        }
        "aria2.getOption" => {
            let v = view_of(mgr, arg(0).as_str().unwrap_or(""))?;
            Ok(json!({
                "dir": v.save_path.parent().map(|p| p.display().to_string()).unwrap_or_default(),
                "out": v.file_name.clone(),
                "max-download-limit": v.speed_limit_kb.map(|k| (k * 1024).to_string()).unwrap_or_default(),
            }))
        }
        "aria2.changeOption" => {
            let v = view_of(mgr, arg(0).as_str().unwrap_or(""))?;
            let opts = arg(1);
            if let Some(limit) = opts.get("max-download-limit").and_then(|x| x.as_str()).and_then(|s| s.parse::<u64>().ok()) {
                mgr.set_download_limit(v.id, (limit > 0).then(|| (limit / 1024).max(1)));
            }
            if let Some(dir) = opt_str(&opts, "dir") {
                let _ = mgr.change_target(v.id, std::path::Path::new(dir), &v.file_name.clone());
            }
            Ok(Value::String("OK".into()))
        }
        "aria2.getGlobalOption" => {
            let s = mgr.settings();
            Ok(json!({
                "max-concurrent-downloads": s.max_active.to_string(),
                "max-overall-download-limit": if s.speed_limit_on { (s.speed_limit_kb * 1024).to_string() } else { "0".into() },
            }))
        }
        "aria2.changeGlobalOption" => {
            let opts = arg(0);
            let mut s = mgr.settings();
            if let Some(n) = opts.get("max-concurrent-downloads").and_then(|x| x.as_str()).and_then(|x| x.parse::<u32>().ok()) {
                s.max_active = n;
            }
            if let Some(limit) = opts.get("max-overall-download-limit").and_then(|x| x.as_str()).and_then(|x| x.parse::<u64>().ok()) {
                s.speed_limit_on = limit > 0;
                s.speed_limit_kb = limit / 1024;
            }
            mgr.set_settings(s).map_err(|e| err(-32603, &format!("{e:#}")))?;
            Ok(Value::String("OK".into()))
        }
        _ => Err(err(-32601, "method not found")),
    }
}

/// Small base64 decoder (the torrent addTorrent parameter is one).
fn base64_decode(text: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a' + 26) as u32),
            b'0'..=b'9' => Some((c - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes: Vec<u8> = text.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut vs = [0u32; 4];
        let mut pad = 0;
        for (i, &c) in chunk.iter().enumerate() {
            if c == b'=' {
                pad += 1;
            } else {
                vs[i] = val(c)?;
            }
        }
        let n = ((vs[0] << 18) | (vs[1] << 12) | (vs[2] << 6) | vs[3]) as u32;
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Some(out)
}
