//! Thumbnail pipeline.
//!
//! Two sizes are cached on disk as JPEG:
//! * `s` (small) — short side 360px, for the grid
//! * `l` (large) — fits in 1920×1920, for the viewer and for formats the
//!   webview cannot display (HEIC, TIFF, …)
//!
//! A background worker walks pending items newest-first. Requests from the UI
//! for a thumbnail that does not exist yet are served on demand by a small
//! LIFO worker pool, so whatever is on screen right now wins.

use crate::db::Db;
use crate::metadata::{tools, MediaKind};
use crate::Emit;
use image::{imageops::FilterType, DynamicImage, ImageDecoder, ImageReader, RgbImage};
use rayon::prelude::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::json;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub const SMALL_SHORT_SIDE: u32 = 360;
pub const SMALL_MAX_LONG: u32 = 1080;
pub const LARGE_MAX: u32 = 1920;
const ONDEMAND_THREADS: usize = 3;
const ONDEMAND_QUEUE_CAP: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Small,
    Large,
}

impl Size {
    pub fn parse(s: &str) -> Option<Size> {
        match s {
            "s" => Some(Size::Small),
            "l" => Some(Size::Large),
            _ => None,
        }
    }
    fn dir(self) -> &'static str {
        match self {
            Size::Small => "s",
            Size::Large => "l",
        }
    }
}

pub fn thumb_path(cache_dir: &Path, size: Size, id: i64) -> PathBuf {
    cache_dir.join("thumbs").join(size.dir()).join(format!("{:02x}", id & 0xff)).join(format!("{id}.jpg"))
}

pub fn remove_thumbs(cache_dir: &Path, id: i64) {
    for s in [Size::Small, Size::Large] {
        let _ = std::fs::remove_file(thumb_path(cache_dir, s, id));
    }
}

type Responder = Box<dyn FnOnce(Option<Vec<u8>>) + Send>;
/// Source dimensions on success.
/// (id, path, media_type, orientation)
type BatchRow = (i64, String, i64, u32);
type GenResult = Result<(u32, u32), String>;

struct Job {
    id: i64,
    size: Size,
    respond: Responder,
}

struct Inner {
    db: Arc<Db>,
    cache_dir: PathBuf,
    emit: Emit,
    wake: Mutex<bool>,
    wake_cv: Condvar,
    inflight: Mutex<HashSet<i64>>,
    inflight_cv: Condvar,
    queue: Mutex<Vec<Job>>,
    queue_cv: Condvar,
    generated: AtomicU64,
}

#[derive(Clone)]
pub struct ThumbService {
    inner: Arc<Inner>,
}

impl ThumbService {
    pub fn start(db: Arc<Db>, cache_dir: PathBuf, emit: Emit) -> ThumbService {
        let _ = std::fs::create_dir_all(cache_dir.join("thumbs"));
        let inner = Arc::new(Inner {
            db,
            cache_dir,
            emit,
            wake: Mutex::new(true),
            wake_cv: Condvar::new(),
            inflight: Mutex::new(HashSet::new()),
            inflight_cv: Condvar::new(),
            queue: Mutex::new(Vec::new()),
            queue_cv: Condvar::new(),
            generated: AtomicU64::new(0),
        });
        let svc = ThumbService { inner };

        let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
        let bg_threads = cpus.saturating_sub(2).clamp(1, 6);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(bg_threads)
            .thread_name(|i| format!("thumb-bg-{i}"))
            .build()
            .expect("thumbnail pool");
        let bg = svc.clone();
        std::thread::Builder::new()
            .name("thumb-scheduler".into())
            .spawn(move || bg.background_loop(pool))
            .expect("spawn thumb scheduler");

        for i in 0..ONDEMAND_THREADS {
            let w = svc.clone();
            std::thread::Builder::new()
                .name(format!("thumb-od-{i}"))
                .spawn(move || w.ondemand_loop())
                .expect("spawn on-demand thumb worker");
        }
        svc
    }

    pub fn cache_dir(&self) -> &Path {
        &self.inner.cache_dir
    }

    /// Nudge the background worker (new pending items exist).
    pub fn wake(&self) {
        *self.inner.wake.lock().unwrap() = true;
        self.inner.wake_cv.notify_all();
    }

