use crate::archive::{import_archive, ImportOptions};
use crate::dependencies::resolve_loadout_dependencies;
use crate::discovery::find_preset_by_id;
use crate::models::LoadoutEntry;
use crate::synchronizer::resolve_loadout_files;
use crate::ui::dropdown::{Dropdown, DropdownOption};
use crate::ui::icons::{Icon, TablerIcon};
use crate::ui::state::{format_bytes, AppCtx, GameTab, NavView, ToastKind};
use chrono::Utc;
use dioxus::prelude::*;
use std::collections::HashMap;

#[component]
pub fn ModsView(mut ctx: AppCtx) -> Element {
    let mut search_query = use_signal(String::new);
    let mut status_filter = use_signal(|| "all".to_string());
    let mut importing = use_signal(|| false);

    let Some(game) = ctx.current_game() else {
        return rsx! {
            div { class: "card",
                div { class: "empty-state",
                    h3 { "No game selected" }
                    p { "Pick a game from the left rail or Home." }
                }
            }
        };
    };

    let db_snap = ctx.db.read().clone();

    let Some(active_loadout) = ctx.current_loadout() else {
        return rsx! {
            div { class: "card",
                div { class: "empty-state", h3 { "No loadout found for {game.name}" } }
            }
        };
    };

    let (resolved_files, _conflicts) =
        resolve_loadout_files(&game, &active_loadout, &db_snap.library);
    let resolved_deps = resolve_loadout_dependencies(&active_loadout, &db_snap.library);

    // Track which mods are actually live on disk vs pending Apply Changes
    let mut applied_by_mod: HashMap<String, HashMap<String, String>> = HashMap::new();
    if let Some(ref applied) = game.applied_state {
        for (rel_key, rec) in &applied.files {
            applied_by_mod
                .entry(rec.source_mod_id.clone())
                .or_default()
                .insert(rel_key.clone(), rec.hash.clone());
        }
    }
    let mut target_by_mod: HashMap<String, HashMap<String, String>> = HashMap::new();
    for (rel_key, rf) in &resolved_files {
        target_by_mod
            .entry(rf.mod_id.clone())
            .or_default()
            .insert(rel_key.clone(), rf.hash.clone());
    }

    let updates_by_mod: HashMap<String, _> = ctx
        .mod_updates
        .read()
        .iter()
        .map(|u| (u.mod_id.clone(), u.clone()))
        .collect();

    let mut missing_deps_by_mod: HashMap<String, usize> = HashMap::new();
    for r in &resolved_deps {
        if !r.dependency.is_optional && !r.status.is_satisfied() {
            *missing_deps_by_mod
                .entry(r.dependent_mod_id.clone())
                .or_default() += 1;
        }
    }

    let q_lower = search_query.read().trim().to_ascii_lowercase();
    let sf = status_filter.read().clone();

    let sorted_entries: Vec<LoadoutEntry> = active_loadout
        .entries_load_order()
        .into_iter()
        .filter(|entry| {
            let status_ok = match sf.as_str() {
                "enabled" => entry.enabled,
                "disabled" => !entry.enabled,
                _ => true,
            };
            if !status_ok {
                return false;
            }
            if q_lower.is_empty() {
                return true;
            }
            db_snap
                .library
                .iter()
                .find(|m| m.id == entry.mod_id)
                .map(|m| m.name.to_ascii_lowercase().contains(&q_lower))
                .unwrap_or(false)
        })
        .cloned()
        .collect();

    let active_loadout_id = active_loadout.id.clone();
    let nexus_browse_url = match &game.nexus_domain {
        Some(dom) if !dom.is_empty() => format!("https://www.nexusmods.com/{dom}/mods/"),
        _ => "https://www.nexusmods.com/".to_string(),
    };

    rsx! {
        // Page Hero Header (Screenshot #2)
        div { class: "page-hero",
            div { class: "page-hero-left",
                div { class: "hero-badge",
                    TablerIcon { icon: Icon::Puzzle, size: 20 }
                }
                div {
                    div { class: "page-title", "Mods" }
                    div { class: "page-subtitle", "Manage the mods installed for {game.name}." }
                }
            }

            div { class: "row-wrap",
                button {
                    class: "btn btn-primary btn-sm",
                    disabled: *importing.read(),
                    onclick: move |_| {
                        let files = rfd::FileDialog::new()
                            .add_filter("Mod Archives", &["zip", "7z", "rar"])
                            .pick_files();
                        let Some(paths) = files else { return };
                        if paths.is_empty() {
                            return;
                        }
                        importing.set(true);
                        let storage = ctx.storage.read().clone();
                        let markers = ctx
                            .current_game()
                            .and_then(|g| g.preset_id)
                            .and_then(|pid| find_preset_by_id(&pid))
                            .map(|p| p.known_root_markers)
                            .unwrap_or_default();
                        let domain_hint = ctx.current_game().and_then(|g| g.nexus_domain);
                        let lid_target = active_loadout_id.clone();

                        spawn(async move {
                            let mut ok_count = 0usize;
                            let mut last_err: Option<String> = None;

                            for path in paths {
                                let fs_clone = storage.file_store.clone();
                                let opts = ImportOptions {
                                    game_domain_hint: domain_hint.clone(),
                                    known_root_markers: markers.clone(),
                                    strip_single_wrapper_dir: true,
                                    ..Default::default()
                                };
                                let res = tokio::task::spawn_blocking(move || {
                                    import_archive(&path, &fs_clone, opts)
                                })
                                .await;

                                match res {
                                    Ok(Ok(lib_mod)) => {
                                        let mid = lib_mod.id.clone();
                                        {
                                            let mut db = ctx.db.write();
                                            db.library.insert(0, lib_mod);
                                            if let Some(l) = db.loadouts.iter_mut().find(|l| l.id == lid_target) {
                                                let prio = l.next_priority();
                                                l.entries.push(LoadoutEntry {
                                                    mod_id: mid,
                                                    enabled: true,
                                                    priority: prio,
                                                    target_subpath_override: None,
                                                });
                                                l.updated_at = Utc::now();
                                            }
                                        }
                                        ok_count += 1;
                                    }
                                    Ok(Err(e)) => last_err = Some(e.to_string()),
                                    Err(e) => last_err = Some(e.to_string()),
                                }
                            }

                            ctx.save_db();
                            importing.set(false);
                            if let Some(err) = last_err {
                                ctx.show_toast(
                                    ToastKind::Error,
                                    format!("Installed {ok_count} archive(s). Error: {err}"),
                                );
                            } else {
                                ctx.show_toast(
                                    ToastKind::Success,
                                    format!("Imported & enabled {ok_count} mod(s)."),
                                );
                            }
                        });
                    },
                    if *importing.read() { "Importing..." } else { "+ Install from Archive" }
                }
            }
        }

        // Filter row matching Screenshot #2 table header filters
        div { class: "mods-toolbar",
            div { class: "row", style: "flex: 1;",
                Dropdown {
                    value: status_filter.read().clone(),
                    style: "width: 132px;".to_string(),
                    options: vec![
                        DropdownOption::new("all", "All status"),
                        DropdownOption::new("enabled", "Enabled"),
                        DropdownOption::new("disabled", "Disabled"),
                    ],
                    on_change: move |val| status_filter.set(val),
                }
                div { class: "search-box", style: "flex: 1; max-width: 520px;",
                    span { class: "search-box-icon",
                        TablerIcon { icon: Icon::Search, size: 15 }
                    }
                    input {
                        class: "text-input",
                        placeholder: "Filter mods by name...",
                        value: "{search_query}",
                        oninput: move |evt| search_query.set(evt.value()),
                    }
                }
            }
            span { style: "font-size: 12px; color: var(--text-muted);",
                "{active_loadout.entries.iter().filter(|e| e.enabled).count()} enabled · {active_loadout.entries.len()} installed"
            }
        }

        // Mods Table (Screenshot #2)
        if sorted_entries.is_empty() {
            div { class: "card",
                div { class: "empty-state",
                    h3 { "No mods in '{active_loadout.name}'" }
                    p { "Install from a local .zip / .7z / .rar archive or download from Nexus Mods in the Browse tab." }
                }
            }
        } else {
            div { class: "table-wrap",
                table {
                    thead {
                        tr {
                            th { style: "width: 112px;", "Status" }
                            th { "Mod Name" }
                            th { style: "width: 100px;", "Version" }
                            th { style: "width: 140px;", "Files / Size" }
                            th { style: "width: 110px;", "Source" }
                            th { style: "width: 108px; text-align: right;", "Actions" }
                        }
                    }
                    tbody {
                        for entry in sorted_entries.iter() {
                            {
                                let mod_info = db_snap.library.iter().find(|m| m.id == entry.mod_id);
                                let mod_name = mod_info.map(|m| m.name.clone()).unwrap_or_else(|| "(Missing Mod)".into());
                                let mod_ver = mod_info.map(|m| m.version.clone()).unwrap_or_else(|| "—".into());
                                let file_count = mod_info.map(|m| m.files.len()).unwrap_or(0);
                                let mod_size = mod_info.map(|m| m.total_size).unwrap_or(0);
                                let nexus_meta = mod_info.and_then(|m| m.nexus_info.as_ref());
                                let is_nexus = nexus_meta.is_some();
                                let mod_page_url = nexus_meta.map(|nx| {
                                    format!("https://www.nexusmods.com/{}/mods/{}", nx.game_domain, nx.mod_id)
                                });
                                let mod_update = updates_by_mod.get(&entry.mod_id).cloned();
                                let missing_cnt = missing_deps_by_mod.get(&entry.mod_id).copied().unwrap_or(0);

                                let lid_toggle = active_loadout.id.clone();
                                let mid_toggle = entry.mod_id.clone();
                                let lid_rm = active_loadout.id.clone();
                                let mid_rm = entry.mod_id.clone();
                                let target_map = target_by_mod.get(&entry.mod_id);
                                let applied_map = applied_by_mod.get(&entry.mod_id);
                                let is_on_disk = applied_map.is_some_and(|m| !m.is_empty());
                                let is_live = entry.enabled
                                    && match (target_map, applied_map) {
                                        (Some(t), Some(a)) => t == a,
                                        (None, None) => true,
                                        _ => false,
                                    };

                                let (status_cls, status_label, status_tip, show_check) = if entry.enabled {
                                    if is_live {
                                        (
                                            "status-toggle status-enabled",
                                            "Enabled",
                                            "Active in your game folder. Click to disable.",
                                            true,
                                        )
                                    } else {
                                        (
                                            "status-toggle status-pending",
                                            "Enabled (Pending)",
                                            "Enabled in profile — click Apply Changes in the top bar to install.",
                                            false,
                                        )
                                    }
                                } else if is_on_disk {
                                    (
                                        "status-toggle status-pending",
                                        "Disabled (Pending)",
                                        "Disabled in profile — click Apply Changes in the top bar to remove from game folder.",
                                        false,
                                    )
                                } else {
                                    (
                                        "status-toggle status-disabled",
                                        "Disabled",
                                        "Not active in your game folder. Click to enable.",
                                        false,
                                    )
                                };

                                rsx! {
                                    tr {
                                        key: "{entry.mod_id}",
                                        class: if entry.enabled { "" } else { "row-disabled" },
                                        td {
                                            button {
                                                class: "{status_cls}",
                                                title: "{status_tip}",
                                                onclick: move |_| {
                                                    {
                                                        let mut db = ctx.db.write();
                                                        if let Some(l) = db.loadouts.iter_mut().find(|l| l.id == lid_toggle) {
                                                            if let Some(e) = l.entries.iter_mut().find(|e| e.mod_id == mid_toggle) {
                                                                e.enabled = !e.enabled;
                                                                l.updated_at = Utc::now();
                                                            }
                                                        }
                                                    }
                                                    ctx.save_db();
                                                },
                                                if show_check {
                                                    TablerIcon { icon: Icon::Check, size: 13 }
                                                }
                                                "{status_label}"
                                            }
                                        }
                                        td {
                                            div { class: "row-wrap", style: "gap: 8px; align-items: center;",
                                                if let Some(page_url) = mod_page_url {
                                                    button {
                                                        class: "mod-name-link",
                                                        title: "Open mod page in Browse",
                                                        onclick: move |_| ctx.open_url_in_browse_tab(page_url.clone()),
                                                        span { "{mod_name}" }
                                                        span { class: "mod-name-link-icon",
                                                            TablerIcon { icon: Icon::ExternalLink, size: 13 }
                                                        }
                                                    }
                                                } else {
                                                    span { style: "font-weight: 500;", "{mod_name}" }
                                                }
                                                if let Some(upd) = mod_update {
                                                    {
                                                        let files_url = format!(
                                                            "https://www.nexusmods.com/{}/mods/{}?tab=files",
                                                            upd.game_domain, upd.nexus_mod_id
                                                        );
                                                        rsx! {
                                                            button {
                                                                class: "pill pill-amber",
                                                                style: "cursor: pointer;",
                                                                title: "Update available: v{upd.current_version} → v{upd.latest_version}. Click to open Files tab.",
                                                                onclick: move |_| ctx.open_url_in_browse_tab(files_url.clone()),
                                                                TablerIcon { icon: Icon::Download, size: 12 }
                                                                "Update v{upd.latest_version}"
                                                            }
                                                        }
                                                    }
                                                }
                                                if missing_cnt > 0 {
                                                    button {
                                                        class: "pill pill-amber",
                                                        style: "cursor: pointer;",
                                                        title: "View missing requirements in Health check",
                                                        onclick: move |_| ctx.nav.set(NavView::Game(GameTab::HealthCheck)),
                                                        TablerIcon { icon: Icon::AlertTriangle, size: 12 }
                                                        "{missing_cnt} req(s)"
                                                    }
                                                }
                                            }
                                        }
                                        td { style: "color: var(--text-secondary);", "{mod_ver}" }
                                        td { style: "color: var(--text-secondary);", "{file_count} · {format_bytes(mod_size)}" }
                                        td {
                                            if is_nexus {
                                                span { class: "pill pill-blue", "Nexus" }
                                            } else {
                                                span { class: "pill", "Archive" }
                                            }
                                        }
                                        td { style: "text-align: right;",
                                            button {
                                                class: "btn btn-orange btn-sm",
                                                onclick: move |_| {
                                                    {
                                                        let mut db = ctx.db.write();
                                                        if let Some(l) = db.loadouts.iter_mut().find(|l| l.id == lid_rm) {
                                                            l.entries.retain(|e| e.mod_id != mid_rm);
                                                            l.updated_at = Utc::now();
                                                        }
                                                    }
                                                    ctx.save_db();
                                                },
                                                TablerIcon { icon: Icon::Trash, size: 13 }
                                                "Remove"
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

        // Centered "Get more mods" CTA button
        div { style: "display: flex; justify-content: center; padding: 8px 0;",
            button {
                class: "btn btn-orange",
                onclick: move |_| ctx.open_url_in_browse_tab(nexus_browse_url.clone()),
                TablerIcon { icon: Icon::World, size: 15 }
                "Get more mods"
            }
        }
    }
}
