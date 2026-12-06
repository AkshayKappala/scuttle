use crate::archive::{import_archive, ImportOptions};
use crate::dependencies::{enable_or_add_dependency_to_loadout, merge_dependencies};
use crate::discovery::find_preset_by_id;
use crate::models::{
    AppDatabase, DownloadJob, DownloadStatus, IntegrityReport, Loadout, LoadoutEntry, ManagedGame,
    NexusModMeta,
};
use crate::nexus::nxm::NxmLink;
use crate::nexus::{is_remote_version_newer, NexusClient};
use crate::store::file_store::FileStore;
use crate::store::AppStorage;
use chrono::{DateTime, Utc};
use dioxus::prelude::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

pub const MAX_SPEED_SAMPLES: usize = 48;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameTab {
    Mods,
    Browse,
    HealthCheck,
    LoadOrder,
    GameSettings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavView {
    Home,
    Game(GameTab),
    /// Dedicated Downloads mode: `None` = "All downloads", `Some(game_id)` = filtered to a managed game.
    Downloads(Option<String>),
    /// Dedicated App Settings mode triggered only from the bottom-left rail gear icon.
    Settings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskDownloadEntry {
    pub filename: String,
    pub path: PathBuf,
    pub size: u64,
    pub modified_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationAction {
    RegisterNxm,
    OpenSettings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationItem {
    pub id: String,
    pub kind: ToastKind,
    pub title: Option<String>,
    pub text: String,
    pub created_at: DateTime<Utc>,
    pub popup_visible: bool,
    pub unread: bool,
    pub action: Option<NotificationAction>,
}

/// Tracks a pending dependency requested via "Install via mod page" so that when the
/// user clicks "Mod Manager Download" (`nxm://`), Scuttle imports and auto-enables it
/// beneath the dependent mod in the active loadout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingDependencyInstall {
    pub game_domain: String,
    pub mod_id: u64,
    pub loadout_id: String,
    pub dependent_mod_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModUpdateInfo {
    pub mod_id: String,
    pub mod_name: String,
    pub game_domain: String,
    pub nexus_mod_id: u64,
    pub current_version: String,
    pub latest_version: String,
}

#[derive(Clone, Copy, PartialEq)]
pub struct AppCtx {
    pub storage: Signal<AppStorage>,
    pub db: Signal<AppDatabase>,
    pub selected_game_id: Signal<Option<String>>,
    pub nav: Signal<NavView>,
    pub notifications: Signal<Vec<NotificationItem>>,
    pub integrity_report: Signal<Option<IntegrityReport>>,
    pub download_jobs: Signal<Vec<DownloadJob>>,
    pub speed_history: Signal<Vec<f64>>,
    pub pending_dep_installs: Signal<Vec<PendingDependencyInstall>>,
    pub browse_requested_url: Signal<Option<String>>,
    pub mod_updates: Signal<Vec<ModUpdateInfo>>,
    pub checking_updates: Signal<bool>,
    pub updates_checked_game_id: Signal<Option<String>>,
}

impl AppCtx {
    pub fn show_toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        self.push_notification(kind, None, text, None, false);
    }

    pub fn push_notification(
        &mut self,
        kind: ToastKind,
        title: Option<String>,
        text: impl Into<String>,
        action: Option<NotificationAction>,
        sticky: bool,
    ) {
        let id = uuid::Uuid::new_v4().to_string();
        let item = NotificationItem {
            id: id.clone(),
            kind,
            title,
            text: text.into(),
            created_at: Utc::now(),
            popup_visible: true,
            unread: true,
            action,
        };
        {
            let mut list = self.notifications.write();
            list.insert(0, item);
            if list.len() > 30 {
                list.truncate(30);
            }
        }

        if !sticky {
            let mut ctx = *self;
            spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(5500)).await;
                ctx.dismiss_popup(&id);
            });
        }
    }

    pub fn dismiss_popup(&mut self, id: &str) {
        let mut list = self.notifications.write();
        if let Some(n) = list.iter_mut().find(|n| n.id == id) {
            n.popup_visible = false;
            n.unread = false;
        }
    }

    pub fn remove_notification(&mut self, id: &str) {
        self.notifications.write().retain(|n| n.id != id);
    }

    pub fn clear_notifications(&mut self) {
        self.notifications.write().clear();
    }

    pub fn mark_all_notifications_read(&mut self) {
        for n in self.notifications.write().iter_mut() {
            n.unread = false;
        }
    }

    pub fn save_db(&mut self) {
        let storage = self.storage.read().clone();
        let db = self.db.read().clone();
        if let Err(err) = storage.save_db(&db) {
            self.show_toast(ToastKind::Error, format!("Failed to save state: {err}"));
        }
    }

    pub fn current_game(&self) -> Option<ManagedGame> {
        let selected = self.selected_game_id.read().clone()?;
        self.db
            .read()
            .games
            .iter()
            .find(|g| g.id == selected)
            .cloned()
    }

    pub fn current_loadout(&self) -> Option<Loadout> {
        let game = self.current_game()?;
        let db = self.db.read();
        if let Some(lid) = &game.active_loadout_id {
            if let Some(l) = db.loadouts.iter().find(|l| &l.id == lid) {
                return Some(l.clone());
            }
        }
        db.loadouts
            .iter()
            .find(|l| l.game_id == game.id)
            .cloned()
    }

    /// Appends a download speed sample (bytes/sec) to the rolling history buffer (max 48 samples).
    pub fn push_speed_sample(&mut self, bytes_per_sec: f64) {
        let sample = if bytes_per_sec.is_finite() && bytes_per_sec >= 0.0 {
            bytes_per_sec
        } else {
            0.0
        };
        let mut hist = self.speed_history.write();
        hist.push(sample);
        if hist.len() > MAX_SPEED_SAMPLES {
            let excess = hist.len() - MAX_SPEED_SAMPLES;
            hist.drain(0..excess);
        }
    }

    /// Adds and enables an already-imported `LibraryMod` in the target game's (or active game's) loadout.
    pub fn install_library_mod(&mut self, library_mod_id: String, target_game_id: Option<String>) {
        let resolved_game_id = target_game_id
            .or_else(|| self.selected_game_id.read().clone())
            .or_else(|| self.db.read().games.first().map(|g| g.id.clone()));

        let (mod_name, installed_game_name) = {
            let mut db = self.db.write();
            let Some(mod_name) = db
                .library
                .iter()
                .find(|m| m.id == library_mod_id)
                .map(|m| m.name.clone())
            else {
                drop(db);
                self.show_toast(ToastKind::Error, "Mod not found in Library.");
                return;
            };

            let game_name = resolved_game_id
                .as_deref()
                .and_then(|gid| enable_mod_in_game_loadout(&mut db, gid, &library_mod_id));
            (mod_name, game_name)
        };

        self.save_db();
        if let Some(gname) = installed_game_name {
            self.show_toast(
                ToastKind::Success,
                format!("Installed '{}' into {}.", mod_name, gname),
            );
        } else {
            self.show_toast(
                ToastKind::Info,
                format!(
                    "'{}' is in your Library — add a game to install it into a loadout.",
                    mod_name
                ),
            );
        }
    }

    /// Imports a `.zip`/`.7z`/`.rar` archive into FileStore + Library (if not already imported by hash)
    /// and adds + enables it in the target game's (or active game's) loadout, saving DB and showing a toast.
    pub fn import_and_install_archive(
        &mut self,
        archive_path: PathBuf,
        target_game_id: Option<String>,
    ) {
        if !archive_path.is_file() {
            self.show_toast(
                ToastKind::Error,
                format!("Archive not found: {}", archive_path.display()),
            );
            return;
        }

        let filename = archive_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "archive".to_string());

        let resolved_game_id = target_game_id
            .or_else(|| self.selected_game_id.read().clone())
            .or_else(|| self.db.read().games.first().map(|g| g.id.clone()));

        let (markers, domain_hint) = {
            let db = self.db.read();
            let target_game = resolved_game_id
                .as_deref()
                .and_then(|gid| db.games.iter().find(|g| g.id == gid));
            let markers = target_game
                .and_then(|g| g.preset_id.as_deref())
                .and_then(find_preset_by_id)
                .map(|p| p.known_root_markers)
                .unwrap_or_default();
            let domain = target_game.and_then(|g| g.nexus_domain.clone());
            (markers, domain)
        };

        self.show_toast(ToastKind::Info, format!("Installing '{}'...", filename));

        let mut ctx = *self;
        let storage = self.storage.read().clone();

        spawn(async move {
            let path_for_hash = archive_path.clone();
            let hash_res =
                tokio::task::spawn_blocking(move || FileStore::hash_file(&path_for_hash)).await;

            let archive_hash = match hash_res {
                Ok(Ok((h, _))) => h,
                Ok(Err(e)) => {
                    ctx.show_toast(ToastKind::Error, format!("Failed to read archive: {e}"));
                    return;
                }
                Err(e) => {
                    ctx.show_toast(ToastKind::Error, format!("Failed to hash archive: {e}"));
                    return;
                }
            };

            let existing_in_lib = {
                let db = ctx.db.read();
                db.library
                    .iter()
                    .find(|m| m.archive_hash == archive_hash)
                    .map(|m| (m.id.clone(), m.name.clone()))
            };

            let (mod_id, mod_name, newly_imported) = if let Some((id, name)) = existing_in_lib {
                (id, name, false)
            } else {
                let file_store = storage.file_store.clone();
                let opts = ImportOptions {
                    game_domain_hint: domain_hint,
                    known_root_markers: markers,
                    strip_single_wrapper_dir: true,
                    ..Default::default()
                };
                let import_res = tokio::task::spawn_blocking(move || {
                    import_archive(&archive_path, &file_store, opts)
                })
                .await;

                match import_res {
                    Ok(Ok(lib_mod)) => {
                        let mut db = ctx.db.write();
                        let dup = db
                            .library
                            .iter()
                            .find(|m| m.archive_hash == lib_mod.archive_hash)
                            .map(|m| (m.id.clone(), m.name.clone()));
                        if let Some((id, name)) = dup {
                            (id, name, false)
                        } else {
                            let id = lib_mod.id.clone();
                            let name = lib_mod.name.clone();
                            db.library.insert(0, lib_mod);
                            (id, name, true)
                        }
                    }
                    Ok(Err(e)) => {
                        ctx.show_toast(ToastKind::Error, format!("Archive import failed: {e}"));
                        return;
                    }
                    Err(e) => {
                        ctx.show_toast(ToastKind::Error, format!("Archive import failed: {e}"));
                        return;
                    }
                }
            };

            let installed_game_name = if let Some(ref gid) = resolved_game_id {
                let mut db = ctx.db.write();
                enable_mod_in_game_loadout(&mut db, gid, &mod_id)
            } else {
                None
            };

            ctx.save_db();

            match (newly_imported, installed_game_name) {
                (true, Some(gname)) => ctx.show_toast(
                    ToastKind::Success,
                    format!("Imported and installed '{}' into {}.", mod_name, gname),
                ),
                (false, Some(gname)) => ctx.show_toast(
                    ToastKind::Success,
                    format!("Installed '{}' into {}.", mod_name, gname),
                ),
                (true, None) => ctx.show_toast(
                    ToastKind::Success,
                    format!(
                        "Imported '{}' into Library (add a game to install it into a loadout).",
                        mod_name
                    ),
                ),
                (false, None) => ctx.show_toast(
                    ToastKind::Info,
                    format!(
                        "'{}' is already in your Library (add a game to install it into a loadout).",
                        mod_name
                    ),
                ),
            }
        });
    }

    /// Queues an `nxm://` link and spawns a background download + archive import into Library.
    pub fn start_nxm_download(&mut self, raw_nxm: String) {
        let parsed = match NxmLink::parse(&raw_nxm) {
            Ok(l) => l,
            Err(err) => {
                self.show_toast(ToastKind::Error, format!("Invalid nxm:// link: {err}"));
                return;
            }
        };

        let maybe_key = self.db.read().config.nexus_api_key.clone();
        let api_key = match maybe_key {
            Some(k) if !k.trim().is_empty() => k,
            _ => {
                self.show_toast(
                    ToastKind::Error,
                    "Set your Nexus Mods API key in Settings before downloading nxm:// links.",
                );
                self.nav.set(NavView::Settings);
                return;
            }
        };

        let job_id = uuid::Uuid::new_v4().to_string();
        let job = DownloadJob {
            id: job_id.clone(),
            nxm_url: parsed.raw.clone(),
            game_domain: parsed.game_domain.clone(),
            mod_id: parsed.mod_id,
            file_id: parsed.file_id,
            display_name: format!(
                "{} #{} (file {})",
                parsed.game_domain, parsed.mod_id, parsed.file_id
            ),
            status: DownloadStatus::Queued,
            downloaded_bytes: 0,
            total_bytes: None,
            imported_mod_id: None,
            started_at: Utc::now(),
        };

        self.download_jobs.write().insert(0, job);
        self.show_toast(
            ToastKind::Info,
            format!(
                "Downloading from Nexus: {} mod #{}",
                parsed.game_domain, parsed.mod_id
            ),
        );

        let mut ctx = *self;
        let storage = self.storage.read().clone();

        spawn(async move {
            let update_job = |ctx: &mut AppCtx, f: &dyn Fn(&mut DownloadJob)| {
                let mut jobs = ctx.download_jobs.write();
                if let Some(j) = jobs.iter_mut().find(|j| j.id == job_id) {
                    f(j);
                }
            };

            let client = match NexusClient::new(&api_key) {
                Ok(c) => c,
                Err(e) => {
                    update_job(&mut ctx, &|j| j.status = DownloadStatus::Failed(e.to_string()));
                    return;
                }
            };

            update_job(&mut ctx, &|j| j.status = DownloadStatus::FetchingLink);

            let mod_info = client
                .get_mod_info(&parsed.game_domain, parsed.mod_id)
                .await
                .ok();
            let file_info = client
                .get_file_info(&parsed.game_domain, parsed.mod_id, parsed.file_id)
                .await
                .ok();
            let nexus_reqs = client
                .get_mod_requirements(&parsed.game_domain, parsed.mod_id)
                .await
                .unwrap_or_default();

            if let Some(ref mi) = mod_info {
                if let Some(ref name) = mi.name {
                    let n = name.clone();
                    update_job(&mut ctx, &|j| j.display_name = n.clone());
                }
            }

            let links = match client.get_download_links(&parsed).await {
                Ok(l) if !l.is_empty() => l,
                Ok(_) => {
                    update_job(&mut ctx, &|j| {
                        j.status = DownloadStatus::Failed("No download mirrors returned".into())
                    });
                    return;
                }
                Err(e) => {
                    update_job(&mut ctx, &|j| j.status = DownloadStatus::Failed(e.to_string()));
                    ctx.show_toast(ToastKind::Error, format!("Nexus download failed: {e}"));
                    return;
                }
            };

            let filename = file_info
                .as_ref()
                .and_then(|fi| fi.file_name.clone())
                .unwrap_or_else(|| format!("nexus_{}_{}.zip", parsed.mod_id, parsed.file_id));
            let safe_name: String = filename
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let dest_path: PathBuf = storage.downloads_dir.join(safe_name);

            update_job(&mut ctx, &|j| j.status = DownloadStatus::Downloading);

            let mut last_sample_time = Instant::now();
            let mut last_sample_bytes = 0u64;
            let mut recorded_any_sample = false;

            let dl_result = client
                .download_to_file(&links[0].uri, &dest_path, |done, total| {
                    {
                        let mut jobs = ctx.download_jobs.write();
                        if let Some(j) = jobs.iter_mut().find(|j| j.id == job_id) {
                            j.downloaded_bytes = done;
                            j.total_bytes = total;
                        }
                    }

                    let now = Instant::now();
                    let elapsed = now.duration_since(last_sample_time).as_secs_f64();
                    if elapsed >= 0.6 {
                        let delta = done.saturating_sub(last_sample_bytes);
                        ctx.push_speed_sample(delta as f64 / elapsed);
                        last_sample_time = now;
                        last_sample_bytes = done;
                        recorded_any_sample = true;
                    }
                })
                .await;

            match &dl_result {
                Ok(total_done) => {
                    let remaining = total_done.saturating_sub(last_sample_bytes);
                    let elapsed = last_sample_time.elapsed().as_secs_f64();
                    if remaining > 0 && (!recorded_any_sample || elapsed >= 0.15) {
                        ctx.push_speed_sample(remaining as f64 / elapsed.max(0.05));
                    }
                    ctx.push_speed_sample(0.0);
                }
                Err(_) => {
                    ctx.push_speed_sample(0.0);
                }
            }

            if let Err(e) = dl_result {
                update_job(&mut ctx, &|j| j.status = DownloadStatus::Failed(e.to_string()));
                ctx.show_toast(ToastKind::Error, format!("Download error: {e}"));
                return;
            }

            update_job(&mut ctx, &|j| j.status = DownloadStatus::Importing);

            let markers = ctx
                .current_game()
                .and_then(|g| g.preset_id)
                .and_then(|pid| find_preset_by_id(&pid))
                .map(|p| p.known_root_markers)
                .unwrap_or_default();

            let nexus_meta = NexusModMeta {
                game_domain: parsed.game_domain.clone(),
                mod_id: parsed.mod_id,
                file_id: parsed.file_id,
                author: mod_info.as_ref().and_then(|m| m.author.clone()),
                summary: mod_info.as_ref().and_then(|m| m.summary.clone()),
                picture_url: mod_info.as_ref().and_then(|m| m.picture_url.clone()),
            };

            let import_opts = ImportOptions {
                custom_name: mod_info.as_ref().and_then(|m| m.name.clone()),
                version: file_info
                    .as_ref()
                    .and_then(|f| f.version.clone())
                    .or_else(|| mod_info.as_ref().and_then(|m| m.version.clone())),
                game_domain_hint: Some(parsed.game_domain.clone()),
                nexus_info: Some(nexus_meta),
                known_root_markers: markers,
                extra_dependencies: nexus_reqs,
                strip_single_wrapper_dir: true,
            };

            let file_store = storage.file_store.clone();
            let import_res = tokio::task::spawn_blocking(move || {
                import_archive(&dest_path, &file_store, import_opts)
            })
            .await;

            match import_res {
                Ok(Ok(lib_mod)) => {
                    let mod_id = lib_mod.id.clone();
                    let mod_name = lib_mod.name.clone();
                    let dep_count = lib_mod.dependencies.len();

                    // Auto-enable in loadout if this mod was requested from Health check or matches current game's domain
                    let matched_pending: Vec<PendingDependencyInstall> = {
                        let mut pending = ctx.pending_dep_installs.write();
                        let mut matched = Vec::new();
                        pending.retain(|p| {
                            if p.game_domain.eq_ignore_ascii_case(&parsed.game_domain)
                                && p.mod_id == parsed.mod_id
                            {
                                matched.push(p.clone());
                                false
                            } else {
                                true
                            }
                        });
                        matched
                    };

                    let replaced_archives = {
                        let mut db = ctx.db.write();
                        let old_archives = replace_existing_nexus_mod(
                            &mut db,
                            &lib_mod.id,
                            &parsed.game_domain,
                            parsed.mod_id,
                            &lib_mod.archive_filename,
                        );
                        db.library.insert(0, lib_mod);
                        if !matched_pending.is_empty() {
                            for req in &matched_pending {
                                if let Some(loadout) =
                                    db.loadouts.iter_mut().find(|l| l.id == req.loadout_id)
                                {
                                    enable_or_add_dependency_to_loadout(
                                        loadout,
                                        req.dependent_mod_id.as_deref(),
                                        &mod_id,
                                    );
                                }
                            }
                        } else if let Some(target_game) = db.games.iter().find(|g| {
                            g.nexus_domain
                                .as_deref()
                                .is_some_and(|d| d.eq_ignore_ascii_case(&parsed.game_domain))
                        }) {
                            let target_lid = target_game.active_loadout_id.clone();
                            let target_gid = target_game.id.clone();
                            if let Some(loadout) = db.loadouts.iter_mut().find(|l| {
                                target_lid.as_deref() == Some(l.id.as_str())
                                    || (target_lid.is_none() && l.game_id == target_gid)
                            }) {
                                if !loadout.entries.iter().any(|e| e.mod_id == mod_id) {
                                    let prio = loadout.next_priority();
                                    loadout.entries.push(crate::models::LoadoutEntry {
                                        mod_id: mod_id.clone(),
                                        enabled: true,
                                        priority: prio,
                                        target_subpath_override: None,
                                    });
                                    loadout.updated_at = chrono::Utc::now();
                                }
                            }
                        }
                        old_archives
                    };

                    let dl_dir = ctx.storage.read().downloads_dir.clone();
                    for old_fname in &replaced_archives {
                        let old_path = dl_dir.join(old_fname);
                        if old_path.is_file() {
                            let _ = std::fs::remove_file(old_path);
                        }
                    }

                    ctx.mod_updates.write().retain(|u| {
                        !(u.game_domain.eq_ignore_ascii_case(&parsed.game_domain)
                            && u.nexus_mod_id == parsed.mod_id)
                    });

                    ctx.save_db();
                    update_job(&mut ctx, &|j| {
                        j.status = DownloadStatus::Completed;
                        j.imported_mod_id = Some(mod_id.clone());
                    });

                    let msg = if !replaced_archives.is_empty() {
                        format!(
                            "Updated '{}' and replaced the previous version in your profile.",
                            mod_name
                        )
                    } else if !matched_pending.is_empty() {
                        format!(
                            "Installed requirement '{}' and enabled it in your loadout.",
                            mod_name
                        )
                    } else if dep_count > 0 {
                        format!(
                            "Installed '{}' ({} requirement(s) detected — check Health check).",
                            mod_name, dep_count
                        )
                    } else {
                        format!("Installed '{}' from Nexus Mods.", mod_name)
                    };
                    ctx.show_toast(ToastKind::Success, msg);
                }
                Ok(Err(e)) => {
                    update_job(&mut ctx, &|j| j.status = DownloadStatus::Failed(e.to_string()));
                    ctx.show_toast(ToastKind::Error, format!("Archive import failed: {e}"));
                }
                Err(e) => {
                    update_job(&mut ctx, &|j| j.status = DownloadStatus::Failed(e.to_string()));
                }
            }
        });
    }

    pub fn open_url_in_browse_tab(&mut self, url: String) {
        self.browse_requested_url.set(Some(url));
        self.nav.set(NavView::Game(GameTab::Browse));
    }

    /// Opens the Nexus mod page for a missing requirement inside the Browse tab and remembers it so that once the
    /// user clicks "Mod Manager Download" (`nxm://`), it is auto-enabled beneath the dependent mod.
    pub fn open_nexus_dependency_page(
        &mut self,
        game_domain: String,
        mod_id: u64,
        dep_name: String,
        loadout_id: String,
        dependent_mod_id: Option<String>,
    ) {
        self.pending_dep_installs
            .write()
            .push(PendingDependencyInstall {
                game_domain: game_domain.clone(),
                mod_id,
                loadout_id,
                dependent_mod_id,
            });

        let files_page_url = format!(
            "https://www.nexusmods.com/{}/mods/{}?tab=files",
            game_domain, mod_id
        );
        self.open_url_in_browse_tab(files_page_url);
        self.show_toast(
            ToastKind::Info,
            format!(
                "Opened '{}' in Browse. Click 'Mod Manager Download' — Scuttle will install and enable it automatically.",
                dep_name
            ),
        );
    }

    /// Queries Nexus Mods v2 GraphQL for `library_mod_id`'s requirements and merges them into the DB.
    pub fn fetch_nexus_requirements_for_mod(&mut self, library_mod_id: String) {
        let (api_key, nx_meta, mod_name) = {
            let db = self.db.read();
            let key = db.config.nexus_api_key.clone();
            let found = db.library.iter().find(|m| m.id == library_mod_id);
            (
                key,
                found.and_then(|m| m.nexus_info.clone()),
                found.map(|m| m.name.clone()).unwrap_or_default(),
            )
        };

        let Some(meta) = nx_meta else {
            self.show_toast(
                ToastKind::Error,
                "This mod is not linked to a Nexus Mod ID.",
            );
            return;
        };
        let Some(key) = api_key.filter(|k| !k.trim().is_empty()) else {
            self.show_toast(
                ToastKind::Error,
                "Set your Nexus Mods API key in Downloads to fetch requirements.",
            );
            return;
        };

        let mut ctx = *self;
        self.show_toast(
            ToastKind::Info,
            format!("Fetching Nexus requirements for '{}'...", mod_name),
        );

        spawn(async move {
            let res = match NexusClient::new(&key) {
                Ok(client) => client.get_mod_requirements(&meta.game_domain, meta.mod_id).await,
                Err(e) => Err(e),
            };

            match res {
                Ok(reqs) => {
                    let count = reqs.len();
                    {
                        let mut db = ctx.db.write();
                        if let Some(m) = db.library.iter_mut().find(|m| m.id == library_mod_id) {
                            merge_dependencies(&mut m.dependencies, reqs);
                        }
                    }
                    ctx.save_db();
                    ctx.show_toast(
                        ToastKind::Success,
                        format!("Fetched {} requirement(s) for '{}'.", count, mod_name),
                    );
                }
                Err(e) => {
                    ctx.show_toast(
                        ToastKind::Error,
                        format!("Failed to fetch requirements: {e}"),
                    );
                }
            }
        });
    }

    /// Checks Nexus Mods for newer versions of all Nexus-linked mods in the active game's loadout.
    pub fn check_for_mod_updates(&mut self, notify: bool) {
        if *self.checking_updates.read() {
            return;
        }
        let Some(game) = self.current_game() else {
            return;
        };
        let Some(loadout) = self.current_loadout() else {
            return;
        };

        let (api_key, candidates) = {
            let db = self.db.read();
            let key = db.config.nexus_api_key.clone();
            let mut items = Vec::new();
            let mut seen_mods = std::collections::HashSet::new();
            for entry in &loadout.entries {
                if !seen_mods.insert(entry.mod_id.clone()) {
                    continue;
                }
                if let Some(m) = db.library.iter().find(|m| m.id == entry.mod_id) {
                    if let Some(ref nx) = m.nexus_info {
                        items.push((
                            m.id.clone(),
                            m.name.clone(),
                            m.version.clone(),
                            nx.game_domain.clone(),
                            nx.mod_id,
                        ));
                    }
                }
            }
            (key, items)
        };

        self.updates_checked_game_id.set(Some(game.id.clone()));

        let Some(key) = api_key.filter(|k| !k.trim().is_empty()) else {
            self.mod_updates.set(Vec::new());
            if notify {
                self.show_toast(
                    ToastKind::Info,
                    "Add a Nexus Mods API key in Settings to check for mod updates.",
                );
            }
            return;
        };

        if candidates.is_empty() {
            self.mod_updates.set(Vec::new());
            if notify {
                self.show_toast(ToastKind::Info, "No Nexus-linked mods in this profile to check.");
            }
            return;
        }

        let mut ctx = *self;
        ctx.checking_updates.set(true);

        spawn(async move {
            let client = match NexusClient::new(&key) {
                Ok(c) => c,
                Err(e) => {
                    ctx.checking_updates.set(false);
                    if notify {
                        ctx.show_toast(ToastKind::Error, format!("Update check failed: {e}"));
                    }
                    return;
                }
            };

            let futs = candidates.into_iter().map(|(id, name, cur_ver, domain, nx_id)| {
                let c = client.clone();
                async move {
                    let info = c.get_mod_info(&domain, nx_id).await.ok()?;
                    let latest = info.version?;
                    if is_remote_version_newer(&cur_ver, &latest) {
                        Some(ModUpdateInfo {
                            mod_id: id,
                            mod_name: name,
                            game_domain: domain,
                            nexus_mod_id: nx_id,
                            current_version: cur_ver,
                            latest_version: latest,
                        })
                    } else {
                        None
                    }
                }
            });

            let results: Vec<ModUpdateInfo> = futures_util::future::join_all(futs)
                .await
                .into_iter()
                .flatten()
                .collect();

            let count = results.len();
            ctx.mod_updates.set(results);
            ctx.checking_updates.set(false);

            if notify {
                if count > 0 {
                    ctx.show_toast(
                        ToastKind::Warning,
                        format!("Found {count} mod update(s) available."),
                    );
                } else {
                    ctx.show_toast(ToastKind::Success, "All Nexus mods are up to date.");
                }
            }
        });
    }
}