    /// Serve a thumbnail: from cache when present, else generate on demand.
    /// `respond(None)` means "not available".
    pub fn request(&self, id: i64, size: Size, respond: Responder) {
        let p = thumb_path(&self.inner.cache_dir, size, id);
        if let Ok(bytes) = std::fs::read(&p) {
            return respond(Some(bytes));
        }
        let mut q = self.inner.queue.lock().unwrap();
        q.push(Job { id, size, respond });
        if q.len() > ONDEMAND_QUEUE_CAP {
            // Shed the oldest requests: they were for tiles scrolled past long ago.
            let excess = q.len() - ONDEMAND_QUEUE_CAP;
            let overflow: Vec<Job> = q.drain(..excess).collect();
            drop(q);
            for j in overflow {
                (j.respond)(None);
            }
        } else {
            drop(q);
        }
        self.inner.queue_cv.notify_one();
    }

    pub fn pending_count(conn: &Connection) -> i64 {
        conn.query_row("SELECT count(*) FROM media WHERE thumb_state = 0", [], |r| r.get(0)).unwrap_or(0)
    }

    fn ondemand_loop(&self) {
        let conn = match self.inner.db.connect() {
            Ok(c) => c,
            Err(e) => return log::error!("on-demand thumb worker: {e}"),
        };
        loop {
            let job = {
                let mut q = self.inner.queue.lock().unwrap();
                loop {
                    if let Some(j) = q.pop() {
                        break j; // LIFO: newest request first
                    }
                    q = self.inner.queue_cv.wait(q).unwrap();
                }
            };
            let path = thumb_path(&self.inner.cache_dir, job.size, job.id);
            if !self.claim_or_wait(job.id) {
                // Someone else just generated it.
                (job.respond)(std::fs::read(&path).ok());
                continue;
            }
            if let Ok(bytes) = std::fs::read(&path) {
                self.release(job.id);
                (job.respond)(Some(bytes));
                continue;
            }
            let row: Option<(String, i64, i64, u32)> = conn
                .query_row("SELECT path, media_type, thumb_state, orientation FROM media WHERE id = ?", [job.id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })
                .optional()
                .ok()
                .flatten();
            let result = match row {
                Some((_, _, 2, _)) => None, // known failure; don't retry on every scroll
                Some((src, kind, _, orientation)) => {
                    let res = generate(Path::new(&src), kind_of(kind), orientation, job.id, &self.inner.cache_dir);
                    record_result(&conn, job.id, &self.inner.cache_dir, &res);
                    self.inner.generated.fetch_add(1, Ordering::Relaxed);
                    res.ok().and_then(|_| std::fs::read(&path).ok())
                }
                None => None,
            };
            self.release(job.id);
            (job.respond)(result);
        }
    }

    /// Returns true if we now own `id`; false if another worker generated it
    /// while we waited.
    fn claim_or_wait(&self, id: i64) -> bool {
        let mut set = self.inner.inflight.lock().unwrap();
        if !set.contains(&id) {
            set.insert(id);
            return true;
        }
        let deadline = Instant::now() + Duration::from_secs(30);
        while set.contains(&id) && Instant::now() < deadline {
            set = self.inner.inflight_cv.wait_timeout(set, Duration::from_millis(500)).unwrap().0;
        }
        false
    }

    fn release(&self, id: i64) {
        self.inner.inflight.lock().unwrap().remove(&id);
        self.inner.inflight_cv.notify_all();
    }

    fn background_loop(&self, pool: rayon::ThreadPool) {
        let conn = match self.inner.db.connect() {
            Ok(c) => c,
            Err(e) => return log::error!("thumb worker: {e}"),
        };
        let mut last_emit = Instant::now() - Duration::from_secs(10);
        let mut was_busy = false;
        loop {
            let batch: Vec<BatchRow> = conn
                .prepare_cached(
                    "SELECT id, path, media_type, orientation FROM media
                     WHERE thumb_state = 0 ORDER BY taken_at DESC LIMIT 48",
                )
                .and_then(|mut st| {
                    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                        .collect::<Result<Vec<_>, _>>()
                })
                .unwrap_or_default();

            let mine: Vec<BatchRow> = {
                let mut set = self.inner.inflight.lock().unwrap();
                batch.into_iter().filter(|(id, ..)| set.insert(*id)).collect()
            };

            if mine.is_empty() {
                if was_busy {
                    was_busy = false;
                    self.emit_progress(&conn);
                }
                let mut woke = self.inner.wake.lock().unwrap();
                if !*woke {
                    woke = self.inner.wake_cv.wait_timeout(woke, Duration::from_secs(30)).unwrap().0;
                }
                if !*woke {
                    // Timed out: items may be held by on-demand workers; loop anyway.
                }
                *woke = false;
                continue;
            }
            was_busy = true;

            let cache = self.inner.cache_dir.clone();
            let results: Vec<(i64, GenResult)> = pool.install(|| {
                mine.par_iter()
                    .map(|(id, path, kind, orientation)| {
                        (*id, generate(Path::new(path), kind_of(*kind), *orientation, *id, &cache))
                    })
                    .collect()
            });
            for (id, res) in &results {
                if let Err(e) = res {
                    log::debug!("thumbnail {id} failed: {e}");
                }
                record_result(&conn, *id, &cache, res);
                self.release(*id);
            }
            self.inner.generated.fetch_add(results.len() as u64, Ordering::Relaxed);

            if last_emit.elapsed() > Duration::from_millis(500) {
                last_emit = Instant::now();
                self.emit_progress(&conn);
            }
        }
    }

