use crate::models::ManagedGame;
use crate::nexus::nxm::enqueue_nxm_link;
use crate::ui::icons::{Icon, TablerIcon};
use crate::ui::state::{open_url_in_browser, AppCtx, ToastKind};
use dioxus::desktop::tao::dpi::{LogicalPosition, LogicalSize};
use dioxus::desktop::window;
use dioxus::desktop::wry::{NewWindowResponse, Rect, WebContext, WebView, WebViewBuilder};
use dioxus::prelude::*;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

pub struct ChildBrowserState {
    pub webview: Option<WebView>,
    pub _web_context: Option<WebContext>,
}

#[derive(Clone)]
pub struct ChildBrowserHandle(pub Rc<RefCell<ChildBrowserState>>);

impl ChildBrowserHandle {
    pub fn new() -> Self {
        Self(Rc::new(RefCell::new(ChildBrowserState {
            webview: None,
            _web_context: None,
        })))
    }
}

impl PartialEq for ChildBrowserHandle {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

pub fn nexus_browse_url_for_game(game: Option<&ManagedGame>) -> String {
    if let Some(domain) = game
        .and_then(|g| g.nexus_domain.as_deref())
        .map(str::trim)
        .filter(|d| !d.is_empty())
    {
        format!("https://www.nexusmods.com/{domain}/mods/")
    } else {
        "https://www.nexusmods.com/mods".to_string()
    }
}

pub fn compute_browse_bounds(extra_top_offset: f64) -> Rect {
    let w = window();
    let scale = w.scale_factor();
    let logical = w.inner_size().to_logical::<f64>(scale);
    let x = 275.0; // 50px rail + 224px subnav + 1px border
    let y = 93.0 + extra_top_offset; // 46px titlebar + 1px border + 46px browse toolbar + popup offset
    let width = (logical.width - x).max(160.0);
    let height = (logical.height - y).max(160.0);
    Rect {
        position: LogicalPosition::new(x, y).into(),
        size: LogicalSize::new(width, height).into(),
    }
}

pub fn sync_child_browser(
    handle: &ChildBrowserHandle,
    visible: bool,
    extra_top_offset: f64,
    target_url: &str,
    inbox_dir: PathBuf,
    webview_data_dir: PathBuf,
    shared_url: Rc<RefCell<String>>,
) {
    if !visible {
        if let Some(wv) = handle.0.borrow().webview.as_ref() {
            let _ = wv.set_visible(false);
        }
        return;
    }

    let bounds = compute_browse_bounds(extra_top_offset);
    if handle.0.borrow().webview.is_none() {
        let _ = std::fs::create_dir_all(&webview_data_dir);
        let mut web_ctx = WebContext::new(Some(webview_data_dir));
        let inbox_nav = inbox_dir.clone();
        let inbox_new_win = inbox_dir;
        let url_tracker = shared_url.clone();

        let builder = WebViewBuilder::new_with_web_context(&mut web_ctx)
            .with_url(target_url)
            .with_bounds(bounds)
            .with_navigation_handler(move |url| {
                if url.to_ascii_lowercase().starts_with("nxm://") {
                    let _ = enqueue_nxm_link(&inbox_nav, &url);
                    return false;
                }
                if url.starts_with("http://") || url.starts_with("https://") {
                    *url_tracker.borrow_mut() = url;
                }
                true
            })
            .with_new_window_req_handler(move |url, _features| {
                if url.to_ascii_lowercase().starts_with("nxm://") {
                    let _ = enqueue_nxm_link(&inbox_new_win, &url);
                    return NewWindowResponse::Deny;
                }
                NewWindowResponse::Allow
            });

        match builder.build_as_child(&*window().window) {
            Ok(wv) => {
                *shared_url.borrow_mut() = target_url.to_string();
                let _ = wv.set_visible(true);
                let mut state = handle.0.borrow_mut();
                state._web_context = Some(web_ctx);
                state.webview = Some(wv);
            }
            Err(err) => {
                tracing::error!("Failed to create child WebView2 browser: {err}");
            }
        }
        return;
    }

    if let Some(wv) = handle.0.borrow().webview.as_ref() {
        let _ = wv.set_bounds(bounds);
        let _ = wv.set_visible(true);
    }
}

#[component]
pub fn BrowseView(
    mut ctx: AppCtx,
    browser_handle: ChildBrowserHandle,
    shared_url: Rc<RefCell<String>>,
) -> Element {
    let game = ctx.current_game();
    let home_url = nexus_browse_url_for_game(game.as_ref());
    let mut address_input = use_signal(|| {
        let cur = shared_url.borrow().clone();
        if cur.is_empty() {
            home_url.clone()
        } else {
            cur
        }
    });

    {
        let shared_sync = shared_url.clone();
        use_effect(move || {
            let _ = ctx.nav.read();
            let _ = ctx.browse_requested_url.read();
            let cur = shared_sync.borrow().clone();
            if !cur.is_empty() && *address_input.peek() != cur {
                address_input.set(cur);
            }
        });
    }

    let navigate_to = {
        let handle = browser_handle.clone();
        let shared = shared_url.clone();
        move |raw_url: String| {
            let trimmed = raw_url.trim().to_string();
            if trimmed.is_empty() {
                return;
            }
            if trimmed.to_ascii_lowercase().starts_with("nxm://") {
                let inbox = ctx.storage.read().nxm_inbox_dir.clone();
                let _ = enqueue_nxm_link(&inbox, &trimmed);
                ctx.show_toast(ToastKind::Info, "Queued nxm:// download.");
                return;
            }
            let normalized = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                trimmed
            } else {
                format!("https://{trimmed}")
            };
            *shared.borrow_mut() = normalized.clone();
            address_input.set(normalized.clone());
            if let Some(wv) = handle.0.borrow().webview.as_ref() {
                let _ = wv.load_url(&normalized);
            }
        }
    };

