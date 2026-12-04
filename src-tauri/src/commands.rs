//! Tauri commands. Every filesystem and database operation the UI needs goes
//! through here; anything slow is handed to a background thread.

use crate::config::{Config, Paths};
use crate::db::{now, Filter};
use crate::importer::{self, ImportPreview, ImportRequest, ImportStatus};
use crate::metadata::{self, browser_displayable, Tools};
use crate::scanner::{Job, ScanStatus};
use crate::thumbs::{remove_thumbs, ThumbService};
use crate::Core;
use rusqlite::{params, params_from_iter, OptionalExtension};
use serde::{Serialize, Serializer};
use serde_json::Value as Json;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::State;

/// Error type returned to the frontend as a plain string.
#[derive(Debug)]
pub struct Error(String);

impl<E: std::fmt::Display> From<E> for Error {
    fn from(e: E) -> Self {
        Error(e.to_string())
    }
}

impl Serialize for Error {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

fn err<T>(msg: impl Into<String>) -> Res<T> {
    Err(Error(msg.into()))
}

type Res<T> = Result<T, Error>;
type Ctx<'a> = State<'a, Arc<Core>>;

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| Error(e.to_string()))?
}

// ---------------------------------------------------------------------------
// Overview & library roots
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct RootInfo {
    id: i64,
    path: String,
    count: i64,
    available: bool,
}

