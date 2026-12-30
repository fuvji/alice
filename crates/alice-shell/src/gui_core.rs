//! Shared browser brain for the Linux and macOS app.
//!
//! The platform backends (`gui/gtk.rs` with GTK 3 and WebKitGTK, `gui/mac.rs`
//! with AppKit and WKWebView) own the window and web views. This module owns
//! tabs, bookmarks, settings, internal pages, policy and command handling, and
//! returns a small list of [`Effect`]s the backend carries out. Keeping the
//! state machine here makes it testable on every platform.

use std::fs;
use std::path::{Path, PathBuf};

use alice_core::{engine, resolve, Resolution, ResourceType, Session, Settings, Url, Verdict};

pub const DEFAULT_ZOOM: f64 = 0.9;
pub const ZOOM_STEPS: [f64; 13] = [
    0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0,
];
pub const TOOLBAR_H: i32 = 38;
pub const BOOKS_H: i32 = 38;
pub const MENU_H: i32 = 442;
/// Height of the chrome web view while the downloads panel is open.
pub const DL_PANEL_H: i32 = 366;
const SETTINGS_VERSION: u32 = 2;

/// A bookmarked address. An empty title is valid and shows the host name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
}

/// One file saved by this session. Windows fills it from the engine download
/// event; the Linux and macOS backends fill it from their download handlers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadItem {
    pub name: String,
    pub path: String,
    /// The engine is still writing the file.
    pub active: bool,
    /// The engine reported a failed or interrupted transfer.
    pub interrupted: bool,
    /// The user opened the file from the Downloads page or panel.
    pub checked: bool,
}

/// One browser tab. `url` is empty for New Tab and `alice:...` for internal
/// pages; the backend loads its web view from the effects returned here.
#[derive(Clone, Debug)]
pub struct Tab {
    pub id: usize,
    pub url: String,
    pub host: String,
    pub title: String,
    pub zoom: f64,
    pub loading: bool,
    pub can_back: bool,
    pub can_forward: bool,
}

/// Work the platform backend must carry out after a command.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    AddTab(usize),
    RemoveTab(usize),
    ShowTab(usize),
    LoadUrl(usize, String),
    LoadHtml(usize, String),
    Back(usize),
    Forward(usize),
    Reload(usize),
    Stop(usize),
    Zoom(usize, f64),
    Find(usize),
    InjectCss(usize, String),
    SyncChrome,
    FocusAddress,
    OpenExternal(String),
    Quit,
}

/// Result of the top-level policy check for a link navigation.
#[derive(Clone, Debug, PartialEq)]
pub enum NavPolicy {
    Allow,
    Rewrite(String),
    Block(String),
}

pub fn is_internal(target: &str) -> bool {
    matches!(target, "alice:bookmarks" | "alice:downloads" | "alice:settings")
}

/// Data folder shared with the Windows app formats: settings.conf and
/// bookmarks.tsv live here on every system.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ALICE_DATA_DIR") {
        return PathBuf::from(dir);
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join("Library/Application Support/Alice");
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("alice");
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(".local/share/alice");
        }
    }
    std::env::temp_dir().join("alice")
}

pub fn download_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ALICE_DOWNLOAD_DIR") {
        return PathBuf::from(dir);
    }
    if let Some(home) = std::env::var_os("HOME") {
        let downloads = PathBuf::from(home).join("Downloads");
        if downloads.is_dir() {
            return downloads;
        }
    }
    data_dir().join("Downloads")
}

