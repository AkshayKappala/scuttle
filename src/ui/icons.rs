//! Crisp Tabler-style inline SVG icons (24x24 viewBox, stroke-width 1.75, round caps/joins).
//! Inspired by https://github.com/tabler/tabler-icons (MIT).

use dioxus::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    LayoutGrid,
    Home,
    DeviceGamepad,
    Package,
    Puzzle,
    ActivityHeartbeat,
    ArrowsSort,
    Settings,
    Download,
    Plus,
    PlayerPlay,
    FolderOpen,
    FolderDown,
    Refresh,
    Search,
    ExternalLink,
    AlertTriangle,
    ShieldCheck,
    Check,
    Trash,
    ChevronUp,
    ChevronDown,
    ArrowLeft,
    ArrowRight,
    PlugConnected,
    User,
    Minus,
    Square,
    Restore,
    X,
    Eye,
    Rocket,
    Bell,
    InfoCircle,
    GripVertical,
    World,
}

#[component]
pub fn TablerIcon(
    icon: Icon,
    #[props(default = 16)] size: u32,
    #[props(default = String::new())] class: String,
) -> Element {
    let cls = if class.is_empty() {
        "ti".to_string()
    } else {
        format!("ti {class}")
    };

    match icon {
        Icon::PlayerPlay => rsx! {
            svg {
                class: "{cls}",
                width: "{size}",
                height: "{size}",
                view_box: "0 0 24 24",
                fill: "currentColor",
                stroke: "none",
                path { d: "M6 4v16a1 1 0 0 0 1.524 .852l13 -8a1 1 0 0 0 0 -1.704l-13 -8a1 1 0 0 0 -1.524 .852z" }
            }
        },
        _ => rsx! {
            svg {
                class: "{cls}",
                width: "{size}",
                height: "{size}",
                view_box: "0 0 24 24",
                fill: "none",
                stroke: "currentColor",
                stroke_width: "1.75",
                stroke_linecap: "round",
                stroke_linejoin: "round",
                match icon {
                    Icon::LayoutGrid => rsx! {
                        path { d: "M4 4m0 1a1 1 0 0 1 1 -1h4a1 1 0 0 1 1 1v4a1 1 0 0 1 -1 1h-4a1 1 0 0 1 -1 -1z" }
                        path { d: "M14 4m0 1a1 1 0 0 1 1 -1h4a1 1 0 0 1 1 1v4a1 1 0 0 1 -1 1h-4a1 1 0 0 1 -1 -1z" }
                        path { d: "M4 14m0 1a1 1 0 0 1 1 -1h4a1 1 0 0 1 1 1v4a1 1 0 0 1 -1 1h-4a1 1 0 0 1 -1 -1z" }
                        path { d: "M14 14m0 1a1 1 0 0 1 1 -1h4a1 1 0 0 1 1 1v4a1 1 0 0 1 -1 1h-4a1 1 0 0 1 -1 -1z" }
                    },
                    Icon::Home => rsx! {
                        path { d: "M5 12l-2 0l9 -9l9 9l-2 0" }
                        path { d: "M5 12v7a2 2 0 0 0 2 2h10a2 2 0 0 0 2 -2v-7" }
                        path { d: "M9 21v-6a2 2 0 0 1 2 -2h2a2 2 0 0 1 2 2v6" }
                    },
                    Icon::DeviceGamepad => rsx! {
                        path { d: "M12 5h3.5a5 5 0 0 1 0 10h-5.5l-4.015 4.227a2.3 2.3 0 0 1 -3.923 -2.035l1.634 -8.173a5 5 0 0 1 4.904 -4.019h3.4z" }
                        path { d: "M14 15l4.07 4.284a2.3 2.3 0 0 0 3.925 -2.023l-1.6 -8.232" }
                        path { d: "M8 9v2" }
                        path { d: "M7 10h2" }
                        path { d: "M14 10h2" }
                    },
                    Icon::Package => rsx! {
                        path { d: "M12 3l8 4.5l0 9l-8 4.5l-8 -4.5l0 -9l8 -4.5" }
                        path { d: "M12 12l8 -4.5" }
                        path { d: "M12 12l0 9" }
                        path { d: "M12 12l-8 -4.5" }
                        path { d: "M16 5.25l-8 4.5" }
                    },
                    Icon::Puzzle => rsx! {
                        path { d: "M4 7h3a1 1 0 0 0 1 -1v-1a2 2 0 0 1 4 0v1a1 1 0 0 0 1 1h3a1 1 0 0 1 1 1v3a1 1 0 0 0 1 1h1a2 2 0 0 1 0 4h-1a1 1 0 0 0 -1 1v3a1 1 0 0 1 -1 1h-3a1 1 0 0 1 -1 -1v-1a2 2 0 0 0 -4 0v1a1 1 0 0 1 -1 1h-3a1 1 0 0 1 -1 -1v-3a1 1 0 0 1 1 -1h1a2 2 0 0 0 0 -4h-1a1 1 0 0 1 -1 -1v-3a1 1 0 0 1 1 -1" }
                    },
                    Icon::ActivityHeartbeat => rsx! {
                        path { d: "M3 12h4.5l1.5 -6l4 12l2 -9l1.5 3h4.5" }
                    },
                    Icon::ArrowsSort => rsx! {
                        path { d: "M3 9l4 -4l4 4m-4 -4v14" }
                        path { d: "M21 15l-4 4l-4 -4m4 4v-14" }
                    },
                    Icon::Settings => rsx! {
                        path { d: "M10.325 4.317c.426 -1.756 2.924 -1.756 3.35 0a1.724 1.724 0 0 0 2.573 1.066c1.543 -.94 3.31 .826 2.37 2.37a1.724 1.724 0 0 0 1.065 2.572c1.756 .426 1.756 2.924 0 3.35a1.724 1.724 0 0 0 -1.066 2.573c.94 1.543 -.826 3.31 -2.37 2.37a1.724 1.724 0 0 0 -2.572 1.065c-.426 1.756 -2.924 1.756 -3.35 0a1.724 1.724 0 0 0 -2.573 -1.066c-1.543 .94 -3.31 -.826 -2.37 -2.37a1.724 1.724 0 0 0 -1.065 -2.572c-1.756 -.426 -1.756 -2.924 0 -3.35a1.724 1.724 0 0 0 1.066 -2.573c-.94 -1.543 .826 -3.31 2.37 -2.37c1 .608 2.296 .07 2.572 -1.065z" }
                        path { d: "M9 12a3 3 0 1 0 6 0a3 3 0 0 0 -6 0" }
                    },
                    Icon::Download => rsx! {
                        path { d: "M4 17v2a2 2 0 0 0 2 2h12a2 2 0 0 0 2 -2v-2" }
                        path { d: "M7 11l5 5l5 -5" }
                        path { d: "M12 4l0 12" }
                    },
                    Icon::Plus => rsx! {
                        path { d: "M12 5l0 14" }
                        path { d: "M5 12l14 0" }
                    },
                    Icon::FolderOpen => rsx! {
                        path { d: "M5 19l2.757 -7.351a1 1 0 0 1 .936 -.649h12.307a1 1 0 0 1 .986 1.164l-.996 5.211a2 2 0 0 1 -1.964 1.625h-14.026a2 2 0 0 1 -2 -2v-11a2 2 0 0 1 2 -2h4l3 3h7a2 2 0 0 1 2 2v2" }
                    },
                    Icon::FolderDown => rsx! {
                        path { d: "M12 19h-7a2 2 0 0 1 -2 -2v-11a2 2 0 0 1 2 -2h4l3 3h7a2 2 0 0 1 2 2v3.5" }
                        path { d: "M19 16v6" }
                        path { d: "M22 19l-3 3l-3 -3" }
                    },
                    Icon::Refresh => rsx! {
                        path { d: "M20 11a8.1 8.1 0 0 0 -15.5 -2m-.5 -4v4h4" }
                        path { d: "M4 13a8.1 8.1 0 0 0 15.5 2m.5 4v-4h-4" }
                    },
                    Icon::Search => rsx! {
                        path { d: "M10 10m-7 0a7 7 0 1 0 14 0a7 7 0 1 0 -14 0" }
                        path { d: "M21 21l-6 -6" }
                    },
                    Icon::ExternalLink => rsx! {
                        path { d: "M12 6h-6a2 2 0 0 0 -2 2v10a2 2 0 0 0 2 2h10a2 2 0 0 0 2 -2v-6" }
                        path { d: "M11 13l9 -9" }
                        path { d: "M15 4h5v5" }
                    },
                    Icon::AlertTriangle => rsx! {
                        path { d: "M12 9v4" }
                        path { d: "M10.363 3.591l-8.106 13.534a1.914 1.914 0 0 0 1.636 2.871h16.214a1.914 1.914 0 0 0 1.636 -2.87l-8.106 -13.536a1.914 1.914 0 0 0 -3.274 0z" }
                        path { d: "M12 16h.01" }
                    },
                    Icon::ShieldCheck => rsx! {
                        path { d: "M11.46 20.846a12 12 0 0 1 -7.96 -14.846a12 12 0 0 0 8.5 -3a12 12 0 0 0 8.5 3a12 12 0 0 1 -.09 7.06" }
                        path { d: "M15 19l2 2l4 -4" }
                    },
                    Icon::Check => rsx! {
                        path { d: "M5 12l5 5l10 -10" }
                    },
                    Icon::Trash => rsx! {
                        path { d: "M4 7l16 0" }
                        path { d: "M10 11l0 6" }
                        path { d: "M14 11l0 6" }
                        path { d: "M5 7l1 12a2 2 0 0 0 2 2h8a2 2 0 0 0 2 -2l1 -12" }
                        path { d: "M9 7v-3a1 1 0 0 1 1 -1h4a1 1 0 0 1 1 1v3" }
                    },
                    Icon::ChevronUp => rsx! {
                        path { d: "M6 15l6 -6l6 6" }
                    },
                    Icon::ChevronDown => rsx! {
                        path { d: "M6 9l6 6l6 -6" }
                    },
                    Icon::ArrowLeft => rsx! {
                        path { d: "M5 12l14 0" }
                        path { d: "M5 12l6 6" }
                        path { d: "M5 12l6 -6" }
                    },
                    Icon::ArrowRight => rsx! {
                        path { d: "M5 12l14 0" }
                        path { d: "M13 18l6 -6" }
                        path { d: "M13 6l6 6" }
                    },
                    Icon::PlugConnected => rsx! {
                        path { d: "M7 12l5 5l-1.5 1.5a3.536 3.536 0 1 1 -5 -5l1.5 -1.5z" }
                        path { d: "M17 12l-5 -5l1.5 -1.5a3.536 3.536 0 1 1 5 5l-1.5 1.5z" }
                        path { d: "M3 21l2.5 -2.5" }
                        path { d: "M18.5 5.5l2.5 -2.5" }
                        path { d: "M10 11l-2 2" }
                        path { d: "M13 14l-2 2" }
                    },
                    Icon::User => rsx! {
                        path { d: "M8 7a4 4 0 1 0 8 0a4 4 0 0 0 -8 0" }
                        path { d: "M6 21v-2a4 4 0 0 1 4 -4h4a4 4 0 0 1 4 4v2" }
                    },
                    Icon::Minus => rsx! {
                        path { d: "M5 12l14 0" }
                    },
                    Icon::Square => rsx! {
                        path { d: "M4 4m0 2a2 2 0 0 1 2 -2h12a2 2 0 0 1 2 2v12a2 2 0 0 1 -2 2h-12a2 2 0 0 1 -2 -2z" }
                    },
                    Icon::Restore => rsx! {
                        path { d: "M8 8m0 2a2 2 0 0 1 2 -2h8a2 2 0 0 1 2 2v8a2 2 0 0 1 -2 2h-8a2 2 0 0 1 -2 -2z" }
                        path { d: "M16 8v-2a2 2 0 0 0 -2 -2h-8a2 2 0 0 0 -2 2v8a2 2 0 0 0 2 2h2" }
                    },
                    Icon::X => rsx! {
                        path { d: "M18 6l-12 12" }
                        path { d: "M6 6l12 12" }
                    },
                    Icon::Eye => rsx! {
                        path { d: "M10 12a2 2 0 1 0 4 0a2 2 0 0 0 -4 0" }
                        path { d: "M21 12c-2.4 4 -5.4 6 -9 6c-3.6 0 -6.6 -2 -9 -6c2.4 -4 5.4 -6 9 -6c3.6 0 6.6 2 9 6" }
                    },
                    Icon::Rocket => rsx! {
                        path { d: "M4 13a8 8 0 0 1 7 7a6 6 0 0 0 3 -5a9 9 0 0 0 6 -8a3 3 0 0 0 -3 -3a9 9 0 0 0 -8 6a6 6 0 0 0 -5 3" }
                        path { d: "M7 14a6 6 0 0 0 -3 6a6 6 0 0 0 6 -3" }
                        path { d: "M15 9m-1 0a1 1 0 1 0 2 0a1 1 0 1 0 -2 0" }
                    },
                    Icon::Bell => rsx! {
                        path { d: "M10 5a2 2 0 1 1 4 0a7 7 0 0 1 4 6v3a4 4 0 0 0 2 3h-16a4 4 0 0 0 2 -3v-3a7 7 0 0 1 4 -6" }
                        path { d: "M9 17v1a3 3 0 0 0 6 0v-1" }
                    },
                    Icon::InfoCircle => rsx! {
                        path { d: "M3 12a9 9 0 1 0 18 0a9 9 0 0 0 -18 0" }
                        path { d: "M12 9h.01" }
                        path { d: "M11 12h1v4h1" }
                    },
                    Icon::GripVertical => rsx! {
                        path { d: "M9 5m-1 0a1 1 0 1 0 2 0a1 1 0 1 0 -2 0" }
                        path { d: "M9 12m-1 0a1 1 0 1 0 2 0a1 1 0 1 0 -2 0" }
                        path { d: "M9 19m-1 0a1 1 0 1 0 2 0a1 1 0 1 0 -2 0" }
                        path { d: "M15 5m-1 0a1 1 0 1 0 2 0a1 1 0 1 0 -2 0" }
                        path { d: "M15 12m-1 0a1 1 0 1 0 2 0a1 1 0 1 0 -2 0" }
                        path { d: "M15 19m-1 0a1 1 0 1 0 2 0a1 1 0 1 0 -2 0" }
                    },
                    Icon::World => rsx! {
                        path { d: "M3 12a9 9 0 1 0 18 0a9 9 0 0 0 -18 0" }
                        path { d: "M3.6 9h16.8" }
                        path { d: "M3.6 15h16.8" }
                        path { d: "M11.5 3a17 17 0 0 0 0 18" }
                        path { d: "M12.5 3a17 17 0 0 1 0 18" }
                    },
                    Icon::PlayerPlay => rsx! {},
                }
            }
        },
    }
}