fn enable_mod_in_game_loadout(
    db: &mut AppDatabase,
    game_id: &str,
    mod_id: &str,
) -> Option<String> {
    let (game_name, target_lid) = db
        .games
        .iter()
        .find(|g| g.id == game_id)
        .map(|g| (g.name.clone(), g.active_loadout_id.clone()))?;

    let loadout_idx = target_lid
        .as_deref()
        .and_then(|lid| db.loadouts.iter().position(|l| l.id == lid))
        .or_else(|| db.loadouts.iter().position(|l| l.game_id == game_id))?;

    let loadout = &mut db.loadouts[loadout_idx];
    if let Some(existing) = loadout.entries.iter_mut().find(|e| e.mod_id == mod_id) {
        existing.enabled = true;
    } else {
        let prio = loadout.next_priority();
        loadout.entries.push(LoadoutEntry {
            mod_id: mod_id.to_string(),
            enabled: true,
            priority: prio,
            target_subpath_override: None,
        });
    }
    loadout.updated_at = Utc::now();
    Some(game_name)
}

/// Replaces any older `LibraryMod` entries matching `(game_domain, nexus_mod_id)` in-place across
/// all loadouts (preserving priority/enabled state) and returns old archive filenames to delete.
pub fn replace_existing_nexus_mod(
    db: &mut AppDatabase,
    new_mod_id: &str,
    game_domain: &str,
    nexus_mod_id: u64,
    new_archive_filename: &str,
) -> Vec<String> {
    let mut old_ids = Vec::new();
    let mut old_archives = Vec::new();

    db.library.retain(|m| {
        let is_same_nexus = m.id != new_mod_id
            && m.nexus_info.as_ref().is_some_and(|nx| {
                nx.game_domain.eq_ignore_ascii_case(game_domain) && nx.mod_id == nexus_mod_id
            });
        if is_same_nexus {
            old_ids.push(m.id.clone());
            if !m.archive_filename.is_empty()
                && !m.archive_filename.eq_ignore_ascii_case(new_archive_filename)
            {
                old_archives.push(m.archive_filename.clone());
            }
            false
        } else {
            true
        }
    });

    if !old_ids.is_empty() {
        for loadout in db.loadouts.iter_mut() {
            let mut already_has_new = loadout.entries.iter().any(|e| e.mod_id == new_mod_id);
            let mut changed = false;
            loadout.entries.retain_mut(|entry| {
                if old_ids.iter().any(|oid| oid == &entry.mod_id) {
                    changed = true;
                    if already_has_new {
                        false
                    } else {
                        entry.mod_id = new_mod_id.to_string();
                        already_has_new = true;
                        true
                    }
                } else {
                    true
                }
            });
            if changed {
                loadout.updated_at = Utc::now();
            }
        }
    }

    old_archives
}