/// Pick a free file path in `dir` for a suggested file name: `name.ext`, then
/// `name (1).ext`, `name (2).ext`, and so on. Path separators and unsafe
/// characters are stripped so a page can never choose where Alice writes.
/// The same rule runs in the Windows app (`unique_download_path`).
pub fn unique_download_path(dir: &Path, suggested: &str) -> PathBuf {
    let raw = suggested.rsplit(['\\', '/']).next().unwrap_or("");
    let cleaned: String = raw
        .chars()
        .filter(|ch| {
            !ch.is_control() && !matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*')
        })
        .take(180)
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').trim();
    let name = if trimmed.is_empty() {
        "download".to_string()
    } else {
        trimmed.to_string()
    };
    let _ = fs::create_dir_all(dir);
    let first = dir.join(&name);
    if !first.exists() {
        return first;
    }
    let (stem, extension) = match name.rfind('.') {
        Some(at) if at > 0 => (&name[..at], &name[at..]),
        _ => (name.as_str(), ""),
    };
    for number in 1..10_000u32 {
        let candidate = dir.join(format!("{stem} ({number}){extension}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("{stem}-{}{extension}", std::process::id()))
}

fn clean_field(text: &str) -> String {
    text.replace(['\t', '\r', '\n'], " ").trim().to_string()
}

pub fn parse_bookmarks(text: &str) -> Vec<Bookmark> {
    text.lines()
        .filter_map(|line| {
            let (url, title) = line.split_once('\t')?;
            if url.is_empty() {
                return None;
            }
            Some(Bookmark {
                title: clean_field(title),
                url: url.to_string(),
            })
        })
        .take(500)
        .collect()
}

pub fn format_bookmarks(bookmarks: &[Bookmark]) -> String {
    let mut out = String::new();
    for bookmark in bookmarks {
        out.push_str(&clean_field(&bookmark.url));
        out.push('\t');
        out.push_str(&clean_field(&bookmark.title));
        out.push('\n');
    }
    out
}

pub fn parse_settings(text: &str) -> (Settings, bool) {
    let mut settings = Settings::strict();
    let mut bookmarks_bar = true;
    let mut version = 1u32;
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        let on = matches!(value, "1" | "true" | "yes" | "on");
        match key.trim() {
            "settings_version" => version = value.parse().unwrap_or(1),
            "block_ads" => settings.block_ads = on,
            "strip_trackers" => settings.strip_trackers = on,
            "https_upgrade" => settings.https_upgrade = on,
            "strict_referrer" => settings.strict_referrer = on,
            "ephemeral" => settings.ephemeral = on,
            "cosmetic_css" => settings.cosmetic_css = on,
            "bookmarks_bar" => bookmarks_bar = on,
            _ => {}
        }
    }
    if version < SETTINGS_VERSION {
        settings.ephemeral = false;
    }
    (settings, bookmarks_bar)
}

pub fn format_settings(settings: Settings, bookmarks_bar: bool) -> String {
    format!(
        "settings_version={SETTINGS_VERSION}\nblock_ads={}\nstrip_trackers={}\nhttps_upgrade={}\nstrict_referrer={}\nephemeral={}\ncosmetic_css={}\nbookmarks_bar={}\n",
        settings.block_ads as u8,
        settings.strip_trackers as u8,
        settings.https_upgrade as u8,
        settings.strict_referrer as u8,
        settings.ephemeral as u8,
        settings.cosmetic_css as u8,
        bookmarks_bar as u8,
    )
}

/// Remembered zoom from the menu bar controls; anything missing, corrupt or
/// outside 25%..500% falls back to the 90% default.
pub fn parse_remembered_zoom(text: &str) -> f64 {
    text.lines()
        .find_map(|line| line.strip_prefix("zoom="))
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|zoom| zoom.is_finite() && (0.25..=5.0).contains(zoom))
        .unwrap_or(DEFAULT_ZOOM)
}

pub fn format_settings_with_zoom(settings: Settings, bookmarks_bar: bool, zoom: f64) -> String {
    let zoom = if zoom.is_finite() && (0.25..=5.0).contains(&zoom) {
        zoom
    } else {
        DEFAULT_ZOOM
    };
    format!(
        "{}zoom={:.4}\n",
        format_settings(settings, bookmarks_bar),
        zoom
    )
}

/// Next zoom level in `direction`: +1 zooms in, -1 zooms out, 0 resets to the
/// 90% default. Off-step values snap to the next standard level.
pub fn zoom_step(current: f64, direction: i32) -> f64 {
    if direction == 0 {
        return DEFAULT_ZOOM;
    }
    if direction > 0 {
        ZOOM_STEPS
            .iter()
            .copied()
            .find(|step| *step > current + 0.0001)
            .unwrap_or(current)
    } else {
        ZOOM_STEPS
            .iter()
            .rev()
            .copied()
            .find(|step| *step < current - 0.0001)
            .unwrap_or(current)
    }
}

pub fn zoom_percent(zoom: f64) -> i32 {
    (zoom * 100.0).round() as i32
}

pub fn host_of(url: &str) -> String {
    url_host(url)
}

pub fn url_host(url: &str) -> String {
    Url::parse(url)
        .map(|parsed| parsed.host.as_str().to_string())
        .unwrap_or_default()
}

/// Quote a string for a JavaScript literal.
pub fn js_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            '<' => out.push_str("\\u003c"),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// One bookmarked address, or the active page, in the browser core.
pub struct Core {
    pub tabs: Vec<Tab>,
    pub active: Option<usize>,
    pub next_id: usize,
    pub bookmarks: Vec<Bookmark>,
    pub settings: Settings,
    pub bookmarks_bar: bool,
    /// Zoom remembered from the menu bar zoom controls; new tabs start here.
    pub zoom: f64,
    pub menu_open: bool,
    pub downloads_open: bool,
    pub closed: Vec<String>,
    pub downloads: Vec<DownloadItem>,
    pub data_dir: PathBuf,
    pub session: Session,
}

impl Core {
    pub fn new(data_dir: PathBuf) -> Self {
        let (settings, bookmarks_bar, zoom, bookmarks) = load_state(&data_dir);
        Core {
            tabs: Vec::new(),
            active: None,
            next_id: 1,
            bookmarks,
            session: Session::new_lazy(settings),
            settings,
            bookmarks_bar,
            zoom,
            menu_open: false,
            downloads_open: false,
            closed: Vec::new(),
            downloads: Vec::new(),
            data_dir,
        }
    }

    /// Record a file saved by the backend and refresh an open Downloads tab.
    pub fn record_download(&mut self, path: &Path) -> Vec<Effect> {
        let full = path.to_string_lossy().to_string();
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| full.clone());
        self.downloads.push(DownloadItem {
            name,
            path: full,
            active: true,
            interrupted: false,
            checked: false,
        });
        if self.downloads.len() > 50 {
            self.downloads.remove(0);
        }
        let mut fx = Vec::new();
        self.refresh_internal("alice:downloads", &mut fx);
        fx.push(Effect::SyncChrome);
        fx
    }

    /// Mark the matching active download as finished. The platform backend
    /// calls this when the engine reports completion or failure.
    pub fn finish_download(&mut self, path: &str) -> Vec<Effect> {
        let mut changed = false;
        for item in &mut self.downloads {
            if item.active && item.path == path {
                item.active = false;
                item.interrupted = false;
                changed = true;
                break;
            }
        }
        let mut fx = Vec::new();
        if changed {
            self.refresh_internal("alice:downloads", &mut fx);
            fx.push(Effect::SyncChrome);
        }
        fx
    }

    /// Mark the matching active download as failed or interrupted.
    pub fn fail_download(&mut self, path: &str) -> Vec<Effect> {
        let mut changed = false;
        for item in &mut self.downloads {
            if item.active && item.path == path {
                item.active = false;
                item.interrupted = true;
                changed = true;
                break;
            }
        }
        let mut fx = Vec::new();
        if changed {
            self.refresh_internal("alice:downloads", &mut fx);
            fx.push(Effect::SyncChrome);
        }
        fx
    }

    /// True while any download is in progress; colors the toolbar icon.
    pub fn downloads_active(&self) -> bool {
        self.downloads.iter().any(|item| item.active)
    }

    /// True while the toolbar download button must stay visible: a download
    /// is running or a finished one has not been opened yet.
    pub fn downloads_visible(&self) -> bool {
        self.downloads.iter().any(|item| item.active || !item.checked)
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        let id = self.active?;
        self.tabs.iter().find(|tab| tab.id == id)
    }

    fn active_index(&self) -> Option<usize> {
        let id = self.active?;
        self.tabs.iter().position(|tab| tab.id == id)
    }

    fn tab_index(&self, id: usize) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    #[cfg(test)]
    pub fn active_id(&self) -> Option<usize> {
        self.active
    }

    /// Height of the chrome web view: toolbar, optional bookmarks bar and the
    /// expanded menu panel.
    pub fn chrome_height(&self) -> i32 {
        if self.menu_open {
            MENU_H
        } else if self.downloads_open {
            DL_PANEL_H
        } else if self.bookmarks_bar && !self.bookmarks.is_empty() {
            TOOLBAR_H + BOOKS_H
        } else {
            TOOLBAR_H
        }
    }

    fn save_bookmarks(&self) {
        let _ = fs::create_dir_all(&self.data_dir);
        let _ = fs::write(self.data_dir.join("bookmarks.tsv"), format_bookmarks(&self.bookmarks));
    }

    fn save_settings(&self) {
        let _ = fs::create_dir_all(&self.data_dir);
        let _ = fs::write(
            self.data_dir.join("settings.conf"),
            format_settings_with_zoom(self.settings, self.bookmarks_bar, self.zoom),
        );
    }

    fn rebuild_session(&mut self) {
        self.session = Session::new(self.settings);
        let host = self.active_tab().map(|tab| tab.host.clone()).unwrap_or_default();
        if !host.is_empty() {
            self.session.set_top_level(&host);
        }
    }

    /// Open a fresh tab and load `target` (empty for New Tab, `alice:...` for
    /// an internal page, or an address/search).
    pub fn open_tab(&mut self, target: &str, activate: bool) -> Vec<Effect> {
        let mut fx = Vec::new();
        self.menu_open = false;
        self.downloads_open = false;
        let id = self.next_id;
        self.next_id += 1;
        let tab = Tab {
            id,
            zoom: self.zoom,
            url: String::new(),
            host: String::new(),
            title: "New Tab".to_string(),
            loading: false,
            can_back: false,
            can_forward: false,
        };
        self.tabs.push(tab);
        fx.push(Effect::AddTab(id));
        if activate || self.active.is_none() {
            self.set_active(id, &mut fx);
        }
        let tab_index = self.tab_index(id).unwrap_or(0);
        self.load_target(tab_index, target, &mut fx);
        fx.push(Effect::SyncChrome);
        fx
    }

    fn set_active(&mut self, id: usize, fx: &mut Vec<Effect>) {
        if self.tab_index(id).is_none() {
            return;
        }
        self.active = Some(id);
        fx.push(Effect::ShowTab(id));
        if let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) {
            self.session.set_top_level(&tab.host);
        }
    }

    /// Load a typed target into an existing tab: internal page, New Tab,
    /// address or DuckDuckGo search.
    fn load_target(&mut self, index: usize, target: &str, fx: &mut Vec<Effect>) {
        self.menu_open = false;
        self.downloads_open = false;
        let Some(id) = self.tabs.get(index).map(|tab| tab.id) else {
            return;
        };
        let mut target = target.trim();
        // Unknown alice: pages (for example the removed alice:history) have
        // no page body; fall back to New Tab instead of an unknown scheme.
        if !is_internal(target)
            && target.len() >= 6
            && target.as_bytes()[..6].eq_ignore_ascii_case(b"alice:")
        {
            target = "";
        }
        if target.is_empty() {
            {
                let tab = &mut self.tabs[index];
                tab.url.clear();
                tab.host.clear();
                tab.title = "New Tab".to_string();
                tab.loading = false;
                tab.can_back = false;
                tab.can_forward = false;
            }
            fx.push(Effect::LoadHtml(id, new_tab_html()));
            return;
        }
        if is_internal(target) {
            self.show_internal(index, target, fx);
            return;
        }
        let Some(resolution) = resolve(target) else {
            return;
        };
        let url = match resolution {
            Resolution::Navigate(url) => url,
            Resolution::Search { url, .. } => url,
        };
        self.navigate_url(index, &url, fx);
    }

    /// Apply the top-level policy and load `url` in the tab at `index`.
    pub fn navigate_url(&mut self, index: usize, url: &Url, fx: &mut Vec<Effect>) -> NavPolicy {
        let id = self.tabs[index].id;
        let decision = self.session.intercept(url, ResourceType::Document, None);
        if let Verdict::Block(_) = decision.verdict {
            let host = url.host.as_str().to_string();
            let original = url.to_string();
            {
                let tab = &mut self.tabs[index];
                tab.url = original;
                tab.host = host.clone();
                tab.title = "Blocked".to_string();
                tab.loading = false;
                tab.can_back = false;
                tab.can_forward = false;
            }
            fx.push(Effect::LoadHtml(id, blocked_html(&host)));
            fx.push(Effect::SyncChrome);
            return NavPolicy::Block(host);
        }
        self.session.set_top_level(decision.url.host.as_str());
        let destination = decision.url.to_string();
        let rewritten = destination != url.to_string();
        {
            let tab = &mut self.tabs[index];
            tab.url = destination.clone();
            tab.host = decision.url.host.as_str().to_string();
            tab.title = tab.host.clone();
            tab.loading = true;
        }
        fx.push(Effect::LoadUrl(id, destination.clone()));
        fx.push(Effect::SyncChrome);
        if rewritten {
            NavPolicy::Rewrite(destination)
        } else {
            NavPolicy::Allow
        }
    }

    fn show_internal(&mut self, index: usize, page: &str, fx: &mut Vec<Effect>) {
        let id = self.tabs[index].id;
        {
            let tab = &mut self.tabs[index];
            tab.url = page.to_string();
            tab.host.clear();
            tab.title = internal_title(page).to_string();
            tab.loading = false;
            tab.can_back = false;
            tab.can_forward = false;
        }
        fx.push(Effect::LoadHtml(id, self.internal_page(page)));
    }

    /// Open an internal page in the active tab (or a new tab when there is no
    /// active tab).
    fn open_internal(&mut self, page: &str, fx: &mut Vec<Effect>) {
        if let Some(index) = self.active_index() {
            self.menu_open = false;
            self.downloads_open = false;
            self.show_internal(index, page, fx);
            fx.push(Effect::SyncChrome);
        } else {
            let mut effects = self.open_tab(page, true);
            fx.append(&mut effects);
        }
    }

    /// Check a URL without loading it: used by the macOS navigation delegate.
    pub fn preview(&mut self, url: &Url) -> NavPolicy {
        let decision = self.session.intercept(url, ResourceType::Document, None);
        if let Verdict::Block(_) = decision.verdict {
            return NavPolicy::Block(url.host.as_str().to_string());
        }
        let destination = decision.url.to_string();
        if destination == url.to_string() {
            NavPolicy::Allow
        } else {
            NavPolicy::Rewrite(destination)
        }
    }

    /// Load a URL the native side saw (a clicked link or a form target) after
    /// applying policy. Returns effects for the backend.
    pub fn navigate_known(&mut self, tab_id: usize, url: &Url) -> Vec<Effect> {
        let mut fx = Vec::new();
        if let Some(index) = self.tab_index(tab_id) {
            self.navigate_url(index, url, &mut fx);
        }
        fx
    }

    fn load_external(&mut self, input: &str, new_tab: bool, fx: &mut Vec<Effect>) {
        let input = input.trim();
        if input.is_empty() {
            return;
        }
        if new_tab {
            let mut effects = self.open_tab(input, true);
            fx.append(&mut effects);
            return;
        }
        let Some(index) = self.active_index() else {
            let mut effects = self.open_tab(input, true);
            fx.append(&mut effects);
            return;
        };
        self.load_target(index, input, fx);
        fx.push(Effect::SyncChrome);
    }

    fn activate(&mut self, id: usize, fx: &mut Vec<Effect>) {
        self.menu_open = false;
        self.downloads_open = false;
        self.set_active(id, fx);
        fx.push(Effect::SyncChrome);
    }

    fn close_tab(&mut self, id: usize, fx: &mut Vec<Effect>) {
        let Some(index) = self.tab_index(id) else {
            return;
        };
        let tab = self.tabs.remove(index);
        fx.push(Effect::RemoveTab(id));
        if !tab.url.is_empty() && !tab.url.starts_with("alice:") {
            self.closed.push(tab.url.clone());
            if self.closed.len() > 24 {
                self.closed.remove(0);
            }
        }
        if self.tabs.is_empty() {
            fx.push(Effect::Quit);
            return;
        }
        if self.active == Some(id) {
            let next = self.tabs[index.min(self.tabs.len() - 1)].id;
            self.active = Some(next);
            fx.push(Effect::ShowTab(next));
        }
        fx.push(Effect::SyncChrome);
    }

    fn close_active(&mut self, fx: &mut Vec<Effect>) {
        if let Some(id) = self.active {
            self.close_tab(id, fx);
        }
    }

    fn cycle_tab(&mut self, delta: i32, fx: &mut Vec<Effect>) {
        if self.tabs.is_empty() {
            return;
        }
        let current = self.active_index().unwrap_or(0) as i32;
        let count = self.tabs.len() as i32;
        let next = (current + delta).rem_euclid(count) as usize;
        let id = self.tabs[next].id;
        self.activate(id, fx);
    }

    /// Zoom from a menu bar control (toolbar pill or main menu stepper):
    /// remembers the level for new tabs and saves it to settings.conf.
    fn zoom_control(&mut self, direction: i32, fx: &mut Vec<Effect>) {
        let before = self.active_tab().map(|tab| tab.zoom).unwrap_or(DEFAULT_ZOOM);
        self.zoom_active(direction, fx);
        let after = self.active_tab().map(|tab| tab.zoom).unwrap_or(DEFAULT_ZOOM);
        if (after - before).abs() > 0.0001 {
            self.zoom = after;
            self.save_settings();
        }
    }

    fn zoom_active(&mut self, direction: i32, fx: &mut Vec<Effect>) {
        let Some(index) = self.active_index() else {
            return;
        };
        let current = self.tabs[index].zoom;
        let target = zoom_step(current, direction);
        if (target - current).abs() < 0.0001 {
            return;
        }
        self.tabs[index].zoom = target;
        let id = self.tabs[index].id;
        fx.push(Effect::Zoom(id, target));
        fx.push(Effect::SyncChrome);
    }

    pub fn page_is_bookmarked(&self) -> bool {
        let Some(tab) = self.active_tab() else {
            return false;
        };
        is_web(&tab.url) && self.bookmarks.iter().any(|bookmark| bookmark.url == tab.url)
    }

    fn toggle_bookmark(&mut self, fx: &mut Vec<Effect>) {
        let Some(tab) = self.active_tab().cloned() else {
            return;
        };
        if !is_web(&tab.url) {
            return;
        }
        if let Some(position) = self
            .bookmarks
            .iter()
            .position(|bookmark| bookmark.url == tab.url)
        {
            self.bookmarks.remove(position);
        } else {
            let title = if tab.title.trim().is_empty() || tab.title == tab.host || tab.title == "New Tab" {
                tab.url.clone()
            } else {
                tab.title.clone()
            };
            self.bookmarks.push(Bookmark {
                title,
                url: tab.url.clone(),
            });
        }
        self.save_bookmarks();
        fx.push(Effect::SyncChrome);
    }

    fn reorder_bookmarks(&mut self, from: usize, to: usize, fx: &mut Vec<Effect>) {
        if from >= self.bookmarks.len() || to >= self.bookmarks.len() || from == to {
            return;
        }
        let bookmark = self.bookmarks.remove(from);
        self.bookmarks.insert(to, bookmark);
        self.save_bookmarks();
        fx.push(Effect::SyncChrome);
    }

    fn reload_active(&mut self, fx: &mut Vec<Effect>) {
        let Some(index) = self.active_index() else {
            return;
        };
        let tab = &self.tabs[index];
        let id = tab.id;
        if tab.url.starts_with("alice:") {
            let page = tab.url.clone();
            self.show_internal(index, &page, fx);
            fx.push(Effect::SyncChrome);
        } else if tab.url.is_empty() {
            fx.push(Effect::LoadHtml(id, new_tab_html()));
        } else {
            fx.push(Effect::Reload(id));
        }
    }

    /// Return to New Tab after the last tab closes.
    #[cfg(test)]
    pub fn new_window_page(&mut self) -> Vec<Effect> {
        self.open_tab("", true)
    }

    pub fn handle(&mut self, message: &str) -> Vec<Effect> {
        let mut fx = Vec::new();
        let (cmd, arg) = match message.split_once(':') {
            Some((cmd, arg)) => (cmd, arg),
            None => (message, ""),
        };
        match cmd {
            "ready" => fx.push(Effect::SyncChrome),
            "menu" => {
                self.menu_open = arg == "1";
                if self.menu_open {
                    self.downloads_open = false;
                }
                fx.push(Effect::SyncChrome);
            }
            "dlpanel" => {
                self.downloads_open = arg == "1";
                if self.downloads_open {
                    self.menu_open = false;
                }
                fx.push(Effect::SyncChrome);
            }
            "newtab" => {
                let mut effects = self.open_tab("", true);
                fx.append(&mut effects);
            }
            "opennew" => self.load_external(arg, true, &mut fx),
            "open" => self.load_external(arg, false, &mut fx),
            "address" => self.load_external(arg, false, &mut fx),
            "select" => {
                if let Ok(id) = arg.parse::<usize>() {
                    self.activate(id, &mut fx);
                }
            }
            "close" => {
                if let Ok(id) = arg.parse::<usize>() {
                    self.close_tab(id, &mut fx);
                }
            }
            "back" | "forward" => {
                if let Some(tab) = self.active_tab() {
                    let id = tab.id;
                    fx.push(if cmd == "back" {
                        Effect::Back(id)
                    } else {
                        Effect::Forward(id)
                    });
                }
            }
            "reload" => self.reload_active(&mut fx),
            "stop" => {
                if let Some(tab) = self.active_tab() {
                    fx.push(Effect::Stop(tab.id));
                }
            }
            "star" => self.toggle_bookmark(&mut fx),
            "zoom" => {
                let direction = arg.parse::<i32>().unwrap_or(0);
                self.zoom_control(direction, &mut fx);
            }
            "reorder" => {
                let mut parts = arg.split(':');
                if let (Some(from), Some(to)) = (parts.next(), parts.next()) {
                    if let (Ok(from), Ok(to)) = (from.parse::<usize>(), to.parse::<usize>()) {
                        self.reorder_bookmarks(from, to, &mut fx);
                    }
                }
            }
            "item" => self.menu_item(arg, &mut fx),
            "cmd" => self.shortcut(arg, &mut fx),
            "internal" => self.internal_command(arg, &mut fx),
            "bm" => self.bookmark_command(arg, &mut fx),
            "dl" => self.download_command(arg, &mut fx),
            _ => {}
        }
        fx
    }

    fn menu_item(&mut self, item: &str, fx: &mut Vec<Effect>) {
        self.menu_open = false;
        self.downloads_open = false;
        match item {
            "newtab" => {
                let mut effects = self.open_tab("", true);
                fx.append(&mut effects);
            }
            "find" => {
                if let Some(tab) = self.active_tab() {
                    fx.push(Effect::Find(tab.id));
                }
                fx.push(Effect::SyncChrome);
            }
            "bookmark" => self.toggle_bookmark(fx),
            "bookmarks" => self.open_internal("alice:bookmarks", fx),
            "downloads" => self.open_internal("alice:downloads", fx),
            "settings" => self.open_internal("alice:settings", fx),
            "zoom-" => self.zoom_control(-1, fx),
            "zoom0" => self.zoom_control(0, fx),
            "zoom+" => self.zoom_control(1, fx),
            "toggle-ads" => self.toggle_setting("block_ads", fx),
            "toggle-https" => self.toggle_setting("https_upgrade", fx),
            "toggle-trackers" => self.toggle_setting("strip_trackers", fx),
            "toggle-bar" => self.toggle_setting("bookmarks_bar", fx),
            "quit" => fx.push(Effect::Quit),
            _ => fx.push(Effect::SyncChrome),
        }
    }

    fn shortcut(&mut self, name: &str, fx: &mut Vec<Effect>) {
        match name {
            "newtab" => {
                let mut effects = self.open_tab("", true);
                fx.append(&mut effects);
            }
            "closetab" => self.close_active(fx),
            "reopen" => {
                if let Some(url) = self.closed.pop() {
                    let mut effects = self.open_tab(&url, true);
                    fx.append(&mut effects);
                }
            }
            "focus" => fx.push(Effect::FocusAddress),
            "reload" => self.reload_active(fx),
            "star" => self.toggle_bookmark(fx),
            "find" => {
                if let Some(tab) = self.active_tab() {
                    fx.push(Effect::Find(tab.id));
                }
            }
            "downloads" => self.open_internal("alice:downloads", fx),
            "bookmarks" => self.open_internal("alice:bookmarks", fx),
            "bar" => self.toggle_setting("bookmarks_bar", fx),
            "zoomin" => self.zoom_active(1, fx),
            "zoomout" => self.zoom_active(-1, fx),
            "zoomreset" => self.zoom_active(0, fx),
            "nexttab" => self.cycle_tab(1, fx),
            "prevtab" => self.cycle_tab(-1, fx),
            "back" | "forward" => {
                if let Some(tab) = self.active_tab() {
                    let id = tab.id;
                    fx.push(if name == "back" { Effect::Back(id) } else { Effect::Forward(id) });
                }
            }
            _ => {
                // Ctrl+1..8 pick that tab (clamped to the last tab), Ctrl+9
                // always picks the last tab, as on Windows.
                if let Some(digit) = name.strip_prefix("selecttab:") {
                    if let Ok(number) = digit.parse::<usize>() {
                        if !self.tabs.is_empty() && number >= 1 {
                            let index = if number == 9 {
                                self.tabs.len() - 1
                            } else {
                                (number - 1).min(self.tabs.len() - 1)
                            };
                            let id = self.tabs[index].id;
                            self.activate(id, fx);
                        }
                    }
                }
            }
        }
    }

    fn toggle_setting(&mut self, key: &str, fx: &mut Vec<Effect>) {
        match key {
            "block_ads" => self.settings.block_ads = !self.settings.block_ads,
            "cosmetic_css" => self.settings.cosmetic_css = !self.settings.cosmetic_css,
            "https_upgrade" => self.settings.https_upgrade = !self.settings.https_upgrade,
            "strip_trackers" => self.settings.strip_trackers = !self.settings.strip_trackers,
            "strict_referrer" => self.settings.strict_referrer = !self.settings.strict_referrer,
            "ephemeral" => self.settings.ephemeral = !self.settings.ephemeral,
            "bookmarks_bar" => {
                self.bookmarks_bar = !self.bookmarks_bar;
                self.save_settings();
                self.refresh_settings_tab(fx);
                fx.push(Effect::SyncChrome);
                return;
            }
            _ => return,
        }
        self.save_settings();
        self.rebuild_session();
        self.refresh_settings_tab(fx);
        fx.push(Effect::SyncChrome);
    }

    fn refresh_settings_tab(&mut self, fx: &mut Vec<Effect>) {
        if let Some(index) = self.active_index() {
            let tab = &self.tabs[index];
            if tab.url.starts_with("alice:settings") {
                let id = tab.id;
                fx.push(Effect::LoadHtml(id, self.internal_page("alice:settings")));
            }
        }
    }

    fn internal_command(&mut self, query: &str, fx: &mut Vec<Effect>) {
        let (path, rest) = match query.split_once('?') {
            Some((path, rest)) => (path, rest),
            None => (query, ""),
        };
        let (key, value) = rest.split_once('=').unwrap_or((rest, ""));
        match (path, key, value) {
            ("settings", "toggle", name) => self.toggle_setting(name, fx),
            ("settings", "clear", "cache") => {
                self.session.wipe();
                self.refresh_settings_tab(fx);
                fx.push(Effect::SyncChrome);
            }
            ("downloads", "action", "folder") | ("downloads", "folder", _) => {
                self.downloads_open = false;
                let dir = download_dir();
                let _ = fs::create_dir_all(&dir);
                fx.push(Effect::OpenExternal(dir.to_string_lossy().to_string()));
                fx.push(Effect::SyncChrome);
            }
            ("downloads", "action", "refresh") | ("downloads", "refresh", _) => {
                self.refresh_internal("alice:downloads", fx);
            }
            ("downloads", "action", "clear") | ("downloads", "clear", _) => {
                self.downloads.clear();
                self.downloads_open = false;
                self.refresh_internal("alice:downloads", fx);
                fx.push(Effect::SyncChrome);
            }
            ("bookmarks", "delete", position) => {
                if let Ok(position) = position.parse::<usize>() {
                    if position < self.bookmarks.len() {
                        self.bookmarks.remove(position);
                        self.save_bookmarks();
                        self.refresh_internal("alice:bookmarks", fx);
                        fx.push(Effect::SyncChrome);
                    }
                }
            }
            _ => {}
        }
    }

    fn refresh_internal(&mut self, page: &str, fx: &mut Vec<Effect>) {
        if let Some(index) = self.active_index() {
            let tab = &self.tabs[index];
            if tab.url.starts_with(page) {
                let id = tab.id;
                fx.push(Effect::LoadHtml(id, self.internal_page(page)));
            }
        }
    }

    fn bookmark_command(&mut self, arg: &str, fx: &mut Vec<Effect>) {
        // `bm:save:<index>:<title>:<url>` comes from the bar editor. Both
        // fields are percent-encoded by the chrome page, so tabs, colons and
        // other separators survive the plain text message channel.
        if let Some(rest) = arg.strip_prefix("save:") {
            let mut parts = rest.splitn(3, ':');
            let (Some(index), Some(encoded_title), Some(encoded_url)) =
                (parts.next(), parts.next(), parts.next())
            else {
                return;
            };
            let Ok(position) = index.parse::<usize>() else {
                return;
            };
            if position >= self.bookmarks.len() {
                return;
            }
            let title: String = clean_field(&decode_uri(encoded_title)).chars().take(300).collect();
            let raw_url = decode_uri(encoded_url);
            if let Some(url) = normalize_bookmark_url(&raw_url) {
                self.bookmarks[position] = Bookmark { title, url };
                self.save_bookmarks();
                self.refresh_internal("alice:bookmarks", fx);
                fx.push(Effect::SyncChrome);
            }
            return;
        }
        let mut parts = arg.splitn(2, ':');
        let action = parts.next().unwrap_or("");
        let value = parts.next().unwrap_or("");
        let Ok(position) = value.parse::<usize>() else {
            return;
        };
        if position >= self.bookmarks.len() {
            return;
        }
        match action {
            "delete" => {
                self.bookmarks.remove(position);
                self.save_bookmarks();
                self.refresh_internal("alice:bookmarks", fx);
                fx.push(Effect::SyncChrome);
            }
            "open" => {
                let url = self.bookmarks[position].url.clone();
                self.load_external(&url, false, fx);
            }
            _ => {}
        }
    }

    fn download_command(&mut self, arg: &str, fx: &mut Vec<Effect>) {
        match arg {
            "folder" => {
                self.downloads_open = false;
                let dir = download_dir();
                let _ = fs::create_dir_all(&dir);
                fx.push(Effect::OpenExternal(dir.to_string_lossy().to_string()));
                fx.push(Effect::SyncChrome);
            }
            "refresh" => self.refresh_internal("alice:downloads", fx),
            "clear" => {
                self.downloads.clear();
                self.downloads_open = false;
                self.refresh_internal("alice:downloads", fx);
                fx.push(Effect::SyncChrome);
            }
            _ => {
                if let Some(value) = arg.strip_prefix("reveal:") {
                    if let Ok(index) = value.parse::<usize>() {
                        if let Some(item) = self.downloads.get(index) {
                            if !item.active {
                                let folder = std::path::Path::new(&item.path)
                                    .parent()
                                    .map(|path| path.to_string_lossy().to_string())
                                    .unwrap_or_else(|| item.path.clone());
                                self.downloads_open = false;
                                fx.push(Effect::OpenExternal(folder));
                                fx.push(Effect::SyncChrome);
                            }
                        }
                    }
                    return;
                }
                if let Some(value) = arg.strip_prefix("dismiss:") {
                    if let Ok(index) = value.parse::<usize>() {
                        if self.downloads.get(index).is_some_and(|item| !item.active) {
                            self.downloads.remove(index);
                            self.downloads_open = false;
                            self.refresh_internal("alice:downloads", fx);
                            fx.push(Effect::SyncChrome);
                        }
                    }
                    return;
                }
                if let Some(value) = arg.strip_prefix("open:") {
                    if let Ok(index) = value.parse::<usize>() {
                        let path = if let Some(item) = self.downloads.get_mut(index) {
                            if item.active {
                                // Not complete yet: no open, no check.
                                None
                            } else {
                                item.checked = true;
                                Some(item.path.clone())
                            }
                        } else {
                            None
                        };
                        if let Some(path) = path {
                            self.downloads_open = false;
                            fx.push(Effect::OpenExternal(path));
                            self.refresh_internal("alice:downloads", fx);
                            fx.push(Effect::SyncChrome);
                        }
                    }
                }
            }
        }
    }

    /// Called by the backend when a content view commits a navigation.
    pub fn page_started(&mut self, tab_id: usize, url: &str) -> Vec<Effect> {
        let mut fx = Vec::new();
        let Some(index) = self.tab_index(tab_id) else {
            return fx;
        };
        if !is_web(url) {
            return fx;
        }
        {
            let tab = &mut self.tabs[index];
            tab.url = url.to_string();
            tab.host = host_of(url);
            tab.loading = true;
        }
        fx.push(Effect::SyncChrome);
        fx
    }

    /// Called by the backend when a content view finishes a navigation.
    pub fn page_finished(
        &mut self,
        tab_id: usize,
        url: &str,
        title: &str,
        can_back: bool,
        can_forward: bool,
    ) -> Vec<Effect> {
        let mut fx = Vec::new();
        let Some(index) = self.tab_index(tab_id) else {
            return fx;
        };
        let internal = {
            let tab = &self.tabs[index];
            tab.url.starts_with("alice:")
        };
        if !internal && is_web(url) {
            let tab = &mut self.tabs[index];
            tab.url = url.to_string();
            tab.host = host_of(url);
            tab.title = if title.trim().is_empty() {
                tab.host.clone()
            } else {
                title.trim().to_string()
            };
            tab.loading = false;
            tab.can_back = can_back;
            tab.can_forward = can_forward;
            self.session.set_top_level(&tab.host);
            if self.settings.cosmetic_css {
                let css = self.session.cosmetic_css_for(&tab.host);
                if !css.is_empty() {
                    fx.push(Effect::InjectCss(tab.id, css));
                }
            }
        } else {
            let tab = &mut self.tabs[index];
            tab.loading = false;
            tab.can_back = can_back;
            tab.can_forward = can_forward;
        }
        fx.push(Effect::SyncChrome);
        fx
    }

    /// Called by the backend when a content view reports a new title or URL.
    #[allow(dead_code)]
    pub fn page_title(&mut self, tab_id: usize, title: &str) -> Vec<Effect> {
        let mut fx = Vec::new();
        let Some(index) = self.tab_index(tab_id) else {
            return fx;
        };
        {
            let tab = &mut self.tabs[index];
            if tab.url.starts_with("alice:") {
                return fx;
            }
            if title.trim().is_empty() {
                return fx;
            }
            if tab.title != title {
                tab.title = title.trim().to_string();
            }
        }
        fx.push(Effect::SyncChrome);
        fx
    }

    /// State pushed to the Chrome UI as JSON.
    pub fn chrome_json(&self) -> String {
        let mut out = String::from("{");
        match self.active_tab() {
            Some(tab) => {
                out.push_str(&format!(
                    "\"url\":{},\"title\":{},\"zoom\":{},\"loading\":{},\"canBack\":{},\"canForward\":{},",
                    js_string(&tab.url),
                    js_string(&tab.title),
                    zoom_percent(tab.zoom),
                    tab.loading,
                    tab.can_back,
                    tab.can_forward
                ));
            }
            None => out.push_str("\"url\":\"\",\"title\":\"Alice\",\"zoom\":90,\"loading\":false,\"canBack\":false,\"canForward\":false,"),
        }
        out.push_str(&format!(
            "\"bookmarked\":{},\"bookmarksBar\":{},\"menuOpen\":{},\"menuHeight\":{},\"downloadsOpen\":{},\"toggles\":{{\"ads\":{},\"https\":{},\"trackers\":{}}},\"tabs\":[",
            self.page_is_bookmarked(),
            self.bookmarks_bar,
            self.menu_open,
            self.chrome_height(),
            self.downloads_open,
            self.settings.block_ads,
            self.settings.https_upgrade,
            self.settings.strip_trackers
        ));
        for (index, tab) in self.tabs.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            let title = if tab.title.trim().is_empty() {
                "New Tab"
            } else {
                tab.title.as_str()
            };
            out.push_str(&format!(
                "{{\"id\":{},\"title\":{},\"active\":{}}}",
                tab.id,
                js_string(title),
                self.active == Some(tab.id)
            ));
        }
        out.push_str("],\"bookmarks\":[");
        for (index, bookmark) in self.bookmarks.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            let title = if bookmark.title.trim().is_empty() {
                let host = url_host(&bookmark.url);
                if host.is_empty() {
                    bookmark.url.clone()
                } else {
                    host
                }
            } else {
                bookmark.title.trim().to_string()
            };
            out.push_str(&format!(
                "{{\"title\":{},\"url\":{},\"host\":{}}}",
                js_string(&title),
                js_string(&bookmark.url),
                js_string(&url_host(&bookmark.url)),
            ));
        }
        out.push_str(&format!(
            "],\"downloadsVisible\":{},\"downloadsActive\":{},\"downloads\":[",
            self.downloads_visible(),
            self.downloads_active()
        ));
        for (index, item) in self.downloads.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            let status = if item.active {
                "active"
            } else if item.interrupted {
                "interrupted"
            } else if item.checked {
                "opened"
            } else {
                "done"
            };
            out.push_str(&format!(
                "{{\"index\":{},\"name\":{},\"status\":{}}}",
                index,
                js_string(&item.name),
                js_string(status)
            ));
        }
        out.push_str("]}");
        out
    }

    fn internal_page(&mut self, page: &str) -> String {
        match page {
            "alice:bookmarks" => self.bookmarks_page(),
            "alice:downloads" => self.downloads_page(),
            "alice:settings" => self.settings_page(),
            _ => page_shell("Alice", "<p class=\"empty\">Unknown page.</p>"),
        }
    }

    fn bookmarks_page(&self) -> String {
        if self.bookmarks.is_empty() {
            return page_shell(
                "Bookmarks",
                "<div class=\"empty\">No bookmarks yet. Press the star or Ctrl+D to add one.</div>",
            );
        }
        let mut list = String::new();
        for (index, bookmark) in self.bookmarks.iter().enumerate() {
            let label = if bookmark.title.trim().is_empty() {
                let host = url_host(&bookmark.url);
                if host.is_empty() {
                    bookmark.url.clone()
                } else {
                    host
                }
            } else {
                bookmark.title.trim().to_string()
            };
            let raw_title = if bookmark.title.trim().is_empty() { "" } else { bookmark.title.trim() };
            list.push_str(&format!(
                "<div class=\"item\"><button class=\"link\" data-cmd=\"bm:open:{index}\">{label}</button><span class=\"u\">{url}</span><button class=\"mini\" type=\"button\" data-edit=\"{index}\">Edit</button><button class=\"mini\" data-cmd=\"bm:delete:{index}\">Delete</button></div><form class=\"editform\" data-save=\"{index}\" hidden><input name=\"title\" value=\"{title_attr}\" placeholder=\"Name\" aria-label=\"Bookmark name\"><input name=\"url\" value=\"{url_attr}\" placeholder=\"https://example.com\" aria-label=\"Bookmark address\"><button class=\"mini\" type=\"submit\">Save</button><button class=\"mini\" type=\"button\" data-cancel>Cancel</button></form>",
                label = escape_html(&label),
                url = escape_html(&bookmark.url),
                title_attr = escape_html(raw_title),
                url_attr = escape_html(&bookmark.url),
            ));
        }
        page_shell(
            "Bookmarks",
            &format!("<div class=\"list\">{list}</div>"),
        )
    }

    fn downloads_page(&self) -> String {
        let folder = "<button class=\"mini\" data-cmd=\"dl:folder\">Open Downloads folder</button>";
        if !self.downloads.is_empty() {
            let mut list = String::new();
            for (index, item) in self.downloads.iter().enumerate().rev() {
                let badge = if item.active {
                    "<span class=\"dl-state active\">Downloading</span>"
                } else if item.interrupted {
                    "<span class=\"dl-state interrupted\">Interrupted</span>"
                } else if !item.checked {
                    "<span class=\"dl-state\">New</span>"
                } else {
                    ""
                };
                // A running transfer is not clickable yet, so it cannot be
                // opened or checked before the file is complete.
                let name = if item.active || item.interrupted {
                    format!("<span class=\"link\">{}</span>", escape_html(&item.name))
                } else {
                    format!(
                        "<button class=\"link\" data-cmd=\"dl:open:{index}\">{}</button>",
                        escape_html(&item.name)
                    )
                };
                let size = fs::metadata(&item.path).ok().map(|meta| meta.len()).unwrap_or(0);
                let meta = if item.active {
                    "<span class=\"dl-sub\">In progress</span>".to_string()
                } else if item.interrupted {
                    if size > 0 {
                        format!("<span class=\"dl-sub\">{}</span>", human_size(size))
                    } else {
                        String::new()
                    }
                } else {
                    format!("<span class=\"dl-sub\">Done \u{b7} {}</span>", human_size(size))
                };
                let bar = if item.active {
                    "<div class=\"dlbar\"><i></i></div>"
                } else {
                    ""
                };
                let mut actions = String::new();
                if !item.active {
                    if item.interrupted && size == 0 {
                        // No partial file to show.
                    } else if std::path::Path::new(&item.path).is_file() {
                        actions.push_str(&format!(
                            "<button class=\"mini\" data-cmd=\"dl:reveal:{index}\">Show in folder</button>"
                        ));
                    }
                    actions.push_str(&format!(
                        "<button class=\"mini\" data-cmd=\"dl:dismiss:{index}\">Dismiss</button>"
                    ));
                }
                list.push_str(&format!(
                    "<div class=\"item dl-item\"><div class=\"dlmain\">{name}{badge}{meta}<span class=\"u\">{}</span>{bar}</div><div class=\"dlacts\">{actions}</div></div>",
                    escape_html(&item.path),
                ));
            }
            let clear = "<button class=\"mini\" data-cmd=\"dl:clear\">Clear list</button>";
            return page_shell(
                "Downloads",
                &format!("<div class=\"list\">{list}</div><div class=\"actions\">{folder}{clear}</div>"),
            );
        }
        let files = recent_downloads(&download_dir());
        if files.is_empty() {
            return page_shell(
                "Downloads",
                &format!("<div class=\"empty\">No downloads yet.</div><div class=\"actions\">{folder}</div>"),
            );
        }
        let mut list = String::new();
        for file in &files {
            list.push_str(&format!(
                "<div class=\"item\"><span class=\"link\">{}</span><span class=\"u\">{}</span></div>",
                escape_html(&file.name),
                escape_html(&file.path),
            ));
        }
        page_shell(
            "Downloads",
            &format!("<div class=\"list\">{list}</div><div class=\"actions\">{folder}</div>"),
        )
    }

    fn settings_page(&self) -> String {
        let stats = self.session.filter_stats();
        let counters = self.session.stats();
        let toggle = |label: &str, key: &str, on: bool| {
            format!(
                "<button class=\"row\" data-cmd=\"internal:settings?toggle={key}\"><span class=\"label\">{}</span><span class=\"switch{}\"><i></i></span></button>",
                escape_html(label),
                if on { " on" } else { "" }
            )
        };
        let body = format!(
            "<h2>Protection</h2><div class=\"rows\">{}{}{}{}{}{}</div>\
             <h2>Browser</h2><div class=\"rows\">{}</div>\
             <h2>Session</h2><div class=\"stats\"><div class=\"stat\"><span>Host rules</span><span class=\"v\">{}</span></div><div class=\"stat\"><span>Site rules</span><span class=\"v\">{}</span></div><div class=\"stat\"><span>Blocked</span><span class=\"v\">{}</span></div><div class=\"stat\"><span>Requests</span><span class=\"v\">{}</span></div></div>\
             <div class=\"actions\"><button class=\"mini\" data-cmd=\"internal:settings?clear=cache\">Wipe session cache</button></div>",
            toggle("Block ads & trackers", "block_ads", self.settings.block_ads),
            toggle("Hide cookie notices", "cosmetic_css", self.settings.cosmetic_css),
            toggle("Upgrade links to HTTPS", "https_upgrade", self.settings.https_upgrade),
            toggle("Strip tracking parameters", "strip_trackers", self.settings.strip_trackers),
            toggle("Withhold cross-site referrers", "strict_referrer", self.settings.strict_referrer),
            toggle("Erase session data", "ephemeral", self.settings.ephemeral),
            toggle("Bookmarks bar", "bookmarks_bar", self.bookmarks_bar),
            stats.rules,
            stats.site_cosmetic,
            counters.blocked,
            counters.requests,
        );
        page_shell("Settings", &body)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentFile {
    pub name: String,
    pub path: String,
}

/// Short human-readable file size (B, KB, MB, GB, TB).
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Newest files in the downloads folder, capped at 30.
pub fn recent_downloads(dir: &Path) -> Vec<RecentFile> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(u64, RecentFile)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let modified = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        files.push((
            modified,
            RecentFile {
                name,
                path: path.to_string_lossy().to_string(),
            },
        ));
    }
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    files.truncate(30);
    files.into_iter().map(|(_, file)| file).collect()
}