    let h_back = browser_handle.clone();
    let h_fwd = browser_handle.clone();
    let h_reload = browser_handle.clone();
    let mut nav_home = navigate_to.clone();
    let home_btn_url = home_url.clone();
    let mut nav_submit = navigate_to.clone();
    let shared_open = shared_url.clone();

    rsx! {
        div { class: "browse-shell",
            div { class: "browse-toolbar",
                div { class: "row", style: "gap: 4px;",
                    button {
                        class: "btn btn-icon btn-sm",
                        title: "Back",
                        onclick: move |_| {
                            if let Some(wv) = h_back.0.borrow().webview.as_ref() {
                                let _ = wv.evaluate_script("window.history.back();");
                            }
                        },
                        TablerIcon { icon: Icon::ArrowLeft, size: 14 }
                    }
                    button {
                        class: "btn btn-icon btn-sm",
                        title: "Forward",
                        onclick: move |_| {
                            if let Some(wv) = h_fwd.0.borrow().webview.as_ref() {
                                let _ = wv.evaluate_script("window.history.forward();");
                            }
                        },
                        TablerIcon { icon: Icon::ArrowRight, size: 14 }
                    }
                    button {
                        class: "btn btn-icon btn-sm",
                        title: "Reload",
                        onclick: move |_| {
                            if let Some(wv) = h_reload.0.borrow().webview.as_ref() {
                                let _ = wv.evaluate_script("window.location.reload();");
                            }
                        },
                        TablerIcon { icon: Icon::Refresh, size: 14 }
                    }
                    button {
                        class: "btn btn-sm",
                        title: "Game Mods Home",
                        onclick: move |_| nav_home(home_btn_url.clone()),
                        TablerIcon { icon: Icon::Home, size: 13 }
                        "Mods Home"
                    }
                }

                form {
                    class: "browse-address-form",
                    onsubmit: move |evt| {
                        evt.prevent_default();
                        nav_submit(address_input.read().clone());
                    },
                    input {
                        class: "text-input browse-address-input",
                        value: "{address_input}",
                        oninput: move |evt| address_input.set(evt.value()),
                        placeholder: "https://www.nexusmods.com/...",
                    }
                }

                button {
                    class: "btn btn-sm",
                    title: "Open current page in external browser",
                    onclick: move |_| {
                        let cur = shared_open.borrow().clone();
                        let target = if cur.is_empty() {
                            home_url.clone()
                        } else {
                            cur
                        };
                        open_url_in_browser(&target);
                    },
                    TablerIcon { icon: Icon::ExternalLink, size: 13 }
                    "External"
                }
            }

            div { class: "browse-canvas",
                div { class: "browse-loading-hint",
                    TablerIcon { icon: Icon::World, size: 22 }
                    span { "Loading Nexus Mods..." }
                }
            }
        }
    }
}
