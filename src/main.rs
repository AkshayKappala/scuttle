#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use dioxus::desktop::{icon_from_memory, Config, LogicalSize, WindowBuilder};
use dioxus::prelude::*;
use scuttle::nexus::nxm::{enqueue_nxm_link, SingleInstanceGuard};
use scuttle::store::AppStorage;
use scuttle::ui::App;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let storage = AppStorage::open_default().expect("Failed to open Scuttle storage");

    // Check if launched with an nxm:// argument from Windows protocol handler
    let nxm_arg = std::env::args()
        .skip(1)
        .find(|a| a.to_ascii_lowercase().starts_with("nxm://"));

    if let Some(link) = nxm_arg {
        let _ = enqueue_nxm_link(&storage.nxm_inbox_dir, &link);
    }

    // Always hold the kernel-level single-instance lock on Windows so browser `nxm://` launches
    // hand off their link via `nxm_inbox/` and exit silently instead of opening a second window.
    // Under `dx serve`, retry briefly in case the previous dev process is still releasing the handle.
    let running_under_dx = std::env::var_os("DIOXUS_CLI_ENABLED").is_some();
    let mut instance_guard = SingleInstanceGuard::try_acquire(storage.root());
    if instance_guard.is_none() && running_under_dx {
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(50));
            instance_guard = SingleInstanceGuard::try_acquire(storage.root());
            if instance_guard.is_some() {
                break;
            }
        }
    }

    let _instance_guard = match instance_guard {
        Some(guard) => guard,
        None => {
            tracing::info!(
                "Another Scuttle instance is already running; handed off args and exiting."
            );
            return;
        }
    };

    let window_icon = icon_from_memory(include_bytes!("../assets/icon.png")).ok();

    let window = WindowBuilder::new()
        .with_title("Scuttle")
        .with_window_icon(window_icon)
        .with_decorations(false)
        .with_inner_size(LogicalSize::new(1280.0, 820.0))
        .with_min_inner_size(LogicalSize::new(920.0, 620.0))
        .with_resizable(true);

    let cfg = Config::new().with_window(window).with_menu(None);

    LaunchBuilder::desktop().with_cfg(cfg).launch(App);
}
