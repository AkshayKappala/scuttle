use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Normalize a relative path to use forward slashes and reject traversal segments.
pub fn normalize_rel_path(raw: &str) -> Option<String> {
    let replaced = raw.replace('\\', "/");
    let mut parts = Vec::new();
    for seg in replaced.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return None;
        }
        parts.push(seg);
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

/// Case-insensitive comparison key for Windows file paths.
pub fn canonical_path_key(rel_path: &str) -> String {
    rel_path.replace('\\', "/").to_ascii_lowercase()
}

/// Join a subpath prefix with a normalized relative path.
pub fn join_rel_subpath(prefix: &str, rel_path: &str) -> String {
    let clean_prefix = prefix.trim().trim_matches(|c| c == '/' || c == '\\');
    if clean_prefix.is_empty() {
        rel_path.to_string()
    } else {
        format!("{}/{}", clean_prefix.replace('\\', "/"), rel_path)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GameStoreSource {
    Steam,
    Gog,
    Epic,
    Custom,
}

impl std::fmt::Display for GameStoreSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GameStoreSource::Steam => write!(f, "Steam"),
            GameStoreSource::Gog => write!(f, "GOG"),
            GameStoreSource::Epic => write!(f, "Epic Games"),
            GameStoreSource::Custom => write!(f, "Custom"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GamePreset {
    pub id: String,
    pub name: String,
    pub nexus_domain: String,
    pub steam_app_id: Option<u32>,
    pub gog_ids: Vec<String>,
    pub epic_app_names: Vec<String>,
    /// Default relative folder inside the game root where mods deploy ("" = game root).
    pub default_mod_subpath: String,
    /// Folders that indicate an archive is already structured at the target root.
    pub known_root_markers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredGame {
    pub name: String,
    pub root_path: PathBuf,
    pub store_source: GameStoreSource,
    pub preset: Option<GamePreset>,
    pub app_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManagedGame {
    pub id: String,
    pub name: String,
    pub root_path: PathBuf,
    /// Relative subpath within `root_path` where mods are deployed (empty = game root).
    pub mod_target_subpath: String,
    pub nexus_domain: Option<String>,
    #[serde(default)]
    pub steam_app_id: Option<u32>,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    pub store_source: GameStoreSource,
    pub preset_id: Option<String>,
    pub active_loadout_id: Option<String>,
    pub vanilla_snapshot: Option<DiskState>,
    pub applied_state: Option<AppliedState>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredModFile {
    /// Forward-slash relative path inside the mod package.
    pub relative_path: String,
    /// 16-char lowercase hex xxh3_64 hash referencing FileStore.
    pub hash: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NexusModMeta {
    pub game_domain: String,
    pub mod_id: u64,
    pub file_id: u64,
    pub author: Option<String>,
    pub summary: Option<String>,
    pub picture_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DependencySource {
    NexusGraphQl,
    ArchiveManifest,
    Manual,
}

impl std::fmt::Display for DependencySource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DependencySource::NexusGraphQl => write!(f, "Nexus"),
            DependencySource::ArchiveManifest => write!(f, "Auto-detected"),
            DependencySource::Manual => write!(f, "Manual"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModDependency {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub target_library_mod_id: Option<String>,
    #[serde(default)]
    pub nexus_game_domain: Option<String>,
    #[serde(default)]
    pub nexus_mod_id: Option<u64>,
    #[serde(default)]
    pub external_url: Option<String>,
    #[serde(default)]
    pub manifest_unique_id: Option<String>,
    #[serde(default)]
    pub min_version: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub is_optional: bool,
    pub source: DependencySource,
    #[serde(default)]
    pub marked_installed_externally: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DependencyStatus {
    Satisfied {
        provider_mod_id: String,
        provider_name: String,
    },
    SatisfiedExternally,
    InLibraryNotEnabled {
        library_mod_id: String,
        library_mod_name: String,
    },
    MissingNexus {
        game_domain: String,
        mod_id: u64,
        url: String,
    },
    MissingExternal {
        url: Option<String>,
    },
}

impl DependencyStatus {
    pub fn is_satisfied(&self) -> bool {
        matches!(
            self,
            DependencyStatus::Satisfied { .. } | DependencyStatus::SatisfiedExternally
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedDependency {
    pub dependent_mod_id: String,
    pub dependent_mod_name: String,
    pub dependency: ModDependency,
    pub status: DependencyStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DependencyOrderWarning {
    pub dependent_mod_id: String,
    pub dependent_mod_name: String,
    pub dependent_priority: i32,
    pub dependency_mod_id: String,
    pub dependency_mod_name: String,
    pub dependency_priority: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryMod {
    pub id: String,
    pub name: String,
    pub version: String,
    pub archive_filename: String,
    pub archive_hash: String,
    pub total_size: u64,
    pub files: Vec<StoredModFile>,
    pub nexus_info: Option<NexusModMeta>,
    pub game_domain_hint: Option<String>,
    #[serde(default)]
    pub manifest_unique_id: Option<String>,
    #[serde(default)]
    pub dependencies: Vec<ModDependency>,
    pub imported_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadoutEntry {
    pub mod_id: String,
    pub enabled: bool,
    /// Higher priority wins file conflicts.
    pub priority: i32,
    /// Optional per-mod target subpath override relative to game root.
    pub target_subpath_override: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Loadout {
    pub id: String,
    pub game_id: String,
    pub name: String,
    pub entries: Vec<LoadoutEntry>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Loadout {
    /// Returns entries in load order: index 0 (`#1` at top) loads first (lowest priority),
    /// and later entries load after and override conflicts (highest priority).
    pub fn entries_load_order(&self) -> Vec<&LoadoutEntry> {
        let mut items: Vec<&LoadoutEntry> = self.entries.iter().collect();
        items.sort_by(|a, b| a.priority.cmp(&b.priority).then_with(|| a.mod_id.cmp(&b.mod_id)));
        items
    }

    /// Moves `mod_id` to `target_index` (0-based in top-to-bottom load order) and normalizes
    /// all priorities to consecutive `1..=N` integers. Returns `true` if the order changed.
    pub fn move_entry_to_index(&mut self, mod_id: &str, target_index: usize) -> bool {
        let mut ordered_ids: Vec<String> = self
            .entries_load_order()
            .into_iter()
            .map(|e| e.mod_id.clone())
            .collect();
        if ordered_ids.len() <= 1 {
            return false;
        }
        let Some(from_idx) = ordered_ids.iter().position(|id| id == mod_id) else {
            return false;
        };
        let to_idx = target_index.min(ordered_ids.len() - 1);
        if from_idx == to_idx {
            return false;
        }
        let moved = ordered_ids.remove(from_idx);
        ordered_ids.insert(to_idx, moved);

        for (idx, mid) in ordered_ids.iter().enumerate() {
            if let Some(entry) = self.entries.iter_mut().find(|e| &e.mod_id == mid) {
                entry.priority = (idx as i32) + 1;
            }
        }
        self.updated_at = Utc::now();
        true
    }

    /// Returns entries sorted from highest priority (index 0) to lowest priority.
    pub fn entries_highest_first(&self) -> Vec<&LoadoutEntry> {
        let mut items: Vec<&LoadoutEntry> = self.entries.iter().collect();
        items.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.mod_id.cmp(&b.mod_id)));
        items
    }

    /// Returns enabled entries sorted from lowest priority to highest priority (for layered resolution).
    pub fn enabled_lowest_first(&self) -> Vec<&LoadoutEntry> {
        let mut items: Vec<&LoadoutEntry> = self.entries.iter().filter(|e| e.enabled).collect();
        items.sort_by(|a, b| a.priority.cmp(&b.priority).then_with(|| a.mod_id.cmp(&b.mod_id)));
        items
    }

    pub fn next_priority(&self) -> i32 {
        self.entries.iter().map(|e| e.priority).max().unwrap_or(0) + 1
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskFileRecord {
    pub relative_path: String,
    pub size: u64,
    pub modified_unix_secs: i64,
    pub hash: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskState {
    pub captured_at: DateTime<Utc>,
    /// Keyed by `canonical_path_key(&relative_path)`.
    pub files: BTreeMap<String, DiskFileRecord>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeployMethod {
    Hardlink,
    Copy,
}

impl std::fmt::Display for DeployMethod {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeployMethod::Hardlink => write!(f, "Hardlink"),
            DeployMethod::Copy => write!(f, "Copy"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppliedFileRecord {
    pub relative_path: String,
    pub source_mod_id: String,
    pub hash: String,
    pub deploy_method: DeployMethod,
    pub replaced_vanilla: bool,
    pub vanilla_backup_hash: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppliedState {
    pub loadout_id: String,
    pub applied_at: DateTime<Utc>,
    /// Keyed by `canonical_path_key(&relative_path)`.
    pub files: BTreeMap<String, AppliedFileRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictInfo {
    pub relative_path: String,
    pub winner_mod_id: String,
    pub winner_mod_name: String,
    pub overridden_mods: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncActionKind {
    DeployNew,
    UpdateModFile,
    OverwriteVanilla,
    RemoveModFile,
    RestoreVanilla,
}

impl std::fmt::Display for SyncActionKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncActionKind::DeployNew => write!(f, "Deploy"),
            SyncActionKind::UpdateModFile => write!(f, "Update"),
            SyncActionKind::OverwriteVanilla => write!(f, "Overwrite Vanilla (Backup)"),
            SyncActionKind::RemoveModFile => write!(f, "Remove"),
            SyncActionKind::RestoreVanilla => write!(f, "Restore Vanilla"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPlanItem {
    pub kind: SyncActionKind,
    pub relative_path: String,
    pub mod_name: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPlan {
    pub actions: Vec<SyncPlanItem>,
    pub conflicts: Vec<ConflictInfo>,
    #[serde(default)]
    pub missing_dependencies: Vec<ResolvedDependency>,
    pub external_modifications: Vec<String>,
    pub total_target_files: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncExecutionSummary {
    pub deployed_hardlinks: usize,
    pub deployed_copies: usize,
    pub removed_files: usize,
    pub restored_vanilla_files: usize,
    pub backed_up_vanilla_files: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrityReport {
    pub checked_at: DateTime<Utc>,
    pub is_clean: bool,
    pub missing_vanilla: Vec<String>,
    pub modified_vanilla: Vec<String>,
    pub unmanaged_extra: Vec<String>,
    pub modified_mod_files: Vec<String>,
    pub deployed_mod_files: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub nexus_api_key: Option<String>,
    pub nexus_username: Option<String>,
    pub nexus_is_premium: bool,
    pub prefer_hardlinks: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            nexus_api_key: None,
            nexus_username: None,
            nexus_is_premium: false,
            prefer_hardlinks: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppDatabase {
    pub config: AppConfig,
    pub games: Vec<ManagedGame>,
    pub library: Vec<LibraryMod>,
    pub loadouts: Vec<Loadout>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DownloadStatus {
    Queued,
    FetchingLink,
    Downloading,
    Importing,
    Completed,
    Failed(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadJob {
    pub id: String,
    pub nxm_url: String,
    pub game_domain: String,
    pub mod_id: u64,
    pub file_id: u64,
    pub display_name: String,
    pub status: DownloadStatus,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub imported_mod_id: Option<String>,
    #[serde(default = "Utc::now")]
    pub started_at: DateTime<Utc>,
}