fn load_state(dir: &Path) -> (Settings, bool, f64, Vec<Bookmark>) {
    let settings_text = fs::read_to_string(dir.join("settings.conf")).unwrap_or_default();
    let (settings, bookmarks_bar) = parse_settings(&settings_text);
    let zoom = parse_remembered_zoom(&settings_text);
    let bookmarks_text = fs::read_to_string(dir.join("bookmarks.tsv")).unwrap_or_default();
    (settings, bookmarks_bar, zoom, parse_bookmarks(&bookmarks_text))
}

pub fn is_web(url: &str) -> bool {
    Url::parse(url)
        .map(|parsed| parsed.scheme == "http" || parsed.scheme == "https")
        .unwrap_or(false)
}

fn internal_title(page: &str) -> &'static str {
    match page {
        "alice:bookmarks" => "Bookmarks",
        "alice:downloads" => "Downloads",
        "alice:settings" => "Settings",
        _ => "Alice",
    }
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Decode a string produced by JavaScript `encodeURIComponent`.
pub fn decode_uri(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let high = (bytes[index + 1] as char).to_digit(16);
            let low = (bytes[index + 2] as char).to_digit(16);
            if let (Some(high), Some(low)) = (high, low) {
                out.push((high * 16 + low) as u8);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Normalize a typed bookmark address the same way the Windows dialog does:
/// bare hosts become HTTPS URLs; search phrases and non-web schemes are rejected.
pub fn normalize_bookmark_url(input: &str) -> Option<String> {
    let text = input.trim();
    if text.is_empty() {
        return None;
    }
    match resolve(text)? {
        Resolution::Navigate(url) if url.scheme == "http" || url.scheme == "https" => {
            Some(url.to_string())
        }
        _ => None,
    }
}

/// Most rules the bundled hosts make per WebKit content-blocker list. Smaller
/// lists compile in parallel, keep memory lower, and fit the 50,000-rule cap
/// of older WebKit versions.
#[allow(dead_code)]
pub const BLOCKER_RULES_PER_LIST: usize = 34_000;

/// Turn the shared host filter text (`||host^` lines) into WebKit content
/// blocker rule lists. Subdomain entries covered by a listed parent are
/// dropped because the rule regex matches subdomains too. Every rule blocks
/// requests to its host at network level: the same set Windows refuses.
#[allow(dead_code)]
pub fn content_blocker_lists(source: &str) -> Vec<String> {
    content_blocker_lists_with(source, BLOCKER_RULES_PER_LIST)
}

fn content_blocker_lists_with(source: &str, per_list: usize) -> Vec<String> {
    let per_list = per_list.max(1);
    let mut hosts: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for line in source.lines() {
        let line = line.trim();
        let Some(host) = line.strip_prefix("||").and_then(|rest| rest.strip_suffix('^')) else {
            continue;
        };
        let host = host.to_ascii_lowercase();
        let valid = host.len() >= 3
            && host.len() <= 253
            && host.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-' || b == b'_'
            });
        if valid && seen.insert(host.clone()) {
            hosts.push(host);
        }
    }
    let kept: Vec<&str> = hosts
        .iter()
        .filter(|host| {
            let mut at = host.find('.');
            while let Some(index) = at {
                if seen.contains(&host[index + 1..]) {
                    return false;
                }
                at = host[index + 1..].find('.').map(|next| index + 1 + next);
            }
            true
        })
        .map(String::as_str)
        .collect();
    let mut lists = Vec::new();
    for chunk in kept.chunks(per_list) {
        let mut json = String::with_capacity(chunk.len() * 110 + 2);
        json.push('[');
        for (position, host) in chunk.iter().enumerate() {
            if position > 0 {
                json.push(',');
            }
            json.push_str("{\"trigger\":{\"url-filter\":\"^[^:]+://+([^:/]+\\\\.)?");
            for ch in host.chars() {
                if ch == '.' {
                    json.push_str("\\\\.");
                } else {
                    json.push(ch);
                }
            }
            // Non-page loads only (images, scripts, styles, frames, XHR/fetch,
            // sockets, media and pings). Top-level pages stay under the page
            // policy, as on Windows, where explicit navigations are allowed
            // unless the host is telemetry.
            json.push_str("[/:]\",\"resource-type\":[\"image\",\"style-sheet\",\"script\",\"font\",\"raw\",\"svg-document\",\"media\",\"popup\",\"ping\",\"fetch\",\"websocket\",\"other\"],\"action\":{\"type\":\"block\"}}");
        }
        json.push(']');
        lists.push(json);
    }
    lists
}

