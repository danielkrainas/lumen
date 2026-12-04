//! Library indexer: walks root folders, extracts metadata for new/changed
//! files in parallel, and keeps the SQLite index in sync. All work happens on
//! a single dedicated thread that receives [`Job`]s; extraction fans out to
//! rayon.

use crate::db::now;
use crate::metadata::{self, classify, ext_of, Extracted, MediaKind};
use crate::thumbs::remove_thumbs;
use crate::Core;
use crossbeam_channel::Receiver;
use rayon::prelude::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub enum Job {
    /// Full incremental scan of one root.
    ScanRoot(i64),
    /// Incremental scan of every root.
    ScanAll,
    /// Re-check specific paths (from the file watcher or an import).
    Paths(Vec<PathBuf>),
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ScanStatus {
    pub running: bool,
    pub phase: String,
    pub root: String,
    pub done: u64,
    pub total: u64,
    pub added: u64,
    pub updated: u64,
    pub removed: u64,
    pub message: Option<String>,
}

/// One directory to reconcile.
#[derive(Clone, Debug)]
struct Scope {
    root_id: i64,
    root: PathBuf,
    dir: PathBuf,
    recursive: bool,
}

#[derive(Debug)]
struct FileStat {
    path: PathBuf,
    size: u64,
    mtime: i64,
}

struct Existing {
    id: i64,
    size: u64,
    mtime: i64,
}

/// Directory names never descended into.
pub fn skip_dir_name(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "@eaDir" | "#recycle" | "$RECYCLE.BIN" | "System Volume Information")
}

pub fn indexer_loop(core: Arc<Core>, rx: Receiver<Job>) {
    let conn = match core.db.connect() {
        Ok(c) => c,
        Err(e) => return log::error!("indexer: cannot open db: {e}"),
    };
    while let Ok(first) = rx.recv() {
        // Coalesce everything queued so a burst of events becomes one pass.
        let mut jobs = vec![first];
        while let Ok(j) = rx.try_recv() {
            jobs.push(j);
        }
        let roots = load_roots(&conn);
        let mut scopes: Vec<Scope> = Vec::new();
        let mut full_root_ids: HashSet<i64> = HashSet::new();
        for job in jobs {
            match job {
                Job::ScanAll => full_root_ids.extend(roots.iter().map(|r| r.0)),
                Job::ScanRoot(id) => {
                    full_root_ids.insert(id);
                }
                Job::Paths(paths) => {
                    for p in paths {
                        if let Some(s) = scope_for_path(&roots, &p) {
                            scopes.push(s);
                        }
                    }
                }
            }
        }
        for (id, root) in &roots {
            if full_root_ids.contains(id) {
                scopes.push(Scope { root_id: *id, root: root.clone(), dir: root.clone(), recursive: true });
            }
        }
        let scopes = dedupe_scopes(scopes);
        if scopes.is_empty() {
            continue;
        }
        let quiet = full_root_ids.is_empty();
        if let Err(e) = run_scopes(&core, &conn, scopes, quiet) {
            log::error!("scan failed: {e}");
            core.set_scan_status(|s| {
                s.running = false;
                s.message = Some(format!("Scan failed: {e}"));
            });
        }
    }
}

fn load_roots(conn: &Connection) -> Vec<(i64, PathBuf)> {
    conn.prepare("SELECT id, path FROM roots ORDER BY length(path) DESC")
        .and_then(|mut st| {
            st.query_map([], |r| Ok((r.get::<_, i64>(0)?, PathBuf::from(r.get::<_, String>(1)?))))?
                .collect::<Result<Vec<_>, _>>()
        })
        .unwrap_or_default()
}

fn scope_for_path(roots: &[(i64, PathBuf)], p: &Path) -> Option<Scope> {
    let (root_id, root) = roots.iter().find(|(_, r)| p.starts_with(r))?;
    // Ignore anything inside a hidden/system directory below the root.
    if p.strip_prefix(root).ok()?.components().any(|c| c.as_os_str().to_str().map(skip_dir_name).unwrap_or(false)) {
        return None;
    }
    let (dir, recursive) = if p.is_dir() {
        (p.to_path_buf(), true)
    } else if p.is_file() || classify(p).is_some() {
        (p.parent()?.to_path_buf(), false)
    } else {
        // Vanished path without a media extension: probably a directory.
        (p.to_path_buf(), true)
    };
    Some(Scope { root_id: *root_id, root: root.clone(), dir, recursive })
}

