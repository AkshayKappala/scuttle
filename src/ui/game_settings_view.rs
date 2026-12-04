use crate::discovery::steam_poster_url;
use crate::synchronizer::{capture_disk_state, restore_vanilla};
use crate::ui::dropdown::{Dropdown, DropdownOption};
use crate::ui::icons::{Icon, TablerIcon};
use crate::ui::state::{AllGamesTab, AppCtx, NavView, ToastKind};
use dioxus::prelude::*;
use std::process::Command;

#[component]
pub fn GameSettingsView(mut ctx: AppCtx) -> Element {
    let Some(game) = ctx.current_game() else {
        return rsx! {
            div { class: "centered-page",
                div { class: "card",
                    div { class: "empty-state", h3 { "No game selected" } }
                }
            }
        };
    };

    let game_id = game.id.clone();
    let mut subpath_input = use_signal(|| game.mod_target_subpath.clone());
    let mut domain_input = use_signal(|| game.nexus_domain.clone().unwrap_or_default());
    let mut steam_id_input = use_signal(|| {
        game.steam_app_id
            .map(|id| id.to_string())
            .unwrap_or_default()
    });
    let mut deploy_mode = use_signal(|| {
        if ctx.db.read().config.prefer_hardlinks {
            "hardlink".to_string()
        } else {
            "copy".to_string()
        }
    });

    // Keep form inputs synced when switching games from the rail
    let mut last_game_id = use_signal(|| game.id.clone());
    if *last_game_id.read() != game.id {
        last_game_id.set(game.id.clone());
        subpath_input.set(game.mod_target_subpath.clone());
        domain_input.set(game.nexus_domain.clone().unwrap_or_default());
        steam_id_input.set(
            game.steam_app_id
                .map(|id| id.to_string())
                .unwrap_or_default(),
        );
    }

    let vanilla_count = game
        .vanilla_snapshot
        .as_ref()
        .map(|s| s.files.len())
        .unwrap_or(0);
    let deployed_count = game
        .applied_state
        .as_ref()
        .map(|s| s.files.len())
        .unwrap_or(0);
    let root_path_display = game.root_path.display().to_string();
    let root_path_open = game.root_path.clone();

    let gid_subpath = game_id.clone();
    let gid_meta = game_id.clone();
    let gid_vanilla = game_id.clone();
    let gid_recap = game_id.clone();
    let gid_remove = game_id.clone();

    rsx! {
        div { class: "centered-page",
            // Hero Header (Screenshot #3)
            div { class: "page-hero",
                div { class: "page-hero-left",
                    div { class: "hero-badge",
                        TablerIcon { icon: Icon::Settings, size: 20 }
                    }
                    div {
                        div { class: "page-title", "Game settings" }
                        div { class: "page-subtitle", "Settings for {game.name}." }
                    }
                }
                button {
                    class: "btn btn-sm",
                    onclick: move |_| ctx.nav.set(NavView::Settings),
                    "App settings"
                    TablerIcon { icon: Icon::ArrowRight, size: 13 }
                }
            }

            div { style: "font-weight: 700; font-size: 13px; color: var(--text-secondary); border-bottom: 1px solid var(--border); padding-bottom: 6px;",
                "Mods"
            }

            // Mod Target Subpath Card (mirrors Screenshot #3 staging folder card)
            div { class: "setting-card",
                div { class: "setting-label", "Mod Target Subpath ({game.name})" }
                div { class: "row",
                    input {
                        class: "text-input mono",
                        style: "flex: 1;",
                        placeholder: "(blank = game root folder)",
                        value: "{subpath_input}",
                        oninput: move |evt| subpath_input.set(evt.value()),
                    }
                    button {
                        class: "btn btn-orange btn-sm",
                        onclick: move |_| {
                            let val = subpath_input.read().trim().to_string();
                            {
                                let mut db = ctx.db.write();
                                if let Some(g) = db.games.iter_mut().find(|g| g.id == gid_subpath) {
                                    g.mod_target_subpath = val;
                                }
                            }
                            ctx.save_db();
                            ctx.show_toast(ToastKind::Success, "Updated mod target subpath.");
                        },
                        "Apply"
                    }
                    button {
                        class: "btn btn-sm",
                        onclick: move |_| {
                            let _ = Command::new("explorer.exe").arg(&root_path_open).spawn();
                        },
                        TablerIcon { icon: Icon::FolderOpen, size: 14 }
                        "Open folder"
                    }
                }
                div { class: "mono", style: "font-size: 11.5px; color: var(--accent);",
                    "{root_path_display}"
                }
            }

            // Deployment Method Card (exact match to Screenshot #3!)
            div { class: "setting-card",
                div { class: "setting-label", "Deployment method" }
                div { class: "row",
                    Dropdown {
                        value: deploy_mode.read().clone(),
                        style: "flex: 1;".to_string(),
                        options: vec![
                            DropdownOption::new(
                                "hardlink",
                                "Hardlink Deployment (with automatic Copy fallback)",
                            ),
                            DropdownOption::new("copy", "Copy Deployment"),
                        ],
                        on_change: move |val| deploy_mode.set(val),
                    }
                    button {
                        class: "btn btn-orange btn-sm",
                        onclick: move |_| {
                            let prefer = *deploy_mode.read() == "hardlink";
                            ctx.db.write().config.prefer_hardlinks = prefer;
                            ctx.save_db();
                            ctx.show_toast(ToastKind::Success, "Updated deployment method.");
                        },
                        "Apply"
                    }
                }
                div { class: "setting-help",
                    "Uses NTFS hard links to deploy mod files to the game directory with zero extra disk space and automatic copy fallback across drives."
                }
            }

            // Nexus Domain & Steam Cover Artwork Card
            div { class: "setting-card",
                div { class: "setting-label", "Nexus Mods Domain & Cover Artwork" }
                div { class: "grid-2",
                    div { class: "field",
                        span { class: "field-label", "Nexus Game Domain" }
                        input {
                            class: "text-input mono",
                            placeholder: "e.g., cyberpunk2077, witcher3",
                            value: "{domain_input}",
                            oninput: move |evt| domain_input.set(evt.value()),
                        }
                    }
                    div { class: "field",
                        span { class: "field-label", "Steam AppID (for cover thumbnail & Play)" }
                        input {
                            class: "text-input mono",
                            placeholder: "e.g., 1091500",
                            value: "{steam_id_input}",
                            oninput: move |evt| steam_id_input.set(evt.value()),
                        }
                    }
                }
                div { class: "row", style: "margin-top: 4px;",
                    button {
                        class: "btn btn-orange btn-sm",
                        onclick: move |_| {
                            let dom = domain_input.read().trim().to_string();
                            let steam_id = steam_id_input.read().trim().parse::<u32>().ok();
                            {
                                let mut db = ctx.db.write();
                                if let Some(g) = db.games.iter_mut().find(|g| g.id == gid_meta) {
                                    g.nexus_domain = if dom.is_empty() { None } else { Some(dom) };
                                    g.steam_app_id = steam_id;
                                    if let Some(sid) = steam_id {
                                        g.thumbnail_url = Some(steam_poster_url(sid));
                                    }
                                }
                            }
                            ctx.save_db();
                            ctx.show_toast(ToastKind::Success, "Updated game metadata & artwork.");
                        },
                        "Apply"
                    }
                }
            }

            // Vanilla Baseline & Danger Zone Card
            div { class: "setting-card",
                div { class: "setting-label", "Vanilla Baseline & Game Maintenance" }
                div { class: "setting-help",
                    "Vanilla snapshot: {vanilla_count} files · Currently deployed mod files: {deployed_count}."
                }
                div { class: "row-wrap", style: "margin-top: 4px;",
                    button {
                        class: "btn btn-sm",
                        disabled: deployed_count == 0,
                        onclick: move |_| {
                            let storage = ctx.storage.read().clone();
                            let res = {
                                let mut db = ctx.db.write();
                                if let Some(g) = db.games.iter_mut().find(|g| g.id == gid_vanilla) {
                                    restore_vanilla(g, &storage.file_store)
                                } else {
                                    Err(anyhow::anyhow!("Game not found"))
                                }
                            };
                            match res {
                                Ok(sum) => {
                                    ctx.save_db();
                                    ctx.show_toast(
                                        ToastKind::Success,
                                        format!(
                                            "Restored vanilla! Removed {} mod file(s) and restored {} vanilla file(s).",
                                            sum.removed_files, sum.restored_vanilla_files
                                        ),
                                    );
                                }
                                Err(e) => ctx.show_toast(ToastKind::Error, format!("Restore failed: {e}")),
                            }
                        },
                        "Restore Vanilla"
                    }
                    button {
                        class: "btn btn-sm",
                        disabled: deployed_count > 0,
                        title: "Restore vanilla before recapturing baseline",
                        onclick: move |_| {
                            let res = {
                                let mut db = ctx.db.write();
                                if let Some(g) = db.games.iter_mut().find(|g| g.id == gid_recap) {
                                    capture_disk_state(&g.root_path, false).map(|s| {
                                        let count = s.files.len();
                                        g.vanilla_snapshot = Some(s);
                                        count
                                    })
                                } else {
                                    Err(anyhow::anyhow!("Game not found"))
                                }
                            };
                            match res {
                                Ok(c) => {
                                    ctx.save_db();
                                    ctx.show_toast(ToastKind::Success, format!("Recaptured vanilla baseline ({c} files)."));
                                }
                                Err(e) => ctx.show_toast(ToastKind::Error, format!("Baseline capture failed: {e}")),
                            }
                        },
                        "Recapture Vanilla Baseline"
                    }
                    button {
                        class: "btn btn-danger btn-sm",
                        onclick: move |_| {
                            {
                                let mut db = ctx.db.write();
                                db.games.retain(|x| x.id != gid_remove);
                                db.loadouts.retain(|l| l.game_id != gid_remove);
                            }
                            let next = ctx.db.read().games.first().map(|x| x.id.clone());
                            ctx.selected_game_id.set(next);
                            ctx.nav.set(NavView::AllGames(AllGamesTab::Games));
                            ctx.save_db();
                            ctx.show_toast(ToastKind::Info, "Removed game from Scuttle (disk files untouched).");
                        },
                        "Stop Managing Game"
                    }
                }
            }
        }
    }
}