    fn emit_progress(&self, conn: &Connection) {
        let pending = Self::pending_count(conn);
        (self.inner.emit)(
            "thumbs-progress",
            json!({ "pending": pending, "generated": self.inner.generated.load(Ordering::Relaxed) }),
        );
    }
}

fn kind_of(v: i64) -> MediaKind {
    if v == 1 {
        MediaKind::Video
    } else {
        MediaKind::Photo
    }
}

fn record_result(conn: &Connection, id: i64, cache: &Path, res: &GenResult) {
    let r = match res {
        Ok((w, h)) => conn.execute(
            "UPDATE media SET thumb_state = 1, thumb_path = ?2,
                 width = COALESCE(width, ?3), height = COALESCE(height, ?4)
             WHERE id = ?1",
            params![id, thumb_path(cache, Size::Small, id).to_string_lossy(), w, h],
        ),
        Err(_) => conn.execute("UPDATE media SET thumb_state = 2 WHERE id = ?1", [id]),
    };
    if let Err(e) = r {
        log::warn!("record thumbnail state {id}: {e}");
    }
}

/// Generate both thumbnail sizes for one file. Returns the (oriented) source
/// dimensions when known.
///
/// `orientation` is the EXIF orientation (1-8) recorded at index time. It is
/// only a fallback for when the decoder finds no orientation itself.
pub fn generate(src: &Path, kind: MediaKind, orientation: u32, id: i64, cache_dir: &Path) -> GenResult {
    let (img, dims) = match kind {
        MediaKind::Photo => match decode_photo(src, orientation) {
            Ok(img) => {
                let d = (img.width(), img.height());
                (img, d)
            }
            Err(e) => {
                // HEIC/AVIF and other formats the `image` crate can't read.
                let img = ffmpeg_frame(src, false).map_err(|e2| format!("{e}; ffmpeg: {e2}"))?;
                let d = (img.width(), img.height());
                (img, d)
            }
        },
        MediaKind::Video => {
            let img = ffmpeg_frame(src, true)?;
            let d = (img.width(), img.height());
            (img, d)
        }
    };

    let large =
        if img.width() > LARGE_MAX || img.height() > LARGE_MAX { img.thumbnail(LARGE_MAX, LARGE_MAX) } else { img };
    let (w, h) = (large.width().max(1), large.height().max(1));
    let short = w.min(h) as f64;
    let long = w.max(h) as f64;
    let scale = (SMALL_SHORT_SIDE as f64 / short).min(SMALL_MAX_LONG as f64 / long).min(1.0);
    let small = if scale < 1.0 {
        large.resize_exact(
            ((w as f64 * scale).round() as u32).max(1),
            ((h as f64 * scale).round() as u32).max(1),
            FilterType::Triangle,
        )
    } else {
        large.clone()
    };

    write_jpeg(&flatten(&large), &thumb_path(cache_dir, Size::Large, id), 84)?;
    write_jpeg(&flatten(&small), &thumb_path(cache_dir, Size::Small, id), 80)?;
    Ok(dims)
}

fn decode_photo(src: &Path, indexed_orientation: u32) -> Result<DynamicImage, String> {
    use image::metadata::Orientation;
    let reader = ImageReader::open(src).map_err(|e| e.to_string())?.with_guessed_format().map_err(|e| e.to_string())?;
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    // The decoder's EXIF reader is minimal (strict tag type, no EXIF in some
    // containers); fall back to the orientation kamadak-exif found at scan time.
    let orientation = match decoder.orientation() {
        Ok(o) if o != Orientation::NoTransforms => o,
        _ => {
            u8::try_from(indexed_orientation).ok().and_then(Orientation::from_exif).unwrap_or(Orientation::NoTransforms)
        }
    };
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    img.apply_orientation(orientation);
    Ok(img)
}