/// Bundled host rules as content-blocker lists for the Linux and macOS backends.
#[cfg(unix)]
pub fn bundled_content_blocker() -> Vec<String> {
    content_blocker_lists(alice_core::blocker_source())
}

/// Stable content-based identifier for one blocker list, shared by the Linux
/// and macOS stores. A changed host list gets a new identifier, so a stale
/// compiled list is never loaded by mistake.
pub fn content_blocker_identifier(index: usize, json: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in json.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("alice-hosts-{hash:016x}-{index}")
}

const ALICE_MARK: &str = r#"<svg viewBox="4 6 22 22" aria-hidden="true"><path d="M6 25c1.4-9.4 6.4-15 11.4-15 3.4 0 5.4 2.3 5.4 5.6 0 4.8-3.9 9-8.8 9" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"/><circle cx="22.6" cy="9.2" r="1.8" fill="currentColor"/></svg>"#;

/// The browser chrome (toolbar, tabs, bookmarks bar, menu) rendered in its own
/// web view. Shared by the Linux and macOS backends.
pub const CHROME_HTML: &str = include_str!("gui/chrome.html");

/// Small injected helper for content pages: click routing, keyboard shortcuts
/// on Linux, viewport size reports and the bridge used by internal pages.
pub fn bridge_script(keys_enabled: bool) -> String {
    let keys = if keys_enabled {
        r#"
  window.addEventListener('keydown', (e) => {
    if (e.altKey && !e.ctrlKey && !e.metaKey && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) {
      e.preventDefault();
      post('cmd:' + (e.key === 'ArrowLeft' ? 'back' : 'forward'));
      return;
    }
    if (e.key === 'F5' && !e.ctrlKey && !e.metaKey && !e.altKey) {
      e.preventDefault();
      post('cmd:reload');
      return;
    }
    if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
    const k = (e.key || '').toLowerCase();
    let cmd = '';
    if (k === 't' && e.shiftKey) cmd = 'reopen';
    else if (k === 't') cmd = 'newtab';
    else if (k === 'w') cmd = 'closetab';
    else if (k === 'l' || k === 'k') cmd = 'focus';
    else if (k === 'r') cmd = 'reload';
    else if (k === 'd') cmd = 'star';
    else if (k === 'f') cmd = 'find';
    else if (k === 'j') cmd = 'downloads';
    else if (k === 'o' && e.shiftKey) cmd = 'bookmarks';
    else if (k === 'b' && e.shiftKey) cmd = 'bar';
    else if (k === '=' || k === '+') cmd = 'zoomin';
    else if (k === '-' || k === '_') cmd = 'zoomout';
    else if (k === '0') cmd = 'zoomreset';
    else if (k === 'tab') cmd = e.shiftKey ? 'prevtab' : 'nexttab';
    else if (k === 'pageup') cmd = 'prevtab';
    else if (k === 'pagedown') cmd = 'nexttab';
    else if (k >= '1' && k <= '9') cmd = 'selecttab:' + k;
    if (cmd) { e.preventDefault(); post('cmd:' + cmd); }
  }, true);
"#
    } else {
        ""
    };
    format!(
        r#"(function(){{
  if (window.__aliceBridge) return;
  window.__aliceBridge = 1;
  const post = (m) => {{ try {{ window.webkit.messageHandlers.alice.postMessage(m); }} catch (_) {{}} }};
  window.__alicePost = post;
  window.addEventListener('click', (e) => {{
    const a = e.target && e.target.closest ? e.target.closest('a[href]') : null;
    if (!a) return;
    const href = a.getAttribute('href') || '';
    if (/^https?:/i.test(href) && e.button === 0 && !e.ctrlKey && !e.metaKey && !e.shiftKey && !e.altKey) {{
      e.preventDefault();
      post((a.target === '_blank' ? 'opennew:' : 'open:') + href);
    }}
  }}, true);{keys}
  const sendSize = () => post('size:' + window.innerWidth + ',' + window.innerHeight);
  window.addEventListener('resize', sendSize);
  window.addEventListener('load', sendSize);
  sendSize();
}})();"#
    )
}

