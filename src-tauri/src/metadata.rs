//! File classification and metadata extraction (EXIF via `kamadak-exif`,
//! video info via optional `ffprobe`), plus the quick content hash.

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime};
use serde_json::{json, Map, Value as Json};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Photo = 0,
    Video = 1,
}

const PHOTO_EXTS: &[&str] = &["jpg", "jpeg", "jpe", "png", "gif", "webp", "heic", "heif", "avif", "tif", "tiff", "bmp"];
const VIDEO_EXTS: &[&str] = &["mp4", "m4v", "mov", "mkv", "webm", "avi", "3gp", "mts", "m2ts", "wmv", "mpg", "mpeg"];

pub fn ext_of(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

pub fn classify(path: &Path) -> Option<MediaKind> {
    let ext = ext_of(path);
    if PHOTO_EXTS.contains(&ext.as_str()) {
        Some(MediaKind::Photo)
    } else if VIDEO_EXTS.contains(&ext.as_str()) {
        Some(MediaKind::Video)
    } else {
        None
    }
}

/// Formats the webview can display natively (everything else is shown via
/// the large cached thumbnail).
pub fn browser_displayable(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "jpe" | "png" | "gif" | "webp" | "bmp" | "avif")
}

pub fn mime_for(ext: &str) -> &'static str {
    match ext {
        "jpg" | "jpeg" | "jpe" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "heic" | "heif" => "image/heic",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "avi" => "video/x-msvideo",
        "3gp" => "video/3gpp",
        "mts" | "m2ts" => "video/mp2t",
        "wmv" => "video/x-ms-wmv",
        "mpg" | "mpeg" => "video/mpeg",
        _ => "application/octet-stream",
    }
}

// ---------------------------------------------------------------------------
// External tools (optional)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, serde::Serialize)]
pub struct Tools {
    pub ffmpeg: Option<PathBuf>,
    pub ffprobe: Option<PathBuf>,
}

pub fn tools() -> &'static Tools {
    static TOOLS: OnceLock<Tools> = OnceLock::new();
    TOOLS.get_or_init(|| Tools { ffmpeg: find_in_path("ffmpeg"), ffprobe: find_in_path("ffprobe") })
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file())
}

// ---------------------------------------------------------------------------
// Extraction
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone)]
pub struct Extracted {
    pub taken_at: Option<NaiveDateTime>,
    pub date_source: &'static str,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub orientation: u32,
    pub duration: Option<f64>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub make: Option<String>,
    pub model: Option<String>,
    /// Human-readable summary shown in the info panel.
    pub meta: Map<String, Json>,
}

/// Extract metadata; never fails — missing fields stay `None` and the capture
/// date falls back to the filename pattern, then the file modification time.
pub fn extract(path: &Path, kind: MediaKind, mtime: i64) -> Extracted {
    let mut x = match kind {
        MediaKind::Photo => read_photo(path),
        MediaKind::Video => read_video(path),
    };
    if x.orientation == 0 {
        x.orientation = 1;
    }
    if x.taken_at.is_none() {
        if let Some(dt) = path.file_name().and_then(|n| n.to_str()).and_then(date_from_filename) {
            x.taken_at = Some(dt);
            x.date_source = "filename";
        } else {
            x.taken_at = Some(mtime_to_local(mtime));
            x.date_source = "mtime";
        }
    }
    x
}

pub fn mtime_to_local(mtime: i64) -> NaiveDateTime {
    DateTime::from_timestamp(mtime, 0).map(|utc| utc.with_timezone(&Local).naive_local()).unwrap_or_default()
}

