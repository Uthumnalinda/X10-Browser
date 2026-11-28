use serde::Serialize;
use std::time::{Duration, Instant};
use url::Url;

pub const DEFAULT_HOME_URL: &str = "https://duckduckgo.com/";

/// Unique identifier for a browser tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct TabId(pub u64);

/// Lifecycle state of a tab's backing renderer process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TabLifecycle {
    Active,
    Background,
    Hibernated,
}

/// Pure metadata for a single tab, kept in Rust memory even when hibernated.
#[derive(Debug, Clone, Serialize)]
pub struct TabState {
    pub id: TabId,
    pub title: String,
    pub url: String,
    pub lifecycle: TabLifecycle,
    #[serde(skip_serializing)]
    pub last_active_at: Instant,
}

impl TabState {
    fn new(id: TabId, url: String) -> Self {
        Self {
            id,
            title: "New Tab".to_string(),
            url,
            lifecycle: TabLifecycle::Active,
            last_active_at: Instant::now(),
        }
    }
}

/// Manages ordered tabs, active focus, and idle hibernation.
pub struct TabManager {
    next_id: u64,
    tabs: Vec<TabState>,
    active_id: Option<TabId>,
}

impl Default for TabManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TabManager {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            tabs: Vec::new(),
            active_id: None,
        }
    }

    pub fn create_tab(&mut self, url: impl Into<String>, make_active: bool) -> TabId {
        let id = TabId(self.next_id);
        self.next_id += 1;

        let mut tab = TabState::new(id, url.into());
        if !make_active && self.active_id.is_some() {
            tab.lifecycle = TabLifecycle::Background;
        }
        self.tabs.push(tab);

        if make_active || self.active_id.is_none() {
            self.activate_tab(id);
        }
        id
    }

    /// Activates `id` and returns `true` if it was previously hibernated and needs renderer recreation.
    pub fn activate_tab(&mut self, id: TabId) -> Option<bool> {
        let now = Instant::now();
        let mut was_hibernated = None;

        for tab in &mut self.tabs {
            if tab.id == id {
                was_hibernated = Some(tab.lifecycle == TabLifecycle::Hibernated);
                tab.lifecycle = TabLifecycle::Active;
                tab.last_active_at = now;
            } else if tab.lifecycle == TabLifecycle::Active {
                tab.lifecycle = TabLifecycle::Background;
                tab.last_active_at = now;
            }
        }

        if was_hibernated.is_some() {
            self.active_id = Some(id);
        }
        was_hibernated
    }

    /// Closes `id` and returns the newly active tab if another tab remains.
    pub fn close_tab(&mut self, id: TabId) -> Option<TabId> {
        let pos = self.tabs.iter().position(|t| t.id == id)?;
        self.tabs.remove(pos);

        if self.tabs.is_empty() {
            self.active_id = None;
            return None;
        }

        if self.active_id == Some(id) {
            let next_idx = pos.min(self.tabs.len() - 1);
            let next_id = self.tabs[next_idx].id;
            self.activate_tab(next_id);
        }
        self.active_id
    }

    pub fn cycle_tab(&mut self, forward: bool) -> Option<(TabId, bool)> {
        if self.tabs.len() <= 1 {
            return None;
        }
        let cur_idx = self
            .active_id
            .and_then(|aid| self.tabs.iter().position(|t| t.id == aid))
            .unwrap_or(0);

        let next_idx = if forward {
            (cur_idx + 1) % self.tabs.len()
        } else if cur_idx == 0 {
            self.tabs.len() - 1
        } else {
            cur_idx - 1
        };

        let next_id = self.tabs[next_idx].id;
        let needs_restore = self.activate_tab(next_id)?;
        Some((next_id, needs_restore))
    }

    pub fn update_url(&mut self, id: TabId, url: impl Into<String>) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
            tab.url = url.into();
        }
    }

    pub fn update_title(&mut self, id: TabId, title: impl Into<String>) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
            let t = title.into();
            if !t.trim().is_empty() {
                tab.title = t;
            }
        }
    }

    /// Marks background tabs idle longer than `max_idle` as `Hibernated` and returns their IDs.
    pub fn hibernate_idle_tabs(&mut self, max_idle: Duration) -> Vec<TabId> {
        let now = Instant::now();
        let mut hibernated = Vec::new();
        for tab in &mut self.tabs {
            if tab.lifecycle == TabLifecycle::Background
                && now.duration_since(tab.last_active_at) >= max_idle
            {
                tab.lifecycle = TabLifecycle::Hibernated;
                hibernated.push(tab.id);
            }
        }
        hibernated
    }

    pub fn active_id(&self) -> Option<TabId> {
        self.active_id
    }

    pub fn active_tab(&self) -> Option<&TabState> {
        let id = self.active_id?;
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn get(&self, id: TabId) -> Option<&TabState> {
        self.tabs.iter().find(|t| t.id == id)
    }

    pub fn tabs(&self) -> &[TabState] {
        &self.tabs
    }
}

