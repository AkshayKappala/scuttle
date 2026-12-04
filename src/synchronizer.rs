use crate::dependencies::resolve_loadout_dependencies;
use crate::models::{
    canonical_path_key, join_rel_subpath, normalize_rel_path, AppliedFileRecord, AppliedState,
    ConflictInfo, DeployMethod, DiskFileRecord, DiskState, IntegrityReport, LibraryMod, Loadout,
    ManagedGame, SyncActionKind, SyncExecutionSummary, SyncPlan, SyncPlanItem,
};
use crate::store::file_store::{make_writable, prune_empty_parents, FileStore};
use anyhow::{bail, Context, Result};
use chrono::Utc;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;
use walkdir::WalkDir;

#[derive(Debug, Clone)]
pub struct ResolvedModFile {
    pub relative_path: String,
    pub mod_id: String,
    pub mod_name: String,
    pub hash: String,
    pub size: u64,
}

/// Captures the physical state of a game directory.
/// By default (`compute_hashes = false`), captures `(size, mtime)` instantaneously so even
/// 100GB AAA games are baselined in milliseconds. Hashes are computed lazily when backing up
/// overwritten vanilla files or checking modified files.
pub fn capture_disk_state(root_path: &Path, compute_hashes: bool) -> Result<DiskState> {
    if !root_path.is_dir() {
        bail!("Game directory does not exist: {:?}", root_path);
    }

    let mut files = BTreeMap::new();
    for entry in WalkDir::new(root_path).into_iter().filter_map(|e| e.ok()) {
        if !entry.file_type().is_file() {
            continue;
        }
        let rel = match entry.path().strip_prefix(root_path) {
            Ok(r) => r,
            Err(_) => continue,
        };
        let Some(norm_rel) = normalize_rel_path(&rel.to_string_lossy()) else {
            continue;
        };
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        let modified_unix_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let hash = if compute_hashes {
            FileStore::hash_file(entry.path()).ok().map(|(h, _)| h)
        } else {
            None
        };

        let key = canonical_path_key(&norm_rel);
        files.insert(
            key,
            DiskFileRecord {
                relative_path: norm_rel,
                size: meta.len(),
                modified_unix_secs,
                hash,
            },
        );
    }

    Ok(DiskState {
        captured_at: Utc::now(),
        files,
    })
}

/// Resolves all enabled mods in `loadout` into the winning virtual file tree and a list of conflicts.
/// Higher priority wins on case-insensitive relative path collisions (Windows semantics).
pub fn resolve_loadout_files(
    game: &ManagedGame,
    loadout: &Loadout,
    library: &[LibraryMod],
) -> (BTreeMap<String, ResolvedModFile>, Vec<ConflictInfo>) {
    let lib_map: HashMap<&str, &LibraryMod> =
        library.iter().map(|m| (m.id.as_str(), m)).collect();

    // Map canonical path -> ordered stack of providers from lowest priority to highest priority.
    let mut providers: BTreeMap<String, Vec<ResolvedModFile>> = BTreeMap::new();

    for entry in loadout.enabled_lowest_first() {
        let Some(mod_rec) = lib_map.get(entry.mod_id.as_str()) else {
            continue;
        };
        let subpath = entry
            .target_subpath_override
            .as_deref()
            .unwrap_or(&game.mod_target_subpath);

        for f in &mod_rec.files {
            let target_rel = join_rel_subpath(subpath, &f.relative_path);
            let Some(norm_target) = normalize_rel_path(&target_rel) else {
                continue;
            };
            let key = canonical_path_key(&norm_target);
            providers.entry(key).or_default().push(ResolvedModFile {
                relative_path: norm_target,
                mod_id: mod_rec.id.clone(),
                mod_name: mod_rec.name.clone(),
                hash: f.hash.clone(),
                size: f.size,
            });
        }
    }

    let mut winners = BTreeMap::new();
    let mut conflicts = Vec::new();

    for (key, mut stack) in providers {
        if let Some(winner) = stack.pop() {
            if !stack.is_empty() {
                // Reverse losers so highest-priority loser appears first.
                stack.reverse();
                let overridden_mods = stack
                    .into_iter()
                    .map(|item| (item.mod_id, item.mod_name))
                    .collect();
                conflicts.push(ConflictInfo {
                    relative_path: winner.relative_path.clone(),
                    winner_mod_id: winner.mod_id.clone(),
                    winner_mod_name: winner.mod_name.clone(),
                    overridden_mods,
                });
            }
            winners.insert(key, winner);
        }
    }

    (winners, conflicts)
}