#[derive(Serialize)]
pub struct Overview {
    roots: Vec<RootInfo>,
    total: i64,
    photos: i64,
    videos: i64,
    favorites: i64,
    with_location: i64,
    thumbs_pending: i64,
    tools: Tools,
    paths: Paths,
    config: Config,
    scan: ScanStatus,
    import: ImportStatus,
    pictures_dir: Option<String>,
    media_base_url: String,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_overview(core: Ctx<'_>) -> Res<Overview> {
    let conn = core.db.lock();
    let roots = conn
        .prepare(
            "SELECT r.id, r.path, (SELECT count(*) FROM media m WHERE m.root_id = r.id) FROM roots r ORDER BY r.path",
        )?
        .query_map([], |r| {
            let path: String = r.get(1)?;
            Ok(RootInfo { id: r.get(0)?, available: Path::new(&path).is_dir(), path, count: r.get(2)? })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let (total, photos, videos, favorites, with_location): (i64, i64, i64, i64, i64) = conn.query_row(
        "SELECT count(*), coalesce(sum(media_type = 0), 0), coalesce(sum(media_type = 1), 0),
                coalesce(sum(favorite), 0), coalesce(sum(lat IS NOT NULL), 0) FROM media",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;
    let thumbs_pending = ThumbService::pending_count(&conn);
    drop(conn);
    let pictures_dir = std::env::var_os("HOME")
        .map(|h| PathBuf::from(h).join("Pictures"))
        .filter(|p| p.is_dir())
        .map(|p| p.to_string_lossy().to_string());
    Ok(Overview {
        roots,
        total,
        photos,
        videos,
        favorites,
        with_location,
        thumbs_pending,
        tools: metadata::tools().clone(),
        paths: core.paths.clone(),
        config: core.config(),
        scan: core.scan_status.lock().unwrap().clone(),
        import: core.import_status.lock().unwrap().clone(),
        pictures_dir,
        media_base_url: core.media_base_url.clone(),
    })
}

fn insert_root(core: &Core, path: &str) -> Res<i64> {
    let p = metadata_path(path)?;
    let conn = core.db.lock();
    let existing: Vec<String> =
        conn.prepare("SELECT path FROM roots")?.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
    for e in &existing {
        let e = Path::new(e);
        if p == e {
            return err(format!("{} is already in the library", p.display()));
        }
        if p.starts_with(e) {
            return err(format!("{} is inside library folder {}", p.display(), e.display()));
        }
        if e.starts_with(&p) {
            return err(format!("{} contains library folder {} — remove that folder first", p.display(), e.display()));
        }
    }
    conn.execute("INSERT INTO roots(path, added_at) VALUES (?, ?)", params![p.to_string_lossy(), now()])?;
    Ok(conn.last_insert_rowid())
}

fn metadata_path(path: &str) -> Res<PathBuf> {
    let p = crate::config::expand_home(path.trim());
    let p = p.canonicalize().map_err(|e| Error(format!("{}: {e}", p.display())))?;
    if !p.is_dir() {
        return err(format!("{} is not a folder", p.display()));
    }
    Ok(p)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn add_root(core: Ctx<'_>, path: String) -> Res<i64> {
    let id = insert_root(&core, &path)?;
    let _ = core.index_tx.send(Job::ScanRoot(id));
    let c = core.inner().clone();
    std::thread::spawn(move || c.refresh_watcher());
    Ok(id)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn remove_root(core: Ctx<'_>, id: i64) -> Res<()> {
    let ids: Vec<i64> = {
        let conn = core.db.lock();
        let ids = conn
            .prepare("SELECT id FROM media WHERE root_id = ?")?
            .query_map([id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        conn.execute("DELETE FROM roots WHERE id = ?", [id])?;
        ids
    };
    {
        let mut cfg = core.config.write().unwrap();
        if cfg.import_target_root == Some(id) {
            cfg.import_target_root = None;
            let _ = cfg.save(&core.paths.config_file);
        }
    }
    let c = core.inner().clone();
    std::thread::spawn(move || {
        for i in ids {
            remove_thumbs(&c.paths.cache_dir, i);
        }
        c.refresh_watcher();
    });
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub async fn rescan(core: Ctx<'_>, root_id: Option<i64>) -> Res<()> {
    let _ = core.index_tx.send(match root_id {
        Some(id) => Job::ScanRoot(id),
        None => Job::ScanAll,
    });
    Ok(())
}

// ---------------------------------------------------------------------------
// Browsing
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct Group {
    key: String,
    count: i64,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_groups(core: Ctx<'_>, filter: Filter, group_by: String) -> Res<Vec<Group>> {
    let (where_sql, params) = filter.to_sql();
    let fmt = match group_by.as_str() {
        "year" => "%Y",
        "month" => "%Y-%m",
        "day" => "%Y-%m-%d",
        _ => "",
    };
    let conn = core.db.lock();
    if fmt.is_empty() {
        let count: i64 =
            conn.query_row(&format!("SELECT count(*) FROM media m {where_sql}"), params_from_iter(params), |r| {
                r.get(0)
            })?;
        return Ok(if count > 0 { vec![Group { key: String::new(), count }] } else { vec![] });
    }
    let sql = format!(
        "SELECT strftime('{fmt}', m.taken_at, 'unixepoch') AS k, count(*) FROM media m {where_sql}
         GROUP BY k ORDER BY k DESC"
    );
    let groups = conn
        .prepare(&sql)?
        .query_map(params_from_iter(params), |r| {
            Ok(Group { key: r.get::<_, Option<String>>(0)?.unwrap_or_default(), count: r.get(1)? })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(groups)
}

#[derive(Serialize)]
pub struct Item {
    id: i64,
    media_type: i64,
    taken_at: i64,
    mtime: i64,
    duration: Option<f64>,
    favorite: bool,
    width: Option<i64>,
    height: Option<i64>,
    thumb_state: i64,
    filename: String,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_items(core: Ctx<'_>, filter: Filter, offset: i64, limit: i64) -> Res<Vec<Item>> {
    let (where_sql, mut params) = filter.to_sql();
    params.push(limit.clamp(1, 5000).into());
    params.push(offset.max(0).into());
    let sql = format!(
        "SELECT id, media_type, taken_at, mtime, duration, favorite, width, height, thumb_state, filename
         FROM media m {where_sql} ORDER BY m.taken_at DESC, m.id DESC LIMIT ? OFFSET ?"
    );
    let conn = core.db.lock();
    let items = conn
        .prepare_cached(&sql)?
        .query_map(params_from_iter(params), |r| {
            Ok(Item {
                id: r.get(0)?,
                media_type: r.get(1)?,
                taken_at: r.get(2)?,
                mtime: r.get(3)?,
                duration: r.get(4)?,
                favorite: r.get::<_, i64>(5)? != 0,
                width: r.get(6)?,
                height: r.get(7)?,
                thumb_state: r.get(8)?,
                filename: r.get(9)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(items)
}

/// Ids in display order (for range selection / select all).
#[tauri::command(rename_all = "snake_case")]
pub async fn get_ids(core: Ctx<'_>, filter: Filter, offset: i64, limit: i64) -> Res<Vec<i64>> {
    let (where_sql, mut params) = filter.to_sql();
    params.push(limit.clamp(1, 1_000_000).into());
    params.push(offset.max(0).into());
    let sql = format!("SELECT id FROM media m {where_sql} ORDER BY m.taken_at DESC, m.id DESC LIMIT ? OFFSET ?");
    let conn = core.db.lock();
    let ids = conn.prepare(&sql)?.query_map(params_from_iter(params), |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(ids)
}

#[derive(Serialize)]
pub struct NamedId {
    id: i64,
    name: String,
}

#[derive(Serialize)]
pub struct Detail {
    id: i64,
    path: String,
    dir: String,
    filename: String,
    ext: String,
    media_type: i64,
    size: i64,
    mtime: i64,
    taken_at: i64,
    date_source: String,
    width: Option<i64>,
    height: Option<i64>,
    orientation: i64,
    duration: Option<f64>,
    lat: Option<f64>,
    lon: Option<f64>,
    camera_make: Option<String>,
    camera_model: Option<String>,
    meta: Json,
    hash: Option<String>,
    favorite: bool,
    thumb_state: i64,
    displayable: bool,
    exists: bool,
    tags: Vec<NamedId>,
    albums: Vec<NamedId>,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn get_media(core: Ctx<'_>, id: i64) -> Res<Detail> {
    let conn = core.db.lock();
    let mut d = conn.query_row(
        "SELECT id, path, dir, filename, ext, media_type, size, mtime, taken_at, date_source, width, height,
                orientation, duration, lat, lon, camera_make, camera_model, meta_json, hash, favorite, thumb_state
         FROM media WHERE id = ?",
        [id],
        |r| {
            let ext: String = r.get(4)?;
            let path: String = r.get(1)?;
            Ok(Detail {
                id: r.get(0)?,
                exists: Path::new(&path).exists(),
                path,
                dir: r.get(2)?,
                filename: r.get(3)?,
                displayable: browser_displayable(&ext),
                ext,
                media_type: r.get(5)?,
                size: r.get(6)?,
                mtime: r.get(7)?,
                taken_at: r.get(8)?,
                date_source: r.get(9)?,
                width: r.get(10)?,
                height: r.get(11)?,
                orientation: r.get(12)?,
                duration: r.get(13)?,
                lat: r.get(14)?,
                lon: r.get(15)?,
                camera_make: r.get(16)?,
                camera_model: r.get(17)?,
                meta: r.get::<_, Option<String>>(18)?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Json::Null),
                hash: r.get(19)?,
                favorite: r.get::<_, i64>(20)? != 0,
                thumb_state: r.get(21)?,
                tags: vec![],
                albums: vec![],
            })
        },
    )?;
    d.tags = conn
        .prepare("SELECT t.id, t.name FROM tags t JOIN media_tags mt ON mt.tag_id = t.id WHERE mt.media_id = ? ORDER BY t.name")?
        .query_map([id], |r| Ok(NamedId { id: r.get(0)?, name: r.get(1)? }))?
        .collect::<Result<_, _>>()?;
    d.albums = conn
        .prepare("SELECT a.id, a.name FROM albums a JOIN album_items ai ON ai.album_id = a.id WHERE ai.media_id = ? ORDER BY a.name")?
        .query_map([id], |r| Ok(NamedId { id: r.get(0)?, name: r.get(1)? }))?
        .collect::<Result<_, _>>()?;
    Ok(d)
}

// ---------------------------------------------------------------------------
// Organisation: favorites, tags, albums
// ---------------------------------------------------------------------------

#[tauri::command(rename_all = "snake_case")]
pub async fn set_favorite(core: Ctx<'_>, ids: Vec<i64>, value: bool) -> Res<()> {
    let conn = core.db.lock();
    let tx = conn.unchecked_transaction()?;
    for id in ids {
        tx.execute("UPDATE media SET favorite = ? WHERE id = ?", params![value as i64, id])?;
    }
    tx.commit()?;
    Ok(())
}

#[derive(Serialize)]
pub struct TagInfo {
    id: i64,
    name: String,
    count: i64,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn list_tags(core: Ctx<'_>) -> Res<Vec<TagInfo>> {
    let conn = core.db.lock();
    let tags = conn
        .prepare(
            "SELECT t.id, t.name, (SELECT count(*) FROM media_tags mt WHERE mt.tag_id = t.id) FROM tags t ORDER BY t.name COLLATE NOCASE",
        )?
        .query_map([], |r| Ok(TagInfo { id: r.get(0)?, name: r.get(1)?, count: r.get(2)? }))?
        .collect::<Result<_, _>>()?;
    Ok(tags)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn add_tags(core: Ctx<'_>, ids: Vec<i64>, names: Vec<String>) -> Res<()> {
    let conn = core.db.lock();
    let tx = conn.unchecked_transaction()?;
    for name in names.iter().map(|n| n.trim()).filter(|n| !n.is_empty()) {
        tx.execute("INSERT OR IGNORE INTO tags(name) VALUES (?)", [name])?;
        let tag_id: i64 = tx.query_row("SELECT id FROM tags WHERE name = ?", [name], |r| r.get(0))?;
        for id in &ids {
            tx.execute("INSERT OR IGNORE INTO media_tags(media_id, tag_id) VALUES (?, ?)", params![id, tag_id])?;
        }
    }
    tx.commit()?;
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub async fn remove_tags(core: Ctx<'_>, ids: Vec<i64>, tag_ids: Vec<i64>) -> Res<()> {
    let conn = core.db.lock();
    let tx = conn.unchecked_transaction()?;
    for t in &tag_ids {
        for id in &ids {
            tx.execute("DELETE FROM media_tags WHERE media_id = ? AND tag_id = ?", params![id, t])?;
        }
    }
    // Drop tags that are no longer used.
    tx.execute("DELETE FROM tags WHERE id NOT IN (SELECT DISTINCT tag_id FROM media_tags)", [])?;
    tx.commit()?;
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub async fn delete_tag(core: Ctx<'_>, id: i64) -> Res<()> {
    core.db.lock().execute("DELETE FROM tags WHERE id = ?", [id])?;
    Ok(())
}

#[derive(Serialize)]
pub struct AlbumInfo {
    id: i64,
    name: String,
    count: i64,
    cover_id: Option<i64>,
    cover_mtime: Option<i64>,
    created_at: i64,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn list_albums(core: Ctx<'_>) -> Res<Vec<AlbumInfo>> {
    let conn = core.db.lock();
    let albums = conn
        .prepare(
            "SELECT a.id, a.name, a.created_at,
                    (SELECT count(*) FROM album_items ai WHERE ai.album_id = a.id),
                    (SELECT m.id FROM album_items ai JOIN media m ON m.id = ai.media_id
                       WHERE ai.album_id = a.id ORDER BY m.taken_at DESC LIMIT 1) AS cover
             FROM albums a ORDER BY a.name COLLATE NOCASE",
        )?
        .query_map([], |r| {
            Ok(AlbumInfo {
                id: r.get(0)?,
                name: r.get(1)?,
                created_at: r.get(2)?,
                count: r.get(3)?,
                cover_id: r.get(4)?,
                cover_mtime: None,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut albums = albums;
    for a in &mut albums {
        if let Some(c) = a.cover_id {
            a.cover_mtime = conn.query_row("SELECT mtime FROM media WHERE id = ?", [c], |r| r.get(0)).optional()?;
        }
    }
    Ok(albums)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn create_album(core: Ctx<'_>, name: String, ids: Vec<i64>) -> Res<i64> {
    let name = name.trim();
    if name.is_empty() {
        return err("Album name cannot be empty");
    }
    let conn = core.db.lock();
    let tx = conn.unchecked_transaction()?;
    tx.execute("INSERT INTO albums(name, created_at, updated_at) VALUES (?, ?, ?)", params![name, now(), now()])?;
    let id = tx.last_insert_rowid();
    for m in ids {
        tx.execute(
            "INSERT OR IGNORE INTO album_items(album_id, media_id, added_at) VALUES (?, ?, ?)",
            params![id, m, now()],
        )?;
    }
    tx.commit()?;
    Ok(id)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn rename_album(core: Ctx<'_>, id: i64, name: String) -> Res<()> {
    let name = name.trim();
    if name.is_empty() {
        return err("Album name cannot be empty");
    }
    core.db.lock().execute("UPDATE albums SET name = ?, updated_at = ? WHERE id = ?", params![name, now(), id])?;
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub async fn delete_album(core: Ctx<'_>, id: i64) -> Res<()> {
    core.db.lock().execute("DELETE FROM albums WHERE id = ?", [id])?;
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub async fn add_to_album(core: Ctx<'_>, album_id: i64, ids: Vec<i64>) -> Res<usize> {
    let conn = core.db.lock();
    let tx = conn.unchecked_transaction()?;
    let mut added = 0;
    for m in ids {
        added += tx.execute(
            "INSERT OR IGNORE INTO album_items(album_id, media_id, added_at) VALUES (?, ?, ?)",
            params![album_id, m, now()],
        )?;
    }
    tx.execute("UPDATE albums SET updated_at = ? WHERE id = ?", params![now(), album_id])?;
    tx.commit()?;
    Ok(added)
}

#[tauri::command(rename_all = "snake_case")]
pub async fn remove_from_album(core: Ctx<'_>, album_id: i64, ids: Vec<i64>) -> Res<()> {
    let conn = core.db.lock();
    let tx = conn.unchecked_transaction()?;
    for m in ids {
        tx.execute("DELETE FROM album_items WHERE album_id = ? AND media_id = ?", params![album_id, m])?;
    }
    tx.commit()?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Folders, places, duplicates
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct FolderInfo {
    root_id: i64,
    dir: String,
    count: i64,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn list_folders(core: Ctx<'_>) -> Res<Vec<FolderInfo>> {
    let conn = core.db.lock();
    let rows = conn
        .prepare("SELECT root_id, dir, count(*) FROM media GROUP BY root_id, dir ORDER BY dir")?
        .query_map([], |r| Ok(FolderInfo { root_id: r.get(0)?, dir: r.get(1)?, count: r.get(2)? }))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

#[derive(Serialize)]
pub struct Place {
    lat: f64,
    lon: f64,
    count: i64,
    cover_id: i64,
    first: i64,
    last: i64,
}

/// GPS-tagged items clustered on a ~11 km grid (0.1°).
#[tauri::command(rename_all = "snake_case")]
pub async fn list_places(core: Ctx<'_>) -> Res<Vec<Place>> {
    let conn = core.db.lock();
    let rows = conn
        .prepare(
            "SELECT round(lat, 1) AS la, round(lon, 1) AS lo, count(*), max(id), min(taken_at), max(taken_at)
             FROM media WHERE lat IS NOT NULL GROUP BY la, lo ORDER BY count(*) DESC",
        )?
        .query_map([], |r| {
            Ok(Place {
                lat: r.get(0)?,
                lon: r.get(1)?,
                count: r.get(2)?,
                cover_id: r.get(3)?,
                first: r.get(4)?,
                last: r.get(5)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

#[derive(Serialize)]
pub struct DupItem {
    id: i64,
    path: String,
    mtime: i64,
    taken_at: i64,
    width: Option<i64>,
    height: Option<i64>,
}

#[derive(Serialize)]
pub struct DupGroup {
    hash: String,
    size: i64,
    items: Vec<DupItem>,
}

#[derive(Serialize)]
pub struct Duplicates {
    total_groups: i64,
    wasted_bytes: i64,
    groups: Vec<DupGroup>,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn list_duplicates(core: Ctx<'_>, offset: i64, limit: i64) -> Res<Duplicates> {
    let conn = core.db.lock();
    let (total_groups, wasted_bytes): (i64, i64) = conn.query_row(
        "SELECT count(*), coalesce(sum(size * (n - 1)), 0) FROM
           (SELECT max(size) AS size, count(*) AS n FROM media WHERE full_hash IS NOT NULL
            GROUP BY full_hash HAVING n > 1)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let heads: Vec<(String, i64)> = conn
        .prepare(
            "SELECT full_hash, max(size) FROM media WHERE full_hash IS NOT NULL GROUP BY full_hash
             HAVING count(*) > 1 ORDER BY max(size) DESC LIMIT ? OFFSET ?",
        )?
        .query_map(params![limit, offset], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut st = conn.prepare(
        "SELECT id, path, mtime, taken_at, width, height FROM media WHERE full_hash = ? ORDER BY taken_at, path",
    )?;
    let mut groups = Vec::new();
    for (hash, size) in heads {
        let items = st
            .query_map([&hash], |r| {
                Ok(DupItem {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    mtime: r.get(2)?,
                    taken_at: r.get(3)?,
                    width: r.get(4)?,
                    height: r.get(5)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        groups.push(DupGroup { hash, size, items });
    }
    Ok(Duplicates { total_groups, wasted_bytes, groups })
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

#[tauri::command(rename_all = "snake_case")]
pub async fn get_config(core: Ctx<'_>) -> Res<Config> {
    Ok(core.config())
}

#[derive(Serialize)]
pub struct SaveResult {
    restart_required: bool,
}

#[tauri::command(rename_all = "snake_case")]
pub async fn save_config(core: Ctx<'_>, config: Config) -> Res<SaveResult> {
    let old = core.config();
    config.save(&core.paths.config_file)?;
    *core.config.write().unwrap() = config.clone();
    if old.watch_folders != config.watch_folders {
        let c = core.inner().clone();
        std::thread::spawn(move || c.refresh_watcher());
    }
    let norm = |s: &Option<String>| s.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    Ok(SaveResult {
        restart_required: norm(&old.db_path) != norm(&config.db_path)
            || norm(&old.cache_dir) != norm(&config.cache_dir),
    })
}

// ---------------------------------------------------------------------------
// Import / export
// ---------------------------------------------------------------------------

fn root_path(core: &Core, id: i64) -> Res<PathBuf> {
    core.db
        .lock()
        .query_row("SELECT path FROM roots WHERE id = ?", [id], |r| r.get::<_, String>(0))
        .optional()?
        .map(PathBuf::from)
        .ok_or_else(|| Error("Choose a library folder to import into".into()))
}

#[tauri::command(rename_all = "snake_case")]
pub async fn import_preview(core: Ctx<'_>, request: ImportRequest) -> Res<ImportPreview> {
    let root = request.root_id.and_then(|id| root_path(&core, id).ok());
    let c = core.inner().clone();
    blocking(move || Ok(importer::preview(&c, &request.sources, &request.template, root.as_deref()))).await
}

#[tauri::command(rename_all = "snake_case")]
pub async fn start_import(core: Ctx<'_>, request: ImportRequest) -> Res<()> {
    if request.sources.is_empty() {
        return err("Choose at least one source folder");
    }
    if core.import_status.lock().unwrap().running {
        return err("An import is already running");
    }
    if request.mode == "in_place" {
        let mut added = 0;
        for s in &request.sources {
            let id = insert_root(&core, s)?;
            let _ = core.index_tx.send(Job::ScanRoot(id));
            added += 1;
        }
        if added > 0 {
            let c = core.inner().clone();
            std::thread::spawn(move || c.refresh_watcher());
        }
        return Ok(());
    }

    let root_id = request.root_id.ok_or_else(|| Error("Choose a library folder to import into".into()))?;
    let root = root_path(&core, root_id)?;
    {
        let mut cfg = core.config.write().unwrap();
        cfg.import_template = request.template.clone();
        cfg.import_target_root = Some(root_id);
        cfg.import_skip_duplicates = request.skip_duplicates;
        let _ = cfg.save(&core.paths.config_file);
    }
    core.import_cancel.store(false, Ordering::Relaxed);
    core.set_import_status(|s| *s = ImportStatus { running: true, ..Default::default() });
    let c = core.inner().clone();
    std::thread::Builder::new().name("import".into()).spawn(move || importer::run_copy_import(&c, &request, &root))?;
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub async fn cancel_import(core: Ctx<'_>) -> Res<()> {
    core.import_cancel.store(true, Ordering::Relaxed);
    Ok(())
}

#[tauri::command(rename_all = "snake_case")]
pub async fn export_items(core: Ctx<'_>, ids: Vec<i64>, dest: String) -> Res<usize> {
    let dest = metadata_path(&dest)?;
    let paths: Vec<String> = {
        let conn = core.db.lock();
        let mut st = conn.prepare("SELECT path FROM media WHERE id = ?")?;
        ids.iter().filter_map(|id| st.query_row([id], |r| r.get(0)).ok()).collect()
    };
    blocking(move || {
        let mut n = 0;
        for p in paths {
            let src = Path::new(&p);
            let Some(name) = src.file_name() else { continue };
            let target = importer::unique_path(&dest.join(name));
            std::fs::copy(src, &target).map_err(|e| Error(format!("{}: {e}", src.display())))?;
            n += 1;
        }
        Ok(n)
    })
    .await
}

fn item_path(core: &Core, id: i64) -> Res<PathBuf> {
    core.db
        .lock()
        .query_row("SELECT path FROM media WHERE id = ?", [id], |r| r.get::<_, String>(0))
        .map(PathBuf::from)
        .map_err(Error::from)
}

fn xdg_open(p: &Path) -> Res<()> {
    #[cfg(target_os = "macos")]
    let cmd = "open";
    #[cfg(target_os = "windows")]
    let cmd = "explorer";
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let cmd = "xdg-open";
    std::process::Command::new(cmd).arg(p).spawn()?;
    Ok(())
}

/// Open the containing folder in the system file manager.
#[tauri::command(rename_all = "snake_case")]
pub async fn reveal_item(core: Ctx<'_>, id: i64) -> Res<()> {
    let p = item_path(&core, id)?;
    xdg_open(p.parent().unwrap_or(&p))
}

/// Open the file in the system's default application.
#[tauri::command(rename_all = "snake_case")]
pub async fn open_item(core: Ctx<'_>, id: i64) -> Res<()> {
    xdg_open(&item_path(&core, id)?)
}

#[derive(Serialize)]
pub struct Device {
    name: String,
    path: String,
    kind: String,
}

/// Removable media and phones mounted by the desktop (udisks / gvfs MTP).
#[tauri::command(rename_all = "snake_case")]
pub async fn detect_devices() -> Res<Vec<Device>> {
    let user = std::env::var("USER").unwrap_or_default();
    let uid = std::fs::metadata("/proc/self").map(|m| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            m.uid()
        }
        #[cfg(not(unix))]
        {
            let _ = m;
            0
        }
    });
    let mut bases: Vec<(PathBuf, &str)> = vec![
        (PathBuf::from(format!("/run/media/{user}")), "drive"),
        (PathBuf::from(format!("/media/{user}")), "drive"),
    ];
    if let Ok(uid) = uid {
        bases.push((PathBuf::from(format!("/run/user/{uid}/gvfs")), "phone"));
    }
    let mut out = Vec::new();
    for (base, kind) in bases {
        let Ok(rd) = std::fs::read_dir(&base) else { continue };
        for e in rd.flatten() {
            let path = e.path();
            if !path.is_dir() {
                continue;
            }
            let raw = e.file_name().to_string_lossy().to_string();
            if kind == "phone" && !(raw.starts_with("mtp:") || raw.starts_with("gphoto2:")) {
                continue; // network shares, cloud drives, …
            }
            let name = if kind == "phone" {
                // gvfs names look like "mtp:host=SAMSUNG_Galaxy_S21_R58N..."; make it readable.
                raw.split_once("host=").map(|(_, h)| h.replace('_', " ")).unwrap_or(raw)
            } else {
                raw
            };
            // Prefer the DCIM folder when present.
            let dcim = ["DCIM", "Internal storage/DCIM", "Internal shared storage/DCIM", "Phone/DCIM"]
                .iter()
                .map(|d| path.join(d))
                .find(|p| p.is_dir());
            out.push(Device { name, path: dcim.unwrap_or(path).to_string_lossy().to_string(), kind: kind.to_string() });
        }
    }
    Ok(out)
}
