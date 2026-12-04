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

    rsx! {
        div { class: "centered-page",
            div { class: "page-hero",
                div { class: "page-hero-left",
                    div { class: "hero-badge",
                        TablerIcon { icon: Icon::Settings, size: 20 }
                    }
                    div {
                        div { class: "page-title", "Settings" }
                        div { class: "page-subtitle", "Nexus Mods integration, Windows nxm:// handler, deployment defaults, and storage." }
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

            // 2. Windows nxm:// Protocol Handler
            div { class: "setting-card",
                div { class: "card-header",
                    div {
                        div { class: "setting-label", "Windows nxm:// Protocol Handler" }
                        div { class: "setting-help",
                            "Registers HKCU\\Software\\Classes\\nxm (no admin required) so 'Mod Manager Download' links open straight into Scuttle."
                        }
                    }
                    if *nxm_registered.read() {
                        span { class: "pill pill-green", "Registered" }
                    } else {
                        span { class: "pill pill-amber", "Not Registered" }
                    }
                }

                if let Some(cmd) = current_cmd.read().as_ref() {
                    div {
                        class: "mono",
                        style: "color: var(--text-muted); font-size: 11.5px; word-break: break-all;",
                        "Current handler: {cmd}"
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
                        TablerIcon { icon: Icon::PlugConnected, size: 14 }
                        "Register nxm:// Handler"
                    }
                    button {
                        class: "btn btn-danger btn-sm",
                        onclick: move |_| {
                            match unregister_nxm_protocol() {
                                Ok(()) => {
                                    nxm_registered.set(is_nxm_registered_for_current_exe());
                                    current_cmd.set(current_nxm_handler_command());
                                    ctx.show_toast(ToastKind::Info, "Unregistered nxm:// protocol handler.");
                                }
                                Err(e) => {
                                    ctx.show_toast(ToastKind::Error, format!("Failed to unregister: {e}"));
                                }
                            }
                        },
                        "Unregister"
                    }
                }
            }

            // 3. Deployment Strategy
            div { class: "setting-card",
                div { class: "setting-label", "Deployment Strategy" }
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
                            ctx.show_toast(ToastKind::Info, "Updated deployment strategy preference.");
                        }
                    }
                    div {
                        div { style: "font-weight: 600;", "Prefer NTFS Hardlinks with automatic Copy fallback (Recommended)" }
                        div { class: "setting-help",
                            "Zero extra disk space and instant deployment when FileStore and game share a drive. Automatically falls back to copy across drives."
                        }
                    }
                }
            }

            // 4. Content-Addressed FileStore & Data Directory
            div { class: "setting-card",
                div { class: "card-header",
                    div {
                        div { class: "setting-label", "Content-Addressed FileStore & Data Directory" }
                        div { class: "setting-help",
                            "All imported mod assets and backed-up vanilla files are stored once by xxh3_64 digest."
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

                div { class: "grid-2", style: "margin-top: 4px;",
                    div { class: "field",
                        span { class: "field-label", "Storage Directory" }
                        div { class: "mono", "{data_dir_str}" }
                    }
                    div { class: "field",
                        span { class: "field-label", "Deduplicated Blobs" }
                        div { "{blob_count} immutable blobs · {format_bytes(blob_bytes)}" }
                    }
                }
            }

            // 5. About
            div { class: "setting-card",
                div { class: "card-header",
                    div {
                        div { class: "setting-label", "About Scuttle" }
                        div { class: "setting-help",
                            "Minimal Windows mod manager written in Rust + Dioxus, inspired by NexusMods.App's Loadout, Synchronizer, DiskState, and FileStore architecture."
                        }
                    }
                    span { class: "pill", "v{env!(\"CARGO_PKG_VERSION\")}" }
                }
            }
        }
    }
}