/// Scans `dir` for `.zip`, `.7z`, and `.rar` mod archives, sorted newest-first.
pub fn scan_downloads_dir(dir: &Path) -> Vec<DiskDownloadEntry> {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut entries = Vec::new();
    for entry in read_dir.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let is_supported = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| {
                let lower = e.to_ascii_lowercase();
                matches!(lower.as_str(), "zip" | "7z" | "rar")
            })
            .unwrap_or(false);
        if !is_supported {
            continue;
        }
        let Some(filename) = path.file_name().map(|s| s.to_string_lossy().to_string()) else {
            continue;
        };
        let modified_at = meta
            .modified()
            .map(DateTime::<Utc>::from)
            .unwrap_or_else(|_| Utc::now());

        entries.push(DiskDownloadEntry {
            filename,
            path,
            size: meta.len(),
            modified_at,
        });
    }

    entries.sort_by(|a, b| {
        b.modified_at
            .cmp(&a.modified_at)
            .then_with(|| a.filename.cmp(&b.filename))
    });
    entries
}

/// Formats a UTC timestamp relative to now (e.g. "just now", "5 mins ago", "2 hours ago",
/// "3 days ago", "2 weeks ago", "1 month ago").
pub fn format_relative_time(dt: DateTime<Utc>) -> String {
    let secs = Utc::now().signed_duration_since(dt).num_seconds();
    if secs < 60 {
        return "just now".to_string();
    }
    let mins = secs / 60;
    if mins < 60 {
        return if mins == 1 {
            "1 min ago".to_string()
        } else {
            format!("{mins} mins ago")
        };
    }
    let hours = mins / 60;
    if hours < 24 {
        return if hours == 1 {
            "1 hour ago".to_string()
        } else {
            format!("{hours} hours ago")
        };
    }
    let days = hours / 24;
    if days < 7 {
        return if days == 1 {
            "1 day ago".to_string()
        } else {
            format!("{days} days ago")
        };
    }
    if days < 30 {
        let weeks = days / 7;
        return if weeks == 1 {
            "1 week ago".to_string()
        } else {
            format!("{weeks} weeks ago")
        };
    }
    if days < 365 {
        let months = days / 30;
        return if months == 1 {
            "1 month ago".to_string()
        } else {
            format!("{months} months ago")
        };
    }
    let years = days / 365;
    if years == 1 {
        "1 year ago".to_string()
    } else {
        format!("{years} years ago")
    }
}