pub fn system_time_secs(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

fn read_photo(path: &Path) -> Extracted {
    let mut x = Extracted { orientation: 1, ..Default::default() };

    if let Ok(file) = File::open(path) {
        let mut reader = BufReader::new(file);
        if let Ok(exif) = exif::Reader::new().read_from_container(&mut reader) {
            apply_exif(&exif, &mut x);
        }
    }

    // Cheap header-only dimension probe; falls back to EXIF pixel dimensions.
    if let Ok((w, h)) = image::ImageReader::open(path)
        .and_then(|r| r.with_guessed_format())
        .map_err(image::ImageError::IoError)
        .and_then(|r| r.into_dimensions())
    {
        x.width = Some(w);
        x.height = Some(h);
    }
    // Both sources report stored-pixel dimensions; orientations 5-8 rotate the
    // picture a quarter turn, so the upright image has width and height swapped.
    if (5..=8).contains(&x.orientation) {
        std::mem::swap(&mut x.width, &mut x.height);
    }
    x
}

fn apply_exif(exif: &exif::Exif, x: &mut Extracted) {
    use exif::{In, Tag, Value};

    let ascii = |tag: Tag| -> Option<String> {
        match &exif.get_field(tag, In::PRIMARY)?.value {
            Value::Ascii(v) => v
                .first()
                .map(|b| String::from_utf8_lossy(b).trim().trim_matches('\0').to_string())
                .filter(|s| !s.is_empty()),
            _ => None,
        }
    };
    let uint = |tag: Tag| exif.get_field(tag, In::PRIMARY).and_then(|f| f.value.get_uint(0));

    for tag in [Tag::DateTimeOriginal, Tag::DateTimeDigitized, Tag::DateTime] {
        if let Some(f) = exif.get_field(tag, In::PRIMARY) {
            if let Value::Ascii(v) = &f.value {
                if let Some(dt) = v.first().and_then(|b| exif::DateTime::from_ascii(b).ok()) {
                    if let Some(nd) = NaiveDate::from_ymd_opt(dt.year as i32, dt.month as u32, dt.day as u32)
                        .and_then(|d| d.and_hms_opt(dt.hour as u32, dt.minute as u32, dt.second as u32))
                    {
                        if dt.year > 1900 {
                            x.taken_at = Some(nd);
                            x.date_source = "exif";
                            break;
                        }
                    }
                }
            }
        }
    }

    x.orientation = uint(Tag::Orientation).filter(|o| (1..=8).contains(o)).unwrap_or(1);
    x.make = ascii(Tag::Make);
    x.model = ascii(Tag::Model);
    if let (Some(w), Some(h)) = (uint(Tag::PixelXDimension), uint(Tag::PixelYDimension)) {
        x.width = Some(w);
        x.height = Some(h);
    }

    let coord = |val: Tag, reference: Tag| -> Option<f64> {
        let f = exif.get_field(val, In::PRIMARY)?;
        let parts = match &f.value {
            Value::Rational(v) if v.len() >= 3 => [v[0].to_f64(), v[1].to_f64(), v[2].to_f64()],
            _ => return None,
        };
        let mut deg = parts[0] + parts[1] / 60.0 + parts[2] / 3600.0;
        if let Some(r) = ascii(reference) {
            if r.starts_with('S') || r.starts_with('W') {
                deg = -deg;
            }
        }
        deg.is_finite().then_some(deg)
    };
    if let (Some(lat), Some(lon)) =
        (coord(Tag::GPSLatitude, Tag::GPSLatitudeRef), coord(Tag::GPSLongitude, Tag::GPSLongitudeRef))
    {
        if lat.abs() <= 90.0 && lon.abs() <= 180.0 && !(lat == 0.0 && lon == 0.0) {
            x.lat = Some(lat);
            x.lon = Some(lon);
        }
    }

    let summary = [
        ("Camera make", Tag::Make),
        ("Camera model", Tag::Model),
        ("Lens", Tag::LensModel),
        ("Exposure", Tag::ExposureTime),
        ("Aperture", Tag::FNumber),
        ("ISO", Tag::PhotographicSensitivity),
        ("Focal length", Tag::FocalLength),
        ("Focal length (35mm)", Tag::FocalLengthIn35mmFilm),
        ("Flash", Tag::Flash),
        ("White balance", Tag::WhiteBalance),
        ("Exposure bias", Tag::ExposureBiasValue),
        ("Software", Tag::Software),
        ("Taken", Tag::DateTimeOriginal),
    ];
    for (label, tag) in summary {
        if let Some(f) = exif.get_field(tag, In::PRIMARY) {
            let s = f.display_value().with_unit(exif).to_string();
            let s = s.trim().trim_matches('"').trim().to_string();
            if !s.is_empty() {
                x.meta.insert(label.to_string(), Json::String(s));
            }
        }
    }
}

fn read_video(path: &Path) -> Extracted {
    let mut x = Extracted { orientation: 1, ..Default::default() };
    let Some(ffprobe) = tools().ffprobe.as_ref() else { return x };
    let out = Command::new(ffprobe)
        .args(["-v", "quiet", "-print_format", "json", "-show_format", "-show_streams"])
        .arg(path)
        .output();
    let Ok(out) = out else { return x };
    let Ok(v) = serde_json::from_slice::<Json>(&out.stdout) else { return x };

    let format = &v["format"];
    x.duration = format["duration"].as_str().and_then(|s| s.parse().ok());
    if let Some(name) = format["format_long_name"].as_str() {
        x.meta.insert("Container".into(), json!(name));
    }

    let streams = v["streams"].as_array().cloned().unwrap_or_default();
    if let Some(vs) = streams.iter().find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1) {
        let (mut w, mut h) = (vs["width"].as_u64(), vs["height"].as_u64());
        let rotation = vs["tags"]["rotate"]
            .as_str()
            .and_then(|r| r.parse::<i64>().ok())
            .or_else(|| {
                vs["side_data_list"].as_array()?.iter().find_map(|sd| sd["rotation"].as_f64().map(|r| r as i64))
            })
            .unwrap_or(0);
        if rotation.rem_euclid(180) == 90 {
            std::mem::swap(&mut w, &mut h);
        }
        x.width = w.map(|v| v as u32);
        x.height = h.map(|v| v as u32);
        if let Some(c) = vs["codec_long_name"].as_str().or(vs["codec_name"].as_str()) {
            x.meta.insert("Video codec".into(), json!(c));
        }
        if let Some(fr) = vs["avg_frame_rate"].as_str().and_then(parse_ratio).filter(|f| *f > 0.0) {
            x.meta.insert("Frame rate".into(), json!(format!("{fr:.2} fps")));
        }
    }
    if let Some(a) = streams.iter().find(|s| s["codec_type"] == "audio") {
        if let Some(c) = a["codec_name"].as_str() {
            x.meta.insert("Audio codec".into(), json!(c));
        }
    }

    let tags = &format["tags"];
    // Apple devices record local time with offset; prefer it (it is wall-clock).
    let apple = tags["com.apple.quicktime.creationdate"].as_str();
    if let Some(dt) = apple.and_then(|s| DateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%z").ok()) {
        x.taken_at = Some(dt.naive_local());
        x.date_source = "video";
    } else if let Some(s) = tags["creation_time"].as_str() {
        // Standard MP4 creation_time is UTC; convert to local wall-clock.
        if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
            if dt.timestamp() > 86_400 * 365 {
                x.taken_at = Some(dt.with_timezone(&Local).naive_local());
                x.date_source = "video";
            }
        }
    }
    x.make = tags["com.apple.quicktime.make"].as_str().map(str::to_string);
    x.model = tags["com.apple.quicktime.model"].as_str().map(str::to_string);
    let loc = tags["com.apple.quicktime.location.ISO6709"].as_str().or(tags["location"].as_str());
    if let Some((lat, lon)) = loc.and_then(parse_iso6709) {
        x.lat = Some(lat);
        x.lon = Some(lon);
    }
    if let Some(m) = &x.make {
        x.meta.insert("Camera make".into(), json!(m));
    }
    if let Some(m) = &x.model {
        x.meta.insert("Camera model".into(), json!(m));
    }
    x
}

