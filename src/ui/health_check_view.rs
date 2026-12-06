use crate::dependencies::{
    auto_fix_dependency_load_order, enable_or_add_dependency_to_loadout,
    find_dependency_order_warnings, resolve_loadout_dependencies,
};
use crate::models::{DependencyStatus, ResolvedDependency};
use crate::synchronizer::{check_integrity, resolve_loadout_files};
use crate::ui::icons::{Icon, TablerIcon};
use crate::ui::state::{game_initials, AppCtx, GameTab, NavView, ToastKind};
use dioxus::prelude::*;
use std::collections::BTreeMap;

#[component]
pub fn HealthCheckView(mut ctx: AppCtx) -> Element {
    let Some(game) = ctx.current_game() else {
        return rsx! {
            div { class: "centered-page",
                div { class: "card",
                    div { class: "empty-state",
                        h3 { "No game selected" }
                    }
                }
            }
        };
    };

    let Some(loadout) = ctx.current_loadout() else {
        return rsx! {
            div { class: "centered-page",
                div { class: "card",
                    div { class: "empty-state", h3 { "No active loadout" } }
                }
            }
        };
    };

    let db_snap = ctx.db.read().clone();
    let (_resolved_files, conflicts) = resolve_loadout_files(&game, &loadout, &db_snap.library);
    let resolved_deps = resolve_loadout_dependencies(&loadout, &db_snap.library);
    let order_warnings = find_dependency_order_warnings(&loadout, &db_snap.library);

    // Group unsatisfied required dependencies by dependent mod (matches Screenshot #1)
    let mut grouped_missing: BTreeMap<(String, String), Vec<ResolvedDependency>> = BTreeMap::new();
    for r in resolved_deps {
        if !r.dependency.is_optional && !r.status.is_satisfied() {
            grouped_missing
                .entry((r.dependent_mod_id.clone(), r.dependent_mod_name.clone()))
                .or_default()
                .push(r);
        }
    }

    let total_missing: usize = grouped_missing.values().map(|v| v.len()).sum();
    let mod_updates = ctx.mod_updates.read().clone();
    let is_checking_updates = *ctx.checking_updates.read();
    let has_nexus_key = db_snap
        .config
        .nexus_api_key
        .as_deref()
        .is_some_and(|k| !k.trim().is_empty());
    let nexus_mod_count = loadout
        .entries
        .iter()
        .filter(|e| {
            db_snap
                .library
                .iter()
                .find(|m| m.id == e.mod_id)
                .is_some_and(|m| m.nexus_info.is_some())
        })
        .count();
    let integrity_report = ctx.integrity_report.read().clone();
    let has_integrity_issues = integrity_report.as_ref().is_some_and(|r| !r.is_clean);
    let has_any_warning = total_missing > 0
        || !order_warnings.is_empty()
        || !conflicts.is_empty()
        || !mod_updates.is_empty()
        || has_integrity_issues;

    let loadout_id = loadout.id.clone();
    let lid_fix_order = loadout.id.clone();
    let game_for_check = game.clone();

    rsx! {
        div { class: "centered-page",
            // Page Hero (Screenshot #1)
            div { class: "page-hero",
                div { class: "page-hero-left",
                    div {
                        class: if has_any_warning { "hero-badge warn" } else { "hero-badge ok" },
                        if has_any_warning {
                            TablerIcon { icon: Icon::ActivityHeartbeat, size: 20 }
                        } else {
                            TablerIcon { icon: Icon::ShieldCheck, size: 20 }
                        }
                    }
                    div {
                        div { class: "page-title",
                            if has_any_warning { "Warning" } else { "Health check" }
                            span { class: "pill", "HEALTH CHECK" }
                        }
                        div { class: "page-subtitle",
                            if has_any_warning {
                                "Issues that may stop parts of your loadout from working."
                            } else {
                                "No missing requirements or loadout warnings detected for {game.name}."
                            }
                        }
                    }
                }

                button {
                    class: "btn btn-sm",
                    onclick: move |_| ctx.nav.set(NavView::Game(GameTab::Mods)),
                    TablerIcon { icon: Icon::ArrowLeft, size: 14 }
                    "Back to Mods"
                }
            }

            // Missing Required Mods Cards (Screenshot #1 — NO one-click install; Install via mod page / Enable from library)
            for ((dep_mod_id, dep_mod_name), items) in grouped_missing.iter() {
                {
                    let has_nexus_parent = db_snap
                        .library
                        .iter()
                        .find(|m| &m.id == dep_mod_id)
                        .and_then(|m| m.nexus_info.as_ref())
                        .is_some();
                    let parent_id_fetch = dep_mod_id.clone();
                    rsx! {
                        div { key: "{dep_mod_id}", class: "hc-group-card",
                            div { class: "hc-group-header",
                                div { class: "row",
                                    span { style: "color: var(--amber); display: inline-flex;",
                                        TablerIcon { icon: Icon::AlertTriangle, size: 16 }
                                    }
                                    span { "Missing required mods for: {dep_mod_name}" }
                                }
                                if has_nexus_parent {
                                    button {
                                        class: "btn btn-sm",
                                        onclick: move |_| ctx.fetch_nexus_requirements_for_mod(parent_id_fetch.clone()),
                                        TablerIcon { icon: Icon::Refresh, size: 13 }
                                        "Refresh Reqs"
                                    }
                                }
                            }

                            div { class: "hc-group-body",
                                div { style: "font-size: 12.5px; color: var(--text-secondary);",
                                    "Requires {items.len()} additional mod file(s) to be installed to work correctly:"
                                }

                                div { class: "hc-inner-panel",
                                    div { class: "card-header",
                                        span { style: "font-weight: 700; font-size: 12.5px;", "Install required" }
                                        span { class: "pill pill-amber", "{items.len()} missing" }
                                    }

                                    for item in items.iter() {
                                        {
                                            let dep_id = item.dependency.id.clone();
                                            let parent_mid = dep_mod_id.clone();
                                            let parent_mid_mark = dep_mod_id.clone();
                                            let lid_act = loadout_id.clone();
                                            let dep_name = item.dependency.name.clone();
                                            let abbr = game_initials(&item.dependency.name);
                                            let desc = item
                                                .dependency
                                                .notes
                                                .clone()
                                                .unwrap_or_else(|| "Required dependency for this mod to function properly.".into());
                                            let meta_label = match (&item.dependency.nexus_game_domain, item.dependency.nexus_mod_id) {
                                                (Some(dom), Some(mid)) => format!("Nexus · {dom} #{mid}"),
                                                _ => format!("{}", item.dependency.source),
                                            };
                                            let status_clone = item.status.clone();

                                            rsx! {
                                                div { key: "{item.dependency.id}", class: "hc-req-card",
                                                    div { class: "hc-req-top",
                                                        div { class: "hc-req-thumb", "{abbr}" }
                                                        div { style: "flex: 1; min-width: 0;",
                                                            div { style: "font-weight: 600; font-size: 13px; color: var(--text-primary);",
                                                                "{item.dependency.name}"
                                                            }
                                                            div { style: "font-size: 12px; color: var(--text-secondary); margin-top: 2px;",
                                                                "{desc}"
                                                            }
                                                        }
                                                    }

                                                    div { class: "hc-req-bottom",
                                                        span { class: "mono", style: "font-size: 11.5px; color: var(--text-muted);",
                                                            "{meta_label}"
                                                        }

                                                        div { class: "row", style: "gap: 6px;",
                                                            match status_clone {
                                                                DependencyStatus::InLibraryNotEnabled { library_mod_id, library_mod_name } => rsx! {
                                                                    button {
                                                                        class: "btn btn-orange btn-sm",
                                                                        onclick: move |_| {
                                                                            {
                                                                                let mut db = ctx.db.write();
                                                                                if let Some(l) = db.loadouts.iter_mut().find(|l| l.id == lid_act) {
                                                                                    enable_or_add_dependency_to_loadout(
                                                                                        l,
                                                                                        Some(&parent_mid),
                                                                                        &library_mod_id,
                                                                                    );
                                                                                }
                                                                            }
                                                                            ctx.save_db();
                                                                            ctx.show_toast(
                                                                                ToastKind::Success,
                                                                                format!("Enabled '{}' from your Library.", library_mod_name),
                                                                            );
                                                                        },
                                                                        TablerIcon { icon: Icon::Check, size: 13 }
                                                                        "Enable from library"
                                                                    }
                                                                },
                                                                DependencyStatus::MissingNexus { game_domain, mod_id, .. } => rsx! {
                                                                    button {
                                                                        class: "btn btn-sm",
                                                                        onclick: move |_| {
                                                                            ctx.open_nexus_dependency_page(
                                                                                game_domain.clone(),
                                                                                mod_id,
                                                                                dep_name.clone(),
                                                                                lid_act.clone(),
                                                                                Some(parent_mid.clone()),
                                                                            );
                                                                        },
                                                                        TablerIcon { icon: Icon::World, size: 13 }
                                                                        "Install via mod page"
                                                                    }
                                                                },
                                                                DependencyStatus::MissingExternal { url } => rsx! {
                                                                    if let Some(u) = url {
                                                                        button {
                                                                            class: "btn btn-sm",
                                                                            onclick: move |_| ctx.open_url_in_browse_tab(u.clone()),
                                                                            TablerIcon { icon: Icon::World, size: 13 }
                                                                            "Install via mod page"
                                                                        }
                                                                    }
                                                                    button {
                                                                        class: "btn btn-sm",
                                                                        onclick: move |_| {
                                                                            {
                                                                                let mut db = ctx.db.write();
                                                                                if let Some(m) = db.library.iter_mut().find(|m| m.id == parent_mid_mark) {
                                                                                    if let Some(d) = m.dependencies.iter_mut().find(|d| d.id == dep_id) {
                                                                                        d.marked_installed_externally = true;
                                                                                    }
                                                                                }
                                                                            }
                                                                            ctx.save_db();
                                                                        },
                                                                        "Mark installed"
                                                                    }
                                                                },
                                                                _ => rsx! {},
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

            // Dependency Load Order Warnings Card
            if !order_warnings.is_empty() {
                div { class: "hc-group-card",
                    div { class: "hc-group-header",
                        div { class: "row",
                            span { style: "color: var(--amber); display: inline-flex;",
                                TablerIcon { icon: Icon::AlertTriangle, size: 16 }
                            }
                            span { "Dependencies loaded after dependent mods ({order_warnings.len()})" }
                        }
                        div { class: "row", style: "gap: 6px;",
                            button {
                                class: "btn btn-orange btn-sm",
                                onclick: move |_| {
                                    let fixed = {
                                        let mut db = ctx.db.write();
                                        let lib_clone = db.library.clone();
                                        if let Some(l) = db.loadouts.iter_mut().find(|l| l.id == lid_fix_order) {
                                            auto_fix_dependency_load_order(l, &lib_clone)
                                        } else {
                                            0
                                        }
                                    };
                                    ctx.save_db();
                                    ctx.show_toast(
                                        ToastKind::Success,
                                        format!("Fixed {fixed} dependency load order warning(s)."),
                                    );
                                },
                                "Fix Order"
                            }
                            button {
                                class: "btn btn-sm",
                                onclick: move |_| ctx.nav.set(NavView::Game(GameTab::LoadOrder)),
                                "Open Load order"
                                TablerIcon { icon: Icon::ArrowRight, size: 13 }
                            }
                        }
                    }
                    div { class: "hc-group-body",
                        div { style: "font-size: 12.5px; color: var(--text-secondary);",
                            "Required dependencies should load earlier (higher in Load order) than the mods that depend on them."
                        }
                        div { class: "file-list-box", style: "max-height: 140px;",
                            for w in order_warnings.iter() {
                                div { "'{w.dependency_mod_name}' loads after '{w.dependent_mod_name}'" }
                            }
                        }
                    }
                }
            }

            // File Conflicts Warning Card
            if !conflicts.is_empty() {
                div { class: "hc-group-card",
                    div { class: "hc-group-header",
                        div { class: "row",
                            span { style: "color: var(--amber); display: inline-flex;",
                                TablerIcon { icon: Icon::AlertTriangle, size: 16 }
                            }
                            span { "File conflicts detected ({conflicts.len()} contested path(s))" }
                        }
                        button {
                            class: "btn btn-sm",
                            onclick: move |_| ctx.nav.set(NavView::Game(GameTab::LoadOrder)),
                            "Manage in Load order"
                            TablerIcon { icon: Icon::ArrowRight, size: 13 }
                        }
                    }
                    div { class: "hc-group-body",
                        div { style: "font-size: 12.5px; color: var(--text-secondary);",
                            "Multiple enabled mods write to the same game path. Mods loaded later (lower in Load order) win."
                        }
                        div { class: "file-list-box", style: "max-height: 140px;",
                            for c in conflicts.iter().take(25) {
                                div { "{c.relative_path}  →  winner: {c.winner_mod_name}" }
                            }
                        }
                    }
                }
            }

            // Mod Updates Check Card
            div { class: "hc-group-card",
                div { class: "hc-group-header",
                    div { class: "row",
                        if !mod_updates.is_empty() {
                            span { style: "color: var(--amber); display: inline-flex;",
                                TablerIcon { icon: Icon::Download, size: 16 }
                            }
                            span { "Mod updates available ({mod_updates.len()})" }
                        } else {
                            TablerIcon { icon: Icon::Download, size: 16 }
                            span { "Mod updates" }
                        }
                    }
                    button {
                        class: "btn btn-sm",
                        disabled: is_checking_updates,
                        onclick: move |_| ctx.check_for_mod_updates(true),
                        TablerIcon { icon: Icon::Refresh, size: 13 }
                        if is_checking_updates { "Checking..." } else { "Check for Updates" }
                    }
                }
                div { class: "hc-group-body",
                    if !has_nexus_key {
                        div { style: "font-size: 12.5px; color: var(--text-secondary);",
                            "Add your Nexus Mods API key in Settings to check for mod updates."
                        }
                    } else if is_checking_updates && mod_updates.is_empty() {
                        div { style: "font-size: 12.5px; color: var(--text-secondary);",
                            "Checking Nexus Mods for newer versions..."
                        }
                    } else if mod_updates.is_empty() {
                        div { class: "row",
                            span { class: "pill pill-green", "Up to date" }
                            span { style: "font-size: 12.5px; color: var(--text-secondary);",
                                "All {nexus_mod_count} Nexus-linked mod(s) in this profile are up to date."
                            }
                        }
                    } else {
                        for u in mod_updates.iter() {
                            {
                                let page_url = format!(
                                    "https://www.nexusmods.com/{}/mods/{}?tab=files",
                                    u.game_domain, u.nexus_mod_id
                                );
                                rsx! {
                                    div {
                                        key: "upd-{u.mod_id}",
                                        class: "row",
                                        style: "justify-content: space-between; padding: 8px 10px; border: 1px solid var(--border); border-radius: var(--radius-xs); background: rgba(255,255,255,0.02);",
                                        div {
                                            div { style: "font-weight: 600; font-size: 13px;", "{u.mod_name}" }
                                            div { class: "mono", style: "font-size: 11.5px; color: var(--amber);",
                                                "v{u.current_version} → v{u.latest_version}"
                                            }
                                        }
                                        button {
                                            class: "btn btn-orange btn-sm",
                                            onclick: move |_| ctx.open_url_in_browse_tab(page_url.clone()),
                                            TablerIcon { icon: Icon::World, size: 13 }
                                            "Open Mod Page"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Game Folder Integrity Diagnostic Card
            div { class: "hc-group-card",
                div { class: "hc-group-header",
                    div { class: "row",
                        TablerIcon { icon: Icon::ShieldCheck, size: 16 }
                        span { "Game folder integrity check" }
                    }
                    button {
                        class: "btn btn-sm",
                        onclick: move |_| {
                            match check_integrity(&game_for_check) {
                                Ok(rep) => ctx.integrity_report.set(Some(rep)),
                                Err(e) => ctx.show_toast(ToastKind::Error, format!("Integrity check failed: {e}")),
                            }
                        },
                        "Run integrity scan"
                    }
                }
                div { class: "hc-group-body",
                    if let Some(rep) = integrity_report {
                        if rep.is_clean {
                            div { class: "row",
                                span { class: "pill pill-green", "Clean & Verified" }
                                span { style: "font-size: 12.5px; color: var(--text-secondary);",
                                    "All vanilla files and {rep.deployed_mod_files} deployed mod file(s) match expected state."
                                }
                            }
                        } else {
                            if !rep.missing_vanilla.is_empty() {
                                div { class: "field",
                                    span { class: "field-label", "Missing game files ({rep.missing_vanilla.len()})" }
                                    div { class: "file-list-box",
                                        for p in rep.missing_vanilla.iter().take(50) { div { "{p}" } }
                                    }
                                }
                            }
                            if !rep.modified_vanilla.is_empty() {
                                div { class: "field",
                                    span { class: "field-label", "Changed game files ({rep.modified_vanilla.len()})" }
                                    div { class: "file-list-box",
                                        for p in rep.modified_vanilla.iter().take(50) { div { "{p}" } }
                                    }
                                }
                            }
                            if !rep.modified_mod_files.is_empty() {
                                div { class: "field",
                                    span { class: "field-label", "Changed or missing mod files ({rep.modified_mod_files.len()})" }
                                    div { class: "file-list-box",
                                        for p in rep.modified_mod_files.iter().take(50) { div { "{p}" } }
                                    }
                                }
                            }
                            if !rep.unmanaged_extra.is_empty() {
                                div { class: "field",
                                    span { class: "field-label", "Extra files in folder ({rep.unmanaged_extra.len()})" }
                                    div { class: "file-list-box",
                                        for p in rep.unmanaged_extra.iter().take(50) { div { "{p}" } }
                                    }
                                }
                            }
                        }
                    } else {
                        div { style: "font-size: 12.5px; color: var(--text-secondary);",
                            "Scan {game.root_path.display()} for missing, changed, or extra files."
                        }
                    }
                }
            }
        }
    }
}