/// Drop scopes that are covered by a recursive scope (or duplicates).
fn dedupe_scopes(mut scopes: Vec<Scope>) -> Vec<Scope> {
    scopes.sort_by(|a, b| a.dir.cmp(&b.dir).then(b.recursive.cmp(&a.recursive)));
    let mut out: Vec<Scope> = Vec::new();
    for s in scopes {
        let covered = out
            .iter()
            .any(|o| (o.recursive && s.dir.starts_with(&o.dir)) || (o.dir == s.dir && o.recursive >= s.recursive));
        if !covered {
            out.push(s);
        }
    }
    out
}

fn run_scopes(core: &Core, conn: &Connection, scopes: Vec<Scope>, quiet: bool) -> rusqlite::Result<()> {
    let started = Instant::now();
    let mut changed_total = 0u64;
    let mut stale: Vec<(i64, String)> = Vec::new();
    let mut moved: HashSet<i64> = HashSet::new();
    let cache_dir = core.thumbs.cache_dir().to_path_buf();

    if !quiet {
        core.set_scan_status(|s| {
            *s = ScanStatus { running: true, phase: "Looking for files".into(), ..Default::default() };
        });
    }

    for scope in &scopes {
        if !scope.root.is_dir() {
            // Unmounted drive or deleted folder: never wipe the index for it.
            core.set_scan_status(|s| {
                s.message = Some(format!("Library folder not available: {}", scope.root.display()));
            });
            continue;
        }
        if !quiet {
            core.set_scan_status(|s| {
                s.phase = "Looking for files".into();
                s.root = scope.root.to_string_lossy().into();
            });
        }

        let files = walk(&scope.dir, scope.recursive, &cache_dir);
        let existing = load_existing(conn, scope)?;
        let seen: HashSet<&str> = files.iter().filter_map(|f| f.path.to_str()).collect();
        for (path, e) in &existing {
            if !seen.contains(path.as_str()) {
                stale.push((e.id, path.clone()));
            }
        }
        let todo: Vec<FileStat> = files
            .into_iter()
            .filter(|f| match f.path.to_str().and_then(|p| existing.get(p)) {
                Some(e) => e.size != f.size || e.mtime != f.mtime,
                None => true,
            })
            .collect();

        if todo.is_empty() {
            continue;
        }
        changed_total += todo.len() as u64;
        let total = todo.len() as u64;
        if !quiet {
            core.set_scan_status(|s| {
                s.phase = "Reading metadata".into();
                s.done = 0;
                s.total = total;
            });
        }

        let mut last_refresh = Instant::now();
        for (i, chunk) in todo.chunks(128).enumerate() {
            let records: Vec<(&FileStat, MediaKind, Extracted, Option<String>)> = chunk
                .par_iter()
                .filter_map(|f| {
                    let kind = classify(&f.path)?;
                    let x = metadata::extract(&f.path, kind, f.mtime);
                    let hash = metadata::quick_hash(&f.path, f.size).ok();
                    Some((f, kind, x, hash))
                })
                .collect();

            let tx = conn.unchecked_transaction()?;
            for (f, kind, x, hash) in &records {
                match write_record(&tx, scope.root_id, f, *kind, x, hash.as_deref(), &existing, &cache_dir) {
                    Ok(Write::Moved(id)) => {
                        moved.insert(id);
                        core.add_scan_counts(0, 1, 0);
                    }
                    Ok(Write::Inserted) => core.add_scan_counts(1, 0, 0),
                    Ok(Write::Updated) => core.add_scan_counts(0, 1, 0),
                    Err(e) => log::warn!("index {}: {e}", f.path.display()),
                }
            }
            tx.commit()?;

            let done = ((i + 1) * 128).min(todo.len()) as u64;
            if !quiet {
                core.set_scan_status(|s| {
                    s.done = done;
                    s.root = chunk.last().map(|f| f.path.to_string_lossy().into()).unwrap_or_default();
                });
            }
            core.thumbs.wake();
            if last_refresh.elapsed() > Duration::from_millis(1500) {
                last_refresh = Instant::now();
                core.emit_library_changed();
            }
        }
    }

    // Remove rows for files that disappeared (unless they were detected as moves).
    let mut removed = 0u64;
    if !stale.is_empty() {
        let tx = conn.unchecked_transaction()?;
        for (id, path) in &stale {
            if moved.contains(id) || Path::new(path).exists() {
                continue;
            }
            tx.execute("DELETE FROM media WHERE id = ?", [id])?;
            remove_thumbs(&cache_dir, *id);
            removed += 1;
        }
        tx.commit()?;
        core.add_scan_counts(0, 0, removed);
    }

    let verified = verify_duplicates(core, conn, quiet)?;

    if changed_total > 0 || removed > 0 || verified > 0 {
        core.emit_library_changed();
        core.thumbs.wake();
    }
    log::info!(
        "scan of {} scope(s): {changed_total} changed, {removed} removed in {:?}",
        scopes.len(),
        started.elapsed()
    );
    if !quiet {
        core.set_scan_status(|s| {
            s.running = false;
            s.phase = "Up to date".into();
        });
    }
    Ok(())
}

