use serde::Deserialize;
use std::sync::Arc;
use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event_loop::EventLoopProxy;
use tao::window::Window;
use wry::{Rect, WebContext, WebView, WebViewBuilder};
use x10_blocker::AdBlocker;
use x10_core::TabId;

pub const CHROME_HEIGHT: f64 = 78.0;

#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum ChromeCommand {
    Navigate { input: String },
    Back,
    Forward,
    Reload,
    Home,
    NewTab,
    SwitchTab { id: u64 },
    CloseTab { id: u64 },
    HibernateOthers,
    ToggleDevtools,
}

#[derive(Debug)]
pub enum BrowserEvent {
    ChromeIpc(ChromeCommand),
    TabUrlChanged { tab_id: TabId, url: String },
    TabTitleChanged { tab_id: TabId, title: String },
    OpenNewTab { url: String },
    BlockedTracker,
    CheckHibernation,
}

pub fn chrome_rect(width: f64) -> Rect {
    Rect {
        position: LogicalPosition::new(0.0, 0.0).into(),
        size: LogicalSize::new(width.max(1.0), CHROME_HEIGHT).into(),
    }
}

pub fn content_rect(width: f64, height: f64) -> Rect {
    let content_h = (height - CHROME_HEIGHT).max(1.0);
    Rect {
        position: LogicalPosition::new(0.0, CHROME_HEIGHT).into(),
        size: LogicalSize::new(width.max(1.0), content_h).into(),
    }
}

pub fn build_chrome_webview(
    window: &Window,
    html: &str,
    width: f64,
    proxy: EventLoopProxy<BrowserEvent>,
) -> wry::Result<WebView> {
    WebViewBuilder::new()
        .with_html(html)
        .with_bounds(chrome_rect(width))
        .with_ipc_handler(move |req| {
            if let Ok(cmd) = serde_json::from_str::<ChromeCommand>(req.body()) {
                let _ = proxy.send_event(BrowserEvent::ChromeIpc(cmd));
            }
        })
        .build_as_child(window)
}

pub fn build_tab_webview(
    window: &Window,
    web_context: &mut WebContext,
    tab_id: TabId,
    url: &str,
    width: f64,
    height: f64,
    blocker: Arc<AdBlocker>,
    proxy: EventLoopProxy<BrowserEvent>,
) -> wry::Result<WebView> {
    let nav_proxy = proxy.clone();
    let title_proxy = proxy.clone();
    let new_win_proxy = proxy;

    WebViewBuilder::new_with_web_context(web_context)
        .with_url(url)
        .with_bounds(content_rect(width, height))
        .with_devtools(true)
        .with_navigation_handler(move |target_url| {
            if blocker.is_blocked(&target_url) {
                let _ = nav_proxy.send_event(BrowserEvent::BlockedTracker);
                return false;
            }
            let _ = nav_proxy.send_event(BrowserEvent::TabUrlChanged {
                tab_id,
                url: target_url,
            });
            true
        })
        .with_document_title_changed_handler(move |title| {
            let _ = title_proxy.send_event(BrowserEvent::TabTitleChanged { tab_id, title });
        })
        .with_new_window_req_handler(move |target_url, _| {
            let _ = new_win_proxy.send_event(BrowserEvent::OpenNewTab { url: target_url });
            wry::NewWindowResponse::Deny
        })
        .build_as_child(window)
}
