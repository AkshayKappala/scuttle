pub mod browse_view;
pub mod downloads_view;
pub mod dropdown;
pub mod game_settings_view;
pub mod games_view;
pub mod health_check_view;
pub mod icons;
pub mod library_view;
pub mod load_order_view;
pub mod mods_view;
pub mod settings_view;
pub mod state;

use crate::dependencies::{find_dependency_order_warnings, resolve_loadout_dependencies};
use crate::discovery::{launch_game, resolve_game_icon};
use crate::models::{Loadout, SyncActionKind, SyncPlan};
use crate::nexus::nxm::{
    drain_nxm_inbox, is_nxm_registered_for_current_exe, register_nxm_protocol,
};
use crate::store::AppStorage;
use crate::synchronizer::{apply_sync, plan_sync, resolve_loadout_files};
use browse_view::{
    compute_browse_bounds, nexus_browse_url_for_game, sync_child_browser, BrowseView,
    ChildBrowserHandle,
};
use chrono::Utc;
use dioxus::desktop::{use_wry_event_handler, window, WindowEvent};
use dioxus::prelude::*;
use downloads_view::DownloadsView;
use dropdown::{Dropdown, DropdownOption};
use game_settings_view::GameSettingsView;
use games_view::GamesView;
use health_check_view::HealthCheckView;
use icons::{Icon, TablerIcon};
use library_view::LibraryView;
use load_order_view::LoadOrderView;
use mods_view::ModsView;
use settings_view::SettingsView;
use state::{
    format_relative_time, game_initials, AllGamesTab, AppCtx, GameTab, NavView,
    NotificationAction, NotificationItem, ToastKind,
};

const STYLE_CSS_ASSET: Asset = asset!("/assets/style.css");
const STYLE_CSS_EMBEDDED: &str = include_str!("../../assets/style.css");

fn bring_window_to_front() {
    let w = window();
    w.set_minimized(false);
    w.set_visible(true);
    // Briefly toggle always-on-top so Windows reliably raises the app above the browser
    w.set_always_on_top(true);
    w.set_focus();
    w.set_always_on_top(false);
}