/// Grab one frame with ffmpeg (video poster, or still-image fallback).
fn ffmpeg_frame(src: &Path, video: bool) -> Result<DynamicImage, String> {
    let ffmpeg = tools().ffmpeg.as_ref().ok_or("ffmpeg not installed")?;
    let tmp = std::env::temp_dir().join(format!(
        "lumen-frame-{}-{}.jpg",
        std::process::id(),
        FRAME_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    // Only ever shrink: min() keeps small sources at their own size.
    let scale = format!("scale=w='min({LARGE_MAX},iw)':h='min({LARGE_MAX},ih)':force_original_aspect_ratio=decrease");
    // Videos: try a few points so fade-ins and black leaders don't become the
    // poster. Seeks past the end yield no frame; the last attempt (no seek) always works.
    let attempts: &[Option<&str>] = if video { &[Some("1"), Some("4"), Some("12"), None] } else { &[None] };
    let mut last_err = String::from("no frame");
    let mut dark_fallback: Option<DynamicImage> = None;
    for seek in attempts {
        let mut cmd = Command::new(ffmpeg);
        cmd.args(["-v", "error", "-nostdin", "-y"]);
        if let Some(s) = seek {
            cmd.args(["-ss", s]);
        }
        cmd.arg("-i").arg(src).args(["-frames:v", "1", "-vf", &scale, "-q:v", "3"]).arg(&tmp);
        match cmd.output() {
            Ok(out) if out.status.success() && tmp.metadata().map(|m| m.len() > 0).unwrap_or(false) => {
                let img = image::open(&tmp).map_err(|e| e.to_string());
                let _ = std::fs::remove_file(&tmp);
                match img {
                    Ok(img) if video && is_dark(&img) => {
                        dark_fallback.get_or_insert(img);
                    }
                    other => return other,
                }
            }
            Ok(out) => last_err = String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("").to_string(),
            Err(e) => last_err = e.to_string(),
        }
    }
    let _ = std::fs::remove_file(&tmp);
    dark_fallback.ok_or(last_err)
}

/// Nearly black frame (fade-in, lens cap, black leader)?
fn is_dark(img: &DynamicImage) -> bool {
    let small = img.thumbnail(32, 32).to_luma8();
    let n = small.pixels().len().max(1) as u64;
    small.pixels().map(|p| p.0[0] as u64).sum::<u64>() / n < 24
}

static FRAME_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Drop alpha by compositing over the app's dark background.
fn flatten(img: &DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }
    let rgba = img.to_rgba8();
    let bg = [28u16, 28, 32];
    RgbImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let p = rgba.get_pixel(x, y).0;
        let a = p[3] as u16;
        let mix = |c: u8, b: u16| ((c as u16 * a + b * (255 - a)) / 255) as u8;
        image::Rgb([mix(p[0], bg[0]), mix(p[1], bg[1]), mix(p[2], bg[2])])
    })
}

