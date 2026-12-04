use crate::dependencies::{auto_fix_dependency_load_order, find_dependency_order_warnings};
use crate::models::LoadoutEntry;
use crate::synchronizer::resolve_loadout_files;
use crate::ui::icons::{Icon, TablerIcon};
use crate::ui::state::{AppCtx, ToastKind};
use chrono::Utc;
use dioxus::html::input_data::MouseButton;
use dioxus::prelude::*;
use std::collections::HashMap;

#[component]
pub fn LoadOrderView(mut ctx: AppCtx) -> Element {
    let mut drag_state = use_signal(|| Option::<(String, usize)>::None);
    let mut hover_index = use_signal(|| Option::<usize>::None);

    let Some(game) = ctx.current_game() else {
        return rsx! {
            div { class: "card",
                div { class: "empty-state", h3 { "No game selected" } }
            }
        };
    };

    let Some(loadout) = ctx.current_loadout() else {
        return rsx! {
            div { class: "card",
                div { class: "empty-state", h3 { "No active loadout" } }
            }
        };
    };

    let library = ctx.db.read().library.clone();
    let (resolved_files, conflicts) = resolve_loadout_files(&game, &loadout, &library);
    let order_warnings = find_dependency_order_warnings(&loadout, &library);

    let mut wins_count: HashMap<String, usize> = HashMap::new();
    let mut loses_count: HashMap<String, usize> = HashMap::new();
    for c in &conflicts {
        *wins_count.entry(c.winner_mod_id.clone()).or_default() += 1;
        for (loser_id, _) in &c.overridden_mods {
            *loses_count.entry(loser_id.clone()).or_default() += 1;
        }
    }

    // Track per-row dependency order warnings for inline badges
    let mut dependent_warnings: HashMap<String, Vec<String>> = HashMap::new();
    let mut loaded_too_late_for: HashMap<String, Vec<String>> = HashMap::new();
    for w in &order_warnings {
        dependent_warnings
            .entry(w.dependent_mod_id.clone())
            .or_default()
            .push(w.dependency_mod_name.clone());
        loaded_too_late_for
            .entry(w.dependency_mod_id.clone())
            .or_default()
            .push(w.dependent_mod_name.clone());
    }

    let sorted_entries: Vec<LoadoutEntry> = loadout
        .entries_load_order()
        .into_iter()
        .cloned()
        .collect();
    let loadout_id = loadout.id.clone();
    let lid_fix = loadout.id.clone();
    let lid_drop = loadout.id.clone();

    let active_drag = drag_state.read().clone();
    let active_hover = *hover_index.read();
    let is_dragging = active_drag.is_some();

    let mut commit_drop = move || {
        let drag_opt = drag_state.read().clone();
        let target_opt = *hover_index.read();
        drag_state.set(None);
        hover_index.set(None);

        if let (Some((drag_mod_id, from_idx)), Some(to_idx)) = (drag_opt, target_opt) {
            if from_idx != to_idx {
                let changed = {
                    let mut db = ctx.db.write();
                    if let Some(l) = db.loadouts.iter_mut().find(|l| l.id == lid_drop) {
                        l.move_entry_to_index(&drag_mod_id, to_idx)
                    } else {
                        false
                    }
                };
                if changed {
                    ctx.save_db();
                }
            }
        }
    };

    rsx! {
        div {
            class: if is_dragging { "load-order-page is-dragging" } else { "load-order-page" },
            onmouseup: move |_| commit_drop(),
            onmousemove: move |evt| {
                if drag_state.read().is_some() && !evt.held_buttons().contains(MouseButton::Primary) {
                    drag_state.set(None);
                    hover_index.set(None);
                }
            },
            div { class: "page-hero",
                div { class: "page-hero-left",
                    div { class: "hero-badge",
                        TablerIcon { icon: Icon::ArrowsSort, size: 20 }
                    }
                    div {
                        div { class: "page-title", "Load order" }
                        div { class: "page-subtitle",
                            "Drag rows to reorder — #1 at top loads first (frameworks & dependencies); mods lower in the list load later and override conflicts. Virtual tree: {resolved_files.len()} files."
                        }
                    }
                }
            div { class: "row",
                if !order_warnings.is_empty() {
                    span { class: "pill pill-amber",
                        TablerIcon { icon: Icon::AlertTriangle, size: 12 }
                        "{order_warnings.len()} Order Warning(s)"
                    }
                }
                if conflicts.is_empty() {
                    span { class: "pill pill-green", "0 Conflicts" }
                } else {
                    span { class: "pill pill-amber", "{conflicts.len()} Contested Paths" }
                }
            }
        }

        // Dependency Load Order Warnings Banner
        if !order_warnings.is_empty() {
            div {
                class: "hc-group-card",
                style: "border-color: rgba(245, 185, 66, 0.45);",
                div { class: "hc-group-header",
                    div { class: "row",
                        span { style: "color: var(--amber); display: inline-flex;",
                            TablerIcon { icon: Icon::AlertTriangle, size: 16 }
                        }
                        span { "Dependencies loaded after dependent mods ({order_warnings.len()})" }
                    }
                    button {
                        class: "btn btn-orange btn-sm",
                        onclick: move |_| {
                            let fixed = {
                                let mut db = ctx.db.write();
                                let lib_clone = db.library.clone();
                                if let Some(l) = db.loadouts.iter_mut().find(|l| l.id == lid_fix) {
                                    auto_fix_dependency_load_order(l, &lib_clone)
                                } else {
                                    0
                                }
                            };
                            ctx.save_db();
                            ctx.show_toast(
                                ToastKind::Success,
                                format!("Reordered load order — fixed {fixed} dependency order warning(s)."),
                            );
                        },
                        "Fix Order Automatically"
                    }
                }
                div { class: "hc-group-body",
                    div { style: "font-size: 12.5px; color: var(--text-secondary);",
                        "Dependencies should load earlier (higher in the list) than the mods that require them so they don't overwrite dependent files."
                    }
                    div { class: "file-list-box", style: "max-height: 150px;",
                        for w in order_warnings.iter() {
                            div {
                                class: "row",
                                style: "gap: 6px; padding: 2px 0;",
                                span { style: "color: var(--amber); display: inline-flex; flex-shrink: 0;",
                                    TablerIcon { icon: Icon::AlertTriangle, size: 13 }
                                }
                                span {
                                    "'{w.dependency_mod_name}' loads after '{w.dependent_mod_name}' — move '{w.dependency_mod_name}' above '{w.dependent_mod_name}'"
                                }
                            }
                        }
                    }
                }
            }
        }

        // Priority Order Table
        if sorted_entries.is_empty() {
            div { class: "card",
                div { class: "empty-state",
                    h3 { "No mods in load order" }
                    p { "Install mods in the Mods tab first." }
                }
            }
        } else {
            div { class: "table-wrap",
                table {
                    thead {
                        tr {
                            th { style: "width: 152px;", "Order" }
                            th { style: "width: 100px;", "Status" }
                            th { "Mod" }
                            th { "Load Order & Overrides" }
                        }
                    }
                    tbody {
                        for (idx, entry) in sorted_entries.iter().enumerate() {
                            {
                                let mod_name = library
                                    .iter()
                                    .find(|m| m.id == entry.mod_id)
                                    .map(|m| m.name.clone())
                                    .unwrap_or_else(|| "(Missing Mod)".into());
                                let wins = wins_count.get(&entry.mod_id).copied().unwrap_or(0);
                                let loses = loses_count.get(&entry.mod_id).copied().unwrap_or(0);
                                let dep_late_list = dependent_warnings.get(&entry.mod_id);
                                let too_late_for_list = loaded_too_late_for.get(&entry.mod_id);

                                let lid_up = loadout_id.clone();
                                let mid_up = entry.mod_id.clone();
                                let lid_down = loadout_id.clone();
                                let mid_down = entry.mod_id.clone();
                                let mid_drag = entry.mod_id.clone();
                                let can_up = idx > 0;
                                let can_down = idx + 1 < sorted_entries.len();
                                let above = if can_up { Some(sorted_entries[idx - 1].mod_id.clone()) } else { None };
                                let below = if can_down { Some(sorted_entries[idx + 1].mod_id.clone()) } else { None };

                                let mut row_classes = vec!["load-order-row"];
                                if !entry.enabled {
                                    row_classes.push("row-disabled");
                                }
                                if let Some((ref drag_id, from_idx)) = active_drag {
                                    if drag_id == &entry.mod_id {
                                        row_classes.push("row-dragging");
                                    } else if active_hover == Some(idx) {
                                        if idx < from_idx {
                                            row_classes.push("drop-before");
                                        } else if idx > from_idx {
                                            row_classes.push("drop-after");
                                        }
                                    }
                                }
                                let row_class = row_classes.join(" ");

                                rsx! {
                                    tr {
                                        key: "{entry.mod_id}",
                                        class: "{row_class}",
                                        onmousedown: move |evt| {
                                            if evt.trigger_button() == Some(MouseButton::Primary) {
                                                drag_state.set(Some((mid_drag.clone(), idx)));
                                                hover_index.set(Some(idx));
                                            }
                                        },
                                        onmouseenter: move |evt| {
                                            if drag_state.read().is_some() {
                                                if evt.held_buttons().contains(MouseButton::Primary) {
                                                    hover_index.set(Some(idx));
                                                } else {
                                                    drag_state.set(None);
                                                    hover_index.set(None);
                                                }
                                            }
                                        },
                                        td {
                                            div { class: "row", style: "gap: 4px;",
                                                span {
                                                    class: "drag-handle",
                                                    title: "Drag to reorder",
                                                    TablerIcon { icon: Icon::GripVertical, size: 15 }
                                                }
                                                span { class: "pill", "#{idx + 1}" }
                                                button {
                                                    class: "btn btn-icon btn-sm",
                                                    title: "Move up (load earlier)",
                                                    disabled: !can_up,
                                                    onmousedown: move |evt| evt.stop_propagation(),
                                                    onclick: move |_| {
                                                        if let Some(other) = &above {
                                                            swap_priorities(&mut ctx, &lid_up, &mid_up, other, true);
                                                        }
                                                    },
                                                    TablerIcon { icon: Icon::ChevronUp, size: 14 }
                                                }
                                                button {
                                                    class: "btn btn-icon btn-sm",
                                                    title: "Move down (load later / override conflicts)",
                                                    disabled: !can_down,
                                                    onmousedown: move |evt| evt.stop_propagation(),
                                                    onclick: move |_| {
                                                        if let Some(other) = &below {
                                                            swap_priorities(&mut ctx, &lid_down, &mid_down, other, false);
                                                        }
                                                    },
                                                    TablerIcon { icon: Icon::ChevronDown, size: 14 }
                                                }
                                            }
                                        }
                                        td {
                                            if entry.enabled {
                                                span { class: "pill pill-green", "Enabled" }
                                            } else {
                                                span { class: "pill", "Disabled" }
                                            }
                                        }
                                        td { style: "font-weight: 500;", "{mod_name}" }
                                        td {
                                            div { class: "row-wrap", style: "gap: 6px;",
                                                if let Some(deps) = dep_late_list {
                                                    span {
                                                        class: "pill pill-amber",
                                                        title: "Move required dependency above this mod",
                                                        TablerIcon { icon: Icon::AlertTriangle, size: 12 }
                                                        "Dependency loaded later: {deps.join(\", \")}"
                                                    }
                                                }
                                                if let Some(parents) = too_late_for_list {
                                                    span {
                                                        class: "pill pill-amber",
                                                        title: "This dependency should load earlier (move up)",
                                                        TablerIcon { icon: Icon::AlertTriangle, size: 12 }
                                                        "Loads after: {parents.join(\", \")}"
                                                    }
                                                }
                                                if wins > 0 {
                                                    span { class: "pill pill-green", "Wins {wins}" }
                                                }
                                                if loses > 0 {
                                                    span { class: "pill pill-amber", "Overridden {loses}" }
                                                }
                                                if wins == 0 && loses == 0 && dep_late_list.is_none() && too_late_for_list.is_none() {
                                                    span { style: "color: var(--text-muted); font-size: 12px;", "Clean" }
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

        // Contested Files Resolution Table
        if !conflicts.is_empty() {
            div { class: "card",
                div { class: "card-header",
                    div {
                        div { class: "card-title", "File Conflicts ({conflicts.len()})" }
                        div { class: "card-subtitle", "Case-insensitive Windows path collisions. Promote any overridden mod to make it win." }
                    }
                }
                div { class: "table-wrap",
                    table {
                        thead {
                            tr {
                                th { "Target Path" }
                                th { "Winning Mod" }
                                th { "Overridden Mods" }
                            }
                        }
                        tbody {
                            for c in conflicts.iter() {
                                tr { key: "{c.relative_path}",
                                    td { span { class: "mono", "{c.relative_path}" } }
                                    td { span { class: "pill pill-green", "{c.winner_mod_name}" } }
                                    td {
                                        div { class: "row-wrap",
                                            for (loser_id, loser_name) in c.overridden_mods.iter() {
                                                {
                                                    let lid = loadout_id.clone();
                                                    let target_mod = loser_id.clone();
                                                    let lname = loser_name.clone();
                                                    rsx! {
                                                        button {
                                                            key: "{loser_id}",
                                                            class: "btn btn-sm",
                                                            onclick: move |_| {
                                                                {
                                                                    let mut db = ctx.db.write();
                                                                    if let Some(l) = db.loadouts.iter_mut().find(|l| l.id == lid) {
                                                                        let top = l.next_priority();
                                                                        if let Some(e) = l.entries.iter_mut().find(|e| e.mod_id == target_mod) {
                                                                            e.priority = top;
                                                                            l.updated_at = Utc::now();
                                                                        }
                                                                    }
                                                                }
                                                                ctx.save_db();
                                                                ctx.show_toast(
                                                                    ToastKind::Success,
                                                                    format!("Moved '{}' to load last so it wins conflicts.", lname),
                                                                );
                                                            },
                                                            "Make '{loser_name}' Win"
                                                            TablerIcon { icon: Icon::ChevronDown, size: 13 }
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
    }
}

fn swap_priorities(ctx: &mut AppCtx, loadout_id: &str, mod_a: &str, mod_b: &str, move_a_earlier: bool) {
    {
        let mut db = ctx.db.write();
        if let Some(l) = db.loadouts.iter_mut().find(|l| l.id == loadout_id) {
            // Normalize to consecutive 1..=N in current load order before swapping so ties never stick.
            let ordered_ids: Vec<String> = l
                .entries_load_order()
                .into_iter()
                .map(|e| e.mod_id.clone())
                .collect();
            for (idx, mid) in ordered_ids.iter().enumerate() {
                if let Some(e) = l.entries.iter_mut().find(|e| &e.mod_id == mid) {
                    e.priority = (idx as i32) + 1;
                }
            }

            let pa = l.entries.iter().find(|e| e.mod_id == mod_a).map(|e| e.priority);
            let pb = l.entries.iter().find(|e| e.mod_id == mod_b).map(|e| e.priority);
            if let (Some(a), Some(b)) = (pa, pb) {
                let (new_a, new_b) = if move_a_earlier {
                    (a.min(b), a.max(b))
                } else {
                    (a.max(b), a.min(b))
                };
                if let Some(ea) = l.entries.iter_mut().find(|e| e.mod_id == mod_a) {
                    ea.priority = new_a;
                }
                if let Some(eb) = l.entries.iter_mut().find(|e| e.mod_id == mod_b) {
                    eb.priority = new_b;
                }
                l.updated_at = Utc::now();
            }
        }
    }
    ctx.save_db();
}
