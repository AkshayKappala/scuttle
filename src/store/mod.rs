pub mod file_store;

use crate::models::{AppConfig, AppDatabase};
use anyhow::{Context, Result};
use directories::BaseDirs;
use file_store::FileStore;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

/// Manages Scuttle's on-disk persistence using standard Windows AppData locations:
/// - Config (`%APPDATA%\Scuttle\config.json`): Nexus API key, account status, preferences
/// - Local Data (`%LOCALAPPDATA%\Scuttle\`):
///   - `state.json` (managed games, library, loadouts — atomic temp+rename writes)
///   - `filestore/` (content-addressed immutable blob store)
///   - `downloads/` (temporary/downloaded mod archives)
///   - `nxm_inbox/` (incoming nxm:// handoff queue for single-instance Windows protocol handling)
#[derive(Debug, Clone)]
pub struct AppStorage {
    pub root_dir: PathBuf,
    pub config_path: PathBuf,
    pub state_path: PathBuf,
    pub downloads_dir: PathBuf,
    pub nxm_inbox_dir: PathBuf,
    pub file_store: FileStore,
}

impl AppStorage {
    pub fn open_default() -> Result<Self> {
        let (root_dir, config_path) = if let Some(base) = BaseDirs::new() {
            let local_root = base.data_local_dir().join("Scuttle");
            let roaming_cfg = base.config_dir().join("Scuttle").join("config.json");

            let legacy_roots = vec![
                base.data_local_dir().join("scuttle").join("Scuttle").join("data"),
                base.data_local_dir().join("modloom").join("ModLoom").join("data"),
            ];
            migrate_legacy_data_if_needed(&local_root, &legacy_roots);

            (local_root, roaming_cfg)
        } else {
            let fallback = std::env::current_dir()?.join(".scuttle_data");
            let cfg = fallback.join("config.json");
            (fallback, cfg)
        };

        Self::open_at_with_config(root_dir, config_path)
    }

    pub fn open_at(root_dir: PathBuf) -> Result<Self> {
        let config_path = root_dir.join("config.json");
        Self::open_at_with_config(root_dir, config_path)
    }

    pub fn open_at_with_config(root_dir: PathBuf, config_path: PathBuf) -> Result<Self> {
        fs::create_dir_all(&root_dir)
            .with_context(|| format!("Failed to create app data directory {:?}", root_dir))?;
        if let Some(cfg_parent) = config_path.parent() {
            fs::create_dir_all(cfg_parent)
                .with_context(|| format!("Failed to create config directory {:?}", cfg_parent))?;
        }
        let state_path = root_dir.join("state.json");
        let downloads_dir = root_dir.join("downloads");
        let nxm_inbox_dir = root_dir.join("nxm_inbox");
        fs::create_dir_all(&downloads_dir)?;
        fs::create_dir_all(&nxm_inbox_dir)?;

        let file_store = FileStore::new(root_dir.join("filestore"))?;
        Ok(Self {
            root_dir,
            config_path,
            state_path,
            downloads_dir,
            nxm_inbox_dir,
            file_store,
        })
    }

    pub fn load_db(&self) -> Result<AppDatabase> {
        let mut db = if self.state_path.is_file() {
            let raw = fs::read_to_string(&self.state_path)
                .with_context(|| format!("Failed to read {:?}", self.state_path))?;
            serde_json::from_str::<AppDatabase>(&raw)
                .with_context(|| format!("Failed to parse {:?}", self.state_path))?
        } else {
            AppDatabase::default()
        };

        if self.config_path.is_file() {
            if let Ok(raw_cfg) = fs::read_to_string(&self.config_path) {
                if let Ok(cfg) = serde_json::from_str::<AppConfig>(&raw_cfg) {
                    db.config = cfg;
                }
            }
        } else if self.state_path.is_file() {
            // Seed standalone config.json on first load after migration.
            let _ = write_json_atomic(&self.config_path, &db.config);
        }

        Ok(db)
    }

    pub fn save_db(&self, db: &AppDatabase) -> Result<()> {
        write_json_atomic(&self.config_path, &db.config)?;
        write_json_atomic(&self.state_path, db)?;
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root_dir
    }
}

fn write_json_atomic<T: Serialize>(target: &Path, value: &T) -> Result<()> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(value)?;
    let file_stem = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("data");
    let tmp_path = target.with_file_name(format!("{file_stem}.{}.tmp", uuid::Uuid::new_v4()));
    fs::write(&tmp_path, json)
        .with_context(|| format!("Failed to write temp file {:?}", tmp_path))?;

    #[cfg(windows)]
    {
        if target.exists() {
            let backup = target.with_file_name(format!("{file_stem}.bak"));
            let _ = fs::remove_file(&backup);
            let _ = fs::rename(target, &backup);
            if let Err(err) = fs::rename(&tmp_path, target) {
                let _ = fs::rename(&backup, target);
                let _ = fs::remove_file(&tmp_path);
                return Err(err).with_context(|| format!("Failed to replace {:?}", target));
            }
            let _ = fs::remove_file(&backup);
            return Ok(());
        }
    }

    fs::rename(&tmp_path, target)
        .with_context(|| format!("Failed to move temp file into {:?}", target))?;
    Ok(())
}

/// One-time non-destructive migration from older `ProjectDirs` paths (`scuttle\Scuttle\data`
/// or `modloom\ModLoom\data`) into `%LOCALAPPDATA%\Scuttle\`.
fn migrate_legacy_data_if_needed(target_root: &Path, legacy_roots: &[PathBuf]) {
    if target_root.join("state.json").is_file() {
        return;
    }

    let mut candidates: Vec<(std::time::SystemTime, &PathBuf)> = legacy_roots
        .iter()
        .filter_map(|dir| {
            let state = dir.join("state.json");
            let modified = fs::metadata(&state).ok()?.modified().ok()?;
            Some((modified, dir))
        })
        .collect();

    if candidates.is_empty() {
        return;
    }

    // Pick the most recently updated legacy state.json as primary.
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    let _ = fs::create_dir_all(target_root);

    let primary = candidates[0].1;
    let _ = fs::copy(primary.join("state.json"), target_root.join("state.json"));

    // Copy any filestore blobs and downloads from all legacy roots without overwriting existing blobs.
    for (_, legacy) in candidates {
        copy_dir_missing(&legacy.join("filestore"), &target_root.join("filestore"));
        copy_dir_missing(&legacy.join("downloads"), &target_root.join("downloads"));
    }
}

fn copy_dir_missing(src: &Path, dst: &Path) {
    if !src.is_dir() {
        return;
    }
    for entry in WalkDir::new(src).into_iter().filter_map(|e| e.ok()) {
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(src) else {
            continue;
        };
        let target = dst.join(rel);
        if target.exists() {
            continue;
        }
        if let Some(parent) = target.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::copy(entry.path(), target);
    }
}