/// Computes a 3-way synchronization plan comparing:
/// - Target Loadout virtual tree
/// - Last AppliedState (what Scuttle last placed on disk)
/// - Current physical disk & Vanilla baseline
pub fn plan_sync(
    game: &ManagedGame,
    loadout: &Loadout,
    library: &[LibraryMod],
) -> Result<SyncPlan> {
    if !game.root_path.is_dir() {
        bail!("Game directory does not exist: {:?}", game.root_path);
    }

    let (target_files, conflicts) = resolve_loadout_files(game, loadout, library);
    let empty_applied = BTreeMap::new();
    let prev_applied = game
        .applied_state
        .as_ref()
        .map(|s| &s.files)
        .unwrap_or(&empty_applied);

    let mut actions = Vec::new();
    let mut external_modifications = Vec::new();

    // 1. Check files previously deployed that are no longer in target_files
    for (key, prev) in prev_applied {
        if !target_files.contains_key(key) {
            let disk_path = game.root_path.join(&prev.relative_path);
            if disk_path.is_file() {
                if let Ok((disk_hash, _)) = FileStore::hash_file(&disk_path) {
                    if disk_hash != prev.hash {
                        external_modifications.push(prev.relative_path.clone());
                    }
                }
            }
            if prev.replaced_vanilla && prev.vanilla_backup_hash.is_some() {
                actions.push(SyncPlanItem {
                    kind: SyncActionKind::RestoreVanilla,
                    relative_path: prev.relative_path.clone(),
                    mod_name: None,
                    detail: "Restore backed-up vanilla file".to_string(),
                });
            } else {
                actions.push(SyncPlanItem {
                    kind: SyncActionKind::RemoveModFile,
                    relative_path: prev.relative_path.clone(),
                    mod_name: None,
                    detail: "Remove previously deployed mod file".to_string(),
                });
            }
        }
    }

    // 2. Check target_files to deploy or update
    for (key, target) in &target_files {
        let disk_path = game.root_path.join(&target.relative_path);
        if let Some(prev) = prev_applied.get(key) {
            let needs_update = if !disk_path.is_file() {
                true
            } else if prev.hash != target.hash {
                true
            } else {
                // Verify disk file hasn't been externally tampered with
                match FileStore::hash_file(&disk_path) {
                    Ok((disk_hash, _)) if disk_hash != target.hash => {
                        external_modifications.push(target.relative_path.clone());
                        true
                    }
                    _ => false,
                }
            };

            if needs_update {
                actions.push(SyncPlanItem {
                    kind: SyncActionKind::UpdateModFile,
                    relative_path: target.relative_path.clone(),
                    mod_name: Some(target.mod_name.clone()),
                    detail: format!("Update from {}", target.mod_name),
                });
            }
        } else if disk_path.is_file() {
            // Existing file on disk not owned by a previous sync -> treat as vanilla/existing and back up!
            actions.push(SyncPlanItem {
                kind: SyncActionKind::OverwriteVanilla,
                relative_path: target.relative_path.clone(),
                mod_name: Some(target.mod_name.clone()),
                detail: format!("Backup existing file & deploy {}", target.mod_name),
            });
        } else {
            actions.push(SyncPlanItem {
                kind: SyncActionKind::DeployNew,
                relative_path: target.relative_path.clone(),
                mod_name: Some(target.mod_name.clone()),
                detail: format!("Deploy from {}", target.mod_name),
            });
        }
    }

    let missing_dependencies = resolve_loadout_dependencies(loadout, library)
        .into_iter()
        .filter(|r| !r.dependency.is_optional && !r.status.is_satisfied())
        .collect();

    Ok(SyncPlan {
        actions,
        conflicts,
        missing_dependencies,
        external_modifications,
        total_target_files: target_files.len(),
    })
}

