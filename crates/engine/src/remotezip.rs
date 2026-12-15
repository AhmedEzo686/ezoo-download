//! A .zip on a server, without downloading the whole of it: the list of
//! its files comes from the central directory at its end (one ranged
//! request for the tail, one more if the directory is big), and one
//! file at a time is fetched by its own range and unpacked. Only
//! stored and deflated entries (no ZIP64, no locked archives), and
//! every unpacked file's CRC must match, as in `unzip.rs`.

use crate::http::{request, SendOrdered};
use crate::model::RequestHeaders;
use anyhow::{anyhow, bail, Context};
use reqwest::header::RANGE;
use reqwest::StatusCode;
use std::io::Read;
use std::path::Path;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// One file inside the archive.
#[derive(Debug, Clone)]
pub struct RemoteEntry {
    pub name: String,
    /// unpacked size
    pub size: u64,
    /// packed size (the bytes between its local header and the next file)
    pub packed: u64,
    /// 0 stored, 8 deflated
    pub method: u16,
    /// where its local header sits in the archive
    pub local_offset: u64,
    pub crc: u32,
}

fn u16_at(b: &[u8], at: usize) -> anyhow::Result<u16> {
    b.get(at..at + 2).map(|x| u16::from_le_bytes([x[0], x[1]])).ok_or_else(|| anyhow!("the archive is cut short"))
}

fn u32_at(b: &[u8], at: usize) -> anyhow::Result<u32> {
    b.get(at..at + 4)
        .map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
        .ok_or_else(|| anyhow!("the archive is cut short"))
}

/// Bytes `start..end` (end exclusive) of the file at `url`, asked with
/// one ranged request; the server must answer with exactly those.
async fn fetch_range(
    client: &reqwest::Client,
    url: &str,
    headers: &RequestHeaders,
    ua: &str,
    start: u64,
    end: u64,
) -> anyhow::Result<Vec<u8>> {
    if end <= start {
        return Ok(Vec::new());
    }
    let rb = request(&crate::http::client_for(client, url), url, headers, ua)
        .header(RANGE, format!("bytes={start}-{}", end - 1));
    let resp = tokio::time::timeout(Duration::from_secs(25), rb.send_ordered())
        .await
        .context("the server did not answer")??;
    if resp.status() != StatusCode::PARTIAL_CONTENT && !(resp.status() == StatusCode::OK && start == 0) {
        bail!("the server did not answer the byte range (HTTP {})", resp.status().as_u16());
    }
    let body = tokio::time::timeout(Duration::from_secs(60), resp.bytes())
        .await
        .context("the server did not answer")??;
    if body.len() as u64 != end - start {
        bail!("the server sent {} bytes instead of {}", body.len(), end - start);
    }
    Ok(body.to_vec())
}

/// The files of the .zip at `url` (`total`: its size, from a look at it).
pub async fn list_zip(
    client: &reqwest::Client,
    url: &str,
    headers: &RequestHeaders,
    ua: &str,
    total: u64,
) -> anyhow::Result<Vec<RemoteEntry>> {
    if total < 22 {
        bail!("not a zip archive");
    }
    let tail_at = total.saturating_sub(22 + 65535);
    let tail = fetch_range(client, url, headers, ua, tail_at, total).await?;
    // the end of the central directory: the last "PK\5\6" whose comment
    // length reaches exactly the end of the file
    let mut eocd = None;
    if tail.len() >= 22 {
        for p in (0..=tail.len() - 22).rev() {
            if tail[p..p + 4] == [0x50, 0x4b, 0x05, 0x06] {
                let comment = u16_at(&tail, p + 20).unwrap_or(0) as usize;
                if p + 22 + comment == tail.len() {
                    eocd = Some(p);
                    break;
                }
            }
        }
    }
    let Some(rel) = eocd else { bail!("not a zip archive") };
    let count = u16_at(&tail, rel + 10)?;
    let dir_size = u32_at(&tail, rel + 12)? as u64;
    let dir_at = u32_at(&tail, rel + 16)? as u64;
    if count == 0xFFFF || dir_at == 0xFFFF_FFFF || dir_size == 0xFFFF_FFFF {
        bail!("a ZIP64 archive, which this program can't read yet");
    }
    if dir_at.checked_add(dir_size).is_none_or(|e| e > total) {
        bail!("the archive's list is damaged");
    }
    let dir_bytes: Vec<u8> = if dir_at >= tail_at {
        tail[(dir_at - tail_at) as usize..(dir_at - tail_at + dir_size) as usize].to_vec()
    } else {
        fetch_range(client, url, headers, ua, dir_at, dir_at + dir_size).await?
    };
    let mut out = Vec::new();
    let mut at = 0usize;
    for _ in 0..count {
        if u32_at(&dir_bytes, at)? != 0x0201_4b50 {
            bail!("the archive's list is damaged");
        }
        let method = u16_at(&dir_bytes, at + 10)?;
        let crc = u32_at(&dir_bytes, at + 16)?;
        let packed = u32_at(&dir_bytes, at + 20)? as u64;
        let size = u32_at(&dir_bytes, at + 24)? as u64;
        let name_len = u16_at(&dir_bytes, at + 28)? as usize;
        let extra_len = u16_at(&dir_bytes, at + 30)? as usize;
        let note_len = u16_at(&dir_bytes, at + 32)? as usize;
        let local_offset = u32_at(&dir_bytes, at + 42)? as u64;
        let name_bytes = dir_bytes
            .get(at + 46..at + 46 + name_len)
            .ok_or_else(|| anyhow!("the archive is cut short"))?;
        let name = String::from_utf8_lossy(name_bytes).into_owned();
        at += 46 + name_len + extra_len + note_len;
        if !(name.ends_with('/') || name.ends_with('\\')) {
            out.push(RemoteEntry { name, size, packed, method, local_offset, crc });
        }
    }
    Ok(out)
}