#[component]
pub fn App() -> Element {
    let storage = use_signal(|| {
        AppStorage::open_default().expect("Failed to initialize Scuttle data directory")
    });
    let db = use_signal(move || storage.read().load_db().unwrap_or_default());
    let selected_game_id = use_signal(move || db.read().games.first().map(|g| g.id.clone()));
    let nav = use_signal(move || {
        if db.read().games.is_empty() {
            NavView::AllGames(AllGamesTab::Games)
        } else {
            NavView::Game(GameTab::Mods)
        }
    });
    // On every app startup, check if Windows nxm:// handler is registered for this executable
    let notifications = use_signal(|| {
        if !is_nxm_registered_for_current_exe() {
            vec![NotificationItem {
                id: uuid::Uuid::new_v4().to_string(),
                kind: ToastKind::Warning,
                title: Some("nxm:// Handler Not Registered".to_string()),
                text: "Scuttle is not registered to handle browser 'Mod Manager Download' links yet."
                    .to_string(),
                created_at: chrono::Utc::now(),
                popup_visible: true,
                unread: true,
                action: Some(NotificationAction::RegisterNxm),
            }]
        } else {
            Vec::new()
        }
    });
    let mut show_notif_center = use_signal(|| false);
    let mut show_new_profile = use_signal(|| false);
    let mut new_profile_name = use_signal(String::new);
    let browser_handle: ChildBrowserHandle = use_hook(ChildBrowserHandle::new);
    let shared_browse_url = use_hook(|| std::rc::Rc::new(std::cell::RefCell::new(String::new())));
    let last_browse_game_id = use_hook(|| std::rc::Rc::new(std::cell::RefCell::new(Option::<String>::None)));

    {
        let bh_resize = browser_handle.clone();
        use_wry_event_handler(move |event, _| {
            if let dioxus::desktop::tao::event::Event::WindowEvent {
                event: WindowEvent::Resized(_),
                ..
            } = event
            {
                if let Some(wv) = bh_resize.0.borrow().as_ref() {
                    let _ = wv.set_bounds(compute_browse_bounds());
                }
            }
        });
    }
    let sync_preview = use_signal(|| None);
    let integrity_report = use_signal(|| None);
    let download_jobs = use_signal(Vec::new);
    let pending_dep_installs = use_signal(Vec::new);
    let speed_history = use_signal(Vec::new);
    let mut is_maximized = use_signal(|| window().is_maximized());
    let mut last_titlebar_click = use_signal(|| Option::<std::time::Instant>::None);

    let mut handle_titlebar_mousedown = move |evt: Event<MouseData>| {
        if evt.trigger_button() != Some(dioxus::html::input_data::MouseButton::Primary) {
            return;
        }
        let now = std::time::Instant::now();
        let is_double_click = last_titlebar_click
            .read()
            .is_some_and(|prev| now.duration_since(prev).as_millis() <= 400);
        if is_double_click {
            last_titlebar_click.set(None);
            let w = window();
            w.toggle_maximized();
            is_maximized.set(w.is_maximized());
        } else {
            last_titlebar_click.set(Some(now));
            window().drag();
        }
    };

    let mut ctx = AppCtx {
        storage,
        db,
        selected_game_id,
        nav,
        notifications,
        sync_preview,
        integrity_report,
        download_jobs,
        pending_dep_installs,
        speed_history,
    };

    // Background poller for incoming nxm:// protocol links dropped into nxm_inbox/
    use_future(move || async move {
        let mut ctx = ctx;
        loop {
            let inbox = ctx.storage.read().nxm_inbox_dir.clone();
            let incoming = drain_nxm_inbox(&inbox);
            if !incoming.is_empty() {
                ctx.nav.set(NavView::Downloads(None));
                bring_window_to_front();
                for link in incoming {
                    ctx.start_nxm_download(link);
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        }
    });

    let current_game = ctx.current_game();
    let current_loadout = ctx.current_loadout();
    let db_snap = ctx.db.read().clone();
    let current_nav = ctx.nav.read().clone();
    let in_all_games = matches!(current_nav, NavView::AllGames(_));
    let in_downloads = matches!(current_nav, NavView::Downloads(_));
    let in_settings = current_nav == NavView::Settings;
    let in_game_mode = matches!(current_nav, NavView::Game(_));

    let conflict_count = match (&current_game, &current_loadout) {
        (Some(g), Some(l)) => resolve_loadout_files(g, l, &db_snap.library).1.len(),
        _ => 0,
    };

    let missing_deps_count = match &current_loadout {
        Some(l) => resolve_loadout_dependencies(l, &db_snap.library)
            .into_iter()
            .filter(|r| !r.dependency.is_optional && !r.status.is_satisfied())
            .count(),
        None => 0,
    };

    let order_warnings_count = match &current_loadout {
        Some(l) => find_dependency_order_warnings(l, &db_snap.library).len(),
        None => 0,
    };

    let has_health_warning = missing_deps_count > 0 || order_warnings_count > 0 || conflict_count > 0;
    let load_order_badge_count = order_warnings_count + conflict_count;
    let active_downloads = ctx
        .download_jobs
        .read()
        .iter()
        .filter(|j| {
            matches!(
                j.status,
                crate::models::DownloadStatus::Queued
                    | crate::models::DownloadStatus::FetchingLink
                    | crate::models::DownloadStatus::Downloading
                    | crate::models::DownloadStatus::Importing
            )
        })
        .count();

    let mut run_apply_sync = move || {
        let Some(game_id) = ctx.selected_game_id.read().clone() else {
            return;
        };
        let Some(loadout) = ctx.current_loadout() else {
            ctx.show_toast(ToastKind::Error, "No active loadout to apply.");
            return;
        };
        let storage = ctx.storage.read().clone();
        let prefer_hardlinks = ctx.db.read().config.prefer_hardlinks;
        let library = ctx.db.read().library.clone();

        let result = {
            let mut db = ctx.db.write();
            if let Some(game) = db.games.iter_mut().find(|g| g.id == game_id) {
                apply_sync(game, &loadout, &library, &storage.file_store, prefer_hardlinks)
            } else {
                Err(anyhow::anyhow!("Selected game not found"))
            }
        };

        match result {
            Ok(summary) => {
                ctx.sync_preview.set(None);
                ctx.save_db();
                ctx.show_toast(
                    ToastKind::Success,
                    format!(
                        "Deployed! {} hardlink(s), {} copy(s), {} vanilla backed up, {} restored, {} removed.",
                        summary.deployed_hardlinks,
                        summary.deployed_copies,
                        summary.backed_up_vanilla_files,
                        summary.restored_vanilla_files,
                        summary.removed_files
                    ),
                );
            }
            Err(e) => {
                ctx.show_toast(ToastKind::Error, format!("Deploy failed: {e}"));
            }
        }
    };

    let running_under_dx = std::env::var_os("DIOXUS_CLI_ENABLED").is_some();
    let notif_open = *show_notif_center.read();
    let in_browse = current_nav == NavView::Game(GameTab::Browse);

    {
        let bh_sync = browser_handle.clone();
        let url_sync = shared_browse_url.clone();
        let last_gid = last_browse_game_id.clone();
        use_effect(move || {
            let nav_now = ctx.nav.read().clone();
            let notif_now = *show_notif_center.read();
            let visible_now = nav_now == NavView::Game(GameTab::Browse) && !notif_now;
            let game_now = ctx.current_game();
            let gid_now = game_now.as_ref().map(|g| g.id.clone());
            let target_url_now = nexus_browse_url_for_game(game_now.as_ref());
            let inbox_now = ctx.storage.read().nxm_inbox_dir.clone();

            let game_changed = {
                let mut prev = last_gid.borrow_mut();
                if *prev != gid_now {
                    *prev = gid_now;
                    true
                } else {
                    false
                }
            };
            sync_child_browser(
                &bh_sync,
                visible_now,
                &target_url_now,
                inbox_now,
                url_sync.clone(),
            );
            if game_changed && visible_now {
                *url_sync.borrow_mut() = target_url_now.clone();
                if let Some(wv) = bh_sync.0.borrow().as_ref() {
                    let _ = wv.load_url(&target_url_now);
                }
            }
        });
    }
    let all_notifs = ctx.notifications.read().clone();
    let unread_count = all_notifs.iter().filter(|n| n.unread).count();
    let active_popups: Vec<NotificationItem> = all_notifs
        .iter()
        .filter(|n| n.popup_visible)
        .take(4)
        .cloned()
        .collect();

    rsx! {
        if running_under_dx {
            document::Stylesheet { href: STYLE_CSS_ASSET }
        } else {
            style { "{STYLE_CSS_EMBEDDED}" }
        }

        div { class: "app-shell",
            // =====================================================
            // 1. FAR-LEFT GAME RAIL
            // =====================================================
            aside { class: "game-rail",
                // Top button: Home
                button {
                    class: if in_all_games { "rail-btn active" } else { "rail-btn" },
                    title: "Home",
                    onclick: move |_| ctx.nav.set(NavView::AllGames(AllGamesTab::Games)),
                    TablerIcon { icon: Icon::Home, size: 17 }
                }

                div { class: "rail-divider" }

                // Vertical list of managed game icons (compact Steam-library style square icons)
                div { class: "rail-games",
                    for g in db_snap.games.iter() {
                        {
                            let gid = g.id.clone();
                            let is_active_game = in_game_mode
                                && ctx.selected_game_id.read().as_deref() == Some(g.id.as_str());
                            let icon_uri = resolve_game_icon(g);
                            let initials = game_initials(&g.name);
                            rsx! {
                                button {
                                    key: "{g.id}",
                                    class: if is_active_game { "rail-btn active" } else { "rail-btn" },
                                    title: "{g.name}",
                                    onclick: move |_| {
                                        ctx.selected_game_id.set(Some(gid.clone()));
                                        ctx.integrity_report.set(None);
                                        if !matches!(*ctx.nav.read(), NavView::Game(_)) {
                                            ctx.nav.set(NavView::Game(GameTab::Mods));
                                        }
                                    },
                                    if let Some(url) = icon_uri {
                                        img { class: "rail-game-img", src: "{url}", alt: "{g.name}" }
                                    } else {
                                        div { class: "rail-game-monogram", "{initials}" }
                                    }
                                }
                            }
                        }
                    }

                    // + button to add a new game
                    button {
                        class: "rail-add-btn",
                        title: "Add a game",
                        onclick: move |_| ctx.nav.set(NavView::AllGames(AllGamesTab::Games)),
                        TablerIcon { icon: Icon::Plus, size: 15 }
                    }
                }

                // Bottom utility icons (App Settings + Circular Downloads)
                div { class: "rail-footer",
                    button {
                        class: if in_settings { "rail-icon-btn active" } else { "rail-icon-btn" },
                        title: "Settings",
                        onclick: move |_| ctx.nav.set(NavView::Settings),
                        TablerIcon { icon: Icon::Settings, size: 16 }
                    }
                    button {
                        class: if in_downloads { "rail-download-btn active" } else { "rail-download-btn" },
                        title: "Downloads",
                        onclick: move |_| ctx.nav.set(NavView::Downloads(None)),
                        TablerIcon { icon: Icon::Download, size: 16 }
                        if active_downloads > 0 {
                            span { class: "rail-dot" }
                        }
                    }
                }
            }

            // =====================================================
            // 2. RIGHT COLUMN: UNIFIED FRAMELESS TITLEBAR + BODY
            // =====================================================
            div { class: "app-right",
                // Unified Frameless Custom Title Bar (matches reference screenshot #2)
                header { class: "titlebar",
                    div {
                        class: "titlebar-left",
                        onmousedown: move |evt| handle_titlebar_mousedown(evt),
                        if in_all_games {
                            div { class: "titlebar-context",
                                TablerIcon { icon: Icon::Home, size: 16 }
                                span { "Home" }
                            }
                        } else if in_downloads {
                            div { class: "titlebar-context",
                                TablerIcon { icon: Icon::Download, size: 16 }
                                span { "Downloads" }
                            }
                        } else if in_settings {
                            div { class: "titlebar-context",
                                TablerIcon { icon: Icon::Settings, size: 16 }
                                span { "Settings" }
                            }
                        } else if let Some(ref game) = current_game {
                            div { class: "titlebar-context",
                                if let Some(url) = resolve_game_icon(game) {
                                    img { class: "subnav-header-icon", src: "{url}", alt: "" }
                                } else {
                                    TablerIcon { icon: Icon::DeviceGamepad, size: 16 }
                                }
                                span { "{game.name}" }
                            }
                            if let Some(ref applied) = game.applied_state {
                                span { class: "pill pill-green", "Deployed · {applied.files.len()} files" }
                            } else {
                                span { class: "pill", "Vanilla" }
                            }
                        } else {
                            div { class: "titlebar-context",
                                span { "Scuttle" }
                            }
                        }
                    }

                    // Draggable spacer
                    div {
                        class: "titlebar-drag",
                        onmousedown: move |evt| handle_titlebar_mousedown(evt),
                    }

                    // Right controls + Windows controls
                    div { class: "titlebar-right",
                        if in_game_mode {
                            if let Some(ref game) = current_game {
                                {
                                    let game_for_preview = game.clone();
                                    rsx! {
                                        button {
                                            class: "btn btn-sm",
                                            onclick: move |_| {
                                                let Some(loadout) = ctx.current_loadout() else {
                                                    ctx.show_toast(ToastKind::Error, "No active loadout.");
                                                    return;
                                                };
                                                let lib = ctx.db.read().library.clone();
                                                match plan_sync(&game_for_preview, &loadout, &lib) {
                                                    Ok(plan) => ctx.sync_preview.set(Some(plan)),
                                                    Err(e) => ctx.show_toast(ToastKind::Error, format!("Preview failed: {e}")),
                                                }
                                            },
                                            TablerIcon { icon: Icon::Eye, size: 14 }
                                            "Preview"
                                        }
                                        button {
                                            class: "btn btn-orange btn-sm",
                                            onclick: move |_| run_apply_sync(),
                                            TablerIcon { icon: Icon::Rocket, size: 14 }
                                            "Deploy Mods"
                                        }
                                    }
                                }
                            }
                        }

                        span { class: "version-tag", "v{env!(\"CARGO_PKG_VERSION\")}" }

                        if let Some(user) = &db_snap.config.nexus_username {
                            span { class: "titlebar-user",
                                TablerIcon { icon: Icon::User, size: 13 }
                                "{user}"
                            }
                        }

                        // Notifications Bell button on top right
                        button {
                            class: if notif_open { "titlebar-notif-btn active" } else { "titlebar-notif-btn" },
                            title: "Notifications",
                            onclick: move |_| {
                                let next = !*show_notif_center.read();
                                show_notif_center.set(next);
                                if next {
                                    ctx.mark_all_notifications_read();
                                }
                            },
                            TablerIcon { icon: Icon::Bell, size: 16 }
                            if unread_count > 0 {
                                span { class: "notif-badge", "{unread_count.min(9)}" }
                            }
                        }

                        div { class: "titlebar-sep" }

                        div { class: "win-controls",
                            button {
                                class: "win-btn",
                                title: "Minimize",
                                onclick: move |_| window().set_minimized(true),
                                TablerIcon { icon: Icon::Minus, size: 15 }
                            }
                            button {
                                class: "win-btn",
                                title: if *is_maximized.read() { "Restore" } else { "Maximize" },
                                onclick: move |_| {
                                    let w = window();
                                    w.toggle_maximized();
                                    is_maximized.set(w.is_maximized());
                                },
                                if *is_maximized.read() {
                                    TablerIcon { icon: Icon::Restore, size: 14 }
                                } else {
                                    TablerIcon { icon: Icon::Square, size: 13 }
                                }
                            }
                            button {
                                class: "win-btn win-btn-close",
                                title: "Close",
                                onclick: move |_| window().close(),
                                TablerIcon { icon: Icon::X, size: 15 }
                            }
                        }
                    }
                }

                // Body: Secondary Nav (hidden in standalone Settings mode) + Rounded Main Canvas
                div { class: "app-body",
                    if !in_settings {
                    aside { class: "subnav",
                        if in_all_games {
                            nav { class: "subnav-list",
                                button {
                                    class: if current_nav == NavView::AllGames(AllGamesTab::Games) { "subnav-item active" } else { "subnav-item" },
                                    onclick: move |_| ctx.nav.set(NavView::AllGames(AllGamesTab::Games)),
                                    div { class: "subnav-item-left",
                                        span { class: "subnav-glyph",
                                            TablerIcon { icon: Icon::DeviceGamepad, size: 16 }
                                        }
                                        span { "Games" }
                                    }
                                    span { class: "subnav-count", "{db_snap.games.len()}" }
                                }
                                button {
                                    class: if current_nav == NavView::AllGames(AllGamesTab::Library) { "subnav-item active" } else { "subnav-item" },
                                    onclick: move |_| ctx.nav.set(NavView::AllGames(AllGamesTab::Library)),
                                    div { class: "subnav-item-left",
                                        span { class: "subnav-glyph",
                                            TablerIcon { icon: Icon::Package, size: 16 }
                                        }
                                        span { "Library" }
                                    }
                                    span { class: "subnav-count", "{db_snap.library.len()}" }
                                }
                            }
                        } else if let NavView::Downloads(ref selected_dl_game) = current_nav {
                            nav { class: "subnav-list",
                                button {
                                    class: if selected_dl_game.is_none() { "subnav-item active" } else { "subnav-item" },
                                    onclick: move |_| ctx.nav.set(NavView::Downloads(None)),
                                    div { class: "subnav-item-left",
                                        span { class: "subnav-glyph",
                                            TablerIcon { icon: Icon::Download, size: 16 }
                                        }
                                        span { "All downloads" }
                                    }
                                    if active_downloads > 0 {
                                        span { class: "pill pill-blue", "{active_downloads}" }
                                    }
                                }

                                for g in db_snap.games.iter() {
                                    {
                                        let gid = g.id.clone();
                                        let is_active = selected_dl_game.as_deref() == Some(g.id.as_str());
                                        let icon_uri = resolve_game_icon(g);
                                        let initials = game_initials(&g.name);
                                        rsx! {
                                            button {
                                                key: "dl-{g.id}",
                                                class: if is_active { "subnav-item active" } else { "subnav-item" },
                                                onclick: move |_| ctx.nav.set(NavView::Downloads(Some(gid.clone()))),
                                                div { class: "subnav-item-left",
                                                    if let Some(url) = icon_uri {
                                                        img { class: "subnav-header-icon", src: "{url}", alt: "" }
                                                    } else {
                                                        span { class: "subnav-game-monogram", "{initials}" }
                                                    }
                                                    span { class: "subnav-item-label", "{g.name}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        } else if let Some(ref game) = current_game {
                            {
                                let game_play = game.clone();
                                let game_id_prof = game.id.clone();
                                let game_id_new = game.id.clone();
                                let game_loadouts: Vec<Loadout> = db_snap
                                    .loadouts
                                    .iter()
                                    .filter(|l| l.game_id == game.id)
                                    .cloned()
                                    .collect();
                                let active_lid = current_loadout
                                    .as_ref()
                                    .map(|l| l.id.clone())
                                    .or_else(|| game_loadouts.first().map(|l| l.id.clone()))
                                    .unwrap_or_default();
                                rsx! {
                                    nav { class: "subnav-list",
                                        button {
                                            class: if current_nav == NavView::Game(GameTab::Mods) { "subnav-item active" } else { "subnav-item" },
                                            onclick: move |_| ctx.nav.set(NavView::Game(GameTab::Mods)),
                                            div { class: "subnav-item-left",
                                                span { class: "subnav-glyph",
                                                    TablerIcon { icon: Icon::Puzzle, size: 16 }
                                                }
                                                span { "Mods" }
                                            }
                                            if let Some(ref l) = current_loadout {
                                                span { class: "subnav-count", "{l.entries.len()}" }
                                            }
                                        }
                                        button {
                                            class: if current_nav == NavView::Game(GameTab::Browse) { "subnav-item active" } else { "subnav-item" },
                                            onclick: move |_| ctx.nav.set(NavView::Game(GameTab::Browse)),
                                            div { class: "subnav-item-left",
                                                span { class: "subnav-glyph",
                                                    TablerIcon { icon: Icon::World, size: 16 }
                                                }
                                                span { "Browse" }
                                            }
                                        }
                                        button {
                                            class: if current_nav == NavView::Game(GameTab::HealthCheck) { "subnav-item active" } else { "subnav-item" },
                                            onclick: move |_| ctx.nav.set(NavView::Game(GameTab::HealthCheck)),
                                            div { class: "subnav-item-left",
                                                span { class: "subnav-glyph",
                                                    TablerIcon { icon: Icon::ActivityHeartbeat, size: 16 }
                                                }
                                                span { "Health check" }
                                            }
                                            if has_health_warning {
                                                span { class: "warn-dot" }
                                            }
                                        }
                                        button {
                                            class: if current_nav == NavView::Game(GameTab::LoadOrder) { "subnav-item active" } else { "subnav-item" },
                                            onclick: move |_| ctx.nav.set(NavView::Game(GameTab::LoadOrder)),
                                            div { class: "subnav-item-left",
                                                span { class: "subnav-glyph",
                                                    TablerIcon { icon: Icon::ArrowsSort, size: 16 }
                                                }
                                                span { "Load order" }
                                            }
                                            if load_order_badge_count > 0 {
                                                span { class: "pill pill-amber", "{load_order_badge_count}" }
                                            }
                                        }
                                        button {
                                            class: if current_nav == NavView::Game(GameTab::GameSettings) { "subnav-item active" } else { "subnav-item" },
                                            onclick: move |_| ctx.nav.set(NavView::Game(GameTab::GameSettings)),
                                            div { class: "subnav-item-left",
                                                span { class: "subnav-glyph",
                                                    TablerIcon { icon: Icon::Settings, size: 16 }
                                                }
                                                span { "Game settings" }
                                            }
                                        }
                                    }

                                    // Bottom Profiles Switcher & Play Button
                                    div { class: "subnav-footer",
                                        div { class: "subnav-profiles",
                                            div { class: "subnav-profiles-header",
                                                span { class: "subnav-profiles-label", "Profiles" }
                                                button {
                                                    class: "btn btn-icon btn-sm",
                                                    title: "Create a new profile",
                                                    onclick: move |_| {
                                                        let cur = *show_new_profile.read();
                                                        show_new_profile.set(!cur);
                                                    },
                                                    if *show_new_profile.read() {
                                                        TablerIcon { icon: Icon::X, size: 13 }
                                                    } else {
                                                        TablerIcon { icon: Icon::Plus, size: 13 }
                                                    }
                                                }
                                            }
                                            if *show_new_profile.read() {
                                                div { class: "subnav-profile-form",
                                                    input {
                                                        class: "text-input",
                                                        placeholder: "Profile name...",
                                                        value: "{new_profile_name}",
                                                        oninput: move |evt| new_profile_name.set(evt.value()),
                                                    }
                                                    button {
                                                        class: "btn btn-primary btn-sm",
                                                        style: "width: 100%;",
                                                        onclick: move |_| {
                                                            let name = new_profile_name.read().trim().to_string();
                                                            if name.is_empty() {
                                                                ctx.show_toast(ToastKind::Error, "Enter a profile name.");
                                                                return;
                                                            }
                                                            let new_id = uuid::Uuid::new_v4().to_string();
                                                            let gid = game_id_new.clone();
                                                            {
                                                                let mut db = ctx.db.write();
                                                                db.loadouts.push(Loadout {
                                                                    id: new_id.clone(),
                                                                    game_id: gid.clone(),
                                                                    name: name.clone(),
                                                                    entries: Vec::new(),
                                                                    created_at: Utc::now(),
                                                                    updated_at: Utc::now(),
                                                                });
                                                                if let Some(g) = db.games.iter_mut().find(|g| g.id == gid) {
                                                                    g.active_loadout_id = Some(new_id);
                                                                }
                                                            }
                                                            new_profile_name.set(String::new());
                                                            show_new_profile.set(false);
                                                            ctx.save_db();
                                                            ctx.show_toast(ToastKind::Success, format!("Created profile '{}'", name));
                                                        },
                                                        "Create Profile"
                                                    }
                                                }
                                            }
                                            Dropdown {
                                                value: active_lid,
                                                style: "width: 100%;".to_string(),
                                                options: game_loadouts
                                                    .iter()
                                                    .map(|l| DropdownOption::new(l.id.clone(), format!("{} ({})", l.name, l.entries.len())))
                                                    .collect(),
                                                on_change: move |new_lid| {
                                                    {
                                                        let mut db = ctx.db.write();
                                                        if let Some(g) = db.games.iter_mut().find(|g| g.id == game_id_prof) {
                                                            g.active_loadout_id = Some(new_lid);
                                                        }
                                                    }
                                                    ctx.save_db();
                                                },
                                            }
                                        }
                                        button {
                                            class: "btn-play",
                                            onclick: move |_| {
                                                match launch_game(&game_play) {
                                                    Ok(msg) => ctx.show_toast(ToastKind::Success, msg),
                                                    Err(e) => ctx.show_toast(ToastKind::Error, format!("Launch failed: {e}")),
                                                }
                                            },
                                            TablerIcon { icon: Icon::PlayerPlay, size: 14 }
                                            span { "Play" }
                                        }
                                    }
                                }
                            }
                        } else {
                            div { class: "subnav-list" }
                        }
                    }
                    }

                    // Rounded Inset Main Workspace Canvas
                    main { class: "main-area",
                        // Active View Content
                        div {
                            class: if in_browse { "content-scroll content-scroll--flush" } else { "content-scroll" },
                            match current_nav.clone() {
                                NavView::AllGames(AllGamesTab::Games) => rsx! { GamesView { ctx } },
                                NavView::AllGames(AllGamesTab::Library) => rsx! { LibraryView { ctx } },
                                NavView::Downloads(filter_game_id) => rsx! { DownloadsView { ctx, filter_game_id } },
                                NavView::Settings => rsx! { SettingsView { ctx } },
                                NavView::Game(GameTab::Mods) => rsx! { ModsView { ctx } },
                                NavView::Game(GameTab::Browse) => rsx! {
                                    BrowseView {
                                        ctx,
                                        browser_handle: browser_handle.clone(),
                                        shared_url: shared_browse_url.clone(),
                                    }
                                },
                                NavView::Game(GameTab::HealthCheck) => rsx! { HealthCheckView { ctx } },
                                NavView::Game(GameTab::LoadOrder) => rsx! { LoadOrderView { ctx } },
                                NavView::Game(GameTab::GameSettings) => rsx! { GameSettingsView { ctx } },
                            }
                        }
                    }
                }
            }
        }

        // Top-Right Floating Popup Notifications (hidden while Notification Center popover is open)
        if !notif_open && !active_popups.is_empty() {
            div { class: "notif-popup-stack",
                for n in active_popups {
                    {
                        let nid_dismiss = n.id.clone();
                        let nid_act = n.id.clone();
                        let kind_cls = match n.kind {
                            ToastKind::Info => "notif-popup notif-info",
                            ToastKind::Success => "notif-popup notif-success",
                            ToastKind::Warning => "notif-popup notif-warning",
                            ToastKind::Error => "notif-popup notif-error",
                        };
                        let icon_kind = match n.kind {
                            ToastKind::Info => Icon::InfoCircle,
                            ToastKind::Success => Icon::Check,
                            ToastKind::Warning | ToastKind::Error => Icon::AlertTriangle,
                        };
                        let action_clone = n.action.clone();
                        rsx! {
                            div { key: "{n.id}", class: "{kind_cls}",
                                div { class: "notif-popup-icon",
                                    TablerIcon { icon: icon_kind, size: 16 }
                                }
                                div { class: "notif-popup-body",
                                    if let Some(ref title) = n.title {
                                        div { class: "notif-popup-title", "{title}" }
                                    }
                                    div { class: "notif-popup-text", "{n.text}" }
                                    if let Some(act) = action_clone {
                                        div { class: "notif-popup-actions",
                                            match act {
                                                NotificationAction::RegisterNxm => rsx! {
                                                    button {
                                                        class: "btn btn-orange btn-sm",
                                                        onclick: move |_| {
                                                            match std::env::current_exe().and_then(|exe| {
                                                                register_nxm_protocol(&exe).map_err(std::io::Error::other)
                                                            }) {
                                                                Ok(()) => {
                                                                    ctx.remove_notification(&nid_act);
                                                                    ctx.show_toast(
                                                                        ToastKind::Success,
                                                                        "Registered Scuttle as your Windows nxm:// protocol handler.",
                                                                    );
                                                                }
                                                                Err(e) => {
                                                                    ctx.show_toast(
                                                                        ToastKind::Error,
                                                                        format!("Failed to register nxm:// handler: {e}"),
                                                                    );
                                                                }
                                                            }
                                                        },
                                                        TablerIcon { icon: Icon::PlugConnected, size: 13 }
                                                        "Register Now"
                                                    }
                                                    button {
                                                        class: "btn btn-sm",
                                                        onclick: move |_| {
                                                            ctx.nav.set(NavView::Settings);
                                                        },
                                                        "Settings"
                                                    }
                                                },
                                                NotificationAction::OpenSettings => rsx! {
                                                    button {
                                                        class: "btn btn-sm",
                                                        onclick: move |_| ctx.nav.set(NavView::Settings),
                                                        "Open Settings"
                                                    }
                                                },
                                            }
                                        }
                                    }
                                }
                                button {
                                    class: "notif-close-btn",
                                    title: "Dismiss",
                                    onclick: move |_| ctx.dismiss_popup(&nid_dismiss),
                                    TablerIcon { icon: Icon::X, size: 14 }
                                }
                            }
                        }
                    }
                }
            }
        }

        // Top-Right Notification Center Popover (toggled by the Bell icon)
        if notif_open {
            div {
                class: "notif-backdrop",
                onclick: move |_| show_notif_center.set(false),
            }
            div { class: "notif-center",
                div { class: "notif-center-header",
                    div { class: "row", style: "gap: 7px;",
                        TablerIcon { icon: Icon::Bell, size: 15 }
                        span { style: "font-weight: 700; font-size: 13px;", "Notifications" }
                        span { class: "pill", "{all_notifs.len()}" }
                    }
                    div { class: "row", style: "gap: 6px;",
                        if !all_notifs.is_empty() {
                            button {
                                class: "btn btn-sm",
                                onclick: move |_| ctx.clear_notifications(),
                                "Clear all"
                            }
                        }
                        button {
                            class: "btn btn-sm btn-icon",
                            onclick: move |_| show_notif_center.set(false),
                            TablerIcon { icon: Icon::X, size: 14 }
                        }
                    }
                }
                div { class: "notif-center-list",
                    if all_notifs.is_empty() {
                        div { class: "empty-state", style: "padding: 28px 16px;",
                            span { style: "color: var(--text-muted);", "No notifications yet." }
                        }
                    } else {
                        for n in all_notifs {
                            {
                                let nid_rm = n.id.clone();
                                let nid_act = n.id.clone();
                                let kind_cls = match n.kind {
                                    ToastKind::Info => "notif-center-item notif-info",
                                    ToastKind::Success => "notif-center-item notif-success",
                                    ToastKind::Warning => "notif-center-item notif-warning",
                                    ToastKind::Error => "notif-center-item notif-error",
                                };
                                let icon_kind = match n.kind {
                                    ToastKind::Info => Icon::InfoCircle,
                                    ToastKind::Success => Icon::Check,
                                    ToastKind::Warning | ToastKind::Error => Icon::AlertTriangle,
                                };
                                let action_clone = n.action.clone();
                                rsx! {
                                    div { key: "nc-{n.id}", class: "{kind_cls}",
                                        div { class: "notif-popup-icon",
                                            TablerIcon { icon: icon_kind, size: 15 }
                                        }
                                        div { class: "notif-popup-body",
                                            if let Some(ref title) = n.title {
                                                div { class: "notif-popup-title", "{title}" }
                                            }
                                            div { class: "notif-popup-text", "{n.text}" }
                                            div { class: "notif-center-time",
                                                "{format_relative_time(n.created_at)}"
                                            }
                                            if let Some(NotificationAction::RegisterNxm) = action_clone {
                                                div { class: "notif-popup-actions",
                                                    button {
                                                        class: "btn btn-orange btn-sm",
                                                        onclick: move |_| {
                                                            match std::env::current_exe().and_then(|exe| {
                                                                register_nxm_protocol(&exe).map_err(std::io::Error::other)
                                                            }) {
                                                                Ok(()) => {
                                                                    ctx.remove_notification(&nid_act);
                                                                    ctx.show_toast(
                                                                        ToastKind::Success,
                                                                        "Registered Scuttle as your Windows nxm:// protocol handler.",
                                                                    );
                                                                }
                                                                Err(e) => {
                                                                    ctx.show_toast(
                                                                        ToastKind::Error,
                                                                        format!("Failed to register nxm:// handler: {e}"),
                                                                    );
                                                                }
                                                            }
                                                        },
                                                        "Register Now"
                                                    }
                                                }
                                            }
                                        }
                                        button {
                                            class: "notif-close-btn",
                                            title: "Remove",
                                            onclick: move |_| ctx.remove_notification(&nid_rm),
                                            TablerIcon { icon: Icon::X, size: 13 }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // Sync Preview Modal
        if let Some(plan) = ctx.sync_preview.read().clone() {
            SyncPreviewModal {
                plan,
                on_close: move |_| ctx.sync_preview.set(None),
                on_apply: move |_| run_apply_sync(),
            }
        }
    }
}

#[component]
fn SyncPreviewModal(
    plan: SyncPlan,
    on_close: EventHandler<()>,
    on_apply: EventHandler<()>,
) -> Element {
    rsx! {
        div { class: "modal-backdrop",
            div { class: "modal-card",
                div { class: "modal-header",
                    div {
                        div { class: "card-title", "3-Way Deploy Preview" }
                        div { class: "card-subtitle",
                            "{plan.actions.len()} pending disk operation(s) · {plan.total_target_files} target file(s) · {plan.conflicts.len()} conflict(s)"
                        }
                    }
                    button {
                        class: "btn btn-sm btn-icon",
                        onclick: move |_| on_close.call(()),
                        TablerIcon { icon: Icon::X, size: 15 }
                    }
                }

                div { class: "modal-body",
                    if !plan.missing_dependencies.is_empty() {
                        div {
                            class: "card",
                            style: "border-color: rgba(245, 185, 66, 0.45); background: rgba(245, 185, 66, 0.08); padding: 12px 14px;",
                            div { class: "row", style: "font-weight: 700; color: var(--amber); font-size: 12.5px;",
                                TablerIcon { icon: Icon::AlertTriangle, size: 15 }
                                span { "{plan.missing_dependencies.len()} missing required mod(s) — see Health check" }
                            }
                            div { class: "file-list-box", style: "max-height: 100px;",
                                for dep in plan.missing_dependencies.iter() {
                                    div { "{dep.dependent_mod_name} requires '{dep.dependency.name}'" }
                                }
                            }
                        }
                    }

                    if !plan.external_modifications.is_empty() {
                        div { class: "pill pill-amber",
                            "Warning: {plan.external_modifications.len()} previously deployed file(s) were modified externally on disk."
                        }
                    }

                    if plan.actions.is_empty() {
                        div { class: "empty-state",
                            h3 { "Game folder is already up to date!" }
                            p { "No file changes are needed to match the active loadout." }
                        }
                    } else {
                        div { class: "table-wrap",
                            table {
                                thead {
                                    tr {
                                        th { "Action" }
                                        th { "Path" }
                                        th { "Detail" }
                                    }
                                }
                                tbody {
                                    for item in plan.actions.iter().take(200) {
                                        {
                                            let badge_cls = match item.kind {
                                                SyncActionKind::DeployNew => "pill pill-green",
                                                SyncActionKind::UpdateModFile => "pill pill-blue",
                                                SyncActionKind::OverwriteVanilla => "pill pill-amber",
                                                SyncActionKind::RemoveModFile => "pill pill-red",
                                                SyncActionKind::RestoreVanilla => "pill pill-green",
                                            };
                                            rsx! {
                                                tr {
                                                    td { span { class: "{badge_cls}", "{item.kind}" } }
                                                    td { span { class: "mono", "{item.relative_path}" } }
                                                    td { "{item.detail}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                div { class: "modal-footer",
                    button { class: "btn", onclick: move |_| on_close.call(()), "Close" }
                    button {
                        class: "btn btn-orange",
                        disabled: plan.actions.is_empty(),
                        onclick: move |_| on_apply.call(()),
                        TablerIcon { icon: Icon::Rocket, size: 14 }
                        "Deploy {plan.actions.len()} Change(s)"
                    }
                }
            }
        }
    }
}
