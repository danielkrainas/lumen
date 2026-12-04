//! Loopback HTTP server for streaming video originals.
//!
//! WebKitGTK's GStreamer-based media player cannot read from custom URI
//! schemes (`lumen://`), so `<video>` elements are pointed here instead. The
//! server only listens on 127.0.0.1, every URL carries a random per-session
//! token, and it serves nothing but indexed media by id:
//!
//! `http://127.0.0.1:{port}/{token}/orig/{id}` serves the file itself.
//! Range requests are supported, so seeking works and large files are never
//! read into memory.
//!
//! `http://127.0.0.1:{port}/{token}/stream/{id}?start={seconds}` serves a live
//! ffmpeg conversion to fragmented MP4 (H.264 + AAC), for videos the webview
//! can't decode itself. A live stream has no byte ranges, so the client seeks
//! by asking for a new stream at a new `start`.

use crate::db::Db;
use crate::metadata::{mime_for, tools};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Concurrent conversions allowed; the viewer only ever needs one or two.
const MAX_STREAMS: usize = 3;
static ACTIVE_STREAMS: AtomicUsize = AtomicUsize::new(0);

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
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        let (route, id) = match segs.as_slice() {
            [t, route @ ("orig" | "stream"), id] if *t == token => (*route, id.parse::<i64>().ok()),
            _ => ("", None),
        };
        let Some(id) = id else {
            respond_status(&mut stream, 404, "Not Found")?;
            return Ok(());
        };
        if route == "stream" {
            let start = query
                .split('&')
                .find_map(|kv| kv.strip_prefix("start="))
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(0.0);
            // A conversion always ends the connection: its length is unknown.
            return serve_stream(stream, db, id, start, head_only);
        }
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

/// Kills the ffmpeg process when the stream ends for any reason, including the
/// viewer closing the connection mid-way.
struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct StreamSlot;

impl StreamSlot {
    fn acquire() -> Option<StreamSlot> {
        let prev = ACTIVE_STREAMS.fetch_add(1, Ordering::SeqCst);
        if prev >= MAX_STREAMS {
            ACTIVE_STREAMS.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        Some(StreamSlot)
    }
}

impl Drop for StreamSlot {
    fn drop(&mut self) {
        ACTIVE_STREAMS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Output half of the conversion command (everything after the input).
#[rustfmt::skip]
const STREAM_OUTPUT_ARGS: &[&str] = &[
    "-map", "0:v:0", "-map", "0:a:0?", "-sn", "-dn",
    // Video: H.264 at most 1920 px on the long side, 8-bit 4:2:0 (plays everywhere).
    // Rotation metadata is applied by ffmpeg's autorotate, so pixels come out upright.
    "-vf", "scale=w='min(1920,iw)':h='min(1920,ih)':force_original_aspect_ratio=decrease:force_divisible_by=2",
    "-c:v", "libx264", "-preset", "veryfast", "-crf", "21", "-pix_fmt", "yuv420p",
    // Keyframe every ~2 s so fragments (and playback) start quickly.
    "-g", "48", "-keyint_min", "24",
    "-c:a", "aac", "-ac", "2", "-b:a", "160k",
    "-f", "mp4", "-movflags", "frag_keyframe+empty_moov+default_base_moof",
    "pipe:1",
];

/// ffmpeg arguments that turn any input into fragmented MP4 that WebKitGTK (or
/// any browser) can play progressively, starting `start` seconds in.
pub fn stream_args(src: &std::path::Path, start: f64) -> Vec<OsString> {
    let mut a: Vec<OsString> = vec!["-v".into(), "error".into(), "-nostdin".into()];
    if start > 0.0 {
        // Input seeking: fast, and output timestamps restart at 0.
        a.extend(["-ss".into(), format!("{start:.3}").into()]);
    }
    a.extend(["-i".into(), src.into()]);
    a.extend(STREAM_OUTPUT_ARGS.iter().map(Into::into));
    a
}

fn serve_stream(mut stream: TcpStream, db: &Db, id: i64, start: f64, head_only: bool) -> std::io::Result<()> {
    let Some(ffmpeg) = tools().ffmpeg.clone() else {
        return respond_status(&mut stream, 503, "ffmpeg Not Installed");
    };
    let src: Option<String> =
        db.lock().query_row("SELECT path FROM media WHERE id = ? AND media_type = 1", [id], |r| r.get(0)).ok();
    let Some(src) = src.filter(|p| std::path::Path::new(p).is_file()) else {
        return respond_status(&mut stream, 404, "Not Found");
    };
    const HEAD: &str = "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nAccept-Ranges: none\r\n\
                        Access-Control-Allow-Origin: *\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n";
    if head_only {
        return stream.write_all(HEAD.as_bytes());
    }
    let Some(_slot) = StreamSlot::acquire() else {
        return respond_status(&mut stream, 503, "Too Many Streams");
    };
    let child = Command::new(ffmpeg)
        .args(stream_args(std::path::Path::new(&src), start))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(c) => KillOnDrop(c),
        Err(e) => {
            log::warn!("stream {id}: cannot start ffmpeg: {e}");
            return respond_status(&mut stream, 500, "Internal Server Error");
        }
    };
    let mut out = child.0.stdout.take().expect("piped stdout");
    let mut buf = vec![0u8; 256 * 1024];
    // Wait for the first bytes before answering, so a file ffmpeg can't read
    // becomes an HTTP error (and a <video> error event) rather than an empty stream.
    let n = out.read(&mut buf)?;
    if n == 0 {
        log::warn!("stream {id}: ffmpeg produced no output for {src}");
        return respond_status(&mut stream, 415, "Unsupported Media Type");
    }
    stream.set_nodelay(true)?;
    stream.write_all(HEAD.as_bytes())?;
    stream.write_all(&buf[..n])?;
    loop {
        let n = out.read(&mut buf)?;
        if n == 0 {
            break;
        }
        // Errors here mean the viewer went away; dropping `child` stops ffmpeg.
        stream.write_all(&buf[..n])?;
    }
    stream.flush()
}

fn respond_status(stream: &mut TcpStream, code: u16, text: &str) -> std::io::Result<()> {
    write!(stream, "HTTP/1.1 {code} {text}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
}