/// Compute full hashes for every file whose quick hash collides with another
/// file's and that has not been verified yet. Collisions are rare, so this is
/// usually a single cheap query. Returns how many files were hashed.
pub fn verify_duplicates(core: &Core, conn: &Connection, quiet: bool) -> rusqlite::Result<u64> {
    let todo: Vec<(i64, String)> = conn
        .prepare(
            "SELECT id, path FROM media WHERE full_hash IS NULL AND hash IN
               (SELECT hash FROM media WHERE hash IS NOT NULL GROUP BY hash HAVING count(*) > 1)
             ORDER BY size",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    if todo.is_empty() {
        return Ok(0);
    }
    let total = todo.len() as u64;
    if !quiet {
        core.set_scan_status(|s| {
            s.phase = "Checking duplicates".into();
            s.done = 0;
            s.total = total;
        });
    }
    let mut done = 0u64;
    // Small chunks: some of these are multi-gigabyte videos.
    for chunk in todo.chunks(8) {
        let hashed: Vec<(i64, String)> = chunk
            .par_iter()
            .filter_map(|(id, path)| metadata::full_hash(Path::new(path)).ok().map(|h| (*id, h)))
            .collect();
        for (id, h) in &hashed {
            conn.execute("UPDATE media SET full_hash = ?2 WHERE id = ?1", params![id, h])?;
        }
        done += chunk.len() as u64;
        if !quiet {
            core.set_scan_status(|s| {
                s.done = done;
                s.root = chunk.last().map(|c| c.1.clone()).unwrap_or_default();
            });
        }
    }
    Ok(total)
}

fn walk(dir: &Path, recursive: bool, cache_dir: &Path) -> Vec<FileStat> {
    let mut out = Vec::new();
    let mut it = walkdir::WalkDir::new(dir).follow_links(false);
    if !recursive {
        it = it.max_depth(1);
    }
    let it = it.into_iter().filter_entry(|e| {
        if e.depth() == 0 {
            return true;
        }
        if e.file_type().is_dir() {
            let name = e.file_name().to_str().unwrap_or("");
            return !skip_dir_name(name) && e.path() != cache_dir;
        }
        !e.file_name().to_str().map(|n| n.starts_with('.')).unwrap_or(true)
    });
    for entry in it.flatten() {
        if !entry.file_type().is_file() || classify(entry.path()).is_none() {
            continue;
        }
        let Ok(md) = entry.metadata() else { continue };
        let mtime = md.modified().map(metadata::system_time_secs).unwrap_or(0);
        out.push(FileStat { path: entry.into_path(), size: md.len(), mtime });
    }
    out
}

fn load_existing(conn: &Connection, scope: &Scope) -> rusqlite::Result<HashMap<String, Existing>> {
    let dir = scope.dir.to_string_lossy().trim_end_matches('/').to_string();
    let (sql, args): (&str, Vec<String>) = if scope.recursive {
        (
            "SELECT id, path, size, mtime FROM media WHERE root_id = ?1 AND (dir = ?2 OR (dir >= ?3 AND dir < ?4))",
            vec![dir.clone(), format!("{dir}/"), format!("{dir}0")],
        )
    } else {
        ("SELECT id, path, size, mtime FROM media WHERE root_id = ?1 AND dir = ?2", vec![dir])
    };
    let mut st = conn.prepare(sql)?;
    let mut params: Vec<rusqlite::types::Value> = vec![scope.root_id.into()];
    params.extend(args.into_iter().map(rusqlite::types::Value::from));
    let rows = st.query_map(rusqlite::params_from_iter(params), |r| {
        Ok((r.get::<_, String>(1)?, Existing { id: r.get(0)?, size: r.get::<_, i64>(2)? as u64, mtime: r.get(3)? }))
    })?;
    rows.collect()
}

