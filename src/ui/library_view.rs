use crate::archive::{import_archive, ImportOptions};
use crate::discovery::find_preset_by_id;
use crate::models::LoadoutEntry;
use crate::ui::icons::{Icon, TablerIcon};
use crate::ui::state::{format_bytes, AppCtx, ToastKind};
use chrono::Utc;
use dioxus::prelude::*;

#[component]
pub fn LibraryView(mut ctx: AppCtx) -> Element {
    let mut expanded_mod_id = use_signal(|| Option::<String>::None);
    let mut strip_wrapper = use_signal(|| true);
    let mut importing = use_signal(|| false);

    let library = ctx.db.read().library.clone();
    let active_loadout = ctx.current_loadout();

    rsx! {
        div { class: "page-hero",
            div { class: "page-hero-left",
                div { class: "hero-badge",
                    TablerIcon { icon: Icon::Package, size: 20 }
                }
                div {
                    div { class: "page-title", "Library" }
                    div { class: "page-subtitle",
                        "Content-addressed FileStore archives (xxh3_64 deduplicated)."
                    }
                }
            }

            div { class: "row-wrap",
                label { class: "row", style: "font-size: 12.5px; color: var(--text-secondary); cursor: pointer;",
                    input {
                        r#type: "checkbox",
                        class: "toggle-check",
                        checked: *strip_wrapper.read(),
                        onchange: move |_| {
                            let cur = *strip_wrapper.read();
                            strip_wrapper.set(!cur);
                        }
                    }
                    "Smart-unwrap root folder"
                }

                button {
                    class: "btn btn-orange",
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
                        let strip = *strip_wrapper.read();
                        let markers = ctx
                            .current_game()
                            .and_then(|g| g.preset_id)
                            .and_then(|pid| find_preset_by_id(&pid))
                            .map(|p| p.known_root_markers)
                            .unwrap_or_default();
                        let domain_hint = ctx.current_game().and_then(|g| g.nexus_domain);

                        spawn(async move {
                            let mut ok_count = 0usize;
                            let mut last_err: Option<String> = None;

                            for path in paths {
                                let fs_clone = storage.file_store.clone();
                                let opts = ImportOptions {
                                    game_domain_hint: domain_hint.clone(),
                                    known_root_markers: markers.clone(),
                                    strip_single_wrapper_dir: strip,
                                    ..Default::default()
                                };
                                let res = tokio::task::spawn_blocking(move || {
                                    import_archive(&path, &fs_clone, opts)
                                })
                                .await;

                                match res {
                                    Ok(Ok(lib_mod)) => {
                                        ctx.db.write().library.insert(0, lib_mod);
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
                                    format!("Imported {ok_count} archive(s). Error: {err}"),
                                );
                            } else {
                                ctx.show_toast(
                                    ToastKind::Success,
                                    format!("Imported {ok_count} archive(s) into FileStore."),
                                );
                            }
                        });
                    },
                    TablerIcon { icon: Icon::Plus, size: 15 }
                    if *importing.read() { "Importing..." } else { "Import Mod Archive" }
                }
            }
        }

        if library.is_empty() {
            div { class: "card",
                div { class: "empty-state",
                    h3 { "Your library is empty" }
                    p { "Click 'Import Mod Archive' above or download via Nexus Mods nxm:// links." }
                }
            }
        } else {
            div { class: "table-wrap",
                table {
                    thead {
                        tr {
                            th { "Mod" }
                            th { style: "width: 90px;", "Files" }
                            th { style: "width: 110px;", "Size" }
                            th { style: "width: 115px;", "Source" }
                            th { style: "width: 240px; text-align: right;", "Actions" }
                        }
                    }
                    tbody {
                        for m in library.iter() {
                            {
                                let mid = m.id.clone();
                                let mid_exp = m.id.clone();
                                let mid_del = m.id.clone();
                                let mname = m.name.clone();
                                let is_expanded = expanded_mod_id.read().as_deref() == Some(m.id.as_str());
                                let already_in_loadout = active_loadout
                                    .as_ref()
                                    .map(|l| l.entries.iter().any(|e| e.mod_id == m.id))
                                    .unwrap_or(false);
                                let active_lid = active_loadout.as_ref().map(|l| l.id.clone());

                                rsx! {
                                    tr { key: "{m.id}",
                                        td {
                                            div { class: "dl-filename-main", "{m.name}" }
                                            div { class: "dl-filename-sub",
                                                span { class: "mono", style: "font-size: 11px;", "{m.archive_filename} · v{m.version}" }
                                                if !m.dependencies.is_empty() {
                                                    span { class: "pill pill-blue", "{m.dependencies.len()} req(s)" }
                                                }
                                            }
                                        }
                                        td { style: "color: var(--text-secondary);", "{m.files.len()}" }
                                        td { class: "dl-size-cell", "{format_bytes(m.total_size)}" }
                                        td {
                                            if let Some(nx) = &m.nexus_info {
                                                span { class: "pill pill-blue", "Nexus #{nx.mod_id}" }
                                            } else {
                                                span { class: "pill", "Local" }
                                            }
                                        }
                                        td { style: "text-align: right;",
                                            div { class: "row", style: "justify-content: flex-end; gap: 6px;",
                                                if let Some(lid) = active_lid {
                                                    button {
                                                        class: "btn btn-orange btn-sm",
                                                        disabled: already_in_loadout,
                                                        onclick: move |_| {
                                                            {
                                                                let mut db = ctx.db.write();
                                                                if let Some(l) = db.loadouts.iter_mut().find(|l| l.id == lid) {
                                                                    let prio = l.next_priority();
                                                                    l.entries.push(LoadoutEntry {
                                                                        mod_id: mid.clone(),
                                                                        enabled: true,
                                                                        priority: prio,
                                                                        target_subpath_override: None,
                                                                    });
                                                                    l.updated_at = Utc::now();
                                                                }
                                                            }
                                                            ctx.save_db();
                                                            ctx.show_toast(ToastKind::Success, format!("Added '{}' to active loadout", mname));
                                                        },
                                                        if already_in_loadout {
                                                            TablerIcon { icon: Icon::Check, size: 13 }
                                                            "In Loadout"
                                                        } else {
                                                            TablerIcon { icon: Icon::Plus, size: 13 }
                                                            "Loadout"
                                                        }
                                                    }
                                                }
                                                button {
                                                    class: "btn btn-sm",
                                                    onclick: move |_| {
                                                        let cur = expanded_mod_id.read().clone();
                                                        if cur.as_deref() == Some(mid_exp.as_str()) {
                                                            expanded_mod_id.set(None);
                                                        } else {
                                                            expanded_mod_id.set(Some(mid_exp.clone()));
                                                        }
                                                    },
                                                    if is_expanded { "Hide" } else { "Files" }
                                                }
                                                button {
                                                    class: "btn btn-danger btn-sm btn-icon",
                                                    title: "Delete from Library",
                                                    onclick: move |_| {
                                                        {
                                                            let mut db = ctx.db.write();
                                                            db.library.retain(|x| x.id != mid_del);
                                                            for l in &mut db.loadouts {
                                                                l.entries.retain(|e| e.mod_id != mid_del);
                                                            }
                                                        }
                                                        ctx.save_db();
                                                        ctx.show_toast(ToastKind::Info, "Deleted mod entry from library.");
                                                    },
                                                    TablerIcon { icon: Icon::Trash, size: 14 }
                                                }
                                            }
                                        }
                                    }
                                    if is_expanded {
                                        tr { key: "{m.id}-files",
                                            td { colspan: "5",
                                                if !m.dependencies.is_empty() {
                                                    div { style: "margin-bottom: 12px;",
                                                        div { class: "field-label", style: "margin-bottom: 6px;",
                                                            "Detected / Declared Requirements ({m.dependencies.len()})"
                                                        }
                                                        div { class: "row-wrap",
                                                            for dep in m.dependencies.iter() {
                                                                span { class: "pill pill-blue",
                                                                    "{dep.name} ({dep.source})"
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                                div { class: "file-list-box",
                                                    for f in m.files.iter() {
                                                        div { "{f.relative_path}  ({format_bytes(f.size)})  [{f.hash}]" }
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
