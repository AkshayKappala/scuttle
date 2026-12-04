pub mod file_store;

use crate::models::AppDatabase;
use anyhow::{Context, Result};
use directories::ProjectDirs;
use file_store::FileStore;
use std::fs;
use std::path::{Path, PathBuf};

/// Manages Scuttle's on-disk persistence:
/// - `state.json` (atomic temp+rename writes)
/// - `filestore/` (content-addressed immutable blob store)
/// - `downloads/` (temporary/downloaded mod archives)
/// - `nxm_inbox/` (incoming nxm:// handoff queue for single-instance Windows protocol handling)
#[derive(Debug, Clone)]
pub struct AppStorage {
    pub root_dir: PathBuf,
    pub state_path: PathBuf,
    pub downloads_dir: PathBuf,
    pub nxm_inbox_dir: PathBuf,
    pub file_store: FileStore,
}

impl AppStorage {
    pub fn open_default() -> Result<Self> {
        let root_dir = if let Some(proj) = ProjectDirs::from("io", "scuttle", "Scuttle") {
            proj.data_local_dir().to_path_buf()
        } else {
            std::env::current_dir()?.join(".scuttle_data")
        };
        Self::open_at(root_dir)
    }

    pub fn open_at(root_dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(&root_dir)
            .with_context(|| format!("Failed to create app data directory {:?}", root_dir))?;
        let state_path = root_dir.join("state.json");
        let downloads_dir = root_dir.join("downloads");
        let nxm_inbox_dir = root_dir.join("nxm_inbox");
        fs::create_dir_all(&downloads_dir)?;
        fs::create_dir_all(&nxm_inbox_dir)?;

        let file_store = FileStore::new(root_dir.join("filestore"))?;
        Ok(Self {
            root_dir,
            state_path,
            downloads_dir,
            nxm_inbox_dir,
            file_store,
        })
    }

    pub fn load_db(&self) -> Result<AppDatabase> {
        if !self.state_path.is_file() {
            return Ok(AppDatabase::default());
        }
        let raw = fs::read_to_string(&self.state_path)
            .with_context(|| format!("Failed to read {:?}", self.state_path))?;
        let db: AppDatabase = serde_json::from_str(&raw)
            .with_context(|| format!("Failed to parse {:?}", self.state_path))?;
        Ok(db)
    }

    pub fn save_db(&self, db: &AppDatabase) -> Result<()> {
        let json = serde_json::to_string_pretty(db)?;
        let tmp_path = self
            .state_path
            .with_file_name(format!("state.{}.tmp", uuid::Uuid::new_v4()));
        fs::write(&tmp_path, json)
            .with_context(|| format!("Failed to write temp state file {:?}", tmp_path))?;

        // On Windows, fs::rename fails if target exists; remove or replace cleanly.
        #[cfg(windows)]
        {
            if self.state_path.exists() {
                let backup = self.state_path.with_extension("json.bak");
                let _ = fs::remove_file(&backup);
                let _ = fs::rename(&self.state_path, &backup);
                if let Err(err) = fs::rename(&tmp_path, &self.state_path) {
                    let _ = fs::rename(&backup, &self.state_path);
                    let _ = fs::remove_file(&tmp_path);
                    return Err(err).context("Failed to replace state.json");
                }
                let _ = fs::remove_file(&backup);
                return Ok(());
            }
        }

        fs::rename(&tmp_path, &self.state_path)
            .with_context(|| format!("Failed to move temp state into {:?}", self.state_path))?;
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root_dir
    }
}
