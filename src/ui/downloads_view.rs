use crate::models::DownloadStatus;
use crate::ui::dropdown::{Dropdown, DropdownOption};
use crate::ui::icons::{Icon, TablerIcon};
use crate::ui::state::{
    format_bytes, format_relative_time, format_speed, scan_downloads_dir, AppCtx, ToastKind,
    MAX_SPEED_SAMPLES,
};
use chrono::{DateTime, Utc};
use dioxus::prelude::*;
use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Command;

#[derive(Clone, PartialEq)]
enum RowProgress {
    Active {
        label: String,
        pct: f64,
        downloaded: u64,
        total: Option<u64>,
    },
    Finished,
    Failed(String),
}

#[derive(Clone, PartialEq)]
enum RowAction {
    InProgress,
    Installed,
    InstallLibrary { mod_id: String },
    InstallDisk { path: PathBuf },
}

#[derive(Clone, PartialEq)]
enum DeleteTarget {
    Job { job_id: String },
    Library { mod_id: String, archive_filename: String },
    Disk { path: PathBuf },
}

#[derive(Clone, PartialEq)]
struct DownloadRow {
    key: String,
    /// Primary bold display title (Mod Name).
    mod_name: String,
    /// Smaller muted secondary line (archive filename + version/file count).
    filename_sub: Option<String>,
    domain_badge: Option<String>,
    timestamp: DateTime<Utc>,
    size_bytes: u64,
    progress_category: &'static str,
    progress: RowProgress,
    action: RowAction,
    delete_target: Option<DeleteTarget>,
}

