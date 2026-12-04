//! Importing from external sources (folders, SD cards, MTP mounts) into a
//! library root using the directory structure template.
//!
//! Template placeholders:
//!
//! | token | meaning                     | example     |
//! |-------|-----------------------------|-------------|
//! | `%Y`  | year                        | `2009`      |
//! | `%y`  | 2-digit year                | `09`        |
//! | `%m`  | month                       | `03`        |
//! | `%B`  | month name                  | `March`     |
//! | `%b`  | short month name            | `Mar`       |
//! | `%d`  | day                         | `10`        |
//! | `%H`  | hour (24h)                  | `14`        |
//! | `%M`  | minute                      | `05`        |
//! | `%S`  | second                      | `09`        |
//! | `%f`  | original filename, no ext   | `IMG_0001`  |
//! | `%e`  | original extension          | `JPG`       |
//! | `%F`  | original filename with ext  | `IMG_0001.JPG` |
//! | `%t`  | media type                  | `Photos` / `Videos` |
//! | `%%`  | a literal `%`               |             |
//!
//! If the template does not use `%f` or `%F` it describes directories only and
//! the original filename is appended. If it uses `%f` without an extension,
//! the original extension is appended automatically.

use crate::metadata::{self, classify, MediaKind};
use crate::scanner::{skip_dir_name, Job};
use crate::Core;
use chrono::{Datelike, NaiveDateTime, Timelike};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// Render a template to a path relative to the library root.
pub fn render_template(template: &str, dt: &NaiveDateTime, filename: &str, kind: MediaKind) -> PathBuf {
    let template = template.trim().trim_matches('/');
    let template = if template.is_empty() { crate::config::DEFAULT_TEMPLATE } else { template };
    let (stem, ext) = match filename.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, e),
        _ => (filename, ""),
    };
    let uses_name = template.contains("%f") || template.contains("%F");

    let mut out = String::new();
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('Y') => out.push_str(&format!("{:04}", dt.year())),
            Some('y') => out.push_str(&format!("{:02}", dt.year() % 100)),
            Some('m') => out.push_str(&format!("{:02}", dt.month())),
            Some('B') => out.push_str(MONTHS[dt.month0() as usize]),
            Some('b') => out.push_str(&MONTHS[dt.month0() as usize][..3]),
            Some('d') => out.push_str(&format!("{:02}", dt.day())),
            Some('H') => out.push_str(&format!("{:02}", dt.hour())),
            Some('M') => out.push_str(&format!("{:02}", dt.minute())),
            Some('S') => out.push_str(&format!("{:02}", dt.second())),
            Some('f') => out.push_str(stem),
            Some('e') => out.push_str(ext),
            Some('F') => out.push_str(filename),
            Some('t') => out.push_str(if kind == MediaKind::Video { "Videos" } else { "Photos" }),
            Some('%') => out.push('%'),
            Some(other) => {
                out.push('%');
                out.push(other);
            }
            None => out.push('%'),
        }
    }

    // Sanitise: no absolute paths, no `..`, no empty components.
    let mut parts: Vec<String> =
        out.split('/').map(|p| p.trim().replace('\0', "")).filter(|p| !p.is_empty() && p != "." && p != "..").collect();

    if uses_name {
        if let Some(last) = parts.last_mut() {
            if !ext.is_empty() && !last.to_ascii_lowercase().ends_with(&format!(".{}", ext.to_ascii_lowercase())) {
                last.push('.');
                last.push_str(ext);
            }
        } else {
            parts.push(filename.to_string());
        }
    } else {
        parts.push(filename.to_string());
    }
    parts.iter().collect()
}

/// Find a free destination by appending " (1)", " (2)", … before the extension.
pub fn unique_path(dest: &Path) -> PathBuf {
    if !dest.exists() {
        return dest.to_path_buf();
    }
    let stem = dest.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = dest.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let parent = dest.parent().unwrap_or(Path::new(""));
    (1..).map(|n| parent.join(format!("{stem} ({n}){ext}"))).find(|p| !p.exists()).expect("unbounded search")
}

#[derive(Debug, Clone, Deserialize)]
pub struct ImportRequest {
    pub sources: Vec<String>,
    pub root_id: Option<i64>,
    pub template: String,
    /// "copy" (into the structured library) or "in_place" (index where they are).
    pub mode: String,
    pub skip_duplicates: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ImportStatus {
    pub running: bool,
    pub total: u64,
    pub done: u64,
    pub copied: u64,
    pub duplicates: u64,
    pub failed: u64,
    pub current: String,
    pub errors: Vec<String>,
    pub cancelled: bool,
}

#[derive(Debug, Serialize)]
pub struct ImportPreview {
    pub total: usize,
    pub photos: usize,
    pub videos: usize,
    pub bytes: u64,
    pub samples: Vec<(String, String)>,
}

pub fn collect_sources(sources: &[String], cache_dir: &Path) -> Vec<(PathBuf, u64)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for s in sources {
        let p = PathBuf::from(s);
        let walker = walkdir::WalkDir::new(&p).follow_links(true).into_iter().filter_entry(|e| {
            e.depth() == 0
                || !(e.file_type().is_dir()
                    && (e.file_name().to_str().map(skip_dir_name).unwrap_or(true) || e.path() == cache_dir))
        });
        for e in walker.flatten() {
            if e.file_type().is_file() && classify(e.path()).is_some() && seen.insert(e.path().to_path_buf()) {
                let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                out.push((e.into_path(), size));
            }
        }
    }
    out
}