fn parse_ratio(s: &str) -> Option<f64> {
    let (a, b) = s.split_once('/')?;
    let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
    (b != 0.0).then(|| a / b)
}

/// Parse "+37.7749-122.4194+010.000/" style coordinates.
pub fn parse_iso6709(s: &str) -> Option<(f64, f64)> {
    let s = s.trim().trim_end_matches('/');
    let mut nums = Vec::new();
    let mut start = None;
    for (i, c) in s.char_indices() {
        if c == '+' || c == '-' {
            if let Some(st) = start {
                nums.push(&s[st..i]);
            }
            start = Some(i);
        }
    }
    if let Some(st) = start {
        nums.push(&s[st..]);
    }
    let lat: f64 = nums.first()?.parse().ok()?;
    let lon: f64 = nums.get(1)?.parse().ok()?;
    (lat.abs() <= 90.0 && lon.abs() <= 180.0).then_some((lat, lon))
}

/// Recognise dates embedded in common camera/phone filenames, e.g.
/// `IMG_20190310_123456.jpg`, `PXL_20190310_123456789.jpg`,
/// `Screenshot 2019-03-10 at 12.34.56.png`, `VID-20190310-WA0001.mp4`.
pub fn date_from_filename(name: &str) -> Option<NaiveDateTime> {
    // Digit runs with their byte spans.
    let b = name.as_bytes();
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let s = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            runs.push((s, i));
        } else {
            i += 1;
        }
    }
    let txt = |r: (usize, usize)| &name[r.0..r.1];
    let gap = |a: (usize, usize), c: (usize, usize)| c.0 - a.1;
    let num = |s: &str| s.parse::<u32>().ok();

    for k in 0..runs.len() {
        // Date: "YYYYMMDD…" or "YYYY-MM-DD".
        let (date_digits, next) = {
            let r = txt(runs[k]);
            if r.len() >= 8 {
                (r.to_string(), k + 1)
            } else if r.len() == 4
                && k + 2 < runs.len()
                && txt(runs[k + 1]).len() == 2
                && txt(runs[k + 2]).len() == 2
                && gap(runs[k], runs[k + 1]) == 1
                && gap(runs[k + 1], runs[k + 2]) == 1
            {
                (format!("{r}{}{}", txt(runs[k + 1]), txt(runs[k + 2])), k + 3)
            } else {
                continue;
            }
        };
        let (y, m, d) = (num(&date_digits[0..4])?, num(&date_digits[4..6])?, num(&date_digits[6..8])?);
        if !(1990..=2100).contains(&y) {
            continue;
        }
        let Some(date) = NaiveDate::from_ymd_opt(y as i32, m, d) else { continue };

        // Time: rest of a long run, or the following run(s) within a short gap.
        let mut time_digits = date_digits[8..].to_string();
        if time_digits.is_empty() {
            let last = runs[next - 1];
            if next < runs.len() && gap(last, runs[next]) <= 4 {
                let r = txt(runs[next]);
                if r.len() >= 6 {
                    time_digits = r.to_string();
                } else if r.len() == 2
                    && next + 2 < runs.len()
                    && txt(runs[next + 1]).len() == 2
                    && txt(runs[next + 2]).len() == 2
                {
                    time_digits = format!("{r}{}{}", txt(runs[next + 1]), txt(runs[next + 2]));
                }
            }
        }
        let time = (time_digits.len() >= 6)
            .then(|| date.and_hms_opt(num(&time_digits[0..2])?, num(&time_digits[2..4])?, num(&time_digits[4..6])?))
            .flatten();
        return Some(time.unwrap_or_else(|| date.and_hms_opt(12, 0, 0).unwrap()));
    }
    None
}

