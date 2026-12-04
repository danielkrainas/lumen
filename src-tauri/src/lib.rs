//! Lumen — local-first photo & video albums.
//!
//! Architecture: the Rust side owns every filesystem and database operation;
//! the Svelte frontend only renders and calls commands. Heavy work runs on
//! dedicated threads:
//!
//! * `indexer`         — scanning/metadata ([`scanner`])
//! * `thumb-*`         — thumbnail generation ([`thumbs`])
//! * `import`          — copying files into the library ([`importer`])
//! * `watch-debounce`  — filesystem notifications ([`watcher`])
//!
//! Images reach the webview through the custom `lumen://` protocol
//! ([`protocol`]) so no file paths are exposed to the page.

pub mod commands;
pub mod config;
pub mod db;
pub mod importer;
pub mod media_server;
pub mod metadata;
pub mod protocol;
pub mod scanner;
pub mod thumbs;
pub mod watcher;

use config::{Config, Paths};
use crossbeam_channel::Sender;
use db::Db;
use importer::ImportStatus;
use scanner::{Job, ScanStatus};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};
use thumbs::ThumbService;

/// Event sink (wraps `AppHandle::emit`; a no-op in tests).
pub type Emit = Arc<dyn Fn(&str, serde_json::Value) + Send + Sync>;

pub struct Core {
    pub db: Arc<Db>,
    pub paths: Paths,
    pub config: RwLock<Config>,
    pub thumbs: ThumbService,
    pub emit: Emit,
    pub index_tx: Sender<Job>,
    /// Loopback URL prefix for streaming videos (see [`media_server`]).
    pub media_base_url: String,
    pub scan_status: Mutex<ScanStatus>,
    pub import_status: Mutex<ImportStatus>,
    pub import_cancel: AtomicBool,
    watcher: Mutex<Option<watcher::LibraryWatcher>>,
    last_scan_emit: Mutex<Instant>,
    last_import_emit: Mutex<Instant>,
}

impl Core {
    pub fn new(config_dir: &Path, data_dir: &Path, emit: Emit) -> Result<Arc<Core>, String> {
        let config = Config::load(&config_dir.join("config.json"));
        let paths = Paths::resolve(config_dir, data_dir, &config);
        std::fs::create_dir_all(&paths.cache_dir).map_err(|e| format!("{}: {e}", paths.cache_dir.display()))?;
        let db = Arc::new(Db::open(&paths.db_path).map_err(|e| format!("{}: {e}", paths.db_path.display()))?);
        let thumbs = ThumbService::start(db.clone(), paths.cache_dir.clone(), emit.clone());
        let media = media_server::start(db.clone()).map_err(|e| format!("media server: {e}"))?;
        let (index_tx, index_rx) = crossbeam_channel::unbounded();
        let long_ago = Instant::now() - Duration::from_secs(60);
        let core = Arc::new(Core {
            db,
            paths,
            config: RwLock::new(config),
            thumbs,
            emit,
            index_tx,
            media_base_url: media.base_url,
            scan_status: Mutex::new(ScanStatus { phase: "Idle".into(), ..Default::default() }),
            import_status: Mutex::new(ImportStatus::default()),
            import_cancel: AtomicBool::new(false),
            watcher: Mutex::new(None),
            last_scan_emit: Mutex::new(long_ago),
            last_import_emit: Mutex::new(long_ago),
        });
        let c = core.clone();
        std::thread::Builder::new()
            .name("indexer".into())
            .spawn(move || scanner::indexer_loop(c, index_rx))
            .map_err(|e| e.to_string())?;
        Ok(core)
    }

    pub fn config(&self) -> Config {
        self.config.read().unwrap().clone()
    }

    pub fn root_paths(&self) -> Vec<PathBuf> {
        let conn = self.db.lock();
        let mut st = conn.prepare("SELECT path FROM roots").expect("prepare roots");
        st.query_map([], |r| r.get::<_, String>(0))
            .map(|rows| rows.flatten().map(PathBuf::from).collect())
            .unwrap_or_default()
    }

    /// (Re)start the filesystem watcher for the current roots.
    pub fn refresh_watcher(&self) {
        let mut slot = self.watcher.lock().unwrap();
        *slot = None;
        if self.config().watch_folders {
            let roots: Vec<PathBuf> = self.root_paths().into_iter().filter(|p| p.is_dir()).collect();
            if !roots.is_empty() {
                *slot = watcher::start(&roots, self.paths.cache_dir.clone(), self.index_tx.clone());
            }
        }
    }

    pub fn set_scan_status(&self, f: impl FnOnce(&mut ScanStatus)) {
        let snapshot = {
            let mut s = self.scan_status.lock().unwrap();
            f(&mut s);
            s.clone()
        };
        if throttle(&self.last_scan_emit, !snapshot.running) {
            (self.emit)("scan-progress", serde_json::json!(snapshot));
        }
    }

    pub fn add_scan_counts(&self, added: u64, updated: u64, removed: u64) {
        let mut s = self.scan_status.lock().unwrap();
        s.added += added;
        s.updated += updated;
        s.removed += removed;
    }

    pub fn set_import_status(&self, f: impl FnOnce(&mut ImportStatus)) {
        let snapshot = {
            let mut s = self.import_status.lock().unwrap();
            f(&mut s);
            s.clone()
        };
        if throttle(&self.last_import_emit, !snapshot.running) {
            (self.emit)("import-progress", serde_json::json!(snapshot));
        }
    }

    pub fn emit_library_changed(&self) {
        (self.emit)("library-changed", serde_json::json!({}));
    }
}

/// Rate-limit progress events to ~10/s; always pass `force` events through.
fn throttle(last: &Mutex<Instant>, force: bool) -> bool {
    let mut l = last.lock().unwrap();
    if force || l.elapsed() >= Duration::from_millis(100) {
        *l = Instant::now();
        true
    } else {
        false
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("lumen_lib=info")).init();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .register_asynchronous_uri_scheme_protocol("lumen", protocol::handle)
        .setup(|app| {
            let config_dir = app.path().app_config_dir()?;
            let data_dir = app.path().app_data_dir()?;
            let handle = app.handle().clone();
            let emit: Emit = Arc::new(move |event, payload| {
                let _ = handle.emit(event, payload);
            });
            let core = Core::new(&config_dir, &data_dir, emit)?;
            log::info!("database: {}", core.paths.db_path.display());
            log::info!("thumbnail cache: {}", core.paths.cache_dir.display());
            app.manage(core.clone());
            // Catch up on changes made while the app was closed, then watch.
            let _ = core.index_tx.send(Job::ScanAll);
            std::thread::spawn(move || core.refresh_watcher());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_overview,
            commands::add_root,
            commands::remove_root,
            commands::rescan,
            commands::get_groups,
            commands::get_items,
            commands::get_ids,
            commands::get_media,
            commands::set_favorite,
            commands::list_tags,
            commands::add_tags,
            commands::remove_tags,
            commands::delete_tag,
            commands::list_albums,
            commands::create_album,
            commands::rename_album,
            commands::delete_album,
            commands::add_to_album,
            commands::remove_from_album,
            commands::list_folders,
            commands::list_places,
            commands::list_duplicates,
            commands::get_config,
            commands::save_config,
            commands::import_preview,
            commands::start_import,
            commands::cancel_import,
            commands::export_items,
            commands::reveal_item,
            commands::open_item,
            commands::detect_devices,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Lumen");
}
