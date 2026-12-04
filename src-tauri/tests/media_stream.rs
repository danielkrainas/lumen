//! The loopback media server's live conversion route (`/stream/{id}`).

use lumen_lib::db::Db;
use lumen_lib::metadata::tools;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

fn add_media(db: &Db, path: &Path, media_type: i64) -> i64 {
    let c = db.lock();
    c.execute("INSERT OR IGNORE INTO roots(id, path, added_at) VALUES (1, '/', 0)", []).unwrap();
    c.execute(
        "INSERT INTO media(root_id,path,dir,filename,ext,media_type,size,mtime,taken_at,date_source,indexed_at)
         VALUES (1,?1,'/','f','avi',?2,1,0,0,'mtime',0)",
        rusqlite::params![path.to_str().unwrap(), media_type],
    )
    .unwrap();
    c.last_insert_rowid()
}

/// Minimal HTTP/1.1 GET; returns (status line, headers, body).
fn get(url: &str) -> (String, String, Vec<u8>) {
    let rest = url.strip_prefix("http://").unwrap();
    let (host, path) = rest.split_once('/').unwrap();
    let mut s = TcpStream::connect(host).unwrap();
    write!(s, "GET /{path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let (status, headers) = head.split_once("\r\n").unwrap_or((&head, ""));
    (status.to_string(), headers.to_lowercase(), raw[split + 4..].to_vec())
}

fn probe(file: &Path) -> serde_json::Value {
    let out = Command::new(tools().ffprobe.as_ref().unwrap())
        .args(["-v", "quiet", "-print_format", "json", "-show_format", "-show_streams"])
        .arg(file)
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn converts_unsupported_video_to_fragmented_mp4() {
    let (Some(ffmpeg), Some(_)) = (tools().ffmpeg.as_ref(), tools().ffprobe.as_ref()) else {
        return eprintln!("ffmpeg/ffprobe not installed; skipping");
    };
    let tmp = tempfile::tempdir().unwrap();
    // MPEG-4 Part 2 + MP3 in AVI: a classic format browsers can't play.
    let src = tmp.path().join("old.avi");
    let ok = Command::new(ffmpeg)
        .args(["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=640x360:d=6:r=25"])
        .args(["-f", "lavfi", "-i", "sine=f=440:d=6", "-c:v", "mpeg4", "-c:a", "libmp3lame"])
        .arg(&src)
        .status()
        .unwrap()
        .success();
    assert!(ok, "fixture encode failed");
    let corrupt = tmp.path().join("corrupt.avi");
    std::fs::write(&corrupt, b"RIFF this is not really a video").unwrap();

    let db = Arc::new(Db::open(&tmp.path().join("t.db")).unwrap());
    let id = add_media(&db, &src, 1);
    let bad = add_media(&db, &corrupt, 1);
    let photo = add_media(&db, &tmp.path().join("photo.jpg"), 0);
    let base = lumen_lib::media_server::start(db).unwrap().base_url;

    let (status, headers, body) = get(&format!("{base}/stream/{id}"));
    assert!(status.contains("200"), "{status}");
    assert!(headers.contains("content-type: video/mp4"), "{headers}");
    assert!(!headers.contains("content-length"), "a live stream has no length");
    let out = tmp.path().join("out.mp4");
    std::fs::write(&out, &body).unwrap();
    let info = probe(&out);
    let codecs: Vec<&str> =
        info["streams"].as_array().unwrap().iter().map(|s| s["codec_name"].as_str().unwrap()).collect();
    assert_eq!(codecs, ["h264", "aac"]);
    let full: f64 = info["format"]["duration"].as_str().unwrap().parse().unwrap();
    assert!((full - 6.0).abs() < 0.5, "duration {full}");

    // Seeking = a new stream that starts later.
    let (_, _, body) = get(&format!("{base}/stream/{id}?start=4"));
    std::fs::write(&out, &body).unwrap();
    let rest: f64 = probe(&out)["format"]["duration"].as_str().unwrap().parse().unwrap();
    assert!((rest - 2.0).abs() < 0.5, "duration after start=4: {rest}");

    // Files ffmpeg can't read fail with an HTTP error, not an empty 200.
    assert!(get(&format!("{base}/stream/{bad}")).0.contains("415"));
    // Only videos, only with the right token.
    assert!(get(&format!("{base}/stream/{photo}")).0.contains("404"));
    let wrong = base.rsplit_once('/').unwrap().0;
    assert!(get(&format!("{wrong}/0000/stream/{id}")).0.contains("404"));
}
