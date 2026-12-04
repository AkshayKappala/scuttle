use crate::discovery::{
    builtin_presets, discover_games, lookup_steam_app_id_by_name, resolve_discovered_thumbnail,
    resolve_game_thumbnail, steam_poster_url,
};
use crate::models::{DiscoveredGame, GameStoreSource, Loadout, ManagedGame};
use crate::synchronizer::capture_disk_state;
use crate::ui::icons::{Icon, TablerIcon};
use crate::ui::state::{game_initials, AppCtx, GameTab, NavView, ToastKind};
use chrono::Utc;
use dioxus::prelude::*;
use std::path::PathBuf;

#[component]
pub fn GamesView(mut ctx: AppCtx) -> Element {
    let mut discovered = use_signal(discover_games);
    let mut search_query = use_signal(String::new);
    let mut show_manual_form = use_signal(|| false);

    // Manual add form state
    let mut custom_path = use_signal(String::new);
    let mut custom_name = use_signal(String::new);
    let mut custom_subpath = use_signal(|| "mods".to_string());

    let managed_games = ctx.db.read().games.clone();
    let query_lower = search_query.read().trim().to_ascii_lowercase();

    let filtered_managed: Vec<ManagedGame> = managed_games
        .iter()
        .filter(|g| {
            query_lower.is_empty() || g.name.to_ascii_lowercase().contains(&query_lower)
        })
        .cloned()
        .collect();

    let undetected_discovered: Vec<DiscoveredGame> = discovered
        .read()
        .iter()
        .filter(|item| {
            let already = managed_games.iter().any(|g| {
                g.root_path
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&item.root_path.to_string_lossy())
            });
            !already
                && (query_lower.is_empty()
                    || item.name.to_ascii_lowercase().contains(&query_lower))
        })
        .cloned()
        .collect();

    let mut add_managed_game = move |name: String,
                                     root_path: PathBuf,
                                     mod_target_subpath: String,
                                     nexus_domain: Option<String>,
                                     steam_app_id: Option<u32>,
                                     store_source: GameStoreSource,
                                     preset_id: Option<String>| {
        if !root_path.is_dir() {
            ctx.show_toast(
                ToastKind::Error,
                format!("Folder does not exist: {}", root_path.display()),
            );
            return;
        }

        let snapshot = match capture_disk_state(&root_path, false) {
            Ok(s) => Some(s),
            Err(e) => {
                ctx.show_toast(ToastKind::Error, format!("Failed to scan game folder: {e}"));
                return;
            }
        };

        let vanilla_count = snapshot.as_ref().map(|s| s.files.len()).unwrap_or(0);
        let game_id = uuid::Uuid::new_v4().to_string();
        let loadout_id = uuid::Uuid::new_v4().to_string();
        let thumbnail_url = steam_app_id.map(steam_poster_url);

        let game = ManagedGame {
            id: game_id.clone(),
            name: name.clone(),
            root_path,
            mod_target_subpath,
            nexus_domain,
            steam_app_id,
            thumbnail_url: thumbnail_url.clone(),
            store_source,
            preset_id,
            active_loadout_id: Some(loadout_id.clone()),
            vanilla_snapshot: snapshot,
            applied_state: None,
            created_at: Utc::now(),
        };

        let default_loadout = Loadout {
            id: loadout_id,
            game_id: game_id.clone(),
            name: "Default Loadout".to_string(),
            entries: Vec::new(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
        };

        {
            let mut db = ctx.db.write();
            db.games.push(game);
            db.loadouts.push(default_loadout);
        }
        ctx.selected_game_id.set(Some(game_id.clone()));
        ctx.save_db();
        ctx.show_toast(
            ToastKind::Success,
            format!(
                "Added '{}' (baseline: {} vanilla files)",
                name, vanilla_count
            ),
        );
        ctx.nav.set(NavView::Game(GameTab::Mods));

        // If no thumbnail yet (e.g., custom/GOG/Epic game without preset), try Steam public store search
        if thumbnail_url.is_none() {
            let mut ctx_bg = ctx;
            let gid_bg = game_id;
            let name_bg = name;
            spawn(async move {
                if let Some(found_id) = lookup_steam_app_id_by_name(&name_bg).await {
                    {
                        let mut db = ctx_bg.db.write();
                        if let Some(g) = db.games.iter_mut().find(|g| g.id == gid_bg) {
                            g.steam_app_id = Some(found_id);
                            g.thumbnail_url = Some(steam_poster_url(found_id));
                        }
                    }
                    ctx_bg.save_db();
                }
            });
        }
    };

    rsx! {
        // Hero Header + Search Bar (Screenshot #4)
        div { class: "page-hero",
            div { class: "page-hero-left",
                div { class: "hero-badge",
                    TablerIcon { icon: Icon::DeviceGamepad, size: 20 }
                }
                div {
                    div { class: "page-title", "Games" }
                    div { class: "page-subtitle", "Manage games to get started." }
                }
            }
            div { class: "row",
                div { class: "search-box",
                    span { class: "search-box-icon",
                        TablerIcon { icon: Icon::Search, size: 15 }
                    }
                    input {
                        class: "text-input",
                        style: "width: 240px;",
                        placeholder: "Search games...",
                        value: "{search_query}",
                        oninput: move |evt| search_query.set(evt.value()),
                    }
                }
                button {
                    class: "btn",
                    onclick: move |_| {
                        let cur = *show_manual_form.read();
                        show_manual_form.set(!cur);
                    },
                    if *show_manual_form.read() {
                        TablerIcon { icon: Icon::X, size: 14 }
                        "Close Form"
                    } else {
                        TablerIcon { icon: Icon::Plus, size: 14 }
                        "Add Custom Game"
                    }
                }
            }
        }

        // Collapsible Add Custom Game Form
        if *show_manual_form.read() {
            {
                let preview_target = {
                    let root = custom_path.read().trim().to_string();
                    let sub = custom_subpath.read().trim().to_string();
                    if root.is_empty() {
                        None
                    } else if sub.is_empty() {
                        Some(root)
                    } else {
                        Some(format!("{}\\{}", root.trim_end_matches(['\\', '/']), sub))
                    }
                };
                rsx! {
                    div { class: "card",
                        div { class: "card-header",
                            div {
                                div { class: "card-title", "Add Any Game Folder" }
                                div { class: "card-subtitle", "Select a game folder to start managing mods for it." }
                            }
                        }

                        // 1. Game Folder Browser (first element)
                        div { class: "field",
                            label { class: "field-label", "Game Folder" }
                            div { class: "row",
                                button {
                                    class: "btn btn-orange",
                                    onclick: move |_| {
                                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                                            if custom_name.read().trim().is_empty() {
                                                if let Some(fname) = folder.file_name() {
                                                    custom_name.set(fname.to_string_lossy().to_string());
                                                }
                                            }
                                            custom_path.set(folder.display().to_string());
                                        }
                                    },
                                    TablerIcon { icon: Icon::FolderOpen, size: 15 }
                                    "Browse..."
                                }
                                input {
                                    class: "text-input mono",
                                    style: "flex: 1;",
                                    placeholder: r"C:\Games\MyGame",
                                    value: "{custom_path}",
                                    oninput: move |evt| custom_path.set(evt.value()),
                                }
                            }
                        }

                        // 2. Display Name & 3. Default Mod Target Subpath (`mods`)
                        div { class: "grid-2",
                            div { class: "field",
                                label { class: "field-label", "Display Name" }
                                input {
                                    class: "text-input",
                                    placeholder: "e.g., Cyberpunk 2077",
                                    value: "{custom_name}",
                                    oninput: move |evt| custom_name.set(evt.value()),
                                }
                            }
                            div { class: "field",
                                label { class: "field-label", "Mod Target Folder (inside game folder)" }
                                input {
                                    class: "text-input mono",
                                    placeholder: "mods (leave blank for game root)",
                                    value: "{custom_subpath}",
                                    oninput: move |evt| custom_subpath.set(evt.value()),
                                }
                                if let Some(target_preview) = preview_target {
                                    div { class: "mono", style: "font-size: 11px; color: var(--text-muted);",
                                        "Deploys to: {target_preview}"
                                    }
                                }
                            }
                        }

                        div { class: "row",
                            button {
                                class: "btn btn-primary",
                                onclick: move |_| {
                                    let path = custom_path.read().trim().to_string();
                                    let mut name = custom_name.read().trim().to_string();
                                    if path.is_empty() {
                                        ctx.show_toast(ToastKind::Error, "Please browse or enter a game folder path.");
                                        return;
                                    }
                                    if name.is_empty() {
                                        name = PathBuf::from(&path)
                                            .file_name()
                                            .map(|n| n.to_string_lossy().to_string())
                                            .unwrap_or_else(|| "Custom Game".to_string());
                                    }
                                    let subpath = custom_subpath.read().trim().to_string();

                                    // Silently match known preset metadata (artwork / domain) by game name if applicable
                                    let lower_name = name.to_ascii_lowercase();
                                    let matched_preset = builtin_presets().into_iter().find(|p| {
                                        let pn = p.name.to_ascii_lowercase();
                                        lower_name.contains(&pn) || pn.contains(&lower_name)
                                    });
                                    let domain = matched_preset.as_ref().map(|p| p.nexus_domain.clone());
                                    let steam_id = matched_preset.as_ref().and_then(|p| p.steam_app_id);
                                    let pid = matched_preset.as_ref().map(|p| p.id.clone());

                                    add_managed_game(
                                        name,
                                        PathBuf::from(path),
                                        subpath,
                                        domain,
                                        steam_id,
                                        GameStoreSource::Custom,
                                        pid,
                                    );
                                    custom_name.set(String::new());
                                    custom_path.set(String::new());
                                    custom_subpath.set("mods".to_string());
                                    show_manual_form.set(false);
                                },
                                TablerIcon { icon: Icon::Plus, size: 14 }
                                "Add Game"
                            }
                        }
                    }
                }
            }
        }

        // Section 1: New games detected (Screenshot #4)
        div { class: "section-block",
            div { class: "section-heading",
                div {
                    div { class: "section-title",
                        "New games detected"
                        span { class: "section-count", "{undetected_discovered.len()}" }
                    }
                    div { class: "section-desc", "We'll show any installed Steam, GOG, or Epic games you haven't added yet here." }
                }
                button {
                    class: "btn btn-sm",
                    title: "Rescan Steam, GOG, and Epic libraries",
                    onclick: move |_| {
                        let found = discover_games();
                        discovered.set(found);
                        ctx.show_toast(ToastKind::Info, "Rescanned installed Windows game libraries.");
                    },
                    TablerIcon { icon: Icon::Refresh, size: 14 }
                    "Scan"
                }
            }

            if !undetected_discovered.is_empty() {
                div { class: "poster-grid",
                    for item in undetected_discovered.iter().take(18) {
                        {
                            let item_clone = item.clone();
                            let thumb = resolve_discovered_thumbnail(item);
                            let initials = game_initials(&item.name);
                            rsx! {
                                div {
                                    key: "{item.root_path.display()}",
                                    class: "poster-card",
                                    onclick: move |_| {
                                        let subpath = item_clone
                                            .preset
                                            .as_ref()
                                            .map(|p| p.default_mod_subpath.clone())
                                            .unwrap_or_default();
                                        let domain = item_clone
                                            .preset
                                            .as_ref()
                                            .map(|p| p.nexus_domain.clone());
                                        let pid = item_clone.preset.as_ref().map(|p| p.id.clone());
                                        let steam_id = item_clone
                                            .app_id
                                            .as_deref()
                                            .and_then(|s| s.parse::<u32>().ok())
                                            .or_else(|| item_clone.preset.as_ref().and_then(|p| p.steam_app_id));
                                        add_managed_game(
                                            item_clone.name.clone(),
                                            item_clone.root_path.clone(),
                                            subpath,
                                            domain,
                                            steam_id,
                                            item_clone.store_source.clone(),
                                            pid,
                                        );
                                    },
                                    div { class: "poster-fallback", "{initials}" }
                                    if let Some(url) = thumb {
                                        img { class: "poster-img", src: "{url}", alt: "{item.name}" }
                                    }
                                    div { class: "poster-scrim" }
                                    span { class: "poster-store-pill", "{item.store_source}" }
                                    div { class: "poster-footer",
                                        div { class: "poster-title", "{item.name}" }
                                        div { class: "poster-meta", "Click to manage" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // Section 2: Added games (Screenshot #4)
        div { class: "section-block", style: "border-top: 1px solid var(--border); padding-top: 20px; margin-top: 4px;",
            div { class: "section-heading",
                div {
                    div { class: "section-title",
                        "Added games"
                        span { class: "section-count", "{filtered_managed.len()}" }
                    }
                    div { class: "section-desc", "Games you're currently managing" }
                }
            }

            if filtered_managed.is_empty() {
                div { class: "card",
                    div { class: "empty-state",
                        h3 { "No managed games yet" }
                        p { "Click any detected game poster above or use '+ Add Custom Game' to get started." }
                    }
                }
            } else {
                div { class: "poster-grid",
                    for g in filtered_managed.iter() {
                        {
                            let gid = g.id.clone();
                            let thumb = resolve_game_thumbnail(g);
                            let initials = game_initials(&g.name);
                            let deployed = g.applied_state.as_ref().map(|s| s.files.len()).unwrap_or(0);
                            rsx! {
                                div {
                                    key: "{g.id}",
                                    class: "poster-card",
                                    onclick: move |_| {
                                        ctx.selected_game_id.set(Some(gid.clone()));
                                        ctx.nav.set(NavView::Game(GameTab::Mods));
                                    },
                                    div { class: "poster-fallback", "{initials}" }
                                    if let Some(url) = thumb {
                                        img { class: "poster-img", src: "{url}", alt: "{g.name}" }
                                    }
                                    div { class: "poster-scrim" }
                                    span { class: "poster-store-pill", "{g.store_source}" }
                                    div { class: "poster-footer",
                                        div { class: "poster-title", "{g.name}" }
                                        div { class: "poster-meta",
                                            if deployed > 0 {
                                                "Synced · {deployed} files"
                                            } else {
                                                "Vanilla"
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
