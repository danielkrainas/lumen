//! SQLite media index: connection setup, schema, and the shared query filter.

use rusqlite::{types::Value, Connection, OpenFlags};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

pub type DbResult<T> = rusqlite::Result<T>;

const SCHEMA_VERSION: i64 = 3;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS roots (
    id        INTEGER PRIMARY KEY,
    path      TEXT NOT NULL UNIQUE,
    added_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS media (
    -- AUTOINCREMENT: ids are never reused, so cached thumbnails can't go stale.
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    root_id      INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
    path         TEXT NOT NULL UNIQUE,
    dir          TEXT NOT NULL,
    filename     TEXT NOT NULL,
    ext          TEXT NOT NULL,
    media_type   INTEGER NOT NULL,          -- 0 = photo, 1 = video
    size         INTEGER NOT NULL,
    mtime        INTEGER NOT NULL,          -- unix seconds
    taken_at     INTEGER NOT NULL,          -- capture time, local wall-clock encoded as unix seconds
    date_source  TEXT NOT NULL,             -- exif | video | filename | mtime
    width        INTEGER,
    height       INTEGER,
    orientation  INTEGER NOT NULL DEFAULT 1,
    duration     REAL,
    lat          REAL,
    lon          REAL,
    camera_make  TEXT,
    camera_model TEXT,
    meta_json    TEXT,
    hash         TEXT,                      -- quick fingerprint (size + first/last 64 KiB)
    full_hash    TEXT,                      -- full BLAKE3, computed only when quick hashes collide
    thumb_path   TEXT,
    thumb_state  INTEGER NOT NULL DEFAULT 0, -- 0 = pending, 1 = ready, 2 = failed
    favorite     INTEGER NOT NULL DEFAULT 0,
    indexed_at   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS media_taken ON media(taken_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS media_dir   ON media(dir);
CREATE INDEX IF NOT EXISTS media_hash  ON media(hash);
CREATE INDEX IF NOT EXISTS media_full_hash ON media(full_hash) WHERE full_hash IS NOT NULL;
CREATE INDEX IF NOT EXISTS media_root  ON media(root_id);
CREATE INDEX IF NOT EXISTS media_thumb ON media(thumb_state, taken_at DESC);
CREATE INDEX IF NOT EXISTS media_geo   ON media(lat, lon) WHERE lat IS NOT NULL;

CREATE TABLE IF NOT EXISTS tags (
    id   INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE
);
CREATE TABLE IF NOT EXISTS media_tags (
    media_id INTEGER NOT NULL REFERENCES media(id) ON DELETE CASCADE,
    tag_id   INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (media_id, tag_id)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS media_tags_tag ON media_tags(tag_id);

CREATE TABLE IF NOT EXISTS albums (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS album_items (
    album_id INTEGER NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
    media_id INTEGER NOT NULL REFERENCES media(id) ON DELETE CASCADE,
    added_at INTEGER NOT NULL,
    PRIMARY KEY (album_id, media_id)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS album_items_media ON album_items(media_id);
"#;

/// Owns the database location and one shared connection for quick UI queries.
/// Background workers open their own connections via [`Db::connect`]; WAL mode
/// lets readers proceed while a writer is active.
pub struct Db {
    path: PathBuf,
    conn: Mutex<Connection>,
}

impl Db {
    pub fn open(path: &Path) -> DbResult<Db> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = open_conn(path)?;
        migrate(&conn)?;
        Ok(Db { path: path.to_path_buf(), conn: Mutex::new(conn) })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Open a fresh connection (for worker threads).
    pub fn connect(&self) -> DbResult<Connection> {
        open_conn(&self.path)
    }

    /// Lock the shared connection.
    pub fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn open_conn(path: &Path) -> DbResult<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_secs(15))?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA temp_store = MEMORY;
         PRAGMA cache_size = -32000;",
    )?;
    Ok(conn)
}

fn migrate(conn: &Connection) -> DbResult<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version < SCHEMA_VERSION {
        // Must exist before SCHEMA creates its index (CREATE TABLE IF NOT EXISTS won't add it).
        let has_table: bool =
            conn.query_row("SELECT count(*) FROM sqlite_master WHERE name = 'media'", [], |r| r.get::<_, i64>(0))? > 0;
        let has_full_hash: bool =
            conn.query_row("SELECT count(*) FROM pragma_table_info('media') WHERE name = 'full_hash'", [], |r| {
                r.get::<_, i64>(0)
            })? > 0;
        if has_table && !has_full_hash {
            conn.execute_batch("ALTER TABLE media ADD COLUMN full_hash TEXT")?;
        }
        conn.execute_batch(SCHEMA)?;
        if version < 2 {
            // v1 stored raw sensor dimensions for quarter-turn EXIF orientations;
            // store the upright size instead.
            conn.execute(
                "UPDATE media SET width = height, height = width WHERE media_type = 0 AND orientation BETWEEN 5 AND 8",
                [],
            )?;
        }
        conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION}"))?;
    }
    Ok(())
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Filter shared by the timeline, albums, folders, search and places views.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct Filter {
    /// "photo", "video" or anything else for all.
    pub kind: Option<String>,
    /// Free text: matches filename or tag name (substring, case-insensitive).
    pub query: Option<String>,
    /// Inclusive bounds on `taken_at` (local wall-clock seconds).
    pub date_from: Option<i64>,
    pub date_to: Option<i64>,
    /// Items must carry all of these tags.
    pub tags: Vec<i64>,
    pub favorites: bool,
    pub album_id: Option<i64>,
    pub root_id: Option<i64>,
    /// Restrict to a directory (absolute path).
    pub dir: Option<String>,
    /// Include sub-directories of `dir`.
    pub recursive: bool,
    /// [min_lat, max_lat, min_lon, max_lon]
    pub geo: Option<[f64; 4]>,
    /// Only items that share their content hash with another item.
    pub duplicates: bool,
}

impl Filter {
    /// Returns a `WHERE ...` clause (or empty string) over alias `m`, plus params.
    pub fn to_sql(&self) -> (String, Vec<Value>) {
        let mut clauses: Vec<String> = Vec::new();
        let mut params: Vec<Value> = Vec::new();

        match self.kind.as_deref() {
            Some("photo") => clauses.push("m.media_type = 0".into()),
            Some("video") => clauses.push("m.media_type = 1".into()),
            _ => {}
        }
        if let Some(q) = self.query.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
            let pattern = format!("%{}%", escape_like(q));
            clauses.push(
                "(m.filename LIKE ? ESCAPE '\\' OR m.id IN (SELECT mt.media_id FROM media_tags mt \
                 JOIN tags t ON t.id = mt.tag_id WHERE t.name LIKE ? ESCAPE '\\'))"
                    .into(),
            );
            params.push(Value::Text(pattern.clone()));
            params.push(Value::Text(pattern));
        }
        if let Some(from) = self.date_from {
            clauses.push("m.taken_at >= ?".into());
            params.push(Value::Integer(from));
        }
        if let Some(to) = self.date_to {
            clauses.push("m.taken_at <= ?".into());
            params.push(Value::Integer(to));
        }
        if !self.tags.is_empty() {
            let marks = vec!["?"; self.tags.len()].join(",");
            clauses.push(format!(
                "m.id IN (SELECT media_id FROM media_tags WHERE tag_id IN ({marks}) \
                 GROUP BY media_id HAVING count(*) = {})",
                self.tags.len()
            ));
            params.extend(self.tags.iter().map(|t| Value::Integer(*t)));
        }
        if self.favorites {
            clauses.push("m.favorite = 1".into());
        }
        if let Some(album) = self.album_id {
            clauses.push("m.id IN (SELECT media_id FROM album_items WHERE album_id = ?)".into());
            params.push(Value::Integer(album));
        }
        if let Some(root) = self.root_id {
            clauses.push("m.root_id = ?".into());
            params.push(Value::Integer(root));
        }
        if let Some(dir) = self.dir.as_deref() {
            let dir = dir.trim_end_matches('/');
            if self.recursive {
                // Prefix match on "dir/" using a range scan: '/' (0x2F) < '0' (0x30).
                clauses.push("(m.dir = ? OR (m.dir >= ? AND m.dir < ?))".into());
                params.push(Value::Text(dir.to_string()));
                params.push(Value::Text(format!("{dir}/")));
                params.push(Value::Text(format!("{dir}0")));
            } else {
                clauses.push("m.dir = ?".into());
                params.push(Value::Text(dir.to_string()));
            }
        }
        if let Some([lat0, lat1, lon0, lon1]) = self.geo {
            clauses.push("(m.lat BETWEEN ? AND ? AND m.lon BETWEEN ? AND ?)".into());
            params.extend([lat0, lat1, lon0, lon1].map(Value::Real));
        }
        if self.duplicates {
            clauses.push(
                "m.full_hash IN (SELECT full_hash FROM media WHERE full_hash IS NOT NULL
                                 GROUP BY full_hash HAVING count(*) > 1)"
                    .into(),
            );
        }

        if clauses.is_empty() {
            (String::new(), params)
        } else {
            (format!("WHERE {}", clauses.join(" AND ")), params)
        }
    }
}

fn escape_like(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v2_migration_stores_upright_dimensions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        {
            let db = Db::open(&path).unwrap();
            let c = db.lock();
            c.execute("INSERT INTO roots(path, added_at) VALUES ('/p', 0)", []).unwrap();
            // (media_type, orientation, width, height) as a v1 index stored them.
            for (i, (kind, o, w, h)) in
                [(0, 6, 4000, 3000), (0, 3, 4000, 3000), (1, 1, 1080, 1920), (0, 8, 300, 200)].into_iter().enumerate()
            {
                c.execute(
                    "INSERT INTO media(root_id,path,dir,filename,ext,media_type,size,mtime,taken_at,date_source,
                                       indexed_at,orientation,width,height)
                     VALUES (1,?1,'/p','f','jpg',?2,1,0,0,'mtime',0,?3,?4,?5)",
                    rusqlite::params![format!("/p/{i}"), kind, o, w, h],
                )
                .unwrap();
            }
            c.execute_batch("PRAGMA user_version = 1").unwrap();
        }
        let db = Db::open(&path).unwrap();
        let c = db.lock();
        let dims: Vec<(i64, i64)> = c
            .prepare("SELECT width, height FROM media ORDER BY id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(dims, [(3000, 4000), (4000, 3000), (1080, 1920), (200, 300)]);
        // Reopening at v2 must not swap again.
        drop(c);
        drop(db);
        let db = Db::open(&path).unwrap();
        let w: i64 = db.lock().query_row("SELECT width FROM media WHERE path = '/p/0'", [], |r| r.get(0)).unwrap();
        assert_eq!(w, 3000);
    }

    #[test]
    fn schema_creates_and_filter_runs() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        let c = db.lock();
        c.execute("INSERT INTO roots(path, added_at) VALUES ('/p', 0)", []).unwrap();
        for (i, d) in ["/p/a", "/p/a/b", "/p/ab", "/p/c"].iter().enumerate() {
            c.execute(
                "INSERT INTO media(root_id,path,dir,filename,ext,media_type,size,mtime,taken_at,date_source,indexed_at)
                 VALUES (1,?1,?2,?3,'jpg',0,1,0,?4,'mtime',0)",
                rusqlite::params![format!("{d}/f{i}.jpg"), d, format!("f{i}_x.jpg"), i as i64],
            )
            .unwrap();
        }
        let count = |f: &Filter| -> i64 {
            let (w, p) = f.to_sql();
            c.query_row(&format!("SELECT count(*) FROM media m {w}"), rusqlite::params_from_iter(p), |r| r.get(0))
                .unwrap()
        };
        assert_eq!(count(&Filter::default()), 4);
        let rec = Filter { dir: Some("/p/a".into()), recursive: true, ..Default::default() };
        assert_eq!(count(&rec), 2, "recursive must not match sibling /p/ab");
        let flat = Filter { dir: Some("/p/a".into()), ..Default::default() };
        assert_eq!(count(&flat), 1);
        let q = Filter { query: Some("F2_".into()), ..Default::default() };
        assert_eq!(count(&q), 1);
        let d = Filter { date_from: Some(1), date_to: Some(2), ..Default::default() };
        assert_eq!(count(&d), 2);
    }
}
