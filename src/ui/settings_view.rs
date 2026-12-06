use crate::nexus::nxm::{
    current_nxm_handler_command, is_nxm_registered_for_current_exe, register_nxm_protocol,
    unregister_nxm_protocol,
};
use crate::nexus::NexusClient;
use crate::ui::icons::{Icon, TablerIcon};
use crate::ui::state::{format_bytes, AppCtx, ToastKind};
use dioxus::prelude::*;
use std::process::Command;

#[component]
pub fn SettingsView(mut ctx: AppCtx) -> Element {
    let initial_key = ctx
        .db
        .read()
        .config
        .nexus_api_key
        .clone()
        .unwrap_or_default();
    let mut api_key_input = use_signal(move || initial_key);
    let mut verifying = use_signal(|| false);
    let mut nxm_registered = use_signal(is_nxm_registered_for_current_exe);
    let mut current_cmd = use_signal(current_nxm_handler_command);

    let cfg = ctx.db.read().config.clone();
    let storage = ctx.storage.read().clone();
    let (blob_count, blob_bytes) = storage.file_store.stats();
    let data_dir_str = storage.root_dir.display().to_string();
    let config_path_str = storage.config_path.display().to_string();

    rsx! {
        div { class: "centered-page",
            div { class: "page-hero",
                div { class: "page-hero-left",
                    div { class: "hero-badge",
                        TablerIcon { icon: Icon::Settings, size: 20 }
                    }
                    div {
                        div { class: "page-title", "Settings" }
                        div { class: "page-subtitle", "Nexus Mods account, browser downloads, install defaults, and storage." }
                    }
                }
            }

            // 1. Nexus Mods API Integration
            div { class: "setting-card",
                div { class: "card-header",
                    div {
                        div { class: "setting-label", "Nexus Mods API Integration" }
                        div { class: "setting-help",
                            "Authenticate with your personal API key (Account Settings → API Keys on nexusmods.com) to fetch mod info, requirements, and downloads."
                        }
                    }
                    if let Some(user) = &cfg.nexus_username {
                        span { class: "pill pill-green",
                            if cfg.nexus_is_premium {
                                "Signed in: {user} (Premium)"
                            } else {
                                "Signed in: {user}"
                            }
                        }
                    } else {
                        span { class: "pill", "Not Signed In" }
                    }
                }

                div { class: "row-wrap", style: "margin-top: 4px;",
                    input {
                        class: "text-input",
                        style: "flex: 1; min-width: 240px;",
                        r#type: "password",
                        placeholder: "Paste your Nexus Mods personal API key...",
                        value: "{api_key_input}",
                        oninput: move |evt| api_key_input.set(evt.value()),
                    }
                    button {
                        class: "btn btn-orange btn-sm",
                        disabled: *verifying.read(),
                        onclick: move |_| {
                            let key = api_key_input.read().trim().to_string();
                            if key.is_empty() {
                                {
                                    let mut db = ctx.db.write();
                                    db.config.nexus_api_key = None;
                                    db.config.nexus_username = None;
                                    db.config.nexus_is_premium = false;
                                }
                                ctx.save_db();
                                ctx.show_toast(ToastKind::Info, "Cleared Nexus API key.");
                                return;
                            }
                            verifying.set(true);
                            spawn(async move {
                                let res = match NexusClient::new(&key) {
                                    Ok(client) => client.validate_api_key().await,
                                    Err(e) => Err(e),
                                };
                                match res {
                                    Ok(user) => {
                                        {
                                            let mut db = ctx.db.write();
                                            db.config.nexus_api_key = Some(key);
                                            db.config.nexus_username = Some(user.name.clone());
                                            db.config.nexus_is_premium = user.is_premium;
                                        }
                                        ctx.save_db();
                                        ctx.show_toast(
                                            ToastKind::Success,
                                            format!("Authenticated with Nexus Mods as '{}'", user.name),
                                        );
                                    }
                                    Err(e) => {
                                        ctx.show_toast(ToastKind::Error, format!("Validation failed: {e}"));
                                    }
                                }
                                verifying.set(false);
                            });
                        },
                        if *verifying.read() { "Validating..." } else { "Save & Validate Key" }
                    }
                }
            }

            // 2. Nexus Mods Browser Links
            div { class: "setting-card",
                div { class: "card-header",
                    div {
                        div { class: "setting-label", "Nexus Mods Browser Links" }
                        div { class: "setting-help",
                            "Lets 'Mod Manager Download' buttons in your browser open directly in Scuttle."
                        }
                    }
                    if *nxm_registered.read() {
                        span { class: "pill pill-green", "Enabled" }
                    } else {
                        span { class: "pill pill-amber", "Not Enabled" }
                    }
                }

                div { class: "row-wrap", style: "margin-top: 4px;",
                    button {
                        class: "btn btn-orange btn-sm",
                        onclick: move |_| {
                            match std::env::current_exe().and_then(|exe| {
                                register_nxm_protocol(&exe).map_err(std::io::Error::other)
                            }) {
                                Ok(()) => {
                                    nxm_registered.set(is_nxm_registered_for_current_exe());
                                    current_cmd.set(current_nxm_handler_command());
                                    ctx.show_toast(
                                        ToastKind::Success,
                                        "Browser download links are now enabled for Scuttle.",
                                    );
                                }
                                Err(e) => {
                                    ctx.show_toast(
                                        ToastKind::Error,
                                        format!("Failed to enable browser links: {e}"),
                                    );
                                }
                            }
                        },
                        TablerIcon { icon: Icon::PlugConnected, size: 14 }
                        "Enable Browser Links"
                    }
                    button {
                        class: "btn btn-danger btn-sm",
                        onclick: move |_| {
                            match unregister_nxm_protocol() {
                                Ok(()) => {
                                    nxm_registered.set(is_nxm_registered_for_current_exe());
                                    current_cmd.set(current_nxm_handler_command());
                                    ctx.show_toast(ToastKind::Info, "Disabled browser download links.");
                                }
                                Err(e) => {
                                    ctx.show_toast(ToastKind::Error, format!("Failed to disable: {e}"));
                                }
                            }
                        },
                        "Disable"
                    }
                }
            }

            // 3. Install Mode
            div { class: "setting-card",
                div { class: "setting-label", "Install Mode" }
                label { class: "row", style: "cursor: pointer; margin-top: 2px;",
                    input {
                        r#type: "checkbox",
                        class: "toggle-check",
                        checked: cfg.prefer_hardlinks,
                        onchange: move |_| {
                            {
                                let mut db = ctx.db.write();
                                db.config.prefer_hardlinks = !db.config.prefer_hardlinks;
                            }
                            ctx.save_db();
                            ctx.show_toast(ToastKind::Info, "Updated install mode.");
                        }
                    }
                    div {
                        div { style: "font-weight: 600;", "Space-Saving Links (Recommended)" }
                        div { class: "setting-help",
                            "Installs mods without duplicating files when possible. Automatically copies files if needed."
                        }
                    }
                }
            }

            // 4. Storage & Data
            div { class: "setting-card",
                div { class: "card-header",
                    div {
                        div { class: "setting-label", "Storage & Data" }
                        div { class: "setting-help",
                            "Where your settings, downloaded mods, and game backups are saved."
                        }
                    }
                    button {
                        class: "btn btn-sm",
                        onclick: move |_| {
                            let _ = Command::new("explorer.exe").arg(&storage.root_dir).spawn();
                        },
                        TablerIcon { icon: Icon::FolderOpen, size: 14 }
                        "Open in Explorer"
                    }
                }

                div { class: "grid-2", style: "margin-top: 6px; gap: 14px 20px;",
                    div { class: "field", style: "min-width: 0;",
                        span { class: "field-label", "App Data" }
                        div { class: "mono", style: "word-break: break-all;", "{data_dir_str}" }
                    }
                    div { class: "field", style: "min-width: 0;",
                        span { class: "field-label", "Settings File" }
                        div { class: "mono", style: "word-break: break-all;", "{config_path_str}" }
                    }
                }
                div { class: "field", style: "margin-top: 8px;",
                    span { class: "field-label", "Saved Mod Files" }
                    div { "{blob_count} files · {format_bytes(blob_bytes)}" }
                }
            }

            // 5. About
            div { class: "setting-card",
                div { class: "card-header",
                    div {
                        div { class: "setting-label", "About Scuttle" }
                        div { class: "setting-help",
                            "A fast, minimal Windows mod manager built with Rust and Dioxus."
                        }
                    }
                    span { class: "pill", "v{env!(\"CARGO_PKG_VERSION\")}" }
                }
            }
        }
    }
}