/// Applies `loadout` onto `game.root_path`, using hardlinks with transparent copy fallback,
/// backing up any overwritten vanilla files into `file_store`, and updating `game.applied_state`.
pub fn apply_sync(
    game: &mut ManagedGame,
    loadout: &Loadout,
    library: &[LibraryMod],
    file_store: &FileStore,
    prefer_hardlinks: bool,
) -> Result<SyncExecutionSummary> {
    if !game.root_path.is_dir() {
        bail!("Game directory does not exist: {:?}", game.root_path);
    }

    // Ensure a vanilla snapshot exists before modifying the game directory for the first time.
    if game.vanilla_snapshot.is_none() {
        game.vanilla_snapshot = Some(capture_disk_state(&game.root_path, false)?);
    }

    let (target_files, _conflicts) = resolve_loadout_files(game, loadout, library);
    let prev_applied = game
        .applied_state
        .as_ref()
        .map(|s| s.files.clone())
        .unwrap_or_default();

    let mut summary = SyncExecutionSummary {
        deployed_hardlinks: 0,
        deployed_copies: 0,
        removed_files: 0,
        restored_vanilla_files: 0,
        backed_up_vanilla_files: 0,
    };

    // Step 1: Remove files that were previously deployed and are no longer in target_files
    for (key, prev) in &prev_applied {
        if !target_files.contains_key(key) {
            let disk_path = game.root_path.join(&prev.relative_path);
            if prev.replaced_vanilla {
                if let Some(backup_hash) = &prev.vanilla_backup_hash {
                    // Always copy vanilla files back so they are independent of the FileStore.
                    file_store
                        .materialize_blob(backup_hash, &disk_path, false)
                        .with_context(|| {
                            format!("Failed to restore vanilla file {:?}", disk_path)
                        })?;
                    summary.restored_vanilla_files += 1;
                    continue;
                }
            }

            if disk_path.is_file() {
                make_writable(&disk_path);
                fs::remove_file(&disk_path).with_context(|| {
                    format!("Failed to remove old mod file {:?}", disk_path)
                })?;
                if let Some(parent) = disk_path.parent() {
                    prune_empty_parents(parent, &game.root_path);
                }
                summary.removed_files += 1;
            }
        }
    }

    // Step 2: Deploy or update target files
    let mut new_applied_files = BTreeMap::new();

    for (key, target) in &target_files {
        let disk_path = game.root_path.join(&target.relative_path);
        let prev = prev_applied.get(key);

        let mut replaced_vanilla = prev.map(|p| p.replaced_vanilla).unwrap_or(false);
        let mut vanilla_backup_hash = prev.and_then(|p| p.vanilla_backup_hash.clone());

        // Fast no-op check: if already deployed with matching hash and disk file still matches, keep it.
        if let Some(prev_rec) = prev {
            if prev_rec.hash == target.hash && disk_path.is_file() {
                if let Ok((disk_hash, _)) = FileStore::hash_file(&disk_path) {
                    if disk_hash == target.hash {
                        new_applied_files.insert(
                            key.clone(),
                            AppliedFileRecord {
                                relative_path: target.relative_path.clone(),
                                source_mod_id: target.mod_id.clone(),
                                hash: target.hash.clone(),
                                deploy_method: prev_rec.deploy_method,
                                replaced_vanilla,
                                vanilla_backup_hash,
                            },
                        );
                        continue;
                    }
                }
            }
        }

        // If this path exists on disk and wasn't deployed by us yet, back it up into FileStore!
        if prev.is_none() && disk_path.is_file() {
            let (backup_hash, _) = file_store.ingest_file(&disk_path).with_context(|| {
                format!(
                    "Failed to back up existing vanilla file before overwriting: {:?}",
                    disk_path
                )
            })?;
            replaced_vanilla = true;
            vanilla_backup_hash = Some(backup_hash);
            summary.backed_up_vanilla_files += 1;
        }

        let used_hardlink = file_store
            .materialize_blob(&target.hash, &disk_path, prefer_hardlinks)
            .with_context(|| {
                format!(
                    "Failed to deploy {} ({}) to {:?}",
                    target.relative_path, target.mod_name, disk_path
                )
            })?;

        let method = if used_hardlink {
            summary.deployed_hardlinks += 1;
            DeployMethod::Hardlink
        } else {
            summary.deployed_copies += 1;
            DeployMethod::Copy
        };

        new_applied_files.insert(
            key.clone(),
            AppliedFileRecord {
                relative_path: target.relative_path.clone(),
                source_mod_id: target.mod_id.clone(),
                hash: target.hash.clone(),
                deploy_method: method,
                replaced_vanilla,
                vanilla_backup_hash,
            },
        );
    }

    game.applied_state = Some(AppliedState {
        loadout_id: loadout.id.clone(),
        applied_at: Utc::now(),
        files: new_applied_files,
    });

    Ok(summary)
}