#[component]
pub fn DownloadsView(mut ctx: AppCtx, filter_game_id: Option<String>) -> Element {
    let initial_downloads_dir = ctx.storage.read().downloads_dir.clone();

    let mut graph_collapsed = use_signal(|| false);
    let mut drop_collapsed = use_signal(|| false);
    let mut show_url_input = use_signal(|| false);
    let mut query_filter = use_signal(String::new);
    let mut progress_filter = use_signal(|| "all".to_string());
    let mut nxm_input = use_signal(String::new);

    let mut disk_entries = use_signal(move || scan_downloads_dir(&initial_downloads_dir));
    let mut last_sync_sig = use_signal(|| (0usize, 0usize));

    let downloads_dir = ctx.storage.read().downloads_dir.clone();
    let db_snap = ctx.db.read().clone();
    let jobs = ctx.download_jobs.read().clone();
    let speed_samples = ctx.speed_history.read().clone();

    // Auto-refresh scanned disk downloads when job or library counts change
    let cur_sig = (jobs.len(), db_snap.library.len());
    if *last_sync_sig.read() != cur_sig {
        last_sync_sig.set(cur_sig);
        disk_entries.set(scan_downloads_dir(&downloads_dir));
    }

    let filter_game = filter_game_id
        .as_deref()
        .and_then(|gid| db_snap.games.iter().find(|g| g.id == gid))
        .cloned();

    let filter_game_domain_lower = filter_game
        .as_ref()
        .and_then(|g| g.nexus_domain.as_deref())
        .map(|d| d.trim().to_ascii_lowercase())
        .filter(|d| !d.is_empty());

    let filter_game_name_lower = filter_game
        .as_ref()
        .map(|g| g.name.trim().to_ascii_lowercase());

    let filter_game_loadout_mod_ids: HashSet<String> = filter_game
        .as_ref()
        .map(|fg| {
            db_snap
                .loadouts
                .iter()
                .filter(|l| l.game_id == fg.id)
                .flat_map(|l| l.entries.iter().map(|e| e.mod_id.clone()))
                .collect()
        })
        .unwrap_or_default();

    // Target game for `+ Install` actions (filtered game -> active game -> first managed game)
    let target_game_id: Option<String> = filter_game_id
        .clone()
        .or_else(|| ctx.selected_game_id.read().clone())
        .or_else(|| db_snap.games.first().map(|g| g.id.clone()));

    let target_enabled_mod_ids: HashSet<String> = target_game_id
        .as_deref()
        .and_then(|gid| {
            let game = db_snap.games.iter().find(|g| g.id == gid)?;
            let loadout = game
                .active_loadout_id
                .as_deref()
                .and_then(|lid| db_snap.loadouts.iter().find(|l| l.id == lid))
                .or_else(|| db_snap.loadouts.iter().find(|l| l.game_id == gid))?;
            Some(
                loadout
                    .entries
                    .iter()
                    .filter(|e| e.enabled)
                    .map(|e| e.mod_id.clone())
                    .collect(),
            )
        })
        .unwrap_or_default();

    let library_ids: HashSet<String> = db_snap.library.iter().map(|m| m.id.clone()).collect();
    let library_filenames_lower: HashSet<String> = db_snap
        .library
        .iter()
        .map(|m| m.archive_filename.to_ascii_lowercase())
        .collect();

    let mut rows: Vec<DownloadRow> = Vec::new();

    // 1. Active / Failed / unimported DownloadJobs
    for job in jobs.iter() {
        if job.status == DownloadStatus::Completed
            && job
                .imported_mod_id
                .as_deref()
                .is_some_and(|mid| library_ids.contains(mid))
        {
            continue;
        }

        if let Some(ref dom) = filter_game_domain_lower {
            if !job.game_domain.eq_ignore_ascii_case(dom) {
                continue;
            }
        } else if filter_game.is_some() {
            continue;
        }

        let pct = match job.total_bytes {
            Some(t) if t > 0 => ((job.downloaded_bytes as f64 / t as f64) * 100.0).min(100.0),
            _ => {
                if job.status == DownloadStatus::Completed {
                    100.0
                } else {
                    0.0
                }
            }
        };

        let (progress_category, progress, action) = match &job.status {
            DownloadStatus::Queued => (
                "downloading",
                RowProgress::Active {
                    label: "Queued".to_string(),
                    pct: 0.0,
                    downloaded: job.downloaded_bytes,
                    total: job.total_bytes,
                },
                RowAction::InProgress,
            ),
            DownloadStatus::FetchingLink => (
                "downloading",
                RowProgress::Active {
                    label: "Fetching link...".to_string(),
                    pct: 0.0,
                    downloaded: job.downloaded_bytes,
                    total: job.total_bytes,
                },
                RowAction::InProgress,
            ),
            DownloadStatus::Downloading => (
                "downloading",
                RowProgress::Active {
                    label: format!("{pct:.0}%"),
                    pct,
                    downloaded: job.downloaded_bytes,
                    total: job.total_bytes,
                },
                RowAction::InProgress,
            ),
            DownloadStatus::Importing => (
                "downloading",
                RowProgress::Active {
                    label: "Importing...".to_string(),
                    pct: 100.0,
                    downloaded: job.downloaded_bytes,
                    total: job.total_bytes,
                },
                RowAction::InProgress,
            ),
            DownloadStatus::Completed => ("finished", RowProgress::Finished, RowAction::Installed),
            DownloadStatus::Failed(err) => (
                "failed",
                RowProgress::Failed(err.clone()),
                RowAction::InProgress,
            ),
        };

        let delete_target = if matches!(
            job.status,
            DownloadStatus::Completed | DownloadStatus::Failed(_)
        ) {
            Some(DeleteTarget::Job {
                job_id: job.id.clone(),
            })
        } else {
            None
        };

        rows.push(DownloadRow {
            key: format!("job-{}", job.id),
            mod_name: job.display_name.clone(),
            filename_sub: Some(format!("mod #{} · file #{}", job.mod_id, job.file_id)),
            domain_badge: Some(job.game_domain.clone()),
            timestamp: job.started_at,
            size_bytes: job.total_bytes.unwrap_or(job.downloaded_bytes),
            progress_category,
            progress,
            action,
            delete_target,
        });
    }

    // 2. Imported Library mods (Mod Name big & bold, archive filename smaller underneath)
    let mut lib_sorted = db_snap.library.clone();
    lib_sorted.sort_by(|a, b| b.imported_at.cmp(&a.imported_at));

    for m in lib_sorted.iter() {
        let mod_domain = m
            .nexus_info
            .as_ref()
            .map(|n| n.game_domain.as_str())
            .or(m.game_domain_hint.as_deref());

        if filter_game.is_some() {
            let in_loadout = filter_game_loadout_mod_ids.contains(&m.id);
            let domain_matches = match (&filter_game_domain_lower, mod_domain) {
                (Some(fg_dom), Some(md)) => md.eq_ignore_ascii_case(fg_dom),
                _ => false,
            };
            if !in_loadout && !domain_matches {
                continue;
            }
        }

        let mod_name = if m.name.trim().is_empty() {
            m.archive_filename.clone()
        } else {
            m.name.clone()
        };

        let filename_sub = if !m.archive_filename.trim().is_empty()
            && !m.archive_filename.eq_ignore_ascii_case(&mod_name)
        {
            Some(format!(
                "{} · v{} · {} file(s)",
                m.archive_filename,
                m.version,
                m.files.len()
            ))
        } else {
            Some(format!("v{} · {} file(s)", m.version, m.files.len()))
        };

        let action = if target_enabled_mod_ids.contains(&m.id) {
            RowAction::Installed
        } else {
            RowAction::InstallLibrary {
                mod_id: m.id.clone(),
            }
        };

        rows.push(DownloadRow {
            key: format!("lib-{}", m.id),
            mod_name,
            filename_sub,
            domain_badge: mod_domain.map(|s| s.to_string()),
            timestamp: m.imported_at,
            size_bytes: m.total_size,
            progress_category: "finished",
            progress: RowProgress::Finished,
            action,
            delete_target: Some(DeleteTarget::Library {
                mod_id: m.id.clone(),
                archive_filename: m.archive_filename.clone(),
            }),
        });
    }

    // 3. Unimported archive files discovered on disk in downloads_dir
    let scanned_disk = disk_entries.read().clone();
    for entry in scanned_disk.iter() {
        let fname_lower = entry.filename.to_ascii_lowercase();
        if library_filenames_lower.contains(&fname_lower) {
            continue;
        }

        if filter_game.is_some() {
            let dom_match = filter_game_domain_lower
                .as_deref()
                .is_some_and(|d| fname_lower.contains(d));
            let name_match = filter_game_name_lower
                .as_deref()
                .is_some_and(|n| !n.is_empty() && fname_lower.contains(n));
            if !dom_match && !name_match {
                continue;
            }
        }

        let clean_title = entry
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().replace('_', " "))
            .unwrap_or_else(|| entry.filename.clone());

        rows.push(DownloadRow {
            key: format!("disk-{}", entry.path.display()),
            mod_name: clean_title,
            filename_sub: Some(format!("{} · on disk", entry.filename)),
            domain_badge: None,
            timestamp: entry.modified_at,
            size_bytes: entry.size,
            progress_category: "finished",
            progress: RowProgress::Finished,
            action: RowAction::InstallDisk {
                path: entry.path.clone(),
            },
            delete_target: Some(DeleteTarget::Disk {
                path: entry.path.clone(),
            }),
        });
    }

    // Apply column filters
    let q = query_filter.read().trim().to_ascii_lowercase();
    let prog_q = progress_filter.read().clone();

    let filtered_rows: Vec<DownloadRow> = rows
        .into_iter()
        .filter(|r| {
            let prog_ok = prog_q == "all" || r.progress_category == prog_q;
            if !prog_ok {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            r.mod_name.to_ascii_lowercase().contains(&q)
                || r.filename_sub
                    .as_deref()
                    .is_some_and(|s| s.to_ascii_lowercase().contains(&q))
        })
        .collect();

    // Compute SVG Download Speed Graph geometry
    let current_speed = speed_samples.last().copied().unwrap_or(0.0);
    let peak_speed = speed_samples.iter().copied().fold(0.0_f64, f64::max);
    let max_y = if peak_speed <= 0.0 {
        2.0 * 1024.0 * 1024.0
    } else {
        (peak_speed * 1.2).max(1024.0)
    };
    let y_top_label = format_speed(max_y);
    let y_mid_label = format_speed(max_y * 0.5);
    let y_bot_label = format_speed(0.0);

    let slots = MAX_SPEED_SAMPLES.max(2);
    let mut padded = vec![0.0_f64; slots];
    let take_len = speed_samples.len().min(slots);
    let offset = slots - take_len;
    for (idx, val) in speed_samples
        .iter()
        .skip(speed_samples.len().saturating_sub(take_len))
        .enumerate()
    {
        padded[offset + idx] = if val.is_finite() && *val > 0.0 {
            *val
        } else {
            0.0
        };
    }

    let line_points: String = padded
        .iter()
        .enumerate()
        .map(|(i, val)| {
            let x = (i as f64 / (slots - 1) as f64) * 600.0;
            let ratio = (*val / max_y).clamp(0.0, 1.0);
            let y = 94.0 - ratio * 88.0;
            format!("{x:.1},{y:.1}")
        })
        .collect::<Vec<_>>()
        .join(" ");
    let area_points = format!("0.0,94.0 {line_points} 600.0,94.0");

    let downloads_dir_open = downloads_dir.clone();
    let downloads_dir_rescan = downloads_dir.clone();
    let target_game_for_picker = target_game_id.clone();

    let scope_label = match &filter_game {
        Some(g) => g.name.clone(),
        None => "All downloads".to_string(),
    };

    rsx! {
        div { class: "downloads-page",
            // 1. Top Slim Toolbar Strip
            div { class: "dl-toolbar",
                div { class: "dl-toolbar-group",
                    button {
                        class: "dl-toolbar-btn",
                        title: "Open downloads folder in Windows Explorer",
                        onclick: move |_| {
                            let _ = std::fs::create_dir_all(&downloads_dir_open);
                            let _ = Command::new("explorer.exe").arg(&downloads_dir_open).spawn();
                        },
                        TablerIcon { icon: Icon::FolderOpen, size: 15 }
                        span { "Open Folder" }
                    }

                    button {
                        class: "dl-toolbar-btn",
                        title: "Rescan downloads folder for new archive files",
                        onclick: move |_| {
                            let found = scan_downloads_dir(&downloads_dir_rescan);
                            let count = found.len();
                            disk_entries.set(found);
                            ctx.show_toast(
                                ToastKind::Info,
                                format!("Scanned downloads folder: {count} archive(s) on disk."),
                            );
                        },
                        TablerIcon { icon: Icon::Refresh, size: 15 }
                        span { "Refresh" }
                    }
                }

                div { class: "dl-toolbar-group",
                    span { style: "font-size: 12px; color: var(--text-muted);", "{scope_label}" }
                    span { class: "pill", "{filtered_rows.len()} item(s)" }
                }
            }

            // 2. Collapsible Download Speed Graph Card
            div { class: "dl-graph-card",
                if *graph_collapsed.read() {
                    div {
                        class: "dl-collapsed-bar",
                        onclick: move |_| graph_collapsed.set(false),
                        div { class: "row",
                            span { "Download Speed" }
                            span { class: "dl-graph-speed-now", "{format_speed(current_speed)}" }
                        }
                        TablerIcon { icon: Icon::ChevronDown, size: 14 }
                    }
                } else {
                    div { class: "dl-graph-header",
                        div { class: "row",
                            span { style: "font-weight: 600; color: var(--text-primary);", "Download Speed" }
                            span { class: "dl-graph-speed-now", "{format_speed(current_speed)}" }
                        }
                        if peak_speed > 0.0 {
                            span { class: "mono", style: "font-size: 11px; color: var(--text-muted);",
                                "Peak: {format_speed(peak_speed)}"
                            }
                        }
                    }

                    div { class: "dl-graph-body",
                        div { class: "dl-graph-canvas",
                            div { class: "dl-graph-yaxis",
                                span { "{y_top_label}" }
                                span { "{y_mid_label}" }
                                span { "{y_bot_label}" }
                            }
                            div { class: "dl-graph-plot",
                                svg {
                                    class: "dl-graph-svg",
                                    view_box: "0 0 600 100",
                                    preserve_aspect_ratio: "none",
                                    line { class: "dl-graph-gridline", x1: "0", y1: "6", x2: "600", y2: "6" }
                                    line { class: "dl-graph-gridline", x1: "0", y1: "50", x2: "600", y2: "50" }
                                    line { class: "dl-graph-gridline", x1: "0", y1: "94", x2: "600", y2: "94" }
                                    polygon { class: "dl-graph-area", points: "{area_points}" }
                                    polyline { class: "dl-graph-line", points: "{line_points}" }
                                }
                            }
                        }

                        button {
                            class: "dl-collapse-corner",
                            title: "Collapse speed graph",
                            onclick: move |_| graph_collapsed.set(true),
                            TablerIcon { icon: Icon::ChevronUp, size: 14 }
                        }
                    }
                }
            }

            // 3. Filterable Downloads Table (Mod Name primary, Archive Filename smaller)
            div { class: "dl-table-wrap",
                table {
                    thead {
                        tr {
                            th { "Mod" }
                            th { style: "width: 132px;", "Downloaded" }
                            th { style: "width: 110px;", "File Size" }
                            th { style: "width: 170px;", "Progress" }
                            th { style: "width: 124px; text-align: right;", "Actions" }
                        }
                        tr { class: "dl-filter-row",
                            th {
                                input {
                                    class: "dl-col-filter",
                                    placeholder: "Filter by mod or filename...",
                                    value: "{query_filter}",
                                    oninput: move |evt| query_filter.set(evt.value()),
                                }
                            }
                            th {}
                            th {}
                            th {
                                Dropdown {
                                    value: progress_filter.read().clone(),
                                    compact: true,
                                    options: vec![
                                        DropdownOption::new("all", "All"),
                                        DropdownOption::new("downloading", "Downloading"),
                                        DropdownOption::new("finished", "Finished"),
                                        DropdownOption::new("failed", "Failed"),
                                    ],
                                    on_change: move |val| progress_filter.set(val),
                                }
                            }
                            th {}
                        }
                    }
                    tbody {
                        if filtered_rows.is_empty() {
                            tr {
                                td { colspan: "5",
                                    div { class: "empty-state", style: "padding: 28px 16px;",
                                        h3 { "No downloads found" }
                                        p {
                                            "Drop or browse archives below, or click 'Mod Manager Download' on Nexus Mods."
                                        }
                                    }
                                }
                            }
                        } else {
                            for row in filtered_rows.iter() {
                                {
                                    let row_action = row.action.clone();
                                    let row_progress = row.progress.clone();
                                    let target_gid_action = target_game_id.clone();

                                    rsx! {
                                        tr { key: "{row.key}",
                                            td {
                                                div { class: "dl-filename-main", "{row.mod_name}" }
                                                if row.filename_sub.is_some() || row.domain_badge.is_some() {
                                                    div { class: "dl-filename-sub",
                                                        if let Some(ref sub) = row.filename_sub {
                                                            span { class: "mono", style: "font-size: 11px;", "{sub}" }
                                                        }
                                                        if let Some(ref dom) = row.domain_badge {
                                                            span { class: "pill pill-blue", "{dom}" }
                                                        }
                                                    }
                                                }
                                            }
                                            td { class: "dl-time-cell",
                                                "{format_relative_time(row.timestamp)}"
                                            }
                                            td { class: "dl-size-cell",
                                                if row.size_bytes > 0 {
                                                    "{format_bytes(row.size_bytes)}"
                                                } else {
                                                    "—"
                                                }
                                            }
                                            td {
                                                match row_progress {
                                                    RowProgress::Active { label, pct, downloaded, total } => rsx! {
                                                        div { class: "dl-progress-active",
                                                            div { class: "progress-track",
                                                                div { class: "progress-fill", style: "width: {pct:.1}%;" }
                                                            }
                                                            div { class: "dl-progress-meta",
                                                                span { "{label}" }
                                                                if let Some(tot) = total {
                                                                    span { "{format_bytes(downloaded)} / {format_bytes(tot)}" }
                                                                } else if downloaded > 0 {
                                                                    span { "{format_bytes(downloaded)}" }
                                                                }
                                                            }
                                                        }
                                                    },
                                                    RowProgress::Finished => rsx! {
                                                        span { class: "dl-progress-finished", "Finished" }
                                                    },
                                                    RowProgress::Failed(err) => rsx! {
                                                        span {
                                                            class: "pill pill-red",
                                                            title: "{err}",
                                                            "Failed"
                                                        }
                                                    },
                                                }
                                            }
                                            td { style: "text-align: right;",
                                                div { class: "row", style: "justify-content: flex-end; gap: 6px;",
                                                    match row_action {
                                                        RowAction::InProgress => rsx! {
                                                            span { style: "font-size: 11.5px; color: var(--text-muted);", "—" }
                                                        },
                                                        RowAction::Installed => rsx! {
                                                            span { class: "pill pill-green",
                                                                TablerIcon { icon: Icon::Check, size: 12 }
                                                                "Installed"
                                                            }
                                                        },
                                                        RowAction::InstallLibrary { mod_id } => rsx! {
                                                            button {
                                                                class: "btn btn-orange btn-sm",
                                                                onclick: move |_| {
                                                                    ctx.install_library_mod(mod_id.clone(), target_gid_action.clone());
                                                                },
                                                                TablerIcon { icon: Icon::Plus, size: 13 }
                                                                "Install"
                                                            }
                                                        },
                                                        RowAction::InstallDisk { path } => rsx! {
                                                            button {
                                                                class: "btn btn-orange btn-sm",
                                                                onclick: move |_| {
                                                                    ctx.import_and_install_archive(path.clone(), target_gid_action.clone());
                                                                },
                                                                TablerIcon { icon: Icon::Plus, size: 13 }
                                                                "Install"
                                                            }
                                                        },
                                                    }
                                                    if let Some(del) = row.delete_target.clone() {
                                                        {
                                                            let dl_dir_del = downloads_dir.clone();
                                                            let del_name = row.mod_name.clone();
                                                            rsx! {
                                                                button {
                                                                    class: "btn btn-icon btn-sm",
                                                                    title: "Delete from download history",
                                                                    onclick: move |_| {
                                                                        match del.clone() {
                                                                            DeleteTarget::Job { job_id } => {
                                                                                ctx.download_jobs.write().retain(|j| j.id != job_id);
                                                                            }
                                                                            DeleteTarget::Library { mod_id, archive_filename } => {
                                                                                {
                                                                                    let mut db = ctx.db.write();
                                                                                    db.library.retain(|m| m.id != mod_id);
                                                                                    for l in db.loadouts.iter_mut() {
                                                                                        l.entries.retain(|e| e.mod_id != mod_id);
                                                                                    }
                                                                                }
                                                                                if !archive_filename.is_empty() {
                                                                                    let disk_file = dl_dir_del.join(&archive_filename);
                                                                                    if disk_file.is_file() {
                                                                                        let _ = std::fs::remove_file(disk_file);
                                                                                    }
                                                                                }
                                                                                ctx.save_db();
                                                                                disk_entries.set(scan_downloads_dir(&dl_dir_del));
                                                                            }
                                                                            DeleteTarget::Disk { path } => {
                                                                                let _ = std::fs::remove_file(&path);
                                                                                disk_entries.set(scan_downloads_dir(&dl_dir_del));
                                                                            }
                                                                        }
                                                                        ctx.show_toast(
                                                                            ToastKind::Info,
                                                                            format!("Deleted '{}' from download history.", del_name),
                                                                        );
                                                                    },
                                                                    TablerIcon { icon: Icon::Trash, size: 14 }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // 4. Minimal Bottom Collapsible Drop URL(s) or File(s) Panel
            div { class: "dl-drop-panel",
                if *drop_collapsed.read() {
                    div {
                        class: "dl-collapsed-bar",
                        onclick: move |_| drop_collapsed.set(false),
                        div { class: "row",
                            TablerIcon { icon: Icon::FolderDown, size: 15 }
                            span { "Drop URL(s) or File(s)" }
                        }
                        TablerIcon { icon: Icon::ChevronDown, size: 14 }
                    }
                } else {
                    div { class: "dl-drop-zone",
                        div { class: "dl-drop-minimal-row",
                            button {
                                class: "dl-drop-trigger",
                                onclick: move |_| {
                                    let files = rfd::FileDialog::new()
                                        .add_filter("Mod Archives", &["zip", "7z", "rar"])
                                        .pick_files();
                                    let Some(paths) = files else { return };
                                    for path in paths {
                                        ctx.import_and_install_archive(path, target_game_for_picker.clone());
                                    }
                                },
                                TablerIcon { icon: Icon::FolderDown, size: 18 }
                                span { "Drop URL(s) or File(s)" }
                            }
                            button {
                                class: "dl-url-toggle",
                                onclick: move |_| {
                                    let cur = *show_url_input.read();
                                    show_url_input.set(!cur);
                                },
                                if *show_url_input.read() { "Hide URL" } else { "Paste nxm://" }
                            }
                        }

                        if *show_url_input.read() {
                            div { class: "dl-drop-url-row",
                                input {
                                    class: "text-input mono",
                                    style: "flex: 1; height: 28px; padding: 3px 9px; font-size: 11.5px;",
                                    placeholder: "nxm://...",
                                    value: "{nxm_input}",
                                    oninput: move |evt| nxm_input.set(evt.value()),
                                    onkeydown: move |evt| {
                                        if evt.key() == Key::Enter {
                                            let raw = nxm_input.read().trim().to_string();
                                            if !raw.is_empty() {
                                                ctx.start_nxm_download(raw);
                                                nxm_input.set(String::new());
                                                show_url_input.set(false);
                                            }
                                        }
                                    },
                                }
                                button {
                                    class: "btn btn-orange btn-sm",
                                    onclick: move |_| {
                                        let raw = nxm_input.read().trim().to_string();
                                        if !raw.is_empty() {
                                            ctx.start_nxm_download(raw);
                                            nxm_input.set(String::new());
                                            show_url_input.set(false);
                                        }
                                    },
                                    "Go"
                                }
                            }
                        }
                    }

                    button {
                        class: "dl-collapse-corner",
                        title: "Collapse drop panel",
                        onclick: move |_| drop_collapsed.set(true),
                        TablerIcon { icon: Icon::ChevronUp, size: 14 }
                    }
                }
            }
        }
    }
}
