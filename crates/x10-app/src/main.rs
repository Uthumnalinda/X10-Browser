#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use wry::{WebContext, WebView};
use x10_blocker::AdBlocker;
use x10_core::{normalize_omnibox_input, TabId, TabLifecycle, TabManager, TabState, DEFAULT_HOME_URL};
use x10_engine::{
    build_chrome_webview, build_tab_webview, chrome_rect, content_rect, BrowserEvent, ChromeCommand,
};

const CHROME_HTML: &str = include_str!("chrome.html");
const IDLE_HIBERNATE_AFTER: Duration = Duration::from_secs(10 * 60);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ChromeSyncPayload<'a> {
    active_id: Option<u64>,
    active_url: &'a str,
    blocked_count: u64,
    hibernated_count: usize,
    tabs: &'a [TabState],
}

struct BrowserApp {
    tabs: TabManager,
    views: HashMap<TabId, WebView>,
    blocker: Arc<AdBlocker>,
    web_context: WebContext,
    blocked_count: u64,
    width: f64,
    height: f64,
}

impl BrowserApp {
    fn new(profile_dir: PathBuf, width: f64, height: f64) -> Self {
        Self {
            tabs: TabManager::new(),
            views: HashMap::new(),
            blocker: Arc::new(AdBlocker::new()),
            web_context: WebContext::new(Some(profile_dir)),
            blocked_count: 0,
            width,
            height,
        }
    }

    fn spawn_tab(
        &mut self,
        window: &tao::window::Window,
        proxy: &tao::event_loop::EventLoopProxy<BrowserEvent>,
        url: String,
    ) {
        let id = self.tabs.create_tab(url.clone(), true);
        self.ensure_webview_for_tab(window, proxy, id, &url);
        self.show_only_active();
    }

    fn ensure_webview_for_tab(
        &mut self,
        window: &tao::window::Window,
        proxy: &tao::event_loop::EventLoopProxy<BrowserEvent>,
        id: TabId,
        url: &str,
    ) {
        if self.views.contains_key(&id) {
            return;
        }
        if let Ok(wv) = build_tab_webview(
            window,
            &mut self.web_context,
            id,
            url,
            self.width,
            self.height,
            Arc::clone(&self.blocker),
            proxy.clone(),
        ) {
            self.views.insert(id, wv);
        }
    }

    fn show_only_active(&self) {
        let active = self.tabs.active_id();
        for (id, wv) in &self.views {
            let _ = wv.set_visible(Some(*id) == active);
        }
    }

    fn switch_to_tab(
        &mut self,
        window: &tao::window::Window,
        proxy: &tao::event_loop::EventLoopProxy<BrowserEvent>,
        id: TabId,
    ) {
        if let Some(needs_restore) = self.tabs.activate_tab(id) {
            if needs_restore {
                if let Some(url) = self.tabs.get(id).map(|t| t.url.clone()) {
                    self.ensure_webview_for_tab(window, proxy, id, &url);
                }
            }
            self.show_only_active();
        }
    }

    fn hibernate_tabs(&mut self, ids: Vec<TabId>) {
        for id in ids {
            self.views.remove(&id);
        }
    }

    fn sync_chrome(&self, chrome: &WebView) {
        let active_url = self
            .tabs
            .active_tab()
            .map(|t| t.url.as_str())
            .unwrap_or(DEFAULT_HOME_URL);
        let hibernated_count = self
            .tabs
            .tabs()
            .iter()
            .filter(|t| t.lifecycle == TabLifecycle::Hibernated)
            .count();

        let payload = ChromeSyncPayload {
            active_id: self.tabs.active_id().map(|id| id.0),
            active_url,
            blocked_count: self.blocked_count,
            hibernated_count,
            tabs: self.tabs.tabs(),
        };

        if let Ok(json) = serde_json::to_string(&payload) {
            let _ = chrome.evaluate_script(&format!("window.x10Sync({json})"));
        }
    }
}

fn profile_directory() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("x10-profile")))
        .unwrap_or_else(|| PathBuf::from("x10-profile"))
}

