//! User settings, persisted as JSON in the app's config directory.
//!
//! The config file itself always lives at `<app_config_dir>/config.json` so it
//! can be found before anything else is opened. Everything else (database,
//! thumbnail cache) defaults to the app data directory but may be relocated.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_TEMPLATE: &str = "%Y/%m/%d";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Custom SQLite database location. `None` = `<app_data_dir>/lumen.db`.
    pub db_path: Option<String>,
    /// Custom thumbnail cache directory. `None` = `<app_data_dir>/cache`.
    pub cache_dir: Option<String>,
    /// Directory structure template applied when importing (copying) files.
    pub import_template: String,
    /// Library root that imports are copied into by default.
    pub import_target_root: Option<i64>,
    /// Skip files whose content already exists in the library.
    pub import_skip_duplicates: bool,
    /// Watch library folders for changes while the app runs.
    pub watch_folders: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            db_path: None,
            cache_dir: None,
            import_template: DEFAULT_TEMPLATE.to_string(),
            import_target_root: None,
            import_skip_duplicates: true,
            watch_folders: true,
        }
    }
}

impl Config {
    pub fn load(file: &Path) -> Config {
        match std::fs::read_to_string(file) {
            Ok(s) => serde_json::from_str(&s).unwrap_or_else(|e| {
                log::warn!("invalid config {}: {e}; using defaults", file.display());
                Config::default()
            }),
            Err(_) => Config::default(),
        }
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = file.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).expect("serialize config"))?;
        std::fs::rename(tmp, file)
    }
}

/// Resolved on-disk locations.
#[derive(Clone, Debug, Serialize)]
pub struct Paths {
    pub config_file: PathBuf,
    pub db_path: PathBuf,
    pub cache_dir: PathBuf,
}

impl Paths {
    pub fn resolve(config_dir: &Path, data_dir: &Path, cfg: &Config) -> Paths {
        let pick = |custom: &Option<String>, default: PathBuf| match custom {
            Some(s) if !s.trim().is_empty() => expand_home(s.trim()),
            _ => default,
        };
        Paths {
            config_file: config_dir.join("config.json"),
            db_path: pick(&cfg.db_path, data_dir.join("lumen.db")),
            cache_dir: pick(&cfg.cache_dir, data_dir.join("cache")),
        }
    }
}

pub fn expand_home(s: &str) -> PathBuf {
    if let Some(rest) = s.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(s)
}