/// Removes all deployed mod files and restores every backed-up vanilla file, returning
/// the game directory to its clean vanilla state.
pub fn restore_vanilla(
    game: &mut ManagedGame,
    file_store: &FileStore,
) -> Result<SyncExecutionSummary> {
    if !game.root_path.is_dir() {
        bail!("Game directory does not exist: {:?}", game.root_path);
    }

    let mut summary = SyncExecutionSummary {
        deployed_hardlinks: 0,
        deployed_copies: 0,
        removed_files: 0,
        restored_vanilla_files: 0,
        backed_up_vanilla_files: 0,
    };

    let Some(applied) = game.applied_state.take() else {
        return Ok(summary);
    };

    for (_key, rec) in applied.files {
        let disk_path = game.root_path.join(&rec.relative_path);
        if rec.replaced_vanilla {
            if let Some(backup_hash) = &rec.vanilla_backup_hash {
                file_store
                    .materialize_blob(backup_hash, &disk_path, false)
                    .with_context(|| {
                        format!("Failed to restore vanilla file {:?}", disk_path)
                    })?;
                summary.restored_vanilla_files += 1;
                continue;
            }
        }

        if disk_path.is_file() {
            make_writable(&disk_path);
            fs::remove_file(&disk_path)
                .with_context(|| format!("Failed to remove mod file {:?}", disk_path))?;
            if let Some(parent) = disk_path.parent() {
                prune_empty_parents(parent, &game.root_path);
            }
            summary.removed_files += 1;
        }
    }

    Ok(summary)
}

/// Inspects the game directory against its vanilla baseline and last applied loadout manifest
/// (inspired by NexusMods.App's game-folder integrity diagnostics).
pub fn check_integrity(game: &ManagedGame) -> Result<IntegrityReport> {
    if !game.root_path.is_dir() {
        bail!("Game directory does not exist: {:?}", game.root_path);
    }

    let current = capture_disk_state(&game.root_path, false)?;
    let empty_vanilla = BTreeMap::new();
    let vanilla = game
        .vanilla_snapshot
        .as_ref()
        .map(|s| &s.files)
        .unwrap_or(&empty_vanilla);

    let empty_applied = BTreeMap::new();
    let applied = game
        .applied_state
        .as_ref()
        .map(|s| &s.files)
        .unwrap_or(&empty_applied);

    let mut missing_vanilla = Vec::new();
    let mut modified_vanilla = Vec::new();
    let mut unmanaged_extra = Vec::new();
    let mut modified_mod_files = Vec::new();

    // Check every vanilla baseline file
    for (key, van_rec) in vanilla {
        if applied.contains_key(key) {
            // Managed by an active mod override (checked below under applied files)
            continue;
        }
        match current.files.get(key) {
            None => missing_vanilla.push(van_rec.relative_path.clone()),
            Some(cur_rec) => {
                let size_diff = cur_rec.size != van_rec.size;
                let mtime_diff = cur_rec.modified_unix_secs != van_rec.modified_unix_secs;
                if size_diff || mtime_diff {
                    // If we had a hash stored, verify hash before flagging
                    let truly_modified = match &van_rec.hash {
                        Some(vh) => {
                            let full_path = game.root_path.join(&cur_rec.relative_path);
                            FileStore::hash_file(&full_path)
                                .map(|(h, _)| &h != vh)
                                .unwrap_or(true)
                        }
                        None => true,
                    };
                    if truly_modified {
                        modified_vanilla.push(van_rec.relative_path.clone());
                    }
                }
            }
        }
    }

    // Check every deployed mod file
    for (key, app_rec) in applied {
        let full_path = game.root_path.join(&app_rec.relative_path);
        if !current.files.contains_key(key) || !full_path.is_file() {
            modified_mod_files.push(format!("{} (missing)", app_rec.relative_path));
        } else if let Ok((disk_hash, _)) = FileStore::hash_file(&full_path) {
            if disk_hash != app_rec.hash {
                modified_mod_files.push(format!("{} (modified)", app_rec.relative_path));
            }
        }
    }

    // Check for unmanaged extra files (neither in vanilla baseline nor deployed by Scuttle)
    if game.vanilla_snapshot.is_some() {
        for (key, cur_rec) in &current.files {
            if !vanilla.contains_key(key) && !applied.contains_key(key) {
                unmanaged_extra.push(cur_rec.relative_path.clone());
            }
        }
    }

    let is_clean = missing_vanilla.is_empty()
        && modified_vanilla.is_empty()
        && unmanaged_extra.is_empty()
        && modified_mod_files.is_empty();

    Ok(IntegrityReport {
        checked_at: Utc::now(),
        is_clean,
        missing_vanilla,
        modified_vanilla,
        unmanaged_extra,
        modified_mod_files,
        deployed_mod_files: applied.len(),
    })
}