/// Inject the cosmetic stylesheet for a host.
#[allow(dead_code)]
pub fn cosmetic_script(css: &str) -> String {
    format!(
        "(()=>{{const s=document.createElement('style');s.textContent={};document.documentElement.appendChild(s);}})()",
        js_string(css)
    )
}

pub const FIND_SCRIPT: &str = r#"
(() => {
  const existing = window.__aliceFind;
  if (existing) { existing.open(); return; }
  const host = document.createElement('div');
  host.id = 'alice-find-root';
  host.style.cssText = 'position:fixed;top:14px;right:18px;z-index:2147483647';
  const shadow = host.attachShadow({ mode: 'closed' });
  const css = `
    :host{all:initial;color-scheme:dark}
    .bar{display:flex;align-items:center;gap:5px;padding:6px 6px 6px 12px;border-radius:16px;background:rgba(20,21,27,.96);
      border:1px solid rgba(255,255,255,.13);color:#f4f4f7;font:100 13px 'Segoe UI',system-ui,sans-serif;
      box-shadow:0 18px 46px -20px rgba(0,0,0,.82);max-width:calc(100vw - 36px)}
    input{width:210px;min-width:80px;background:rgba(255,255,255,.06);border:1px solid transparent;border-radius:999px;
      color:inherit;font:inherit;padding:6px 12px;outline:none}
    input:focus{border-color:rgba(154,164,255,.65);background:rgba(255,255,255,.09)}
    .count{min-width:40px;text-align:center;color:#c2c5d0;font-variant-numeric:tabular-nums;font-size:11px}
    button{border:0;width:26px;height:26px;border-radius:50%;background:transparent;color:#c2c5d0;cursor:pointer;font:100 15px system-ui}
    button:hover{background:rgba(255,255,255,.12);color:#fff}
  `;
  try { const sheet = new CSSStyleSheet(); sheet.replaceSync(css); shadow.adoptedStyleSheets = [sheet]; }
  catch (_) { const style = document.createElement('style'); style.textContent = css; shadow.appendChild(style); }
  const bar = document.createElement('div'); bar.className = 'bar';
  const input = document.createElement('input'); input.placeholder = 'Find in page'; input.spellcheck = false;
  const count = document.createElement('span'); count.className = 'count'; count.textContent = '0/0';
  const mk = (label, text) => { const b = document.createElement('button'); b.type = 'button'; b.title = label; b.textContent = text; return b; };
  const prev = mk('Previous match', '\u2191'); const next = mk('Next match', '\u2193'); const closeButton = mk('Close find', '\u2715');
  bar.append(input, count, prev, next, closeButton); shadow.appendChild(bar);
  const skip = 'script,style,noscript,textarea,select,option,[contenteditable="true"]';
  let marks = []; let active = -1;
  function clearHighlights() {
    for (const mark of marks) {
      const parent = mark.parentNode; if (!parent) continue;
      parent.replaceChild(document.createTextNode(mark.textContent || ''), mark);
      if (parent.normalize) parent.normalize();
    }
    marks = []; active = -1; count.textContent = '0/0';
  }
  function setActive(index) {
    if (!marks.length) { count.textContent = '0/0'; return; }
    active = (index + marks.length) % marks.length;
    marks.forEach((mark, at) => {
      const current = at === active;
      mark.style.background = current ? '#6f7cff' : 'rgba(111,124,255,.34)';
      mark.style.color = current ? '#101116' : 'inherit';
    });
    try { marks[active].scrollIntoView({ block: 'center' }); } catch (_) {}
    count.textContent = (active + 1) + '/' + marks.length;
  }
  function search() {
    clearHighlights();
    const query = input.value.trim(); if (!query) return;
    const needle = query.toLocaleLowerCase();
    const walker = document.createTreeWalker(document.body || document.documentElement, NodeFilter.SHOW_TEXT, {
      acceptNode(node) {
        if (!node.nodeValue || !node.nodeValue.trim()) return NodeFilter.FILTER_REJECT;
        const parent = node.parentElement;
        if (!parent || parent.closest(skip)) return NodeFilter.FILTER_REJECT;
        return NodeFilter.FILTER_ACCEPT;
      }
    });
    const nodes = []; while (walker.nextNode()) nodes.push(walker.currentNode);
    for (const node of nodes) {
      const value = node.nodeValue; const hay = value.toLocaleLowerCase(); const positions = [];
      let at = 0;
      while (at <= hay.length) {
        const found = hay.indexOf(needle, at); if (found < 0) break;
        positions.push(found); at = found + Math.max(needle.length, 1);
      }
      if (!positions.length) continue;
      const fragment = document.createDocumentFragment(); let last = 0;
      for (const position of positions) {
        if (position > last) fragment.appendChild(document.createTextNode(value.slice(last, position)));
        const mark = document.createElement('mark');
        mark.style.cssText = 'background:rgba(111,124,255,.34);color:inherit;border-radius:6px;padding:0 2px';
        mark.textContent = value.slice(position, position + query.length);
        fragment.appendChild(mark); marks.push(mark); last = position + query.length;
      }
      if (last < value.length) fragment.appendChild(document.createTextNode(value.slice(last)));
      node.parentNode.replaceChild(fragment, node);
    }
    if (marks.length) setActive(0);
  }
  function close() {
    clearHighlights(); host.remove(); input.value = '';
    document.removeEventListener('keydown', onKey, true);
  }
  function onKey(event) {
    if (event.key === 'Escape') { event.preventDefault(); close(); }
    else if (event.key === 'Enter') { event.preventDefault(); setActive(active + (event.shiftKey ? -1 : 1)); }
  }
  function open() {
    if (!host.isConnected) document.documentElement.appendChild(host);
    document.addEventListener('keydown', onKey, true);
    input.focus(); input.select();
  }
  input.addEventListener('input', search);
  input.addEventListener('keydown', onKey);
  prev.addEventListener('click', () => setActive(active - 1));
  next.addEventListener('click', () => setActive(active + 1));
  closeButton.addEventListener('click', close);
  window.__aliceFind = { open, close };
  open();
})();
"#;