fn capture_time(path: &Path) -> (NaiveDateTime, MediaKind, std::time::SystemTime) {
    let kind = classify(path).unwrap_or(MediaKind::Photo);
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
    let x = metadata::extract(path, kind, metadata::system_time_secs(modified));
    (x.taken_at.unwrap_or_default(), kind, modified)
}

pub fn preview(core: &Core, sources: &[String], template: &str, root: Option<&Path>) -> ImportPreview {
    let files = collect_sources(sources, core.thumbs.cache_dir());
    let photos = files.iter().filter(|(p, _)| classify(p) == Some(MediaKind::Photo)).count();
    let root = root.map(Path::to_path_buf).unwrap_or_default();
    let samples = files
        .par_iter()
        .take(8)
        .map(|(p, _)| {
            let (dt, kind, _) = capture_time(p);
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            (
                p.to_string_lossy().to_string(),
                root.join(render_template(template, &dt, &name, kind)).to_string_lossy().to_string(),
            )
        })
        .collect();
    ImportPreview {
        total: files.len(),
        photos,
        videos: files.len() - photos,
        bytes: files.iter().map(|(_, s)| s).sum(),
        samples,
    }
}

/// Copy files into `root` following the template. Runs on its own thread.
pub fn run_copy_import(core: &Core, req: &ImportRequest, root: &Path) {
    let files = collect_sources(&req.sources, core.thumbs.cache_dir());
    let total = files.len() as u64;
    core.set_import_status(|s| {
        *s = ImportStatus { running: true, total, ..Default::default() };
    });

    let conn = match core.db.connect() {
        Ok(c) => c,
        Err(e) => {
            core.set_import_status(|s| {
                s.running = false;
                s.errors.push(e.to_string());
            });
            return;
        }
    };
    // Quick hash -> sources copied this session, to skip duplicates within one import.
    let mut session: HashMap<String, Vec<PathBuf>> = HashMap::new();
    let mut full = FullHashes::default();
    let mut pending_index: Vec<PathBuf> = Vec::new();
    let mut last_flush = Instant::now();

    for chunk in files.chunks(16) {
        if core.import_cancel.load(Ordering::Relaxed) {
            core.set_import_status(|s| s.cancelled = true);
            break;
        }
        // Metadata + hashing in parallel; copying stays sequential (disk-bound).
        let prepared: Vec<_> = chunk
            .par_iter()
            .map(|(p, size)| {
                let hash = metadata::quick_hash(p, *size).ok();
                let (dt, kind, modified) = capture_time(p);
                (p, *size, hash, dt, kind, modified)
            })
            .collect();

        for (src, size, hash, dt, kind, modified) in prepared {
            core.set_import_status(|s| s.current = src.to_string_lossy().into());
            let result = (|| -> Result<bool, String> {
                // A quick-hash match is only a candidate; skip only when the full contents match.
                if req.skip_duplicates {
                    if let Some(h) = &hash {
                        let candidates: Vec<(i64, String, Option<String>)> = conn
                            .prepare_cached("SELECT id, path, full_hash FROM media WHERE hash = ?1 AND size = ?2")
                            .and_then(|mut st| {
                                st.query_map(rusqlite::params![h, size as i64], |r| {
                                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                                })?
                                .collect()
                            })
                            .map_err(|e| e.to_string())?;
                        for (id, path, stored) in candidates {
                            let theirs = match stored {
                                Some(s) => Some(s),
                                None => {
                                    let computed = full.get(Path::new(&path));
                                    if let Some(c) = &computed {
                                        let _ = conn.execute(
                                            "UPDATE media SET full_hash = ?2 WHERE id = ?1 AND full_hash IS NULL",
                                            rusqlite::params![id, c],
                                        );
                                    }
                                    computed
                                }
                            };
                            if theirs.is_some() && theirs == full.get(src) {
                                return Ok(false);
                            }
                        }
                        let earlier = session.get(h).cloned().unwrap_or_default();
                        if earlier.iter().any(|other| full.same(other, src)) {
                            return Ok(false);
                        }
                    }
                }
                let name = src.file_name().map(|n| n.to_string_lossy().to_string()).ok_or("bad filename")?;
                let rel = render_template(&req.template, &dt, &name, kind);
                debug_assert!(rel.components().all(|c| matches!(c, Component::Normal(_))));
                let wanted = root.join(rel);
                // Same file already at the destination (e.g. re-import): skip.
                if wanted.exists() {
                    let same = std::fs::metadata(&wanted).map(|m| m.len() == size).unwrap_or(false)
                        && hash.is_some()
                        && metadata::quick_hash(&wanted, size).ok() == hash
                        && full.same(&wanted, src);
                    if same {
                        return Ok(false);
                    }
                }
                let dest = unique_path(&wanted);
                let parent = dest.parent().ok_or("bad destination")?;
                std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
                // Copy to a hidden temp name first so watchers never see partial files.
                let tmp = parent.join(format!(".{}.lumen-part", dest.file_name().unwrap().to_string_lossy()));
                std::fs::copy(src, &tmp).map_err(|e| format!("{}: {e}", src.display()))?;
                if let Ok(f) = std::fs::File::options().write(true).open(&tmp) {
                    let _ = f.set_modified(modified);
                }
                std::fs::rename(&tmp, &dest).map_err(|e| {
                    let _ = std::fs::remove_file(&tmp);
                    format!("{}: {e}", dest.display())
                })?;
                if let Some(h) = &hash {
                    session.entry(h.clone()).or_default().push(src.clone());
                }
                pending_index.push(dest);
                Ok(true)
            })();
            core.set_import_status(|s| {
                s.done += 1;
                match &result {
                    Ok(true) => s.copied += 1,
                    Ok(false) => s.duplicates += 1,
                    Err(e) => {
                        s.failed += 1;
                        if s.errors.len() < 20 {
                            s.errors.push(e.clone());
                        }
                    }
                }
            });
        }

        if !pending_index.is_empty() && (pending_index.len() >= 200 || last_flush.elapsed() > Duration::from_secs(3)) {
            let _ = core.index_tx.send(Job::Paths(std::mem::take(&mut pending_index)));
            last_flush = Instant::now();
        }
    }
    if !pending_index.is_empty() {
        let _ = core.index_tx.send(Job::Paths(pending_index));
    }
    core.set_import_status(|s| {
        s.running = false;
        s.current.clear();
    });
    (core.emit)("import-finished", json!({}));
}

