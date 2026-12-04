//! Loopback HTTP server for streaming video originals.
//!
//! WebKitGTK's GStreamer-based media player cannot read from custom URI
//! schemes (`lumen://`), so `<video>` elements are pointed here instead. The
//! server only listens on 127.0.0.1, every URL carries a random per-session
//! token, and it serves nothing but indexed media by id:
//!
//! `http://127.0.0.1:{port}/{token}/orig/{id}`
//!
//! Range requests are supported so seeking works and large files are never
//! read into memory.

use crate::db::Db;
use crate::metadata::mime_for;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

pub struct MediaServer {
    pub base_url: String,
}

pub fn start(db: Arc<Db>) -> std::io::Result<MediaServer> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let token = random_token();
    let base_url = format!("http://127.0.0.1:{port}/{token}");
    std::thread::Builder::new().name("media-server".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let db = db.clone();
            let token = token.clone();
            let _ = std::thread::Builder::new().name("media-conn".into()).spawn(move || {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
                if let Err(e) = handle(stream, &db, &token) {
                    log::debug!("media server: {e}");
                }
            });
        }
    })?;
    Ok(MediaServer { base_url })
}

fn random_token() -> String {
    let mut h = blake3::Hasher::new();
    h.update(&std::process::id().to_le_bytes());
    h.update(&format!("{:?}", std::time::SystemTime::now()).into_bytes());
    h.update(&format!("{:p}", &h as *const _).into_bytes());
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let mut buf = [0u8; 32];
        if f.read_exact(&mut buf).is_ok() {
            h.update(&buf);
        }
    }
    h.finalize().to_hex()[..32].to_string()
}

fn handle(mut stream: TcpStream, db: &Db, token: &str) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    // Serve sequential requests on a keep-alive connection.
    loop {
        let mut request_line = String::new();
        if reader.read_line(&mut request_line)? == 0 {
            return Ok(());
        }
        let mut range: Option<String> = None;
        let mut close = false;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line)? == 0 {
                return Ok(());
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                let k = k.trim().to_ascii_lowercase();
                if k == "range" {
                    range = Some(v.trim().to_string());
                } else if k == "connection" && v.trim().eq_ignore_ascii_case("close") {
                    close = true;
                }
            }
        }

        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("");
        let target = parts.next().unwrap_or("");
        let head_only = method == "HEAD";
        if method != "GET" && !head_only {
            respond_status(&mut stream, 405, "Method Not Allowed")?;
            return Ok(());
        }
        let path = target.split('?').next().unwrap_or("");
        let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        let id = match segs.as_slice() {
            [t, "orig", id] if *t == token => id.parse::<i64>().ok(),
            _ => None,
        };
        let Some(id) = id else {
            respond_status(&mut stream, 404, "Not Found")?;
            return Ok(());
        };
        let row: Option<(String, String)> =
            db.lock().query_row("SELECT path, ext FROM media WHERE id = ?", [id], |r| Ok((r.get(0)?, r.get(1)?))).ok();
        let Some((file_path, ext)) = row else {
            respond_status(&mut stream, 404, "Not Found")?;
            return Ok(());
        };
        let Ok(mut file) = std::fs::File::open(&file_path) else {
            respond_status(&mut stream, 404, "Not Found")?;
            return Ok(());
        };
        let len = file.metadata()?.len();

        let (status, start, end) = match range.as_deref().and_then(|r| crate::protocol::parse_range(r, len)) {
            Some((s, e)) => (206, s, e),
            None if range.is_some() => {
                write!(
                    stream,
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nContent-Length: 0\r\n\r\n"
                )?;
                continue;
            }
            None => (200, 0, len.saturating_sub(1)),
        };
        let body_len = if len == 0 { 0 } else { end - start + 1 };
        let mut head = format!(
            "HTTP/1.1 {status} {}\r\nContent-Type: {}\r\nContent-Length: {body_len}\r\nAccept-Ranges: bytes\r\n\
             Access-Control-Allow-Origin: *\r\nCache-Control: no-cache\r\n",
            if status == 206 { "Partial Content" } else { "OK" },
            mime_for(&ext),
        );
        if status == 206 {
            head.push_str(&format!("Content-Range: bytes {start}-{end}/{len}\r\n"));
        }
        head.push_str(if close { "Connection: close\r\n\r\n" } else { "Connection: keep-alive\r\n\r\n" });
        stream.write_all(head.as_bytes())?;
        if !head_only && body_len > 0 {
            file.seek(SeekFrom::Start(start))?;
            std::io::copy(&mut (&mut file).take(body_len), &mut stream)?;
        }
        stream.flush()?;
        if close {
            return Ok(());
        }
    }
}

fn respond_status(stream: &mut TcpStream, code: u16, text: &str) -> std::io::Result<()> {
    write!(stream, "HTTP/1.1 {code} {text}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
}