fn main() {
    let event_loop = EventLoopBuilder::<BrowserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let init_width = 1280.0;
    let init_height = 820.0;

    let window = WindowBuilder::new()
        .with_title("X10 Browser")
        .with_inner_size(LogicalSize::new(init_width, init_height))
        .with_min_inner_size(LogicalSize::new(640.0, 480.0))
        .build(&event_loop)
        .expect("failed to create window");

    let chrome = build_chrome_webview(&window, CHROME_HTML, init_width, proxy.clone())
        .expect("failed to create chrome bar");

    let mut app = BrowserApp::new(profile_directory(), init_width, init_height);
    app.spawn_tab(&window, &proxy, DEFAULT_HOME_URL.to_string());
    app.sync_chrome(&chrome);

    // Background timer to hibernate inactive tabs every 60 seconds.
    let timer_proxy = proxy.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(60));
        if timer_proxy.send_event(BrowserEvent::CheckHibernation).is_err() {
            break;
        }
    });

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                *control_flow = ControlFlow::Exit;
            }
            Event::WindowEvent {
                event: WindowEvent::Resized(physical_size),
                ..
            } => {
                let scale = window.scale_factor();
                let logical = physical_size.to_logical::<f64>(scale);
                app.width = logical.width;
                app.height = logical.height;

                let _ = chrome.set_bounds(chrome_rect(app.width));
                let c_rect = content_rect(app.width, app.height);
                for wv in app.views.values() {
                    let _ = wv.set_bounds(c_rect);
                }
            }
            Event::UserEvent(browser_event) => {
                match browser_event {
                    BrowserEvent::ChromeIpc(cmd) => match cmd {
                        ChromeCommand::Navigate { input } => {
                            let url = normalize_omnibox_input(&input);
                            if let Some(id) = app.tabs.active_id() {
                                app.tabs.update_url(id, url.clone());
                                if let Some(wv) = app.views.get(&id) {
                                    let _ = wv.load_url(&url);
                                }
                            }
                        }
                        ChromeCommand::Back => {
                            if let Some(wv) = app.tabs.active_id().and_then(|id| app.views.get(&id)) {
                                let _ = wv.evaluate_script("history.back()");
                            }
                        }
                        ChromeCommand::Forward => {
                            if let Some(wv) = app.tabs.active_id().and_then(|id| app.views.get(&id)) {
                                let _ = wv.evaluate_script("history.forward()");
                            }
                        }
                        ChromeCommand::Reload => {
                            if let Some(wv) = app.tabs.active_id().and_then(|id| app.views.get(&id)) {
                                let _ = wv.evaluate_script("location.reload()");
                            }
                        }
                        ChromeCommand::Home => {
                            if let Some(id) = app.tabs.active_id() {
                                app.tabs.update_url(id, DEFAULT_HOME_URL);
                                if let Some(wv) = app.views.get(&id) {
                                    let _ = wv.load_url(DEFAULT_HOME_URL);
                                }
                            }
                        }
                        ChromeCommand::NewTab => {
                            app.spawn_tab(&window, &proxy, DEFAULT_HOME_URL.to_string());
                        }
                        ChromeCommand::SwitchTab { id } => {
                            app.switch_to_tab(&window, &proxy, TabId(id));
                        }
                        ChromeCommand::CloseTab { id } => {
                            let target = TabId(id);
                            app.views.remove(&target);
                            if app.tabs.close_tab(target).is_none() {
                                app.spawn_tab(&window, &proxy, DEFAULT_HOME_URL.to_string());
                            } else {
                                if let Some(active_id) = app.tabs.active_id() {
                                    app.switch_to_tab(&window, &proxy, active_id);
                                }
                            }
                        }
                        ChromeCommand::HibernateOthers => {
                            let hibernated = app.tabs.hibernate_idle_tabs(Duration::ZERO);
                            app.hibernate_tabs(hibernated);
                        }
                        ChromeCommand::ToggleDevtools => {
                            if let Some(wv) = app.tabs.active_id().and_then(|id| app.views.get(&id)) {
                                if wv.is_devtools_open() {
                                    wv.close_devtools();
                                } else {
                                    wv.open_devtools();
                                }
                            }
                        }
                    },
                    BrowserEvent::TabUrlChanged { tab_id, url } => {
                        app.tabs.update_url(tab_id, url);
                    }
                    BrowserEvent::TabTitleChanged { tab_id, title } => {
                        app.tabs.update_title(tab_id, title);
                    }
                    BrowserEvent::OpenNewTab { url } => {
                        app.spawn_tab(&window, &proxy, url);
                    }
                    BrowserEvent::BlockedTracker => {
                        app.blocked_count += 1;
                    }
                    BrowserEvent::CheckHibernation => {
                        let hibernated = app.tabs.hibernate_idle_tabs(IDLE_HIBERNATE_AFTER);
                        app.hibernate_tabs(hibernated);
                    }
                }
                app.sync_chrome(&chrome);
            }
            _ => {}
        }
    });
}