enum Write {
    Inserted,
    Updated,
    Moved(i64),
}

#[allow(clippy::too_many_arguments)]
fn write_record(
    conn: &Connection,
    root_id: i64,
    f: &FileStat,
    kind: MediaKind,
    x: &Extracted,
    hash: Option<&str>,
    existing: &HashMap<String, Existing>,
    cache_dir: &Path,
) -> rusqlite::Result<Write> {
    let path = f.path.to_string_lossy().to_string();
    let dir = f.path.parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    let filename = f.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let taken = x.taken_at.map(|t| t.and_utc().timestamp()).unwrap_or(f.mtime);
    let meta = if x.meta.is_empty() { None } else { Some(serde_json::Value::Object(x.meta.clone()).to_string()) };

    if let Some(e) = existing.get(&path) {
        remove_thumbs(cache_dir, e.id);
        conn.execute(
            "UPDATE media SET size=?2, mtime=?3, taken_at=?4, date_source=?5, width=?6, height=?7, orientation=?8,
                 duration=?9, lat=?10, lon=?11, camera_make=?12, camera_model=?13, meta_json=?14, hash=?15,
                 full_hash=NULL, thumb_state=0, thumb_path=NULL, indexed_at=?16
             WHERE id=?1",
            params![
                e.id,
                f.size as i64,
                f.mtime,
                taken,
                x.date_source,
                x.width,
                x.height,
                x.orientation,
                x.duration,
                x.lat,
                x.lon,
                x.make,
                x.model,
                meta,
                hash,
                now()
            ],
        )?;
        return Ok(Write::Updated);
    }

    // Move detection: same content already indexed at a path that no longer exists.
    // The old file is gone, so a full-hash check is only possible when one was stored.
    if let Some(h) = hash {
        let candidates: Vec<(i64, String, Option<String>)> = conn
            .prepare_cached("SELECT id, path, full_hash FROM media WHERE hash = ?1 AND size = ?2")?
            .query_map(params![h, f.size as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let mut new_full: Option<Option<String>> = None;
        let moved_from = candidates.into_iter().find(|(_, p, stored)| {
            if Path::new(p).exists() {
                return false;
            }
            match stored {
                None => true,
                Some(stored) => {
                    new_full.get_or_insert_with(|| metadata::full_hash(&f.path).ok()).as_deref() == Some(stored)
                }
            }
        });
        if let Some((id, ..)) = moved_from {
            conn.execute(
                "UPDATE media SET root_id=?2, path=?3, dir=?4, filename=?5, mtime=?6, indexed_at=?7 WHERE id=?1",
                params![id, root_id, path, dir, filename, f.mtime, now()],
            )?;
            return Ok(Write::Moved(id));
        }
    }

    let existed: Option<i64> =
        conn.query_row("SELECT id FROM media WHERE path = ?", [&path], |r| r.get(0)).optional()?;
    if let Some(id) = existed {
        remove_thumbs(cache_dir, id);
    }
    conn.execute(
        "INSERT INTO media (root_id, path, dir, filename, ext, media_type, size, mtime, taken_at, date_source,
             width, height, orientation, duration, lat, lon, camera_make, camera_model, meta_json, hash, indexed_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)
         ON CONFLICT(path) DO UPDATE SET size=excluded.size, mtime=excluded.mtime, taken_at=excluded.taken_at,
             date_source=excluded.date_source, width=excluded.width, height=excluded.height,
             orientation=excluded.orientation, duration=excluded.duration, lat=excluded.lat, lon=excluded.lon,
             camera_make=excluded.camera_make, camera_model=excluded.camera_model, meta_json=excluded.meta_json,
             hash=excluded.hash, full_hash=NULL, thumb_state=0, thumb_path=NULL, indexed_at=excluded.indexed_at",
        params![
            root_id,
            path,
            dir,
            filename,
            ext_of(&f.path),
            kind as i64,
            f.size as i64,
            f.mtime,
            taken,
            x.date_source,
            x.width,
            x.height,
            x.orientation,
            x.duration,
            x.lat,
            x.lon,
            x.make,
            x.model,
            meta,
            hash,
            now()
        ],
    )?;
    Ok(if existed.is_some() { Write::Updated } else { Write::Inserted })
}

/// Emit-friendly snapshot of the scan status.
pub fn status_json(s: &ScanStatus) -> serde_json::Value {
    json!(s)
}
