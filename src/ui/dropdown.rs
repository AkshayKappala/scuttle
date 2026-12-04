use crate::ui::icons::{Icon, TablerIcon};
use dioxus::prelude::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DropdownOption {
    pub value: String,
    pub label: String,
}

impl DropdownOption {
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
        }
    }
}

#[component]
pub fn Dropdown(
    value: String,
    options: Vec<DropdownOption>,
    on_change: EventHandler<String>,
    #[props(default = false)] compact: bool,
    #[props(default = String::new())] style: String,
) -> Element {
    let mut open = use_signal(|| false);
    let is_open = *open.read();

    let current_label = options
        .iter()
        .find(|o| o.value == value)
        .map(|o| o.label.clone())
        .or_else(|| options.first().map(|o| o.label.clone()))
        .unwrap_or_default();

    let trigger_cls = match (compact, is_open) {
        (true, true) => "dd-trigger dd-compact open",
        (true, false) => "dd-trigger dd-compact",
        (false, true) => "dd-trigger open",
        (false, false) => "dd-trigger",
    };

    rsx! {
        div { class: "dd-root", style: "{style}",
            button {
                r#type: "button",
                class: "{trigger_cls}",
                onclick: move |evt| {
                    evt.stop_propagation();
                    let cur = *open.read();
                    open.set(!cur);
                },
                span { class: "dd-label", "{current_label}" }
                span {
                    class: if is_open { "dd-chevron open" } else { "dd-chevron" },
                    TablerIcon { icon: Icon::ChevronDown, size: 14 }
                }
            }

            if is_open {
                div {
                    class: "dd-backdrop",
                    onclick: move |_| open.set(false),
                }
                div { class: "dd-menu",
                    for opt in options {
                        {
                            let opt_val = opt.value.clone();
                            let is_selected = opt.value == value;
                            rsx! {
                                button {
                                    key: "{opt.value}",
                                    r#type: "button",
                                    class: if is_selected { "dd-option selected" } else { "dd-option" },
                                    onclick: move |evt| {
                                        evt.stop_propagation();
                                        open.set(false);
                                        on_change.call(opt_val.clone());
                                    },
                                    span { class: "dd-option-label", "{opt.label}" }
                                    if is_selected {
                                        span { class: "dd-option-check",
                                            TablerIcon { icon: Icon::Check, size: 14 }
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