/// Save one file of the archive to `dest` (its folders are made): its
/// packed bytes are fetched by range to a temporary file, then packed
/// out streaming, and the unpacked bytes must match the entry's size
/// and CRC. Anything else is an error and nothing is left at `dest`.
pub async fn extract_entry(
    client: &reqwest::Client,
    url: &str,
    headers: &RequestHeaders,
    ua: &str,
    entry: &RemoteEntry,
    dest: &Path,
    cancel: &CancellationToken,
) -> anyhow::Result<()> {
    if !matches!(entry.method, 0 | 8) {
        bail!("a file packed in a way this program can't read ({})", entry.method);
    }
    // the file's own header, then its data begins
    let head = fetch_range(client, url, headers, ua, entry.local_offset, entry.local_offset + 30).await?;
    if u32_at(&head, 0)? != 0x0403_4b50 {
        bail!("the archive is damaged");
    }
    if u16_at(&head, 6)? & 1 != 0 {
        bail!("a locked archive");
    }
    let start = entry.local_offset + 30 + u16_at(&head, 26)? as u64 + u16_at(&head, 28)? as u64;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // the packed bytes first, to a temporary file beside the destination
    let tmp = Path::new(&format!("{}.sgzippart", dest.display())).to_path_buf();
    let fetched = fetch_to_file(client, url, headers, ua, start, start + entry.packed, &tmp, cancel).await;
    if let Err(e) = fetched {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    // then unpack it, streaming, checking the CRC as it goes
    let unpacked = tokio::task::spawn_blocking({
        let (tmp, dest) = (tmp.clone(), dest.to_path_buf());
        let (size, crc, method) = (entry.size, entry.crc, entry.method);
        move || unpack_file(&tmp, &dest, method, size, crc)
    })
    .await;
    let _ = std::fs::remove_file(&tmp);
    match unpacked {
        Ok(r) => r,
        Err(_) => bail!("unpacking could not finish"),
    }
}

/// Stream one byte range of `url` into `to`.
async fn fetch_to_file(
    client: &reqwest::Client,
    url: &str,
    headers: &RequestHeaders,
    ua: &str,
    start: u64,
    end: u64,
    to: &Path,
    cancel: &CancellationToken,
) -> anyhow::Result<()> {
    use tokio::io::AsyncWriteExt;
    let rb = request(&crate::http::client_for(client, url), url, headers, ua)
        .header(RANGE, format!("bytes={start}-{}", end.saturating_sub(1)));
    let mut resp = tokio::time::timeout(Duration::from_secs(25), rb.send_ordered())
        .await
        .context("the server did not answer")??;
    if resp.status() != StatusCode::PARTIAL_CONTENT && !(resp.status() == StatusCode::OK && start == 0) {
        bail!("the server did not answer the byte range (HTTP {})", resp.status().as_u16());
    }
    let mut out = tokio::fs::File::create(to).await?;
    let mut done = 0u64;
    while done < end - start {
        if cancel.is_cancelled() {
            return Err(crate::http_download::Cancelled.into());
        }
        let chunk = tokio::time::timeout(crate::http::ANSWER_TIMEOUT, resp.chunk())
            .await
            .context("the server did not answer")??;
        let Some(chunk) = chunk else { break };
        out.write_all(&chunk).await?;
        done += chunk.len() as u64;
    }
    if done != end - start {
        bail!("the server sent {} bytes instead of {}", done, end - start);
    }
    Ok(())
}

/// Unpack the packed file at `from` to `dest`, checking size and CRC.
fn unpack_file(from: &Path, dest: &Path, method: u16, size: u64, crc: u32) -> anyhow::Result<()> {
    use std::io::Write;
    let input: Box<dyn Read> = Box::new(std::fs::File::open(from)?);
    let mut reader: Box<dyn Read> = match method {
        0 => input,
        8 => Box::new(flate2::read::DeflateDecoder::new(input)),
        m => bail!("a file packed in a way this program can't read ({m})"),
    };
    let mut out = std::fs::File::create(dest)?;
    let mut hasher = crc32fast::Hasher::new();
    let mut total = 0u64;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).context("a damaged file in the archive")?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
        out.write_all(&buf[..n])?;
    }
    drop(out);
    if total != size || hasher.finalize() != crc {
        let _ = std::fs::remove_file(dest);
        bail!("a damaged file in the archive");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{build_client_with, probe, ProxyConfig};
    use crate::model::RequestHeaders as RH;
    use std::sync::Arc;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    fn stored_zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        use std::io::Write;
        let mut out = Vec::new();
        let mut dir = Vec::new();
        for (name, body, pack) in entries {
            let data = if *pack {
                let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                e.write_all(body).unwrap();
                e.finish().unwrap()
            } else {
                body.to_vec()
            };
            let crc = crc32fast::hash(body);
            let local = out.len() as u32;
            let method: u16 = if *pack { 8 } else { 0 };
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&[20, 0, 0, 0]);
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&[0, 0]);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&data);
            dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            dir.extend_from_slice(&[20, 0, 20, 0]);
            dir.extend_from_slice(&[0, 0]);
            dir.extend_from_slice(&method.to_le_bytes());
            dir.extend_from_slice(&[0; 4]);
            dir.extend_from_slice(&crc.to_le_bytes());
            dir.extend_from_slice(&(data.len() as u32).to_le_bytes());
            dir.extend_from_slice(&(body.len() as u32).to_le_bytes());
            dir.extend_from_slice(&(name.len() as u16).to_le_bytes());
            dir.extend_from_slice(&[0; 12]);
            dir.extend_from_slice(&local.to_le_bytes());
            dir.extend_from_slice(name.as_bytes());
        }
        let at = out.len() as u32;
        out.extend_from_slice(&dir);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(dir.len() as u32).to_le_bytes());
        out.extend_from_slice(&at.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out
    }

    async fn serve(data: Arc<Vec<u8>>) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((sock, _)) = listener.accept().await else { return };
                let data = data.clone();
                tokio::spawn(async move {
                    let (r, mut w) = sock.into_split();
                    let mut r = BufReader::new(r);
                    let mut range: Option<(usize, usize)> = None;
                    let mut line = String::new();
                    loop {
                        line.clear();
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
                    let (a, b, head) = match range {
                        Some((a, b)) => (a, b, format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{b}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            data.len(),
                            b - a + 1
                        )),
                        None => (0, data.len() - 1, format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", data.len())),
                    };
                    let _ = w.write_all(head.as_bytes()).await;
                    let _ = w.write_all(&data[a..=b]).await;
                });
            }
        });
        port
    }

    #[tokio::test]
    async fn lists_and_extracts_without_downloading_the_whole_archive() {
        let big = vec![7u8; 100_000];
        let zip = stored_zip(&[("a.txt", b"hello", false), ("dir/b.bin", &big, true)]);
        let total = zip.len() as u64;
        let port = serve(Arc::new(zip)).await;
        let url = format!("http://127.0.0.1:{port}/a.zip");
        let client = build_client_with(&ProxyConfig { mode: 0, ..Default::default() }).unwrap();
        let entries = list_zip(&client, &url, &RH::default(), "UA", total).await.unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "a.txt");
        assert_eq!(entries[1].name, "dir/b.bin");
        assert_eq!(entries[1].size, 100_000);

        let dir = std::env::temp_dir().join(format!("ezoo-remotezip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for e in &entries {
            extract_entry(&client, &url, &RH::default(), "UA", e, &dir.join(&e.name), &CancellationToken::new())
                .await
                .unwrap();
        }
        assert_eq!(std::fs::read(dir.join("a.txt")).unwrap(), b"hello");
        assert_eq!(std::fs::read(dir.join("dir/b.bin")).unwrap(), big);
        let _ = std::fs::remove_dir_all(&dir);

        // and the look at the same address gives the size the list walked by
        let p = probe(&client, &url, &RH::default(), "UA").await.unwrap();
        assert_eq!(p.total_size, Some(total));
    }
}