fn write_jpeg(img: &RgbImage, dest: &Path, quality: u8) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = dest.with_extension(format!("tmp{}", FRAME_COUNTER.fetch_add(1, Ordering::Relaxed)));
    {
        let file = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        let mut w = std::io::BufWriter::new(file);
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut w, quality)
            .encode_image(img)
            .map_err(|e| e.to_string())?;
    }
    std::fs::rename(&tmp, dest).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_both_sizes() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("big.png");
        image::RgbaImage::from_fn(3000, 2000, |x, y| image::Rgba([(x % 255) as u8, (y % 255) as u8, 90, 200]))
            .save(&src)
            .unwrap();
        let dims = generate(&src, MediaKind::Photo, 1, 7, dir.path()).unwrap();
        assert_eq!(dims, (3000, 2000));
        let l = image::open(thumb_path(dir.path(), Size::Large, 7)).unwrap();
        let s = image::open(thumb_path(dir.path(), Size::Small, 7)).unwrap();
        assert_eq!((l.width(), l.height()), (1920, 1280));
        assert_eq!(s.height(), SMALL_SHORT_SIDE);
    }

    /// Minimal little-endian TIFF block holding only an Orientation tag, stored
    /// as SHORT (what cameras write) or LONG (which only kamadak-exif accepts).
    fn exif_orientation(o: u32, long: bool) -> Vec<u8> {
        let mut v = b"II\x2a\x00\x08\x00\x00\x00\x01\x00\x12\x01".to_vec();
        v.extend_from_slice(&(if long { 4u16 } else { 3 }).to_le_bytes());
        v.extend_from_slice(&1u32.to_le_bytes());
        v.extend_from_slice(&o.to_le_bytes()); // SHORT value + padding, or LONG
        v.extend_from_slice(&0u32.to_le_bytes());
        v
    }

    /// Write a 60x40 upright scene (red top-left, blue bottom-right) stored the
    /// way a camera would for EXIF orientation `o`.
    fn oriented_jpeg(path: &Path, o: u32, long: bool) {
        use image::metadata::Orientation;
        use image::ImageEncoder;
        let upright = RgbImage::from_fn(60, 40, |x, y| match (x, y) {
            (0..20, 0..14) => image::Rgb([255, 0, 0]),
            (40.., 26..) => image::Rgb([0, 0, 255]),
            _ => image::Rgb([200, 200, 200]),
        });
        let inverse = match o {
            6 => 8,
            8 => 6,
            o => o,
        };
        let mut stored = DynamicImage::ImageRgb8(upright);
        stored.apply_orientation(Orientation::from_exif(inverse as u8).unwrap());
        let stored = stored.to_rgb8();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(std::fs::File::create(path).unwrap(), 95);
        enc.set_exif_metadata(exif_orientation(o, long)).unwrap();
        enc.write_image(&stored, stored.width(), stored.height(), image::ExtendedColorType::Rgb8).unwrap();
    }

    fn assert_upright(cache: &Path, id: i64) {
        for size in [Size::Small, Size::Large] {
            let t = image::open(thumb_path(cache, size, id)).unwrap().to_rgb8();
            assert_eq!(t.dimensions(), (60, 40), "thumb {id} is not landscape");
            let tl = t.get_pixel(3, 3).0;
            let br = t.get_pixel(56, 36).0;
            assert!(tl[0] > 200 && tl[2] < 80, "thumb {id}: top-left should be red, got {tl:?}");
            assert!(br[2] > 200 && br[0] < 80, "thumb {id}: bottom-right should be blue, got {br:?}");
        }
    }

    #[test]
    fn video_poster_skips_black_leader() {
        let Some(ffmpeg) = tools().ffmpeg.as_ref() else {
            return eprintln!("ffmpeg not installed; skipping");
        };
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("fade.mp4");
        let ok = Command::new(ffmpeg)
            .args(["-v", "error", "-f", "lavfi", "-i"])
            .arg("color=c=black:s=320x240:d=3[b];testsrc=s=320x240:d=5[t];[b][t]concat=n=2:v=1")
            .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
            .arg(&src)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            return eprintln!("ffmpeg cannot encode H.264 here; skipping");
        }
        assert_eq!(generate(&src, MediaKind::Video, 1, 1, dir.path()), Ok((320, 240)));
        let poster = image::open(thumb_path(dir.path(), Size::Small, 1)).unwrap();
        assert!(!is_dark(&poster), "poster came from the black leader");
    }

    #[test]
    fn honours_exif_orientation() {
        let dir = tempfile::tempdir().unwrap();
        for o in 1..=8 {
            let src = dir.path().join(format!("o{o}.jpg"));
            oriented_jpeg(&src, o, false);
            let x = crate::metadata::extract(&src, MediaKind::Photo, 0);
            assert_eq!(x.orientation, o);
            assert_eq!((x.width, x.height), (Some(60), Some(40)), "indexed dims for orientation {o}");
            // Indexed orientation deliberately 1: the decoder must find it on its own.
            assert_eq!(generate(&src, MediaKind::Photo, 1, o.into(), dir.path()), Ok((60, 40)));
            assert_upright(dir.path(), o.into());
        }

        // A LONG-typed tag is skipped by the decoder; the indexed value covers it.
        let src = dir.path().join("long6.jpg");
        oriented_jpeg(&src, 6, true);
        let x = crate::metadata::extract(&src, MediaKind::Photo, 0);
        assert_eq!(x.orientation, 6);
        assert_eq!(generate(&src, MediaKind::Photo, x.orientation, 100, dir.path()), Ok((60, 40)));
        assert_upright(dir.path(), 100);
    }
}