/// Memoised full-content hashes for files touched during one import.
#[derive(Default)]
struct FullHashes(HashMap<PathBuf, Option<String>>);

impl FullHashes {
    fn get(&mut self, path: &Path) -> Option<String> {
        self.0.entry(path.to_path_buf()).or_insert_with(|| metadata::full_hash(path).ok()).clone()
    }

    fn same(&mut self, a: &Path, b: &Path) -> bool {
        let a = self.get(a);
        a.is_some() && a == self.get(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt() -> NaiveDateTime {
        NaiveDateTime::parse_from_str("2009-03-10 14:05:09", "%Y-%m-%d %H:%M:%S").unwrap()
    }

    #[test]
    fn default_template() {
        assert_eq!(
            render_template("%Y/%m/%d", &dt(), "IMG_1.JPG", MediaKind::Photo),
            PathBuf::from("2009/03/10/IMG_1.JPG")
        );
        assert_eq!(render_template("", &dt(), "a.jpg", MediaKind::Photo), PathBuf::from("2009/03/10/a.jpg"));
    }

    #[test]
    fn custom_templates() {
        let r = |t: &str, n: &str| render_template(t, &dt(), n, MediaKind::Video);
        assert_eq!(r("%t/%Y/%m - %B", "v.mp4"), PathBuf::from("Videos/2009/03 - March/v.mp4"));
        assert_eq!(r("%Y/%Y-%m-%d_%H%M%S_%f", "clip.MOV"), PathBuf::from("2009/2009-03-10_140509_clip.MOV"));
        assert_eq!(r("%Y/%F", "x.mp4"), PathBuf::from("2009/x.mp4"));
        assert_eq!(r("%Y/%f.%e", "x.mp4"), PathBuf::from("2009/x.mp4"));
        assert_eq!(r("/../%Y/./%b//", "x.mp4"), PathBuf::from("2009/Mar/x.mp4"));
        assert_eq!(r("100%%/%Q", "x.mp4"), PathBuf::from("100%/%Q/x.mp4"));
    }

    #[test]
    fn collision_suffix() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.jpg");
        assert_eq!(unique_path(&p), p);
        std::fs::write(&p, b"x").unwrap();
        assert_eq!(unique_path(&p), d.path().join("a (1).jpg"));
        std::fs::write(d.path().join("a (1).jpg"), b"x").unwrap();
        assert_eq!(unique_path(&p), d.path().join("a (2).jpg"));
    }
}