/// Full BLAKE3 of the file contents (64 hex chars). Only computed when two
/// files share a [`quick_hash`], to confirm they really are identical.
pub fn full_hash(path: &Path) -> std::io::Result<String> {
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(BufReader::with_capacity(1 << 20, File::open(path)?))?;
    Ok(hasher.finalize().to_hex().to_string())
}

/// Fast content fingerprint for duplicate detection: BLAKE3 over the file
/// size plus the first and last 64 KiB. Collisions between different files
/// are astronomically unlikely for camera output, and it avoids reading
/// gigabytes of video during a scan.
pub fn quick_hash(path: &Path, size: u64) -> std::io::Result<String> {
    const CHUNK: u64 = 64 * 1024;
    let mut f = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    hasher.update(&size.to_le_bytes());
    let mut buf = vec![0u8; CHUNK as usize];
    let n = read_full(&mut f, &mut buf)?;
    hasher.update(&buf[..n]);
    if size > CHUNK * 2 {
        f.seek(SeekFrom::Start(size - CHUNK))?;
        let n = read_full(&mut f, &mut buf)?;
        hasher.update(&buf[..n]);
    } else if size > CHUNK {
        let n = read_full(&mut f, &mut buf)?;
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().to_hex()[..32].to_string())
}

fn read_full(f: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut total = 0;
    while total < buf.len() {
        match f.read(&mut buf[total..])? {
            0 => break,
            n => total += n,
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap()
    }

    #[test]
    fn filename_dates() {
        assert_eq!(date_from_filename("IMG_20190310_123456.jpg"), Some(dt("2019-03-10 12:34:56")));
        assert_eq!(date_from_filename("PXL_20210102_030405123.jpg"), Some(dt("2021-01-02 03:04:05")));
        assert_eq!(date_from_filename("Screenshot 2019-03-10 at 12.34.56.png"), Some(dt("2019-03-10 12:34:56")));
        assert_eq!(date_from_filename("VID-20190310-WA0001.mp4"), Some(dt("2019-03-10 12:00:00")));
        assert_eq!(date_from_filename("DSC_0042.JPG"), None);
        assert_eq!(date_from_filename("holiday.jpg"), None);
        assert_eq!(date_from_filename("12345678.jpg"), None);
    }

    #[test]
    fn iso6709() {
        assert_eq!(parse_iso6709("+37.7749-122.4194+010.000/"), Some((37.7749, -122.4194)));
        assert_eq!(parse_iso6709("-33.8688+151.2093/"), Some((-33.8688, 151.2093)));
    }

    #[test]
    fn classify_exts() {
        assert_eq!(classify(Path::new("/a/B.JPG")), Some(MediaKind::Photo));
        assert_eq!(classify(Path::new("/a/b.mov")), Some(MediaKind::Video));
        assert_eq!(classify(Path::new("/a/b.txt")), None);
    }
}