fn js_bangs() -> String {
    let mut out = String::from("{");
    for (index, bang) in alice_core::BANGS.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{}:[{},{},{},{}]",
            js_string(bang.tag),
            js_string(bang.host),
            js_string(bang.path),
            js_string(bang.query_key),
            js_string(bang.suffix)
        ));
    }
    out.push('}');
    out
}

pub fn new_tab_html() -> String {
    let action = engine("ddg").action();
    NEW_TAB_TEMPLATE
        .replace("{{MARK}}", ALICE_MARK)
        .replace("{{ACTION}}", &escape_html(&action))
        .replace("{{BANGS}}", &js_bangs())
        .replace("{{ACTION_JS}}", &js_string(&action))
}

pub fn blocked_html(host: &str) -> String {
    page_shell(
        "Blocked",
        &format!(
            "<div class=\"empty\"><b>{}</b> is blocked.</div>",
            escape_html(host)
        ),
    )
}

fn page_shell(title: &str, body: &str) -> String {
    let mark = ALICE_MARK;
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="color-scheme" content="dark"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{title}</title>
<style>
html{{color-scheme:dark}}html,body{{margin:0;min-height:100%;background:radial-gradient(820px 520px at 16% -16%,#1f2740 0,#15161b 54%,#111217 100%);color:#f4f5f8;font-family:'Segoe UI Variable Text','Segoe UI',system-ui,sans-serif;font-weight:100}}
main{{max-width:760px;margin:0 auto;padding:36px 24px 64px}}
.brand{{display:flex;align-items:center;gap:10px;margin-bottom:24px;color:#9aa4ff}}.brand svg{{width:26px;height:26px}}.brand .name{{font-size:15px;letter-spacing:.06em;color:#f4f5f8}}
h1{{font-size:27px;font-weight:100;letter-spacing:-.02em;margin:0 0 20px}}h2{{font-size:12px;font-weight:100;letter-spacing:.04em;color:#9aa0b0;margin:24px 0 9px}}
::-webkit-scrollbar{{width:10px;height:10px}}::-webkit-scrollbar-thumb{{background:rgba(255,255,255,.16);border-radius:999px;border:3px solid transparent;background-clip:content-box}}::-webkit-scrollbar-track{{background:transparent}}
.empty{{color:#a4a8b7;padding:18px 20px;border-radius:18px;background:rgba(255,255,255,.03);border:1px solid rgba(255,255,255,.07);line-height:1.65;font-size:13.5px}}
:focus-visible{{outline:2px solid #9aa4ff;outline-offset:2px}}
.rows,.list{{display:flex;flex-direction:column;border:1px solid rgba(255,255,255,.075);border-radius:20px;overflow:hidden;background:rgba(255,255,255,.025)}}
button{{font:inherit;color:inherit;background:none;border:0;text-align:left;cursor:pointer}}
.row,.item{{display:flex;align-items:center;gap:16px;padding:13px 16px;border-bottom:1px solid rgba(255,255,255,.055);transition:background .18s ease}}
.row:last-child,.item:last-child{{border-bottom:0}}.row:hover,.item:hover{{background:rgba(255,255,255,.05)}}
.row .copy{{display:flex;flex-direction:column;gap:2px;min-width:0}}.row .label{{font-size:13.5px}}.row small{{color:#a8adbc;font-size:12px;line-height:1.5}}
.switch{{margin-left:auto;flex:none;width:36px;height:20px;border-radius:999px;background:rgba(255,255,255,.12);position:relative;transition:background .2s ease}}
.switch i{{position:absolute;left:3px;top:3px;width:14px;height:14px;border-radius:50%;background:#b9bcc8;transition:transform .2s ease,background .2s ease}}
.switch.on{{background:rgba(124,140,255,.9)}}.switch.on i{{transform:translateX(16px);background:#fff}}
.stats{{display:grid;grid-template-columns:repeat(4,1fr);gap:8px}}.stat{{padding:13px 15px;border-radius:18px;background:rgba(255,255,255,.03);border:1px solid rgba(255,255,255,.07)}}
.stat span{{display:block;font-size:11.5px;color:#9aa0b0}}.stat .v{{display:block;font-size:22px;letter-spacing:-.02em;margin-top:3px;font-variant-numeric:tabular-nums}}
.actions{{display:flex;gap:8px;flex-wrap:wrap;margin-top:14px}}
.mini{{font-size:12.5px;color:#c9cdd8;padding:8px 16px;border-radius:999px;border:1px solid rgba(255,255,255,.1);background:rgba(255,255,255,.04);transition:background .18s,color .18s}}
.mini:hover{{background:rgba(255,255,255,.085);color:#fff}}
.item .link{{flex:1;min-width:0;color:#aeb6ff;font-size:14px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;padding:0}}
.item .link:hover{{color:#fff;text-decoration:underline;text-underline-offset:3px}}
.item .u{{display:block;color:#9aa0b0;font-size:12px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:55%}}
.item .mini{{flex:none;padding:6px 14px}}
.dl-state{{flex:none;font-size:11px;letter-spacing:.04em;border-radius:999px;padding:3px 10px;border:1px solid rgba(154,164,255,.28);color:#c7cdff;background:rgba(124,140,255,.12)}}
.dl-state.active{{color:#fff;background:rgba(124,140,255,.85);border-color:rgba(124,140,255,.95)}}.dl-state.interrupted{{color:#ffd0c4;border-color:rgba(255,154,128,.32);background:rgba(255,120,96,.12)}}
.dl-item{{align-items:flex-start;gap:12px}}.dlmain{{flex:1;min-width:0;display:flex;flex-direction:column;gap:4px}}.dlacts{{display:flex;gap:6px;flex:none;flex-wrap:wrap;justify-content:flex-end}}.dlmain .link{{flex:none;width:auto;max-width:100%}}.dlmain .u{{max-width:100%}}.dl-sub{{color:#b8bcc9;font-size:12px;font-variant-numeric:tabular-nums}}.dlbar{{position:relative;height:4px;border-radius:999px;background:rgba(255,255,255,.08);overflow:hidden;margin-top:4px}}.dlbar i{{position:absolute;left:0;top:0;bottom:0;width:32%;border-radius:999px;background:#7c8cff;animation:dlslide 1.3s ease-in-out infinite alternate}}@keyframes dlslide{{from{{left:0}}to{{left:68%}}}}
.editform{{display:flex;flex-wrap:wrap;gap:8px;align-items:center;padding:12px 16px;border-bottom:1px solid rgba(255,255,255,.055);background:rgba(255,255,255,.02)}}
.editform[hidden]{{display:none}}
.editform input{{font:inherit;font-size:13px;color:#f4f5f8;background:rgba(255,255,255,.05);border:1px solid rgba(255,255,255,.12);border-radius:999px;padding:7px 12px;min-width:0;flex:1 1 160px}}
.editform input:focus{{outline:2px solid #9aa4ff;outline-offset:1px}}
@media (max-width:560px){{.stats{{grid-template-columns:1fr 1fr}}}}
@media (prefers-reduced-motion:reduce){{*{{transition:none!important;animation:none!important}}.dlbar i{{animation:none!important;left:0!important;width:100%!important;opacity:.4}}}}
</style></head><body><main><div class="brand"><span>{mark}</span><span class="name">Alice</span></div><h1>{title}</h1>{body}</main>
<script>
document.addEventListener('click',function(e){{
  const t=e.target;if(!t||!t.closest)return;
  const ed=t.closest('[data-edit]');
  if(ed){{e.preventDefault();const form=document.querySelector('[data-save="'+ed.getAttribute('data-edit')+'"]');if(form){{form.hidden=!form.hidden;if(!form.hidden){{const first=form.querySelector('input');if(first){{first.focus();first.select();}}}}}}return;}}
  const cancel=t.closest('[data-cancel]');
  if(cancel){{e.preventDefault();const form=cancel.closest('form');if(form)form.hidden=true;return;}}
  const el=t.closest('[data-cmd]');
  if(el){{e.preventDefault();if(window.__alicePost)window.__alicePost(el.getAttribute('data-cmd'));}}
}});
document.addEventListener('submit',function(e){{
  const form=e.target&&e.target.closest?e.target.closest('form[data-save]'):null;if(!form)return;e.preventDefault();
  const ti=form.querySelector('input[name=title]'),ui=form.querySelector('input[name=url]');
  const title=ti?ti.value.trim():'',url=ui?ui.value.trim():'';
  if(window.__alicePost)window.__alicePost('bm:save:'+form.getAttribute('data-save')+':'+encodeURIComponent(title)+':'+encodeURIComponent(url));
}});
document.addEventListener('keydown',function(e){{if(e.key==='Escape'){{const form=e.target&&e.target.closest?e.target.closest('form[data-save]'):null;if(form){{form.hidden=true;e.preventDefault();}}}}}});
</script>
</body></html>"#
    )
}

const NEW_TAB_TEMPLATE: &str = r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="color-scheme" content="dark"><meta name="viewport" content="width=device-width,initial-scale=1"><title>New Tab</title><style>
html{color-scheme:dark}html,body{height:100%;margin:0}body{background:radial-gradient(680px 440px at 50% -12%,#1e253c 0,#15171d 56%,#101116 100%);color:#f4f5f8;font-family:'Segoe UI Variable Text','Segoe UI',system-ui,sans-serif;font-weight:100;display:grid;place-items:center;min-height:100vh}
main{width:min(420px,88vw);text-align:center;padding:20px 0 8px}.brand{display:flex;align-items:center;justify-content:center;gap:9px;margin-bottom:24px}.logo{display:grid;place-items:center;width:30px;height:30px;color:#aab3ff}.logo svg{display:block;width:100%;height:100%}
.wordmark{font-size:18px;letter-spacing:.06em;color:#f4f5f8}
form{display:flex;align-items:center;gap:6px;box-sizing:border-box;height:46px;background:rgba(26,28,36,.94);border:1px solid rgba(255,255,255,.09);border-radius:999px;padding:4px 4px 4px 14px;box-shadow:0 20px 48px -24px rgba(0,0,0,.9);transition:border-color .18s,box-shadow .18s}
form:focus-within{border-color:rgba(154,164,255,.6);box-shadow:0 22px 52px -24px rgba(0,0,0,.92),0 0 0 3px rgba(124,140,255,.12)}
input{flex:1;min-width:0;height:36px;background:transparent;border:0;outline:0;color:#f4f5f8;font:100 14px/20px 'Segoe UI',system-ui,sans-serif;padding:0;caret-color:#aab3ff}input::placeholder{color:#9aa0b0}
button{display:inline-flex;align-items:center;justify-content:center;height:36px;background:#7c8cff;color:#0d0e13;border:0;border-radius:999px;padding:0 16px;font:100 13px/1 'Segoe UI',system-ui,sans-serif;cursor:pointer}
button:hover{filter:brightness(1.08)}
@media (prefers-reduced-motion:reduce){*{transition:none!important;animation:none!important}}
</style></head><body><main><div class="brand"><span class="logo">{{MARK}}</span><span class="wordmark">Alice</span></div>
<form id="f" action="{{ACTION}}" method="get"><input id="q" name="q" autocomplete="off" spellcheck="false" placeholder="Search or enter address" aria-label="Search or enter address"><button type="submit">Search</button></form></main>
<script>
(function(){
  var form=document.getElementById('f'),input=document.getElementById('q');
  var bangs={{BANGS}},action={{ACTION_JS}};
  function enc(v){return encodeURIComponent(v).replace(/%20/g,'+');}
  input.addEventListener('keydown',function(e){if(e.key==='Escape')input.value='';});
  form.addEventListener('submit',function(e){
    var text=input.value.trim();
    if(!text){e.preventDefault();return;}
    if(text.charAt(0)==='!'){
      var parts=text.slice(1).split(/\s+/),tag=parts.shift().toLowerCase(),bang=bangs[tag];
      if(bang){e.preventDefault();var q=parts.join(' ');location.href=q?'https://'+bang[0]+bang[1]+'?'+bang[2]+'='+enc(q)+bang[3]:'https://'+bang[0]+'/';return;}
    }
    if(/^https?:\/\//i.test(text)){e.preventDefault();location.href=text;return;}
    if(/^(localhost|127\.\d+\.\d+\.\d+)(:\d+)?([\/?#]|$)/i.test(text)){e.preventDefault();location.href='http://'+text;return;}
    if(!/\s/.test(text)&&/^[^\s\/]+\.[a-z]{2,}([\/?#:]|$)/i.test(text)){e.preventDefault();location.href='https://'+text;return;}
  });
})();
</script></body></html>"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_core(name: &str) -> (Core, PathBuf) {
        let dir = std::env::temp_dir().join(format!("alice-gui-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        (Core::new(dir.clone()), dir)
    }

    #[test]
    fn first_tab_shows_new_tab_and_marks_itself_active() {
        let (mut core, dir) = temp_core("first");
        let fx = core.new_window_page();
        assert_eq!(core.tabs.len(), 1);
        let id = core.tabs[0].id;
        assert!(fx.contains(&Effect::AddTab(id)));
        assert!(fx.contains(&Effect::ShowTab(id)));
        assert!(matches!(fx.last(), Some(Effect::SyncChrome)));
        let html = fx
            .iter()
            .find_map(|effect| match effect {
                Effect::LoadHtml(_, html) => Some(html.as_str()),
                _ => None,
            })
            .expect("new tab html");
        assert!(html.contains("duckduckgo.com"));
        assert!(html.contains("Search or enter address"));
        assert_eq!(core.chrome_height(), TOOLBAR_H);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn address_search_uses_duckduckgo_and_https_upgrade_strips_trackers() {
        let (mut core, dir) = temp_core("search");
        core.new_window_page();
        let fx = core.handle("address:quiet browser");
        let url = fx
            .iter()
            .find_map(|effect| match effect {
                Effect::LoadUrl(_, url) => Some(url.clone()),
                _ => None,
            })
            .expect("search load");
        assert!(url.starts_with("https://duckduckgo.com/"));
        assert!(url.contains("q=quiet"));
        let fx = core.handle("open:http://shop.example/p?utm_source=x&id=9");
        let url = fx
            .iter()
            .find_map(|effect| match effect {
                Effect::LoadUrl(_, url) => Some(url.clone()),
                _ => None,
            })
            .expect("rewritten load");
        assert_eq!(url, "https://shop.example/p?id=9");
        let fx = core.handle("open:https://incoming.telemetry.mozilla.org/x");
        assert!(fx.iter().any(|effect| matches!(effect, Effect::LoadHtml(_, html) if html.contains("blocked"))));
        assert_eq!(core.tabs[0].title, "Blocked");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn star_appends_to_the_right_end_and_toggles_off() {
        let (mut core, dir) = temp_core("star");
        core.new_window_page();
        core.handle("open:https://first.example/");
        core.page_finished(1, "https://first.example/", "First", false, false);
        core.handle("star");
        core.handle("newtab");
        core.handle("open:https://second.example/");
        core.page_finished(2, "https://second.example/", "Second", false, false);
        core.handle("star");
        let titles: Vec<&str> = core.bookmarks.iter().map(|b| b.title.as_str()).collect();
        assert_eq!(titles, vec!["First", "Second"]);
        let saved = fs::read_to_string(dir.join("bookmarks.tsv")).unwrap();
        assert_eq!(saved, "https://first.example/\tFirst\nhttps://second.example/\tSecond\n");
        assert!(core.page_is_bookmarked());
        core.handle("star");
        assert_eq!(core.bookmarks.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bookmark_reorder_moves_chips_and_persists() {
        let (mut core, dir) = temp_core("reorder");
        core.bookmarks = ["a", "b", "c"]
            .iter()
            .map(|name| Bookmark {
                title: name.to_string(),
                url: format!("https://{name}.example/"),
            })
            .collect();
        core.save_bookmarks();
        let fx = core.handle("reorder:0:2");
        assert!(matches!(fx.last(), Some(Effect::SyncChrome)));
        let titles: Vec<&str> = core.bookmarks.iter().map(|b| b.title.as_str()).collect();
        assert_eq!(titles, vec!["b", "c", "a"]);
        core.handle("reorder:1:1");
        let titles: Vec<&str> = core.bookmarks.iter().map(|b| b.title.as_str()).collect();
        assert_eq!(titles, vec!["b", "c", "a"]);
        core.handle("reorder:9:0");
        assert_eq!(core.bookmarks.len(), 3);
        let saved = fs::read_to_string(dir.join("bookmarks.tsv")).unwrap();
        assert!(saved.starts_with("https://b.example/\tb\n"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_and_settings_commands_return_expected_effects() {
        let (mut core, dir) = temp_core("commands");
        core.new_window_page();
        let fx = core.handle("item:downloads");
        let html = fx
            .iter()
            .find_map(|effect| match effect {
                Effect::LoadHtml(_, html) => Some(html.clone()),
                _ => None,
            })
            .expect("downloads page");
        assert!(html.contains("Open Downloads folder"));
        assert!(html.contains("Downloads"));
        let fx = core.handle("dl:folder");
        assert!(matches!(fx.first(), Some(Effect::OpenExternal(_))));
        let fx = core.handle("item:settings");
        let html = fx
            .iter()
            .find_map(|effect| match effect {
                Effect::LoadHtml(_, html) => Some(html.clone()),
                _ => None,
            })
            .expect("settings page");
        assert!(html.contains("Erase session data"));
        assert!(html.contains("data-cmd=\"internal:settings?toggle=block_ads\""));
        let fx = core.handle("internal:settings?toggle=block_ads");
        assert!(!core.settings.block_ads);
        assert!(fx.iter().any(|effect| matches!(effect, Effect::LoadHtml(_, html) if html.contains("data-cmd=\"internal:settings?toggle=block_ads\""))));
        let saved = fs::read_to_string(dir.join("settings.conf")).unwrap();
        assert!(saved.contains("settings_version=2"));
        assert!(saved.contains("block_ads=0"));
        assert!(saved.contains("ephemeral=0"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn close_tab_selects_neighbor_and_last_tab_quits() {
        let (mut core, dir) = temp_core("close");
        core.new_window_page();
        core.open_tab("https://second.example/", true);
        core.open_tab("https://third.example/", true);
        let first = core.tabs[0].id;
        let third = core.tabs[2].id;
        let fx = core.handle(&format!("close:{third}"));
        assert!(fx.contains(&Effect::RemoveTab(third)));
        assert_eq!(core.active_id(), Some(core.tabs[1].id));
        assert!(fx.contains(&Effect::ShowTab(core.tabs[1].id)));
        let fx = core.handle(&format!("close:{}", core.tabs[0].id));
        assert!(!fx.contains(&Effect::Quit));
        let last = core.tabs[0].id;
        let fx = core.handle(&format!("close:{last}"));
        assert!(fx.contains(&Effect::Quit));
        let _ = (first, dir);
    }

    #[test]
    fn zoom_is_per_tab_transient_and_resets_to_ninety() {
        assert_eq!(zoom_step(1.0, 1), 1.1);
        assert_eq!(zoom_step(1.0, -1), 0.9);
        assert_eq!(zoom_step(0.67, 0), DEFAULT_ZOOM);
        assert_eq!(zoom_percent(DEFAULT_ZOOM), 90);
        assert_eq!(ZOOM_STEPS.len(), 13);
        let (mut core, dir) = temp_core("zoom");
        core.new_window_page();
        assert_eq!(core.tabs[0].zoom, DEFAULT_ZOOM);
        let fx = core.handle("zoom:1");
        assert!(fx.iter().any(|effect| matches!(effect, Effect::Zoom(1, z) if (z - 1.0).abs() < 0.0001)));
        assert_eq!(core.tabs[0].zoom, 1.0);
        let json = core.chrome_json();
        assert!(json.contains("\"zoom\":100"));
        core.handle("zoom:0");
        assert_eq!(core.tabs[0].zoom, DEFAULT_ZOOM);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn menu_bar_zoom_is_remembered_and_shortcuts_stay_per_tab() {
        let (mut core, dir) = temp_core("zoom-memory");
        core.new_window_page();
        assert_eq!(core.zoom, DEFAULT_ZOOM);
        // Toolbar and main menu zoom controls remember the level on disk.
        core.handle("zoom:1");
        assert_eq!(core.zoom, 1.0);
        core.handle("item:zoom+");
        assert_eq!(core.zoom, 1.1);
        let (_, _, stored, _) = load_state(&dir);
        assert_eq!(stored, 1.1);
        // A new tab starts at the remembered zoom.
        core.open_tab("", true);
        assert_eq!(core.active_tab().map(|tab| tab.zoom), Some(1.1));
        // Keyboard zoom shortcuts stay per-tab and do not change the memory.
        core.handle("cmd:zoomin");
        assert_eq!(core.zoom, 1.1);
        assert_eq!(core.active_tab().map(|tab| tab.zoom), Some(1.25));
        let (_, _, stored, _) = load_state(&dir);
        assert_eq!(stored, 1.1);
        // The menu reset control returns to 90% and is remembered too.
        core.handle("item:zoom0");
        assert_eq!(core.zoom, DEFAULT_ZOOM);
        let (_, _, stored, _) = load_state(&dir);
        assert_eq!(stored, DEFAULT_ZOOM);
        // Corrupt or out-of-range stored zoom falls back to the default.
        assert_eq!(parse_remembered_zoom("zoom=99\n"), DEFAULT_ZOOM);
        assert_eq!(parse_remembered_zoom("zoom=0\n"), DEFAULT_ZOOM);
        assert_eq!(parse_remembered_zoom("zoom=xyz\n"), DEFAULT_ZOOM);
        assert_eq!(parse_remembered_zoom("zoom=0.5\n"), 0.5);
        let text = format_settings_with_zoom(core.settings, true, 1.25);
        assert!(text.contains("zoom=1.2500"));
        assert_eq!(parse_remembered_zoom(&text), 1.25);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn menu_and_keyboard_shortcuts_map_to_actions() {
        let (mut core, dir) = temp_core("menu-shortcuts");
        core.new_window_page();
        let fx = core.handle("menu:1");
        assert!(core.menu_open);
        assert_eq!(core.chrome_height(), MENU_H);
        assert!(matches!(fx.last(), Some(Effect::SyncChrome)));
        let _ = core.handle("menu:0");
        assert!(!core.menu_open);
        assert_eq!(core.chrome_height(), TOOLBAR_H);
        let _ = core.handle("cmd:newtab");
        assert_eq!(core.tabs.len(), 2);
        assert!(core.active_id() == Some(core.tabs[1].id));
        let id = core.tabs[1].id;
        let fx = core.handle("cmd:closetab");
        assert!(fx.contains(&Effect::RemoveTab(id)));
        core.bookmarks.push(Bookmark {
            title: "Home".to_string(),
            url: "https://home.example/".to_string(),
        });
        assert_eq!(core.chrome_height(), TOOLBAR_H + BOOKS_H);
        core.bookmarks_bar = false;
        assert_eq!(core.chrome_height(), TOOLBAR_H);
        core.bookmarks_bar = true;
        let json = core.chrome_json();
        assert!(json.contains("\"bookmarksBar\":true"));
        assert!(json.contains("\"host\":\"home.example\""));
        let fx = core.handle("item:quit");
        assert!(fx.contains(&Effect::Quit));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn chrome_json_escapes_script_breaking_text() {
        let (mut core, dir) = temp_core("json");
        core.new_window_page();
        core.page_finished(1, "https://example.test/", "A </script> title", false, false);
        let json = core.chrome_json();
        assert!(json.contains("A \\u003c/script> title"));
        assert!(!json.contains("A </script>"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_settings_keep_erase_session_off_and_ephemeral_stays_optional() {
        let (settings, bar) = parse_settings("block_ads=1\nstrip_trackers=1\nhttps_upgrade=1\nstrict_referrer=1\nephemeral=1\ncosmetic_css=1\n");
        assert!(!settings.ephemeral);
        assert!(bar);
        let (settings, bar) = parse_settings("settings_version=2\nephemeral=1\nbookmarks_bar=0\n");
        assert!(settings.ephemeral);
        assert!(!bar);
        let (settings, _) = parse_settings("settings_version=2\nephemeral=0\n");
        assert!(!settings.ephemeral);
        let text = format_settings(settings, true);
        assert!(text.contains("ephemeral=0"));
    }

    #[test]
    fn bookmark_and_icon_only_entries_round_trip() {
        let parsed = parse_bookmarks("https://example.com/\tExample\nhttps://icon.example/\t\n");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[1].title, "");
        assert_eq!(format_bookmarks(&parsed), "https://example.com/\tExample\nhttps://icon.example/\t\n");
    }

    #[test]
    fn http_links_are_rewritten_and_blocked_hosts_open_a_blocked_page() {
        let (mut core, dir) = temp_core("policy");
        core.new_window_page();
        let url = Url::parse("http://news.example/a?utm_source=x&id=1").unwrap();
        let policy = core.preview(&url);
        assert!(matches!(policy, NavPolicy::Rewrite(dest) if dest == "https://news.example/a?id=1"));
        let url = Url::parse("https://incoming.telemetry.mozilla.org/x").unwrap();
        let policy = core.preview(&url);
        assert_eq!(policy, NavPolicy::Block("incoming.telemetry.mozilla.org".to_string()));
        let id = core.tabs[0].id;
        let fx = core.navigate_known(id, &url);
        assert!(fx.iter().any(|effect| matches!(effect, Effect::LoadHtml(tab, html) if *tab == id && html.contains("blocked"))));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn navigation_events_update_tab_state_and_cosmetic_css() {
        let (mut core, dir) = temp_core("page");
        core.new_window_page();
        let fx = core.page_started(1, "https://www.nytimes.com/");
        assert!(core.tabs[0].loading);
        assert!(fx.contains(&Effect::SyncChrome));
        let fx = core.page_finished(1, "https://www.nytimes.com/", "NY Times", true, false);
        assert_eq!(core.tabs[0].title, "NY Times");
        assert_eq!(core.tabs[0].host, "www.nytimes.com");
        assert!(core.tabs[0].can_back);
        assert!(fx.iter().any(|effect| matches!(effect, Effect::InjectCss(tab, css) if *tab == 1 && css.contains("display:none"))));
        let fx = core.page_title(1, "Updated");
        assert_eq!(core.tabs[0].title, "Updated");
        assert!(fx.contains(&Effect::SyncChrome));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scripts_and_pages_use_rounded_thin_design() {
        assert!(CHROME_HTML.contains("border-radius"));
        assert!(CHROME_HTML.contains("font-weight: 100"));
        assert!(!CHROME_HTML.contains("font-weight: 400"));
        assert!(CHROME_HTML.contains("data-item=\"downloads\""));
        assert!(CHROME_HTML.contains("data-item=\"toggle-ads\""));
        assert!(CHROME_HTML.contains("setTimeout(function () { zoomEl.classList.remove('show'); }, 1600)"));
        assert!(FIND_SCRIPT.contains("border-radius:16px"));
        assert!(FIND_SCRIPT.contains("border-radius:50%"));
        let new_tab = new_tab_html();
        assert!(new_tab.contains("border-radius:999px"));
        assert!(new_tab.contains("duckduckgo.com"));
        let bridge = bridge_script(true);
        assert!(bridge.contains("cmd = 'newtab'"));
        assert!(bridge.contains("post('cmd:' + cmd)"));
        assert!(bridge.contains("messageHandlers.alice"));
        assert!(!bridge_script(false).contains("cmd = 'newtab'"));
        let page = page_shell("Settings", "");
        assert!(page.contains("border-radius:20px"));
        assert!(page.contains("__alicePost"));
    }

    #[test]
    fn unknown_alice_page_falls_back_to_new_tab() {
        let (mut core, dir) = temp_core("history");
        core.new_window_page();
        let fx = core.open_tab("https://example.com/", true);
        assert!(fx.iter().any(|effect| matches!(effect, Effect::LoadUrl(2, url) if url == "https://example.com/")));
        let fx = core.open_tab("alice:history", true);
        let tab = core.tabs.last().expect("tab");
        assert!(tab.url.is_empty());
        assert_eq!(tab.title, "New Tab");
        assert!(fx.iter().any(|effect| matches!(effect, Effect::LoadHtml(id, html) if *id == tab.id && html.contains("duckduckgo.com"))));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn content_blocker_lists_are_block_rules_and_split() {
        let source = "! comment\n||ads.example.com^\n||tracker.example^\n||sub.ads.example.com^\n||ADS2.example^\n##.ad-slot\n@@||ok.example^\n||bad host^\n";
        let lists = content_blocker_lists_with(source, 2);
        assert_eq!(lists.len(), 2);
        assert!(lists.iter().all(|list| list.starts_with('[') && list.ends_with(']')));
        let all = lists.join(",");
        assert!(all.contains("ads\\\\.example\\\\.com"));
        assert!(all.contains("tracker\\\\.example"));
        assert!(all.contains("ads2\\\\.example"));
        assert!(!all.contains("sub"));
        assert!(!all.contains("ok"));
        assert!(!all.contains("bad host"));
        assert_eq!(all.matches("\"type\":\"block\"").count(), 3);
        assert_eq!(all.matches("\"url-filter\":\"^[^:]+://+([^:/]+\\\\.)?").count(), 3);
        assert_eq!(all.matches("\"resource-type\":[\"image\",\"style-sheet\",\"script\",\"font\",\"raw\",\"svg-document\",\"media\",\"popup\",\"ping\",\"fetch\",\"websocket\",\"other\"]").count(), 3);
        assert!(!all.contains("\"document\""));
        let id = content_blocker_identifier(0, &lists[0]);
        assert!(id.starts_with("alice-hosts-") && id.ends_with("-0"));
        assert_ne!(id, content_blocker_identifier(1, &lists[0]));
        assert_ne!(id, content_blocker_identifier(0, &lists[1]));
        assert_eq!(lists[0].matches("\"url-filter\"").count(), 2);
        for list in &lists {
            assert_eq!(list.matches('[').count(), list.matches(']').count());
        }
    }

    #[test]
    fn unique_download_path_sanitizes_and_avoids_overwrites() {
        let dir = std::env::temp_dir().join(format!("alice-dl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let first = unique_download_path(&dir, "../evil/report.pdf");
        assert_eq!(first.file_name().unwrap().to_string_lossy(), "report.pdf");
        fs::write(&first, b"x").unwrap();
        let second = unique_download_path(&dir, "report.pdf");
        assert_eq!(second.file_name().unwrap().to_string_lossy(), "report (1).pdf");
        let blank = unique_download_path(&dir, "  . .  ");
        assert_eq!(blank.file_name().unwrap().to_string_lossy(), "download");
        let strange = unique_download_path(&dir, "a<b>:c?.txt");
        assert_eq!(strange.file_name().unwrap().to_string_lossy(), "abc.txt");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bookmark_edit_downloads_and_percent_decoding() {
        assert_eq!(decode_uri("A%20B%3A%2F%2F"), "A B://");
        assert_eq!(decode_uri("100%25"), "100%");
        assert_eq!(decode_uri("bad%zz"), "bad%zz");
        let (mut core, dir) = temp_core("parity");
        core.new_window_page();
        core.page_finished(1, "https://example.com/start", "Start", false, false);
        let _ = core.handle("star");
        assert_eq!(core.bookmarks.len(), 1);
        let _ = core.handle("bm:save:0:My%20page:https%3A%2F%2Fexample.com%2Fnew");
        assert_eq!(core.bookmarks[0].title, "My page");
        assert_eq!(core.bookmarks[0].url, "https://example.com/new");
        let _ = core.handle("bm:save:0:Home:example.org");
        assert!(core.bookmarks[0].url.starts_with("https://example.org"));
        let saved = core.bookmarks[0].url.clone();
        let _ = core.handle("bm:save:0:Bad:just%20some%20words");
        assert_eq!(core.bookmarks[0].url, saved);
        let _ = core.handle("bm:save:0::https%3A%2F%2Fexample.org%2F");
        assert_eq!(core.bookmarks[0].title, "");
        let fx = core.handle("cmd:bookmarks");
        assert!(fx.iter().any(|effect| matches!(effect, Effect::LoadHtml(_, html) if html.contains("data-edit=\"0\"") && html.contains("data-save=\"0\"") && html.contains(">Edit</button>"))));
        let _ = core.handle("item:downloads");
        let file = dir.join("report.pdf");
        let fx = core.record_download(&file);
        assert!(fx.iter().any(|effect| matches!(effect, Effect::LoadHtml(_, html) if html.contains("report.pdf") && html.contains("Clear list"))));
        let fx = core.handle("dl:clear");
        assert!(core.downloads.is_empty());
        assert!(fx.iter().any(|effect| matches!(effect, Effect::LoadHtml(_, html) if !html.contains("Clear list"))));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_state_controls_toolbar_button_and_checking() {
        let (mut core, dir) = temp_core("dlstate");
        assert!(!core.downloads_visible());
        assert!(!core.downloads_active());
        let file = dir.join("archive.zip");
        let fx = core.record_download(&file);
        assert!(core.downloads_visible() && core.downloads_active());
        assert!(fx.contains(&Effect::SyncChrome));
        let json = core.chrome_json();
        assert!(json.contains("\"downloadsVisible\":true"));
        assert!(json.contains("\"downloadsActive\":true"));
        // An active transfer cannot be opened or checked yet.
        let fx = core.handle("dl:open:0");
        assert!(core.downloads[0].active && !core.downloads[0].checked);
        assert!(!fx.iter().any(|effect| matches!(effect, Effect::OpenExternal(_))));
        let fx = core.finish_download(&file.to_string_lossy());
        assert!(core.downloads_visible() && !core.downloads_active());
        assert!(fx.contains(&Effect::SyncChrome));
        let json = core.chrome_json();
        assert!(json.contains("\"downloadsVisible\":true"));
        assert!(json.contains("\"downloadsActive\":false"));
        let fx = core.handle("dl:open:0");
        assert!(fx
            .iter()
            .any(|effect| matches!(effect, Effect::OpenExternal(path) if path.ends_with("archive.zip"))));
        assert!(core.downloads[0].checked);
        assert!(!core.downloads_visible());
        assert!(core.chrome_json().contains("\"downloadsVisible\":false"));
        let _ = core.record_download(&dir.join("second.bin"));
        assert!(core.downloads_visible());
        let fx = core.handle("dl:clear");
        assert!(!core.downloads_visible());
        assert!(fx.contains(&Effect::SyncChrome));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn downloads_panel_state_height_and_statuses() {
        let (mut core, dir) = temp_core("dlpanel");
        core.new_window_page();
        let file = dir.join("panel.bin");
        let _ = core.record_download(&file);
        let fx = core.handle("dlpanel:1");
        assert!(core.downloads_open);
        assert_eq!(core.chrome_height(), DL_PANEL_H);
        assert!(fx.contains(&Effect::SyncChrome));
        let json = core.chrome_json();
        assert!(json.contains("\"downloadsOpen\":true"));
        assert!(json.contains("\"name\":\"panel.bin\",\"status\":\"active\""));
        // Opening the main menu closes the panel.
        let _ = core.handle("menu:1");
        assert!(core.menu_open && !core.downloads_open);
        let _ = core.handle("menu:0");
        // Opening a tab closes the panel too.
        let _ = core.handle("dlpanel:1");
        let fx = core.handle("cmd:newtab");
        assert!(fx.contains(&Effect::SyncChrome));
        assert!(!core.downloads_open);
        let _ = core.handle("dlpanel:1");
        let fx = core.fail_download(&file.to_string_lossy());
        assert!(fx.contains(&Effect::SyncChrome));
        assert!(core.downloads[0].interrupted && !core.downloads[0].active);
        assert!(core.chrome_json().contains("\"status\":\"interrupted\""));
        assert!(core.downloads_page().contains("dl-state interrupted"));
        let fx = core.handle("dl:clear");
        assert!(!core.downloads_open);
        assert!(fx.contains(&Effect::SyncChrome));
        assert_eq!(core.chrome_height(), TOOLBAR_H);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tab_shortcuts_match_windows() {
        let (mut core, dir) = temp_core("tab-shortcuts");
        core.new_window_page();
        core.page_finished(1, "https://one.example/", "One", false, false);
        let _ = core.handle("cmd:newtab");
        let _ = core.handle("cmd:newtab");
        assert_eq!(core.tabs.len(), 3);
        let first = core.tabs[0].id;
        let fx = core.handle("cmd:selecttab:1");
        assert!(fx.contains(&Effect::ShowTab(first)));
        assert_eq!(core.active_id(), Some(first));
        let last = core.tabs[2].id;
        let fx = core.handle("cmd:selecttab:9");
        assert!(fx.contains(&Effect::ShowTab(last)));
        assert_eq!(core.active_id(), Some(last));
        let fx = core.handle("cmd:back");
        assert!(fx.contains(&Effect::Back(last)));
        let fx = core.handle("cmd:forward");
        assert!(fx.contains(&Effect::Forward(last)));
        let bridge = bridge_script(true);
        assert!(bridge.contains("F5"));
        assert!(bridge.contains("ArrowLeft"));
        assert!(bridge.contains("pagedown"));
        assert!(bridge.contains("selecttab:"));
        let _ = fs::remove_dir_all(&dir);
    }
}