/// Converts raw omnibox input into a navigable URL or search query.
pub fn normalize_omnibox_input(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return DEFAULT_HOME_URL.to_string();
    }

    for scheme in ["https://", "http://", "file://", "about:"] {
        if trimmed.len() >= scheme.len() && trimmed[..scheme.len()].eq_ignore_ascii_case(scheme) {
            if let Ok(parsed) = Url::parse(trimmed) {
                return parsed.to_string();
            }
        }
    }

    let has_whitespace = trimmed.chars().any(char::is_whitespace);
    if !has_whitespace {
        let (host_part, _) = trimmed.split_once('/').unwrap_or((trimmed, ""));
        let host_only = host_part.split(':').next().unwrap_or(host_part);
        let is_local = host_only.eq_ignore_ascii_case("localhost") || host_only == "127.0.0.1";
        let looks_like_domain = host_only.contains('.') && !host_only.starts_with('.') && !host_only.ends_with('.');

        if is_local || looks_like_domain {
            let scheme = if is_local { "http" } else { "https" };
            let candidate = format!("{scheme}://{trimmed}");
            if let Ok(parsed) = Url::parse(&candidate) {
                return parsed.to_string();
            }
        }
    }

    let mut search = Url::parse("https://duckduckgo.com/").expect("valid base search url");
    search.query_pairs_mut().append_pair("q", trimmed);
    search.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omnibox_normalizes_urls_and_queries() {
        assert_eq!(normalize_omnibox_input(""), DEFAULT_HOME_URL);
        assert_eq!(normalize_omnibox_input("https://rust-lang.org"), "https://rust-lang.org/");
        assert_eq!(normalize_omnibox_input("github.com/tauri-apps/wry"), "https://github.com/tauri-apps/wry");
        assert_eq!(normalize_omnibox_input("localhost:3000/app"), "http://localhost:3000/app");
        assert_eq!(
            normalize_omnibox_input("rust webview2 tutorial"),
            "https://duckduckgo.com/?q=rust+webview2+tutorial"
        );
    }

    #[test]
    fn tab_manager_lifecycle_and_hibernation() {
        let mut mgr = TabManager::new();
        let t1 = mgr.create_tab("https://example.com", true);
        let t2 = mgr.create_tab("https://rust-lang.org", true);

        assert_eq!(mgr.active_id(), Some(t2));
        assert_eq!(mgr.get(t1).unwrap().lifecycle, TabLifecycle::Background);
        assert_eq!(mgr.get(t2).unwrap().lifecycle, TabLifecycle::Active);

        // Zero duration immediately hibernates background tabs.
        let hib = mgr.hibernate_idle_tabs(Duration::ZERO);
        assert_eq!(hib, vec![t1]);
        assert_eq!(mgr.get(t1).unwrap().lifecycle, TabLifecycle::Hibernated);

        // Activating a hibernated tab signals restoration is needed.
        assert_eq!(mgr.activate_tab(t1), Some(true));
        assert_eq!(mgr.get(t1).unwrap().lifecycle, TabLifecycle::Active);

        // Closing active tab falls back cleanly.
        assert_eq!(mgr.close_tab(t1), Some(t2));
        assert_eq!(mgr.active_id(), Some(t2));
    }
}