/// Formats a transfer rate in bytes/sec (e.g. "1.5 MB/s", "768 KB/s", "0 B/s").
pub fn format_speed(bytes_per_sec: f64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    if !bytes_per_sec.is_finite() || bytes_per_sec <= 0.0 {
        return "0 B/s".to_string();
    }
    if bytes_per_sec >= GB {
        format!("{:.2} GB/s", bytes_per_sec / GB)
    } else if bytes_per_sec >= MB {
        format!("{:.1} MB/s", bytes_per_sec / MB)
    } else if bytes_per_sec >= KB {
        format!("{:.0} KB/s", bytes_per_sec / KB)
    } else {
        format!("{:.0} B/s", bytes_per_sec)
    }
}

pub fn open_url_in_browser(url: &str) {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return;
    }
    #[cfg(windows)]
    {
        let _ = Command::new("cmd").args(["/C", "start", "", trimmed]).spawn();
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{} B", bytes)
    }
}

pub fn game_initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    match words.len() {
        0 => "?".into(),
        1 => words[0].chars().take(2).collect::<String>().to_uppercase(),
        _ => format!(
            "{}{}",
            words[0].chars().next().unwrap_or('?'),
            words[1].chars().next().unwrap_or('?')
        )
        .to_uppercase(),
    }
}
