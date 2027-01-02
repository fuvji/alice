//! Alice's native window.
//!
//! This is a real browser window: Win32 owns the frame, tab strip and toolbar.
//! Every tab owns its own WebView2 controller, and only the active tab is
//! visible. No Helium, Edge or Chrome window is launched.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use alice_core::{
    engine, resolve, BlockReason, FilterEngine, HeaderPlan, Resolution, ResourceType, Session,
    Settings, Url, Verdict,
};

use crate::icons::{self, Icon};
use crate::update;
use crate::webview2;
use crate::win32::*;

mod check;
use check::Check;
mod bookmark_ui;
mod context_menu;
mod downloads_panel;
mod hid_chooser;
mod external_app;
mod image_save;
mod media_fix;
mod menu;
mod pages;
mod wallpaper;
mod webview2_setup;
use pages::{
    blocked_html, cosmetic_script, internal_page_html, new_tab_html, page_guard_script, FIND_SCRIPT,
    YOUTUBE_AD_SCRIPT,
};

const GW_OWNER: u32 = 4;
/// LZ4 block of `runtime/WebView2Loader.dll`, packed by the build script.
const LOADER_PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/loader.lz4"));
/// Unpacked size of the loader DLL; the round-trip test checks it.
const LOADER_LEN: usize = 194_912;
const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const APP_ICON_ID: usize = 1;

// Helium Compact layout: one 36 px bar holds navigation, a capped address
// field, tabs right after the field and right-aligned actions. Controls
// follow Helium's compact constants: 28 px fields and buttons, 3 px base
// padding, thin type and pill radii.
const BAR_H: i32 = 36;
/// Slim bookmarks row under the bar; it has no strip fill of its own, so the
/// icons and thin labels float directly on the window background.
const BOOKS: i32 = 24;
const BUTTON: i32 = 28;
const GAP: i32 = 3;
const PAD: i32 = 6;
const FIELD: i32 = 28;
/// A compact address field leaves the bar for tabs: the star lives inside the
/// field on the right, so tabs start right after a short field.
const FIELD_MAX: i32 = 300;
/// Inline star button inside the right end of the address field.
const STAR: i32 = 24;
/// Speaker button on a tab that is playing or muted.
const MUTE: i32 = 18;
/// Favicon size on a bookmark chip.
const FAVICON: i32 = 16;
/// Single-line edit controls draw text from their top edge. The edit window is
/// a centered band of this height inside the field so the text sits exactly in
/// the vertical centre.
const EDIT_BAND: i32 = 18;
const GLYPH: i32 = 20;
const FIELD_RADIUS: i32 = 14;
const TAB_RADIUS: i32 = 14;
const CLOSE: i32 = 20;
/// Combined `− value% +` zoom control in the toolbar.
const ZOOM_MINUS: i32 = 26;
const ZOOM_VALUE: i32 = 46;
const ZOOM_PLUS: i32 = 26;
const ZOOM_PAD: i32 = 3;
/// New tabs start at 90% zoom; a click on the zoom percentage returns here.
const DEFAULT_ZOOM: f64 = 0.9;
/// Standard browser zoom levels; stepping always lands on one of these.
const ZOOM_STEPS: [f64; 13] = [
    0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0,
];
/// Native chrome and edit controls use thin type (weight 100).
const UI_FONT_WEIGHT: i32 = FW_THIN;

/// Idle governor: a hidden tab lowers its memory target at once and sleeps
/// after 8 s in a foreground window. When Alice is minimized or in the
/// background, every controller is hidden and suspended at once (full rest)
/// with no foreground grace. The visible foreground tab is never hidden, so
/// reading a page never blanks it. Input and activation restore the active
/// tab. A quiet foreground window ticks once per second; full rest slows to
/// one tick per 2 s and trims working sets once every tab confirms suspension.
/// The 4 Hz pace runs only while something needs it: a focus or minimize
/// transition, pending media probes, pending suspends or the zoom pill.
/// Focus loss, restore and minimize also run the governor at once through
/// their window messages, so rest still starts within about a second.
const TIMER_IDLE: usize = 1;
/// Loading bar ticker: runs only while a web page loads or its bar fades.
const TIMER_LOAD: usize = 3;
const TIMER_DEVTOOLS: usize = 4;
/// Downloads ticker: 10 Hz while a download is active and a downloads view
/// is visible, so speed, ETA and progress bars stay live (and indeterminate
/// bars move) without touching the page when no one is looking.
const TIMER_DOWNLOAD: usize = 5;
const DOWNLOAD_TICK_MS: u32 = 100;
/// No bytes for this long while active means the transfer is stalled.
const DOWNLOAD_STALL_MS: u64 = 4_000;
/// Fallback completion delay after all expected bytes arrived while WebView2
/// still reports IN_PROGRESS without a StateChanged event.
const DOWNLOAD_COMPLETE_FALLBACK_MS: u64 = 600;
/// Session download list cap: oldest finished entries leave first, so the
/// per-paint and per-tick scans stay bounded however long the session runs.
const MAX_DOWNLOADS: usize = 64;
const LOAD_TICK_MS: u32 = 16;
const LOAD_FADE_MS: u64 = 220;
const FAST_TICK_MS: u32 = 250;
const IDLE_TICK_MS: u32 = 1_000;
const REST_TICK_MS: u32 = 2_000;
/// Moderate idle (a chat tab holds a live socket) stays at 1 Hz, so probes
/// still run every 2 s and Discord answers as before.
const MODERATE_TICK_MS: u32 = 1_000;
/// While resting or in moderate idle, rescan the process tree this often so
/// WebView2 helper processes that start later also get efficiency mode.
const ENERGY_RESCAN_MS: u64 = 5_000;
const SLEEP_FOREGROUND_MS: u64 = 8_000;
const SLEEP_BACKGROUND_MS: u64 = 0;
/// A hidden tab that stays asleep this long releases its WebView2 view and
/// renderer process. The tab keeps its title and address; selecting it builds
/// a fresh view and loads the page again.
const RELEASE_AFTER_MS: u64 = 30_000;
/// While a tab is audible, holds a capture track or call, plays media in
/// the active tab, or has a live chat socket, the governor polls the page
/// counters at this interval to learn when they end. No page state is touched.
const MEDIA_PROBE_MS: u64 = 1_500;
/// How long the toolbar zoom pill stays after a zoom change.
const ZOOM_SHOW_MS: u64 = 1_600;
/// A probe with no callback after this long is ignored so a stalled renderer
/// can never block rest forever.
const MEDIA_PROBE_STALE_MS: u64 = 1_000;
/// Minimum background time before rest, with probes at each tick, so capture
/// that resolves just after minimize is seen before any tab is suspended.
const MEDIA_PROBE_SETTLE_MS: u64 = 750;
/// After a tab's media stops, the tab keeps its media hold for this long so a
/// site can loop the track or start the next one before the governor rests
/// the session or sleeps the tab.
const MEDIA_END_GRACE_MS: u64 = 8_000;
const MEDIA_PROBE_SCRIPT: &str = "(() => { try { const c = (typeof window.__aliceCaptureActive === 'function') ? window.__aliceCaptureActive() : 0; const p = (typeof window.__aliceMediaPlaying === 'function') ? window.__aliceMediaPlaying() : 0; const l = (typeof window.__aliceLiveSockets === 'function') ? window.__aliceLiveSockets() : 0; return (c * 65536) + (p * 256) + l; } catch (_) { return 0; } })()";
/// Largest probe answer the native side accepts: 64 of each counter.
const MEDIA_PROBE_MAX: u32 = (64 << 16) + (64 << 8) + 64;
const SIZE_MINIMIZED: usize = 1;
/// Page script that leaves HTML fullscreen when the window leaves fullscreen.
const EXIT_FULLSCREEN_SCRIPT: &str = "(() => { try { if (document.fullscreenElement && document.exitFullscreen) { const done = document.exitFullscreen(); if (done && done.catch) done.catch(() => {}); } } catch (_) {} })()";

const ADDRESS_HINT: &str = "Search or enter address";
const NEW_TAB: i32 = 28;
const TAB_MAX: i32 = 176;
/// Minimum comfortable tab width; narrower space switches to a tab window
/// with an overflow chip.
const TAB_MIN: i32 = 36;
/// A tab shows its site icon (in the close button slot) from this width up.
const TAB_ICON_MIN: i32 = 44;
const OVERFLOW: i32 = 30;
const SETTINGS_VERSION: u32 = 2;
/// Smallest client width that keeps the compact bar readable.
const MIN_CLIENT_W: i32 = 560;
const MIN_CLIENT_H: i32 = 360;

const BG: u32 = rgb(0x0f, 0x10, 0x14);
const BAR: u32 = rgb(0x15, 0x16, 0x1b);
const BUTTON_BG: u32 = rgb(0x21, 0x23, 0x2a);
const BUTTON_HOT: u32 = rgb(0x2d, 0x30, 0x39);
const BUTTON_PRESS: u32 = rgb(0x39, 0x3d, 0x49);
const FIELD_BG: u32 = rgb(0x1c, 0x1e, 0x24);
const TEXT: u32 = rgb(0xf4, 0xf5, 0xf8);
const TEXT_DIM: u32 = rgb(0xa4, 0xa8, 0xb6);
const TEXT_OFF: u32 = rgb(0x55, 0x59, 0x64);
const ICON_TEXT: u32 = rgb(0xc8, 0xcd, 0xda);
const ACCENT: u32 = rgb(0x7c, 0x8c, 0xff);
/// Soft accent wash behind the download button while a download is active.
const ACCENT_SOFT: u32 = rgb(0x25, 0x29, 0x4b);
const WARN: u32 = rgb(0xff, 0x8a, 0x78);
const LINE: u32 = rgb(0x23, 0x25, 0x2c);
const FIELD_LINE: u32 = rgb(0x31, 0x34, 0x3f);
const ACTIVE_TAB: u32 = rgb(0x25, 0x28, 0x31);

const WM_APP_NEW_TAB: u32 = 0x8001;
const WM_APP_CLOSE_TAB: u32 = 0x8002;
const WM_APP_CYCLE_TAB: u32 = 0x8003;
const WM_APP_BOOKMARKS: u32 = 0x8004;
const WM_APP_REOPEN_TAB: u32 = 0x8006;
const WM_APP_EDIT_BOOKMARK: u32 = 0x8007;
const WM_APP_UPDATE: u32 = 0x8008;
const WM_APP_MENU: u32 = 0x8009;
const WM_APP_ICONS: u32 = 0x800A;
const WM_APP_SELECT_TAB: u32 = 0x800B;
const WM_APP_ZOOM: u32 = 0x800C;
const WM_APP_BOOKMARKS_BAR: u32 = 0x800D;
const WM_APP_DOWNLOADS: u32 = 0x800E;
const WM_APP_DOWNLOADS_PANEL: u32 = 0x800F;
const WM_APP_CONTEXT_MENU: u32 = 0x8010;
const WM_APP_IMAGE_SAVED: u32 = 0x8011;
const WM_APP_WALLPAPER: u32 = 0x8012;
const WM_APP_MEDIA: u32 = 0x8013;
/// A download ended; close any kept tab views that have nothing left to track.
const WM_APP_ORPHAN_DONE: u32 = 0x8015;
/// Progress events coalesce into one downloads repaint on the window thread.
const WM_APP_DOWNLOAD_TICK: u32 = 0x8016;
/// A download finished and asked to open itself (Open when done / saved type).
const WM_APP_DOWNLOAD_OPEN: u32 = 0x8017;
/// A transfer started: open or refresh the downloads panel on the window
/// queue, outside the engine's DownloadStarting callback.
const WM_APP_DOWNLOAD_PANEL_OPEN: u32 = 0x8018;
/// Engine creation failed: repair WebView2 once on the window thread and retry.
const WM_APP_WEBVIEW_REPAIR: u32 = 0x8019;
/// Posted to an owned popup window to close it after the activation that
/// dismissed it finished, so the click that dismissed it reaches the page.
const WM_APP_POPUP_DISMISS: u32 = 0x80F0;
/// Downloads panel actions posted from its popup window.
const DL_PANEL_FOLDER: usize = 2;
const DL_PANEL_CLEAR: usize = 3;
const DL_PANEL_OPEN: usize = 4;
const DL_PANEL_PAUSE: usize = 5;
const DL_PANEL_RESUME: usize = 6;
const DL_PANEL_CANCEL: usize = 7;
const DL_PANEL_REVEAL: usize = 8;
const UPDATE_RECHECK_MS: u64 = 6 * 60 * 60 * 1_000;
const UPDATE_INSTALL_REST_MS: u64 = 4_000;
const MB_ICONWARNING: u32 = 0x0000_0030;

const MENU_NEW_TAB: usize = 101;
const MENU_BOOKMARK: usize = 102;
const MENU_BOOKMARKS: usize = 103;
const MENU_DOWNLOADS: usize = 104;
const MENU_ZOOM: usize = 105;
const MENU_TOGGLE_ADS: usize = 108;
const MENU_TOGGLE_HTTPS: usize = 109;
const MENU_TOGGLE_TRACKERS: usize = 110;
const MENU_SETTINGS: usize = 111;
const MENU_FIND: usize = 114;
const MENU_UPDATE: usize = 116;
const MENU_DEFAULT: usize = 117;
const MENU_DEVTOOLS: usize = 118;
const EM_SETMARGINS: u32 = 0xD3;
const EM_CHARFROMPOS: u32 = 0xD7;

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    ((b as u32) << 16) | ((g as u32) << 8) | (r as u32)
}

/// One live iframe of the tab's current top-level document. Both COM
/// references are owned by the tab and released when the frame ends or the
/// top-level document changes.
struct FrameEntry {
    frame: *mut c_void,
    frame2: *mut c_void,
}

/// A NewWindowRequested request held open while the new tab's view is created.
/// The engine navigates that view itself through put_NewWindow, so a form POST
/// body (for example the OBS Studio download redirect) is kept.
struct PendingWindow {
    args: *mut c_void,
    deferral: *mut c_void,
    uri: String,
}

/// What the open right-click menu acts on. The selection, link and image
/// values are read from the page when the menu opens.
#[derive(Default)]
struct PageMenuContext {
    selection: String,
    link: String,
    image: String,
}

struct Tab {
    id: usize,
    controller: *mut c_void,
    core: *mut c_void,
    /// Open NewWindowRequested request that waits for this tab's first view.
    pending_window: Option<PendingWindow>,
    title: String,
    url: String,
    /// Lowercase host of `url`, kept in step with it so every subresource
    /// request does not parse the page URL again.
    host: String,
    pending_document: String,
    /// Tick count when the tab was last active.
    last_active: u64,
    /// Hidden controller suspended through `ICoreWebView2_3::TrySuspend`.
    suspended: bool,
    /// A `TrySuspend` request is waiting for its completion handler.
    suspend_pending: bool,
    /// Renderer currently asked to use its low memory target level.
    memory_low: bool,
    /// Tick count when `TrySuspend` was confirmed; `None` unless asleep.
    sleep_since: Option<u64>,
    /// The WebView2 view was released after a long sleep and is rebuilt on
    /// activation.
    discarded: bool,
    /// A rebuild request for a released view is in flight.
    rebuilding: bool,
    /// A top-level web document load is in progress in this tab.
    loading: bool,
    /// The page is producing audio (ICoreWebView2_8 IsDocumentPlayingAudio).
    audible: bool,
    /// The whole view is muted (ICoreWebView2_8 IsMuted).
    muted: bool,
    /// The page holds a live microphone, camera or screen-capture track, or
    /// a connected WebRTC peer with a live track.
    media_capture: bool,
    /// The page is playing audio or video (including muted video). This holds
    /// the session only while the tab is active, so hidden media tabs rest.
    media_playing: bool,
    /// Tick until which the tab still counts as a media holder after its
    /// media stopped, so a site can loop or start its next track first.
    media_hold_until: u64,
    /// The page holds an open WebSocket. Chat and team web apps use this so
    /// the session stays in moderate idle and never drops the connection.
    websocket_live: bool,
    /// A capture probe is waiting for its script result.
    media_probe_pending: bool,
    /// Tick when the last capture probe was sent.
    media_probe_at: u64,
    /// Increments for every probe so stale results are dropped.
    media_probe_gen: u64,
    /// Iframes of the current top-level document, probed with the top-level
    /// page so capture inside cross-origin frames is seen too.
    frames: Vec<FrameEntry>,
    /// Probe answers received so far for the current probe generation.
    media_probe_results: u32,
    /// Probe answers expected for the current probe generation: top-level
    /// page plus every tracked iframe.
    media_probe_expected: u32,
    /// Summed live capture tracks and active peers reported by all answers of
    /// this probe.
    media_probe_count: u32,
    /// Summed playing audio/video elements reported by all answers of this
    /// probe.
    media_probe_playing: u32,
    /// Summed open WebSockets reported by all answers of this probe.
    media_probe_live: u32,
    /// Zoom state remembered across tab switches and view rebuilds.
    zoom: TabZoom,
    /// WebView2 id of the registered YouTube ad script, empty when none.
    ad_script_id: String,
    /// Increments for every new controller so late callbacks cannot attach an
    /// old script id to a rebuilt tab.
    ad_script_gen: u64,
    /// Reload the tab once a pending script registration completes.
    ad_reload_pending: bool,
    /// Initial navigation is waiting for document-start scripts to register.
    navigate_pending: bool,
    /// The capture guard registration callback has not arrived yet.
    media_script_pending: bool,
    /// The ad script registration callback has not arrived yet.
    ad_script_pending: bool,
}

impl Tab {
    /// Replace the tab URL and its cached lowercase host together, so the two
    /// can never drift apart when a new navigation path is added.
    fn set_url(&mut self, url: String) {
        self.host = host_of(&url);
        self.url = url;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Bookmark {
    title: String,
    url: String,
}

/// One file saved through the engine this session. Downloads are not written
/// to disk as a list, so nothing about past browsing is kept.
#[derive(Clone, Debug, PartialEq)]
struct DownloadEntry {
    id: usize,
    name: String,
    path: String,
    /// Id of the tab that started the transfer; 0 when it had no tab.
    tab: usize,
    /// The engine is still writing the file.
    active: bool,
    /// The engine reported a failed or interrupted transfer.
    interrupted: bool,
    /// The user opened the file from the downloads panel or it opened itself
    /// on completion.
    checked: bool,
    /// Open the file as soon as this transfer completes ("Open when done").
    open_when_done: bool,
    /// The user paused the transfer (WebView2 keeps State = in progress).
    paused: bool,
    /// WebView2 can resume the transfer after an interruption.
    can_resume: bool,
    /// COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON; 0 while nothing failed.
    interrupt_reason: i32,
    /// Bytes received so far and expected total (0 when the server gave none).
    received: u64,
    total: u64,
    /// Smoothed bytes per second, sampled from received bytes over time.
    speed_bps: f64,
    sample_at: u64,
    sample_bytes: u64,
    /// Tick when the received byte count last grew; detects a stalled link.
    progress_at: u64,
    started_at: u64,
    ended_at: u64,
    /// Retained ICoreWebView2DownloadOperation pointer for pause/resume/cancel.
    operation: usize,
    uri: String,
    logged_percent: u32,
}

impl DownloadEntry {
    fn new(id: usize, name: String, path: String, tab: usize, active: bool, now: u64) -> Self {
        DownloadEntry {
            id,
            name,
            path,
            tab,
            active,
            interrupted: false,
            checked: false,
            open_when_done: false,
            paused: false,
            can_resume: false,
            interrupt_reason: 0,
            received: 0,
            total: 0,
            speed_bps: 0.0,
            sample_at: now,
            sample_bytes: 0,
            progress_at: now,
            started_at: now,
            ended_at: 0,
            operation: 0,
            uri: String::new(),
            logged_percent: 0,
        }
    }

    fn percent(&self) -> Option<u32> {
        if self.total == 0 {
            None
        } else {
            Some(((self.received.min(self.total) as u128 * 100) / self.total as u128) as u32)
        }
    }
}

/// A closed tab's view, kept alive but hidden while downloads it started are
/// still running. Closing the controller stops its download state events, so
/// the panel and toolbar icon would stay on "Downloading…" for a file that
/// already finished. The view is released once its last download settles.
struct OrphanTab {
    tab: usize,
    controller: *mut c_void,
    core: *mut c_void,
}

/// Window state saved when fullscreen starts and restored when it ends.
#[derive(Clone, Copy)]
struct FullscreenRestore {
    style: isize,
    exstyle: isize,
    rect: RECT,
    zoomed: bool,
}

/// Loading bar state for the active tab: a thin iris pill on the bottom edge
/// of the chrome, under the bookmark bar when it shows.
#[derive(Default)]
struct Loader {
    progress: f32,
    /// Tick when the finish fade ends; 0 while loading or idle.
    done_at: u64,
    /// The TAB_LOAD timer is running.
    running: bool,
}

struct App {
    hwnd: HWND,
    edit: HWND,
    hover: Option<Tool>,
    pressed: Option<Tool>,
    hover_zoom: Option<ZoomPart>,
    pressed_zoom: Option<ZoomPart>,
    hover_tab: Option<usize>,
    hover_close: Option<usize>,
    hover_mute: Option<usize>,
    hover_bookmark: Option<usize>,
    /// Chip pressed or dragged on the bookmarks bar.
    drag_bookmark: Option<BookmarkDrag>,
    hover_new_tab: bool,
    font_ui: HFONT,
    /// 11 px font for status lines and footer buttons in the downloads panel.
    font_small: HFONT,
    brush_bg: HBRUSH,
    brush_bar: HBRUSH,
    brush_button: HBRUSH,
    brush_hot: HBRUSH,
    brush_field: HBRUSH,
    brush_accent: HBRUSH,
    brush_line: HBRUSH,
    brush_field_line: HBRUSH,
    brush_tab: HBRUSH,
    /// Last client rect given to the address EDIT, so every chrome paint can
    /// keep it in sync with the pill when the toolbar geometry changes.
    edit_rect: RECT,
    tabs: Vec<Tab>,
    active: usize,
    next_tab: usize,
    env: *mut c_void,
    session: Session,
    settings: Settings,
    /// Show bookmarks under the toolbar; toggled in Settings or with
    /// Ctrl+Shift+B, like Chromium's bookmark bar switch.
    bookmarks_bar: bool,
    bookmarks: Vec<Bookmark>,
    downloads: Vec<DownloadEntry>,
    next_download: usize,
    /// File types that open by themselves when a download finishes
    /// (`open_types.txt`, bare lowercase extensions without the dot).
    open_types: Vec<String>,
    /// Finished downloads waiting for WM_APP_DOWNLOAD_OPEN: entry id and
    /// whether the type list (not "Open when done") asked for the open.
    auto_open: Vec<(usize, bool)>,
    /// A progress callback already queued one WM_APP_DOWNLOAD_TICK.
    download_tick_posted: bool,
    /// TIMER_DOWNLOAD is running.
    download_timer_on: bool,
    /// Terminal COM operations released after their callback returns.
    retired_ops: Vec<usize>,
    /// Closed tabs whose views stay alive while their downloads run.
    orphan_tabs: Vec<OrphanTab>,
    /// Fullscreen: the window is a borderless topmost popup that covers the
    /// whole monitor (taskbar included) and the chrome is hidden.
    fullscreen: bool,
    /// Fullscreen was entered by a page element (a video player). Leaving it
    /// also exits the page's fullscreen element.
    fullscreen_from_page: bool,
    /// Window state to put back when fullscreen ends.
    fullscreen_restore: Option<FullscreenRestore>,
    dpi: u32,
    initial: String,
    edit_focused: bool,
    closed: Vec<String>,
    /// All controllers are hidden and suspended while Alice is in the
    /// background or the user is idle. The active tab wakes on input.
    resting: bool,
    /// Moderate idle: a chat tab holds a live socket, so the session stays
    /// awake at 1 Hz and never suspends that tab. Returning wakes at once.
    moderate: bool,
    /// Tick until which the toolbar zoom pill is visible. A zoom change sets
    /// it; the pill hides again when it passes.
    zoom_until: u64,
    /// Tick when Alice last became background or idle.
    background_since: Option<u64>,
    /// Tick when full rest began, used by the background updater.
    resting_since: Option<u64>,
    /// Working sets were trimmed after every tab suspended in this rest.
    rest_trimmed: bool,
    /// Windows power state of the app tree: normal, or efficiency mode
    /// (EcoQoS) during moderate idle and full rest.
    energy: Energy,
    /// Tick of the last process-tree energy sweep, so helper processes that
    /// start later also get the current state.
    energy_scan_at: u64,
    /// Current idle timer period in milliseconds, so the timer is retimed
    /// only when the governor's pace changes.
    idle_ms: u32,
    /// Tick when the last capture-probe sweep ran.
    media_probe_last: u64,
    /// Background auto-update state for installed builds.
    auto_update: bool,
    update_checking: bool,
    last_update_check: u64,
    /// Do not retry a failed install-helper launch before this tick.
    update_retry_after: u64,
    update_ready: Option<PathBuf>,
    update_status: String,
    /// Open Helium-style main menu popup, if any.
    menu: Option<menu::Menu>,
    /// Open Chromium-style downloads panel popup, if any.
    downloads_panel: Option<downloads_panel::DownloadsPanel>,
    /// Alice-styled WebHID chooser replacing WebView2's native dialog, if any.
    hid_chooser: Option<hid_chooser::HidChooser>,
    /// Native HID chooser restored after a fallback; never adopt it again.
    hid_ignored: HWND,
    /// Open rounded right-click menu popup, if any.
    context_menu: Option<context_menu::ContextMenu>,
    /// What the open page context menu acts on (selection, link, image).
    page_menu: PageMenuContext,
    /// Target of the open right-click menu (page, bookmark, address bar or
    /// downloads row).
    menu_target: context_menu::Target,
    /// Zoom that new tabs start at; saved from the zoom controls only.
    default_zoom: f64,
    /// Loading bar state of the active tab.
    loader: Loader,
    /// Address bar press that may become a drag selection: start x, start y
    /// and the anchor character index under the press.
    edit_press: Option<(i32, i32, i32)>,
    /// The address bar had focus when the window was deactivated (Alt-Tab,
    /// taskbar, another app). Activation returns focus to it instead of the
    /// page, so an address that was being typed is still there to edit.
    edit_was_focused: bool,
    /// `WM_MOUSELEAVE` tracking is armed; re-arming it on every mouse move
    /// is a wasted call while the pointer stays inside.
    mouse_tracked: bool,
    /// Loaded site icons (bookmark bar and tabs) keyed by host.
    favicons: HashMap<String, HICON>,
    /// Popup that just closed itself because another window was activated:
    /// tick of the close and popup kind. The next click on that popup's own
    /// toolbar button is the click that dismissed it and must not reopen it.
    popup_dismissed: Option<(u64, u8)>,
    /// DevTools windows already dressed in Alice's frame and layout.
    devtools_styled: Vec<isize>,
    /// Ticks spent looking for a just-opened DevTools window.
    devtools_tries: u32,
    check: check::Runtime,
    /// Engine creation failed and a repair retry is queued on the window.
    webview_repair_pending: bool,
    /// The one repair after an engine failure already ran in this launch.
    webview_repair: bool,
}

struct UpdateMessage {
    result: update::CheckResult,
    prepared: Option<Result<PathBuf, String>>,
}

/// Result posted from the image-save worker thread. `fallback` is the file
/// name used for an Interrupted entry when the download fails.
struct ImageSaveMessage {
    url: String,
    fallback: String,
    result: Result<(PathBuf, u64), String>,
}

/// Result posted from the wallpaper worker thread: the pixel size and BMP
/// path, or why the image could not be prepared.
struct WallpaperMessage {
    url: String,
    result: Result<(u32, u32, PathBuf), String>,
}

/// Result posted from the Medal link resolver thread: the borrowed request and
/// its WebView2 deferral plus the H.264 CDN target, when one was found.
struct MediaResolve {
    request: usize,
    deferral: usize,
    cdn: Option<String>,
    original: String,
    ms: u64,
}

struct TabHit {
    id: usize,
    rect: RECT,
    close: RECT,
    mute: RECT,
}

struct BookHit {
    index: usize,
    rect: RECT,
}

/// A press on a bookmark chip that becomes a drag reorder once the pointer
/// moves past a small threshold.
#[derive(Clone, Copy)]
struct BookmarkDrag {
    index: usize,
    start_x: i32,
    start_y: i32,
    x: i32,
    dragging: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Back,
    Forward,
    Reload,
    Star,
    Download,
    Menu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ZoomPart {
    Minus,
    Value,
    Plus,
}

#[derive(Clone, Copy)]
struct TabOverflow {
    rect: RECT,
    hidden: usize,
}

struct ChromeLayout {
    bar: Toolbar,
    tabs: Vec<TabHit>,
    new_tab: RECT,
    overflow: Option<TabOverflow>,
}

#[repr(C)]
struct MinMaxInfo {
    reserved: POINT,
    max_size: POINT,
    max_position: POINT,
    min_track_size: POINT,
    max_track_size: POINT,
}

struct Toolbar {
    back: RECT,
    forward: RECT,
    reload: RECT,
    edit: RECT,
    star: RECT,
    zoom: RECT,
    zoom_minus: RECT,
    zoom_value: RECT,
    zoom_plus: RECT,
    download: RECT,
    menu: RECT,
}

impl Toolbar {
    /// Part of the combined zoom control under a client point, if shown.
    fn zoom_at(&self, x: i32, y: i32) -> Option<ZoomPart> {
        if self.zoom.right <= self.zoom.left {
            return None;
        }
        for (part, rect) in [
            (ZoomPart::Minus, self.zoom_minus),
            (ZoomPart::Value, self.zoom_value),
            (ZoomPart::Plus, self.zoom_plus),
        ] {
            if inside(&rect, x, y) {
                return Some(part);
            }
        }
        None
    }

    fn rect(&self, tool: Tool) -> RECT {
        match tool {
            Tool::Back => self.back,
            Tool::Forward => self.forward,
            Tool::Reload => self.reload,
            Tool::Star => self.star,
            Tool::Download => self.download,
            Tool::Menu => self.menu,
        }
    }

    fn tool_at(&self, x: i32, y: i32) -> Option<Tool> {
        for tool in [
            Tool::Back,
            Tool::Forward,
            Tool::Reload,
            Tool::Star,
            Tool::Download,
            Tool::Menu,
        ] {
            let rect = self.rect(tool);
            if x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom {
                return Some(tool);
            }
        }
        None
    }
}

static mut APP: *mut App = ptr::null_mut();
static mut OLD_EDIT_PROC: WNDPROC = None;

unsafe fn app() -> &'static mut App {
    unsafe { &mut *APP }
}

fn sc(dpi: u32, value: i32) -> i32 {
    // Round to the nearest pixel: truncating turned 15 px at 125% into 18
    // instead of 19 and left controls a pixel off their crisp grid.
    ((value * dpi as i32 + 48) / 96).max(1)
}

fn scaled(app: &App, value: i32) -> i32 {
    sc(app.dpi, value)
}

fn active_index(app: &App) -> Option<usize> {
    if app.active < app.tabs.len() {
        Some(app.active)
    } else {
        None
    }
}

fn tab_index(app: &App, id: usize) -> Option<usize> {
    app.tabs.iter().position(|tab| tab.id == id)
}

fn active_id(app: &App) -> Option<usize> {
    active_index(app).map(|index| app.tabs[index].id)
}

fn active_core(app: &App) -> *mut c_void {
    active_index(app)
        .map(|index| app.tabs[index].core)
        .unwrap_or(ptr::null_mut())
}

/// Ask Windows to use dark native popup menus and context menus. The uxtheme
/// entry points are undocumented ordinals; if the call fails the menus simply
/// keep the system default and nothing else changes.
fn enable_dark_menus() {
    unsafe {
        let name = wide("uxtheme.dll");
        let module = LoadLibraryW(name.as_ptr());
        if module.is_null() {
            return;
        }
        let set = GetProcAddress(module, 135usize as *const u8);
        if !set.is_null() {
            let apply: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set);
            let _ = apply(2);
        }
        let flush = GetProcAddress(module, 136usize as *const u8);
        if !flush.is_null() {
            let apply: unsafe extern "system" fn() = std::mem::transmute(flush);
            apply();
        }
    }
}

pub fn run() {
    boot_mark("run_start");
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--update-check") {
        let result = update::check();
        let text = match &result {
            update::CheckResult::UpToDate(version) => format!("up-to-date {version}\n"),
            update::CheckResult::Available(info) => {
                format!("available {} {}\n", info.tag, info.setup_url)
            }
            update::CheckResult::Error(error) => format!("error {error}\n"),
        };
        let _ = fs::create_dir_all(app_dir());
        let _ = fs::write(app_dir().join("update-check.txt"), text);
        std::process::exit(if matches!(result, update::CheckResult::Error(_)) {
            1
        } else {
            0
        });
    }
    if args.iter().any(|arg| arg == "--webview2-check") {
        let ready = webview2_setup::check_report();
        std::process::exit(if ready { 0 } else { 1 });
    }
    // Parse the bundled list on a worker while the window and WebView2 start
    // (about 1 ms today; the worker keeps that cost off the window path). The
    // session below waits only if a request needs the rules before this worker
    // has finished. If the thread cannot start, the lazy session parses the
    // list on its first request instead.
    let _ = std::thread::Builder::new()
        .name("alice-filter-prefetch".to_string())
        .spawn(FilterEngine::bundled);
    let (check, targets) = check::parse_flags(&args);
    let target = check::target(check, &targets);
            let mut prefs = load_preferences();
        // Alice keeps no browsing history. Delete any file left by an older
        // build so no past visits stay on disk.
        let _ = fs::remove_file(app_dir().join("history.tsv"));
    check::apply_preferences(check, &mut prefs);
    let initial = initial_url(&target);
    let runtime = check::Runtime::new(check, &targets, &initial);
    boot_mark("prefs");

    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(ptr::null_mut(), COINIT_APARTMENTTHREADED);
        enable_dark_menus();
        reset_log();
        set_app_id();
        // One Alice per desktop. A second launch restores the window it finds
        // instead of paying for another WebView2 environment. The isolated
        // check runs skip the guard so they can never steal a real window.
        if check == Check::None {
            let mutex_name = wide("Local\\AliceBrowser.SingleInstance");
            let mutex = CreateMutexW(ptr::null_mut(), 0, mutex_name.as_ptr());
            if !mutex.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
                let class = wide("AliceNativeWindow");
                let existing = FindWindowW(class.as_ptr(), ptr::null());
                if !existing.is_null() {
                    // A link clicked in another app starts Alice with the URL.
                    // Hand it to the running window instead of dropping it.
                    if !initial.is_empty() {
                        forward_url(existing, &initial);
                    }
                    ShowWindow(existing, SW_RESTORE);
                    ShowWindow(existing, SW_SHOWMAXIMIZED);
                    SetForegroundWindow(existing);
                }
                return;
            }
        }
        if check == Check::None {
            // Make Alice a registered browser candidate in HKCU so Windows
            // Default apps lists it. Only the user can confirm the choice.
            // This runs after the single-instance guard so a forwarded link
            // does not touch the registry.
            if register_default_browser() {
                log("default browser capability registered");
            }
            // Ask Windows to skip fullscreen optimizations for Alice.exe.
            // Windows reads this compatibility flag at process start, so it
            // applies from the next launch.
            disable_fullscreen_optimizations();
        }

        if check == Check::Setup {
            webview2_setup::force_missing_for_check();
        }
        // Check WebView2 before the window that hosts it exists. Missing or
        // broken runtimes are installed silently (per-user when not elevated)
        // and the normal startup below continues with no restart.
        let Some(runtime_dir) = webview2_setup::ensure_runtime() else {
            CoUninitialize();
            return;
        };

        boot_mark("init");
        let instance = GetModuleHandleW(ptr::null());
        let class_name = wide("AliceNativeWindow");
        let brush_bg = CreateSolidBrush(BG);
        let icon_path = ensure_icon();
        let (big_icon, small_icon) = window_icon_sizes();
        let icon_big = load_icon(icon_path.as_deref(), big_icon);
        let icon_small = load_icon(icon_path.as_deref(), small_icon);

        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: instance,
            h_icon: icon_big,
            h_cursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbr_background: brush_bg,
            lpsz_menu_name: ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
        };
        if RegisterClassW(&class) == 0 {
            fatal("Alice could not register its window class.");
            return;
        }

        let title = wide("Alice");
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1200,
            800,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::null_mut(),
        );
        if hwnd.is_null() {
            fatal("Alice could not create its window.");
            return;
        }
        dark_frame(hwnd);
        if !icon_big.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG, icon_big as isize);
        }
        if !icon_small.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL, icon_small as isize);
        }

        let mut dpi = GetDpiForWindow(hwnd);
        if dpi == 0 {
            dpi = 96;
        }

        boot_mark("window_created");
        let face_ui = wide("Segoe UI");
        let settings = prefs.settings;
        let bookmarks_bar = prefs.bookmarks_bar;
        let session = Session::new_lazy(settings);
        boot_mark("session_ready");
        let bookmarks = load_bookmarks();
        let mut app = Box::new(App {
            hwnd,
            edit: ptr::null_mut(),
            hover: None,
            pressed: None,
            hover_zoom: None,
            pressed_zoom: None,
            hover_tab: None,
            hover_close: None,
            hover_mute: None,
            hover_bookmark: None,
            drag_bookmark: None,
            hover_new_tab: false,
            // Compact browser type: 13 px Segoe UI at thin weight (100).
            font_ui: ui_font(&face_ui, dpi, 13),
            font_small: ui_font(&face_ui, dpi, 11),
            brush_bg,
            brush_bar: CreateSolidBrush(BAR),
            brush_button: CreateSolidBrush(BUTTON_BG),
            brush_hot: CreateSolidBrush(BUTTON_HOT),
            brush_field: CreateSolidBrush(FIELD_BG),
            brush_accent: CreateSolidBrush(ACCENT),
            brush_line: CreateSolidBrush(LINE),
            brush_field_line: CreateSolidBrush(FIELD_LINE),
            brush_tab: CreateSolidBrush(ACTIVE_TAB),
            edit_rect: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            tabs: Vec::new(),
            active: usize::MAX,
            next_tab: 1,
            env: ptr::null_mut(),
            session,
            settings,
            bookmarks_bar,
            bookmarks,
            downloads: Vec::new(),
            next_download: 1,
            open_types: load_open_types(),
            auto_open: Vec::new(),
            download_tick_posted: false,
            download_timer_on: false,
            retired_ops: Vec::new(),
            orphan_tabs: Vec::new(),
            fullscreen: false,
            fullscreen_from_page: false,
            fullscreen_restore: None,
            dpi,
            initial,
            edit_focused: false,
            closed: Vec::new(),
            resting: false,
            moderate: false,
            zoom_until: 0,
            background_since: None,
            resting_since: None,
            rest_trimmed: false,
            energy: Energy::Awake,
            energy_scan_at: 0,
            idle_ms: IDLE_TICK_MS,
            media_probe_last: 0,
            auto_update: false,
            update_checking: false,
            last_update_check: 0,
            update_retry_after: 0,
            update_ready: None,
            update_status: String::new(),
            loader: Loader::default(),
            edit_press: None,
            edit_was_focused: false,
            mouse_tracked: false,
            menu: None,
            downloads_panel: None,
            hid_chooser: None,
            hid_ignored: ptr::null_mut(),
            context_menu: None,
            page_menu: PageMenuContext::default(),
            menu_target: context_menu::Target::Page,
            default_zoom: prefs.zoom,
            favicons: HashMap::new(),
            popup_dismissed: None,
            devtools_styled: Vec::new(),
            devtools_tries: 0,
            check: runtime,
            webview_repair_pending: false,
            webview_repair: false,
        });

        APP = &mut *app;
        boot_mark("app_ready");
        build_chrome(&mut app);
        layout(&mut app);
        bookmark_ui::refresh_favicons(&mut app);
        SetTimer(hwnd, TIMER_IDLE, IDLE_TICK_MS, ptr::null_mut());
        if check == Check::Idle {
            SetTimer(
                hwnd,
                check::TIMER_CHECK,
                check::CHECK_TICK_MS,
                ptr::null_mut(),
            );
        }

        boot_mark("chrome_ready");
        if app.settings.ephemeral && check == Check::None {
            // The previous launch's cookies, cache and storage are erased before
            // a new engine starts, so the next session begins from zero. Check
            // runs never erase a profile, even without ALICE_DATA_DIR.
            purge_profile();
        }
        // Cache and GPU shader cache folders are always rebuilt, so they never
        // survive a restart even when sign-ins stay.
        purge_caches();
        // Ask for the WebView2 environment and the first controller before the
        // window is shown. The environment callback can run inside this call
        // and requests the controller; the controller, script and navigation
        // callbacks arrive through the message loop below, after ShowWindow.
        // The activate_tab calls made on the hidden window are harmless and
        // focus_address runs again once the window is visible. The engine
        // boots its browser process while the first paint runs, so the window
        // show overlaps the asynchronous controller creation instead of
        // delaying it.
        start_engine(&mut app, Some(runtime_dir));
        // Alice opens filling the screen (maximized), never minimized.
        ShowWindow(hwnd, SW_SHOWMAXIMIZED);
        UpdateWindow(hwnd);
        boot_mark("window_shown");
        init_energy(&mut app);
        app.auto_update = check == Check::None
            && std::env::var_os("ALICE_DATA_DIR").is_none()
            && std::env::var_os("ALICE_NO_UPDATE").is_none()
            && update::is_installed_build();
        if app.auto_update {
            spawn_update_check(&mut app);
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        CoUninitialize();
        drop(app);
    }
}

fn initial_url(target: &str) -> String {
    let target = target.trim();
    if target.is_empty() {
        return String::new();
    }
    if target.starts_with("file:///") {
        return target.to_string();
    }
    match resolve(target) {
        Some(Resolution::Navigate(url)) => url.to_string(),
        Some(Resolution::Search { url, .. }) => url.to_string(),
        None => String::new(),
    }
}

fn set_app_id() {
    unsafe {
        let id = wide("Alice.Browser");
        let _ = SetCurrentProcessExplicitAppUserModelID(id.as_ptr());
    }
}

/// Create a registry key under HKCU and set one string value when it differs
/// from what is already stored. A normal launch changes nothing, so the
/// registry is not rewritten every time Alice starts.
fn reg_string(key: &str, name: Option<&str>, value: &str) -> bool {
    unsafe {
        let sub = wide(key);
        let mut handle: HKEY = ptr::null_mut();
        let mut disposition = 0u32;
        let created = RegCreateKeyExW(
            hkey_current_user(),
            sub.as_ptr(),
            0,
            ptr::null(),
            0,
            0x0002_001f, // KEY_READ | KEY_WRITE
            ptr::null_mut(),
            &mut handle,
            &mut disposition,
        );
        if created != 0 || handle.is_null() {
            return false;
        }
        let name_w = name.map(wide);
        let name_ptr = name_w.as_ref().map_or(ptr::null(), |text| text.as_ptr());
        let data = wide(value);
        let bytes = (data.len() * 2) as u32;
        let mut kind = 0u32;
        let mut stored = vec![0u16; data.len()];
        let mut got = (stored.len() * 2) as u32;
        let queried = RegQueryValueExW(
            handle,
            name_ptr,
            ptr::null_mut(),
            &mut kind,
            stored.as_mut_ptr() as *mut u8,
            &mut got,
        );
        let unchanged = queried == 0 && kind == 1 && got == bytes && stored == data;
        let ok = unchanged
            || RegSetValueExW(
                handle,
                name_ptr,
                0,
                1, // REG_SZ
                data.as_ptr() as *const u8,
                bytes,
            ) == 0;
        RegCloseKey(handle);
        ok
    }
}

/// Read one REG_SZ value under HKCU. `None` when the key, value or type is
/// not a string.
fn reg_string_value(key: &str, name: &str) -> Option<String> {
    unsafe {
        let sub = wide(key);
        let mut handle: HKEY = ptr::null_mut();
        let mut disposition = 0u32;
        let created = RegCreateKeyExW(
            hkey_current_user(),
            sub.as_ptr(),
            0,
            ptr::null(),
            0,
            0x0001_0019, // KEY_READ | KEY_QUERY_VALUE
            ptr::null_mut(),
            &mut handle,
            &mut disposition,
        );
        if created != 0 || handle.is_null() {
            return None;
        }
        let name_w = wide(name);
        let mut kind = 0u32;
        let mut buffer = vec![0u16; 1024];
        let mut bytes = (buffer.len() * 2) as u32;
        let queried = RegQueryValueExW(
            handle,
            name_w.as_ptr(),
            ptr::null_mut(),
            &mut kind,
            buffer.as_mut_ptr() as *mut u8,
            &mut bytes,
        );
        RegCloseKey(handle);
        if queried != 0 || kind != 1 {
            return None;
        }
        let units = (bytes as usize / 2).min(buffer.len());
        let text = String::from_utf16_lossy(&buffer[..units]);
        Some(text.trim_end_matches('\0').to_string())
    }
}

/// The AppCompatFlags Layers value for a path that turns fullscreen
/// optimizations off. `None` when the stored value already has the flag.
fn layer_value_with_flag(existing: &str) -> Option<String> {
    const FLAG: &str = "DISABLEDXMAXIMIZEDWINDOWEDMODE";
    let tokens: Vec<&str> = existing.split_whitespace().collect();
    if tokens.contains(&"~") && tokens.contains(&FLAG) {
        return None;
    }
    let mut out: Vec<&str> = Vec::with_capacity(tokens.len() + 2);
    out.push("~");
    for token in tokens {
        if token != "~" && token != FLAG {
            out.push(token);
        }
    }
    out.push(FLAG);
    Some(out.join(" "))
}

/// Turn off Windows fullscreen optimizations for Alice's executable through
/// the per-user compatibility layers key. Other flags for the same path stay.
fn disable_fullscreen_optimizations() -> bool {
    const KEY: &str = r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let exe = exe.to_string_lossy();
    let existing = reg_string_value(KEY, &exe).unwrap_or_default();
    let Some(value) = layer_value_with_flag(&existing) else {
        return true;
    };
    reg_string(KEY, Some(&exe), &value)
}

/// Register Alice as a per-user browser candidate: StartMenuInternet client,
/// HTTP/HTTPS and web document associations, and the RegisteredApplications
/// entry that Windows Default apps reads. Windows still requires the user to
/// confirm the default in Settings; this makes Alice appear there.
fn register_default_browser() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let exe = exe.to_string_lossy();
    let quoted = format!("\"{exe}\"");
    let open = format!("\"{exe}\" \"%1\"");
    let icon = format!("\"{exe}\",0");
    let caps = r"Software\Clients\StartMenuInternet\Alice\Capabilities";
    let mut ok = true;
    ok &= reg_string(caps, Some("ApplicationName"), "Alice");
    ok &= reg_string(
        caps,
        Some("ApplicationDescription"),
        "Alice - fast, quiet, private",
    );
    ok &= reg_string(caps, Some("ApplicationIcon"), &icon);
    let urls = format!(r"{caps}\URLAssociations");
    ok &= reg_string(&urls, Some("http"), "AliceHTML");
    ok &= reg_string(&urls, Some("https"), "AliceHTML");
    let files = format!(r"{caps}\FileAssociations");
    for ext in [".htm", ".html", ".shtml", ".xht", ".xhtml"] {
        ok &= reg_string(&files, Some(ext), "AliceHTML");
    }
    ok &= reg_string(
        r"Software\RegisteredApplications",
        Some("Alice"),
        caps,
    );
    let client = r"Software\Clients\StartMenuInternet\Alice";
    ok &= reg_string(&format!(r"{client}\DefaultIcon"), None, &icon);
    ok &= reg_string(&format!(r"{client}\shell\open\command"), None, &quoted);
    ok &= reg_string(
        r"Software\Classes\AliceHTML",
        None,
        "Alice HTML Document",
    );
    ok &= reg_string(r"Software\Classes\AliceHTML\DefaultIcon", None, &icon);
    ok &= reg_string(
        r"Software\Classes\AliceHTML\Application",
        Some("ApplicationName"),
        "Alice",
    );
    ok &= reg_string(
        r"Software\Classes\AliceHTML\Application",
        Some("ApplicationIcon"),
        &icon,
    );
    ok &= reg_string(r"Software\Classes\AliceHTML\shell\open\command", None, &open);
    ok
}

/// Start the uninstaller next to the installed executable: `Uninstall
/// Alice.exe` when the package installed it (it stops Alice, runs
/// unins000.exe silently and deletes every folder, shortcut and registry key),
/// else Inno's own unins000.exe. The window closes right away so the
/// uninstaller can remove the program files.
fn uninstall_app() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(dir) = exe.parent() else {
        return false;
    };
    let full = dir.join("Uninstall Alice.exe");
    let uninstaller = if full.is_file() {
        full
    } else {
        dir.join("unins000.exe")
    };
    if !uninstaller.is_file() {
        return false;
    }
    match std::process::Command::new(&uninstaller).spawn() {
        Ok(_) => true,
        Err(error) => {
            log(&format!("uninstall could not start · {error}"));
            false
        }
    }
}

/// Open the Windows Default apps page directly on Alice's entry. Windows 11
/// 22H2 with the 2023-04 update or later honours registeredAppUser; older
/// builds fall back to the main Default apps page.
unsafe fn open_default_apps() {
    unsafe {
        let verb = wide("open");
        let target = wide("ms-settings:defaultapps?registeredAppUser=Alice");
        let opened = ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        );
        if opened as isize <= 32 {
            let fallback = wide("ms-settings:defaultapps");
            ShellExecuteW(
                ptr::null_mut(),
                verb.as_ptr(),
                fallback.as_ptr(),
                ptr::null(),
                ptr::null(),
                SW_SHOWNORMAL,
            );
        }
    }
}

/// Hand a URL from a second launch to the running window.
unsafe fn forward_url(hwnd: HWND, url: &str) {
    let data = wide(url);
    let copy = COPYDATASTRUCT {
        dw_data: 1,
        cb_data: (data.len() * 2) as u32,
        lp_data: data.as_ptr() as *mut c_void,
    };
    unsafe {
        SendMessageW(
            hwnd,
            WM_COPYDATA,
            0,
            &copy as *const COPYDATASTRUCT as isize,
        );
    }
}

/// Delete the previous session's WebView2 profile. Called before the engine
/// starts so cookies, cache, storage and GPU shader caches never survive a
/// restart; settings and bookmarks live outside this folder.
fn purge_profile() {
    let dir = app_dir().join("WebView2");
    if dir.exists() {
        let _ = fs::remove_dir_all(dir);
    }
}

/// Cache, code cache and GPU shader cache folders inside the WebView2 profile.
/// Cookies, sign-ins and local storage are not in this list and stay.
fn profile_cache_paths(profile: &Path) -> Vec<PathBuf> {
    const CACHE_DIRS: [&str; 16] = [
        "Default/Cache",
        "Default/AutofillAiModelCache",
        "Default/Code Cache",
        "Default/GPUCache",
        "Default/DawnGraphiteCache",
        "Default/DawnWebGPUCache",
        "Default/Media Cache",
        "Default/Service Worker/CacheStorage",
        "Default/Service Worker/ScriptCache",
        "Default/Shared Dictionary",
        "GPUPersistentCache",
        "GrShaderCache",
        "ShaderCache",
        "component_crx_cache",
        "Crashpad",
        "BrowserMetrics",
    ];
    CACHE_DIRS.iter().map(|dir| profile.join(dir)).collect()
}

/// Erase every cache folder under one profile. Missing folders are ignored.
fn purge_cache_dirs(profile: &Path) {
    for path in profile_cache_paths(profile) {
        let _ = fs::remove_dir_all(path);
    }
}

/// Erase the WebView2 cache folders on start and exit. The engine rebuilds
/// them on the next page load, so no history or sign-in is lost.
fn purge_caches() {
    purge_cache_dirs(&app_dir().join("WebView2").join("EBWebView"));
}

/// Repeat the cache erase for a short time while WebView2 lets go of its
/// cache files during shutdown. Returns the number of folders still present.
fn purge_caches_until_released(max_ms: u64) -> usize {
    let profile = app_dir().join("WebView2").join("EBWebView");
    let paths = profile_cache_paths(&profile);
    let start = Instant::now();
    loop {
        for path in &paths {
            let _ = fs::remove_dir_all(path);
        }
        let left = paths.iter().filter(|path| path.exists()).count();
        if left == 0 || start.elapsed().as_millis() as u64 >= max_ms {
            return left;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}


/// `ALICE_TRACE` is read once per process: `log()` runs on engine callbacks
/// and env lookups allocate, so the flag is cached after the first read.
fn trace_env() -> bool {
    static TRACE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TRACE.get_or_init(|| std::env::var_os("ALICE_TRACE").is_some())
}

/// `ALICE_NO_REST` likewise, read by the idle governor every tick.
fn no_rest_env() -> bool {
    static NO_REST: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *NO_REST.get_or_init(|| std::env::var_os("ALICE_NO_REST").is_some())
}

fn reset_log() {
    // A traced run starts from an empty log, so app.log stays bounded to
    // one session instead of growing across launches forever.
    let _ = fs::remove_file(app_dir().join("app.log"));
}

fn log(line: &str) {
    if !trace_env() {
        return;
    }
    let dir = app_dir();
    let _ = fs::create_dir_all(&dir);
    if let Ok(mut file) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("app.log"))
    {
        let _ = writeln!(file, "{line}");
    }
}

/// Opt-in startup timing marks. `ALICE_TRACE=1` buffers marks while the
/// window and first tab start, then writes them to app.log before the first
/// "tab 1 ready" line so measurements can see the time spent in each stage.
fn boot_mark(label: &'static str) {
    if BOOT_FLUSHED.load(Ordering::Relaxed) || !trace_env() {
        return;
    }
    let start = BOOT_START.get_or_init(Instant::now);
    if let Ok(mut marks) = BOOT_MARKS.get_or_init(|| Mutex::new(Vec::new())).lock() {
        marks.push((label, start.elapsed().as_secs_f64() * 1000.0));
    }
}

fn boot_flush() {
    if !trace_env() {
        return;
    }
    let Some(marks) = BOOT_MARKS.get() else {
        return;
    };
    let Ok(mut marks) = marks.lock() else {
        return;
    };
    if marks.is_empty() {
        return;
    }
    let mut out = String::new();
    for (label, ms) in marks.drain(..) {
        out.push_str(&format!("boot {label} {ms:.1} ms\n"));
    }
    let dir = app_dir();
    let _ = fs::create_dir_all(&dir);
    if let Ok(mut file) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("app.log"))
    {
        let _ = file.write_all(out.as_bytes());
    }
    BOOT_FLUSHED.store(true, Ordering::Relaxed);
}

static BOOT_START: OnceLock<Instant> = OnceLock::new();
static BOOT_MARKS: OnceLock<Mutex<Vec<(&'static str, f64)>>> = OnceLock::new();
static BOOT_FLUSHED: AtomicBool = AtomicBool::new(false);

fn app_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ALICE_DATA_DIR") {
        return PathBuf::from(dir);
    }
    let local = std::env::var_os("LOCALAPPDATA").unwrap_or_default();
    PathBuf::from(local).join("Alice")
}

fn settings_path() -> PathBuf {
    app_dir().join("settings.conf")
}

fn bookmarks_path() -> PathBuf {
    app_dir().join("bookmarks.tsv")
}

fn open_types_path() -> PathBuf {
    app_dir().join("open_types.txt")
}

/// File extension of a download name, lowercased without the dot, when it is
/// a plain alphanumeric suffix of 1-10 characters ("notes.PDF" -> "pdf").
fn download_extension(name: &str) -> Option<String> {
    let (stem, ext) = name.rsplit_once('.')?;
    if stem.is_empty()
        || ext.is_empty()
        || ext.len() > 10
        || !ext.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return None;
    }
    Some(ext.to_ascii_lowercase())
}

/// Types that never open by themselves on completion and cannot be saved to
/// "Always open files of this type": Chromium's dangerous set plus Windows
/// Script Host and scriptlet types, compiled help and certificates that
/// Windows opens or runs, and disk images, which Windows mounts on open.
/// Extensions must be plain ASCII letters or digits (`download_extension`),
/// so hyphenated shell types such as `search-ms` or `settingcontent-ms` are
/// refused before this list is reached.
fn always_open_allowed(name: &str) -> bool {
    let Some(ext) = download_extension(name) else {
        return false;
    };
    !matches!(
        ext.as_str(),
        "exe" | "com" | "bat" | "cmd" | "scr" | "pif" | "msi" | "msp" | "mst" | "cpl"
            | "hta" | "vbs" | "vbe" | "vb" | "js" | "jse" | "wsf" | "wsh" | "ws" | "wsc"
            | "sct" | "shb" | "ps1" | "psm1" | "msc" | "jar" | "reg" | "lnk" | "inf"
            | "url" | "scf" | "gadget" | "chm" | "hlp" | "crt" | "diagcab" | "appref-ms"
            | "appx" | "msix" | "dll" | "sys" | "iso" | "img" | "vhd" | "vhdx"
    )
}

/// Parse `open_types.txt`: one bare extension per line, lowercased and
/// deduplicated; dangerous or malformed entries are dropped.
fn parse_open_types(text: &str) -> Vec<String> {
    let mut types: Vec<String> = Vec::new();
    for line in text.lines() {
        let ext = line.trim().trim_start_matches('.').to_ascii_lowercase();
        let sample = format!("file.{ext}");
        if download_extension(&sample).as_deref() == Some(ext.as_str())
            && always_open_allowed(&sample)
            && !types.iter().any(|known| *known == ext)
        {
            types.push(ext);
        }
    }
    types
}

fn load_open_types() -> Vec<String> {
    fs::read_to_string(open_types_path())
        .map(|text| parse_open_types(&text))
        .unwrap_or_default()
}

fn save_open_types(types: &[String]) {
    let _ = fs::create_dir_all(app_dir());
    let _ = fs::write(open_types_path(), types.join("\n"));
}

/// Folder where engine downloads are saved. `ALICE_DOWNLOAD_DIR` overrides
/// the user's Downloads folder for isolated proof runs.
fn download_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("ALICE_DOWNLOAD_DIR") {
        return PathBuf::from(dir);
    }
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        let downloads = PathBuf::from(profile).join("Downloads");
        if downloads.is_dir() {
            return downloads;
        }
    }
    app_dir().join("Downloads")
}

/// Pick a free file path in `dir` for a suggested file name: `name.ext`,
/// then `name (1).ext`, `name (2).ext`, and so on. A path outside `dir` is
/// reduced to its file name so a page can never choose where Alice writes.
fn unique_download_path(dir: &std::path::Path, suggested: &str) -> PathBuf {
    let raw = suggested.rsplit(['\\', '/']).next().unwrap_or("");
    let cleaned: String = raw
        .chars()
        .filter(|ch| !ch.is_control() && !matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        .collect();
    let name = if cleaned.trim().is_empty() {
        "download".to_string()
    } else {
        cleaned.trim().to_string()
    };
    let (stem, extension) = match name.rfind('.') {
        Some(at) if at > 0 => (&name[..at], &name[at..]),
        _ => (name.as_str(), ""),
    };
    let first = dir.join(&name);
    if !first.exists() {
        return first;
    }
    for number in 1..10_000u32 {
        let candidate = dir.join(format!("{stem} ({number}){extension}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!("{stem}-{}", std::process::id()))
}

/// Native Windows path text for WebView2's save target. Forward slashes in
/// an `ALICE_DOWNLOAD_DIR` override would make the engine interrupt the save.
fn native_path_text(path: &std::path::Path) -> String {
    path.to_string_lossy().replace('/', "\\")
}

struct Preferences {
    settings: Settings,
    bookmarks_bar: bool,
    /// Zoom remembered from the menu bar zoom controls; new tabs start here.
    zoom: f64,
}

/// Keep a remembered zoom inside the range the browser can show; anything
/// else (missing, corrupt, out of range) falls back to the 90% default.
fn sanitize_zoom(zoom: f64) -> f64 {
    if zoom.is_finite() && (0.25..=5.0).contains(&zoom) {
        zoom
    } else {
        DEFAULT_ZOOM
    }
}

fn parse_preferences(text: &str) -> Preferences {
    let mut prefs = Preferences {
        settings: Settings::strict(),
        bookmarks_bar: true,
        zoom: DEFAULT_ZOOM,
    };
    let mut version = 1u32;
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        let on = matches!(value, "1" | "true" | "yes" | "on");
        match key.trim() {
            "settings_version" => version = value.parse().unwrap_or(1),
            "block_ads" => prefs.settings.block_ads = on,
            "strip_trackers" => prefs.settings.strip_trackers = on,
            "https_upgrade" => prefs.settings.https_upgrade = on,
            "strict_referrer" => prefs.settings.strict_referrer = on,
            "ephemeral" => prefs.settings.ephemeral = on,
            "cosmetic_css" => prefs.settings.cosmetic_css = on,
            "bookmarks_bar" => prefs.bookmarks_bar = on,
            "zoom" => prefs.zoom = sanitize_zoom(value.parse().unwrap_or(DEFAULT_ZOOM)),
            _ => {}
        }
    }
    if version < SETTINGS_VERSION {
        // 1.1.1 and older wrote ephemeral=1 whenever any switch was saved.
        // Reset it once so the new opt-in default reaches upgraded profiles.
        prefs.settings.ephemeral = false;
    }
    prefs
}

fn load_preferences() -> Preferences {
    match fs::read_to_string(settings_path()) {
        Ok(text) => parse_preferences(&text),
        Err(_) => Preferences {
            settings: Settings::strict(),
            bookmarks_bar: true,
            zoom: DEFAULT_ZOOM,
        },
    }
}

fn save_preferences(settings: Settings, bookmarks_bar: bool, zoom: f64) {
    let _ = fs::create_dir_all(app_dir());
    let _ = fs::write(
        settings_path(),
        format!(
            "settings_version={}\nblock_ads={}\nstrip_trackers={}\nhttps_upgrade={}\nstrict_referrer={}\nephemeral={}\ncosmetic_css={}\nbookmarks_bar={}\nzoom={:.4}\n",
            SETTINGS_VERSION,
            settings.block_ads as u8,
            settings.strip_trackers as u8,
            settings.https_upgrade as u8,
            settings.strict_referrer as u8,
            settings.ephemeral as u8,
            settings.cosmetic_css as u8,
            bookmarks_bar as u8,
            sanitize_zoom(zoom),
        ),
    );
}

fn clean_field(text: &str) -> String {
    text.replace('\t', " ")
        .replace('\r', " ")
        .replace('\n', " ")
        .trim()
        .to_string()
}

/// Parse `bookmarks.tsv`: one `url<TAB>title` line per bookmark. An empty
/// title is valid and means an icon-only bookmark.
fn parse_bookmarks(text: &str) -> Vec<Bookmark> {
    text.lines()
        .filter_map(|line| {
            let (url, title) = line.split_once('\t')?;
            if url.is_empty() {
                return None;
            }
            Some(Bookmark {
                url: url.to_string(),
                title: clean_field(title),
            })
        })
        .take(500)
        .collect()
}

fn format_bookmarks(bookmarks: &[Bookmark]) -> String {
    let mut output = String::new();
    for bookmark in bookmarks {
        output.push_str(&clean_field(&bookmark.url));
        output.push('\t');
        output.push_str(&clean_field(&bookmark.title));
        output.push('\n');
    }
    output
}

fn load_bookmarks() -> Vec<Bookmark> {
    match fs::read_to_string(bookmarks_path()) {
        Ok(text) => parse_bookmarks(&text),
        Err(_) => Vec::new(),
    }
}

fn save_bookmarks(bookmarks: &[Bookmark]) {
    let _ = fs::create_dir_all(app_dir());
    let _ = fs::write(bookmarks_path(), format_bookmarks(bookmarks));
}

fn add_bookmark(bookmarks: &mut Vec<Bookmark>, url: String, title: String) {
    bookmarks.push(Bookmark { title, url });
}

fn active_page(app: &App) -> Option<(String, String)> {
    let index = active_index(app)?;
    let tab = &app.tabs[index];
    let url = Url::parse(&tab.url)?;
    if url.scheme != "http" && url.scheme != "https" {
        return None;
    }
    Some((tab.url.clone(), tab.title.clone()))
}

fn page_is_bookmarked(app: &App) -> bool {
    // Paint-rate check: compare the stored URL directly instead of parsing
    // it and cloning the page (and title) on every repaint.
    let Some(index) = active_index(app) else {
        return false;
    };
    let url = &app.tabs[index].url;
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return false;
    }
    app.bookmarks.iter().any(|bookmark| bookmark.url == *url)
}

unsafe fn update_star(app: &App) {
    unsafe {
        InvalidateRect(app.hwnd, ptr::null(), 0);
    }
}

unsafe fn toggle_bookmark(app: &mut App) {
    let Some((url, title)) = active_page(app) else {
        return;
    };
    if let Some(position) = app
        .bookmarks
        .iter()
        .position(|bookmark| bookmark.url == url)
    {
        app.bookmarks.remove(position);
        log(&format!("bookmark removed · {url}"));
    } else {
        add_bookmark(
            &mut app.bookmarks,
            url.clone(),
            if title.is_empty() { url.clone() } else { title },
        );
        log(&format!("bookmark added · {url}"));
    }
    save_bookmarks(&app.bookmarks);
    bookmark_ui::refresh_favicons(app);
    update_star(app);
    // The bookmark bar changes the page bounds; move WebView2 down at once so
    // it never covers the new bar until the next tab switch.
    layout(app);
}

/// Show or hide the bookmarks bar. The choice is saved with the other
/// preferences and takes effect at once, moving the page bounds with it.
unsafe fn toggle_bookmarks_bar(app: &mut App) {
    app.bookmarks_bar = !app.bookmarks_bar;
    save_preferences(app.settings, app.bookmarks_bar, app.default_zoom);
    layout(app);
    InvalidateRect(app.hwnd, ptr::null(), 1);
}

/// Re-render an open Settings tab so its Bookmarks bar row matches the real
/// bar state after a toggle that did not come from a click on that row.
unsafe fn refresh_settings_if_open(app: &mut App) {
    let Some(index) = active_index(app) else {
        return;
    };
    if app.tabs[index].url.starts_with("alice:settings") {
        refresh_internal_page(app, index, "alice:settings");
    }
}

fn internal_title(page: &str) -> &'static str {
    match page {
        "alice:bookmarks" => "Bookmarks",
        "alice:settings" => "Settings",
        _ => "Alice",
    }
}

unsafe fn copy_wide(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while unsafe { *ptr.add(len) } != 0 {
        len += 1;
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(ptr, len) })
}

/// Permission policy: autoplay is always allowed; microphone and camera only
/// when the request comes from a user click or key gesture. The live-fixture
/// flag `ALICE_FAKE_MEDIA` also lets a synthetic capture start without a
/// gesture so the media-hold proof can run unattended; it never affects a
/// normal launch.
fn permission_allowed(kind: i32, user_initiated: bool, fake_media: bool) -> bool {
    if kind == webview2::PERMISSION_AUTOPLAY {
        return true;
    }
    if kind == webview2::PERMISSION_MICROPHONE || kind == webview2::PERMISSION_CAMERA {
        return user_initiated || fake_media;
    }
    false
}

fn is_youtube_host(host: &str) -> bool {
    host == "youtube.com"
        || host.ends_with(".youtube.com")
        || host == "youtube-nocookie.com"
        || host.ends_with(".youtube-nocookie.com")
}

unsafe extern "system" fn on_ad_script(
    app_ptr: *mut c_void,
    tag: usize,
    generation: u64,
    hr: i32,
    id: *const u16,
) {
    if app_ptr.is_null() {
        return;
    }
    if hr < 0 {
        log(&format!(
            "ad script registration failed for tab {tag} (0x{:08X})",
            hr as u32
        ));
        let app = unsafe { &mut *(app_ptr as *mut App) };
        if let Some(index) = tab_index(app, tag) {
            if app.tabs[index].ad_script_gen == generation {
                app.tabs[index].ad_script_pending = false;
                unsafe { start_tab_navigation_if_ready(app, tag) };
            }
        }
        return;
    }
    let id = unsafe { copy_wide(id) };
    let app = unsafe { &mut *(app_ptr as *mut App) };
    let Some(index) = tab_index(app, tag) else {
        return;
    };
    let core = app.tabs[index].core;
    if core.is_null() || app.tabs[index].ad_script_gen != generation {
        return;
    }
    if id.is_empty() {
        app.tabs[index].ad_script_pending = false;
        unsafe { start_tab_navigation_if_ready(app, tag) };
        return;
    }
    if !app.settings.block_ads {
        // The toggle changed while registration was in flight.
        app.tabs[index].ad_script_id.clear();
        app.tabs[index].ad_reload_pending = false;
        app.tabs[index].ad_script_pending = false;
        let removed = unsafe { webview2::core_remove_document_script(core, &id) };
        if removed < 0 {
            log(&format!(
                "ad script removal failed for tab {tag} (0x{:08X})",
                removed as u32
            ));
        }
        unsafe { start_tab_navigation_if_ready(app, tag) };
        return;
    }
    if app.tabs[index].ad_script_id.is_empty() {
        app.tabs[index].ad_script_id = id;
        log(&format!("ad script active · tab {tag}"));
    } else {
        // A registration raced an earlier one; drop the duplicate so no
        // active script is left without a tracked id.
        let removed = unsafe { webview2::core_remove_document_script(core, &id) };
        if removed < 0 {
            log(&format!(
                "ad script duplicate cleanup failed for tab {tag} (0x{:08X})",
                removed as u32
            ));
        }
    }
    app.tabs[index].ad_script_pending = false;
    unsafe { start_tab_navigation_if_ready(app, tag) };
    if app.tabs[index].ad_reload_pending {
        app.tabs[index].ad_reload_pending = false;
        unsafe {
            webview2::core_reload(core);
        }
        log(&format!("ad script toggle reload · tab {tag}"));
    }
}

/// Add or remove the YouTube ad script for the current block-ads setting.
/// Open YouTube tabs reload so the new setting applies to the current page at
/// once; other tabs only need the registration for future navigations.
unsafe fn sync_ad_scripts(app: &mut App) {
    let enabled = app.settings.block_ads;
    let app_ptr = app as *mut App as *mut c_void;
    for index in 0..app.tabs.len() {
        let core = app.tabs[index].core;
        if core.is_null() {
            continue;
        }
        let id = app.tabs[index].ad_script_id.clone();
        let tag = app.tabs[index].id;
        let generation = app.tabs[index].ad_script_gen;
        let youtube = is_youtube_host(&app.tabs[index].host);
        if enabled {
            if id.is_empty() {
                if youtube {
                    app.tabs[index].ad_reload_pending = true;
                }
                unsafe {
                    webview2::core_add_document_script(
                        core,
                        YOUTUBE_AD_SCRIPT,
                        app_ptr,
                        tag,
                        generation,
                        on_ad_script,
                    );
                }
            } else if youtube {
                unsafe {
                    webview2::core_reload(core);
                }
            }
        } else {
            app.tabs[index].ad_reload_pending = false;
            if !id.is_empty() {
                app.tabs[index].ad_script_id.clear();
                let removed = unsafe { webview2::core_remove_document_script(core, &id) };
                if removed < 0 {
                    log(&format!(
                        "ad script removal failed for tab {tag} (0x{:08X})",
                        removed as u32
                    ));
                }
            }
            if youtube {
                unsafe {
                    webview2::core_reload(core);
                }
            }
        }
    }
}

/// Apply a toggle or action from the settings page. The click cancels the
/// navigation and re-renders the internal page in place, so the settings tab
/// never turns into a failed `alice:` load.
unsafe fn apply_settings_command(app: &mut App, index: usize, uri: &str) {
    let Some(query) = uri.strip_prefix("alice:settings?") else {
        return;
    };
    let (action, value) = query.split_once('=').unwrap_or((query, ""));
    if action == "toggle" && value == "bookmarks_bar" {
        toggle_bookmarks_bar(app);
        refresh_internal_page(app, index, "alice:settings");
        return;
    }
    let ads_toggled = action == "toggle" && value == "block_ads";
    if action == "action" {
        match value {
            "default" => {
                register_default_browser();
                open_default_apps();
            }
            "uninstall" => {
                if uninstall_app() {
                    log("uninstaller started");
                    PostMessageW(app.hwnd, WM_CLOSE, 0, 0);
                } else {
                    log("uninstaller not found");
                }
            }
            _ => {}
        }
        return;
    }
    match (action, value) {
        ("toggle", "block_ads") => app.settings.block_ads = !app.settings.block_ads,
        ("toggle", "https_upgrade") => app.settings.https_upgrade = !app.settings.https_upgrade,
        ("toggle", "strip_trackers") => app.settings.strip_trackers = !app.settings.strip_trackers,
        ("toggle", "strict_referrer") => {
            app.settings.strict_referrer = !app.settings.strict_referrer
        }
        ("toggle", "ephemeral") => app.settings.ephemeral = !app.settings.ephemeral,
        ("toggle", "cosmetic_css") => app.settings.cosmetic_css = !app.settings.cosmetic_css,
        ("clear", "cache") => app.session.wipe(),
        _ => return,
    }
    save_preferences(app.settings, app.bookmarks_bar, app.default_zoom);
    app.session = Session::new(app.settings);
    if let Some(active) = active_index(app) {
        if let Some(url) = Url::parse(&app.tabs[active].url) {
            app.session.set_top_level(&url.host.to_string());
        }
    }
    if ads_toggled {
        sync_ad_scripts(app);
    }
    refresh_internal_page(app, index, "alice:settings");
}

/// Re-render an internal page in its existing tab without a network load.
unsafe fn refresh_internal_page(app: &mut App, index: usize, page: &str) {
    let html = internal_page_html(app, page);
    let core = {
        let Some(tab) = app.tabs.get_mut(index) else {
            return;
        };
        tab.set_url(page.to_string());
        tab.title = internal_title(page).to_string();
        tab.pending_document.clear();
        tab.core
    };
    apply_tab_zoom(app, index, page);
    if !core.is_null() {
        webview2::core_navigate_to_string(core, &html);
    }
    if active_index(app) == Some(index) {
        show_address(app, page);
        update_window_title(app);
        layout(app);
    }
    InvalidateRect(app.hwnd, ptr::null(), 1);
}

/// Apply an Edit or Delete action from the bookmarks page. Editing is posted
/// to the window queue so the modal editor never opens inside a WebView2
/// callback.
unsafe fn apply_bookmarks_command(app: &mut App, index: usize, uri: &str) {
    let Some(query) = uri.strip_prefix("alice:bookmarks?") else {
        return;
    };
    let (action, value) = query.split_once('=').unwrap_or((query, ""));
    let Ok(bookmark) = value.parse::<usize>() else {
        return;
    };
    if bookmark >= app.bookmarks.len() {
        return;
    }
    match action {
        "edit" => {
            PostMessageW(app.hwnd, WM_APP_EDIT_BOOKMARK, index, bookmark as isize);
        }
        "delete" => {
            bookmark_ui::delete_bookmark(app, bookmark);
            refresh_internal_page(app, index, "alice:bookmarks");
        }
        _ => {}
    }
}

fn downloads_active_in(downloads: &[DownloadEntry]) -> bool {
    downloads.iter().any(|entry| entry.active)
}

fn downloads_visible_in(downloads: &[DownloadEntry]) -> bool {
    downloads.iter().any(|entry| entry.active || !entry.checked)
}

/// True when a download started by this tab id is still running.
fn downloads_active_in_tab(downloads: &[DownloadEntry], tab: usize) -> bool {
    downloads.iter().any(|entry| entry.tab == tab && entry.active)
}

fn downloads_active(app: &App) -> bool {
    downloads_active_in(&app.downloads)
}

fn downloads_visible(app: &App) -> bool {
    downloads_visible_in(&app.downloads)
}

/// Record the toolbar download button state in the trace log so live proofs
/// can check icon visibility and color state without reading pixels.
fn log_download_icon(app: &App, reason: &str) {
    let state = if downloads_active(app) {
        "active"
    } else if downloads_visible(app) {
        "unseen"
    } else {
        "hidden"
    };
    log(&format!("download icon · {state} · {reason}"));
}

fn format_bytes(bytes: u64) -> String {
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

fn format_speed(bytes_per_second: f64) -> String {
    if !bytes_per_second.is_finite() || bytes_per_second <= 0.5 {
        "0 B/s".to_string()
    } else {
        format!("{}/s", format_bytes(bytes_per_second.round() as u64))
    }
}

fn format_eta(seconds: u64) -> String {
    if seconds <= 1 {
        "almost done".to_string()
    } else if seconds < 60 {
        format!("{seconds} s left")
    } else if seconds < 3600 {
        format!("{} min {} s left", seconds / 60, seconds % 60)
    } else {
        format!("{} h {} min left", seconds / 3600, (seconds % 3600) / 60)
    }
}

fn download_size(entry: &DownloadEntry) -> u64 {
    entry.total.max(entry.received)
}

fn download_size_text(entry: &DownloadEntry) -> String {
    if entry.total > 0 {
        format!(
            "{} of {}",
            format_bytes(entry.received.min(entry.total)),
            format_bytes(entry.total)
        )
    } else {
        format_bytes(entry.received)
    }
}

fn download_interrupt_label(reason: i32) -> &'static str {
    match reason {
        1 => "File error",
        2 => "Access denied",
        3 => "Disk full",
        4..=6 => "File error",
        7 => "File busy",
        8 => "Blocked by policy",
        9 => "Security check failed",
        10 => "Incomplete file",
        11 => "File changed",
        12 => "Network error",
        13 => "Network timeout",
        14 => "Disconnected",
        15 => "Server down",
        16 => "Network error",
        17 => "Server error",
        18 => "Cannot resume",
        19 => "Bad content",
        20 => "Unauthorized",
        21 => "Certificate error",
        22 => "Forbidden",
        23 => "Server error",
        24 => "Incomplete file",
        25 => "Redirect blocked",
        26 => "Canceled",
        27 => "Interrupted",
        28 => "Paused",
        29 => "Interrupted",
        _ => "Interrupted",
    }
}

fn download_is_stalled(entry: &DownloadEntry, now: u64) -> bool {
    entry.active && !entry.paused && now.saturating_sub(entry.progress_at) >= DOWNLOAD_STALL_MS
}

fn download_speed_at(entry: &DownloadEntry, now: u64) -> f64 {
    if !entry.active || entry.paused || download_is_stalled(entry, now) {
        0.0
    } else {
        entry.speed_bps
    }
}

fn download_eta_secs(entry: &DownloadEntry, now: u64) -> Option<u64> {
    if !entry.active || entry.paused || entry.total <= entry.received {
        return None;
    }
    let speed = download_speed_at(entry, now);
    if speed <= 1.0 {
        return None;
    }
    Some((((entry.total - entry.received) as f64 / speed).ceil() as u64).max(1))
}

/// Short status line under a file name in the downloads panel.
fn download_status_short(entry: &DownloadEntry, now: u64) -> String {
    if entry.active {
        if entry.paused {
            return match entry.percent() {
                Some(pct) => format!("Paused · {pct}% · {}", download_size_text(entry)),
                None => format!("Paused · {}", format_bytes(entry.received)),
            };
        }
        if download_is_stalled(entry, now) {
            return match entry.percent() {
                Some(pct) => format!("{pct}% · Stalled"),
                None => format!("{} · Stalled", format_bytes(entry.received)),
            };
        }
        let speed = download_speed_at(entry, now);
        if let Some(pct) = entry.percent() {
            if speed > 0.5 {
                return match download_eta_secs(entry, now) {
                    Some(eta) => format!("{pct}% · {} · {}", format_speed(speed), format_eta(eta)),
                    None => format!("{pct}% · {}", format_speed(speed)),
                };
            }
            if entry.received == 0 {
                return format!("0% · {}", format_bytes(entry.total));
            }
            return format!("{pct}% · {}", download_size_text(entry));
        }
        if entry.received == 0 {
            return "Starting\u{2026}".to_string();
        }
        return if speed > 0.5 {
            format!("{} · {}", format_bytes(entry.received), format_speed(speed))
        } else {
            format_bytes(entry.received)
        };
    }
    if entry.interrupted {
        if entry.interrupt_reason == 26 {
            return "Canceled".to_string();
        }
        let label = download_interrupt_label(entry.interrupt_reason);
        if entry.received > 0 {
            return format!("{label} · {}", format_bytes(entry.received));
        }
        return label.to_string();
    }
    if entry.checked {
        format!("Opened · {}", format_bytes(download_size(entry)))
    } else {
        format!("Done · {}", format_bytes(download_size(entry)))
    }
}

/// Combined progress of active downloads for the toolbar button. `None`
/// means at least one transfer has no known total (indeterminate bar).
#[cfg(test)]
fn download_overall_progress(downloads: &[DownloadEntry]) -> (Option<f32>, bool) {
    let active: Vec<&DownloadEntry> = downloads.iter().filter(|entry| entry.active).collect();
    if active.is_empty() {
        return (None, false);
    }
    let paused = active.iter().all(|entry| entry.paused);
    if active.iter().any(|entry| entry.total == 0) {
        return (None, paused);
    }
    let received: u128 = active.iter().map(|entry| entry.received.min(entry.total) as u128).sum();
    let total: u128 = active.iter().map(|entry| entry.total as u128).sum();
    if total == 0 {
        (None, paused)
    } else {
        (Some((received as f32 / total as f32).clamp(0.0, 1.0)), paused)
    }
}

/// Update bytes and speed from one sample. Speed is an exponential moving
/// average over samples at least 180 ms apart, so WebView2's bursty byte
/// events still produce a steady, readable number.
fn download_apply_bytes(entry: &mut DownloadEntry, received: i64, total: i64, now: u64) {
    let received = received.max(0) as u64;
    let total = if total > 0 { total as u64 } else { 0 };
    if total > 0 {
        entry.total = total;
    }
    if received > entry.received {
        entry.received = received;
        entry.progress_at = now;
    }
    if entry.paused || !entry.active {
        entry.sample_at = now;
        entry.sample_bytes = entry.received;
        entry.speed_bps = 0.0;
        return;
    }
    // Start the speed clock at the first bytes, so an early burst is not
    // divided by time that passed before any data arrived.
    if entry.speed_bps <= 0.5 && entry.sample_bytes == 0 && entry.received > 0 {
        entry.sample_at = now;
        entry.sample_bytes = entry.received;
        return;
    }
    let dt = now.saturating_sub(entry.sample_at);
    if dt >= 180 {
        let delta = entry.received.saturating_sub(entry.sample_bytes);
        let instant = delta as f64 * 1000.0 / dt as f64;
        if entry.speed_bps <= 0.5 {
            entry.speed_bps = instant;
        } else {
            entry.speed_bps = entry.speed_bps * 0.62 + instant * 0.38;
        }
        if instant < 0.5 && now.saturating_sub(entry.progress_at) >= DOWNLOAD_STALL_MS {
            entry.speed_bps = 0.0;
        }
        entry.sample_at = now;
        entry.sample_bytes = entry.received;
    }
}

fn log_download_milestone(entry: &mut DownloadEntry, now: u64) {
    let Some(pct) = entry.percent() else {
        return;
    };
    let milestone = if pct >= 100 {
        100
    } else if pct >= 75 {
        75
    } else if pct >= 50 {
        50
    } else if pct >= 25 {
        25
    } else {
        0
    };
    if milestone > entry.logged_percent {
        entry.logged_percent = milestone;
        let speed = download_speed_at(entry, now);
        log(&format!(
            "download progress · {} · {pct}% · {} · {}",
            entry.name,
            download_size_text(entry),
            format_speed(speed)
        ));
    }
}

fn downloads_need_live_tick(app: &App) -> bool {
    // The toolbar button shows a live progress strip whenever a transfer is
    // running, so the 10 Hz ticker runs only while at least one transfer is
    // actively moving bytes. A paused transfer reports no progress, so it
    // does not hold the ticker (or its full repaints) alive forever; resume
    // and engine progress events re-enter through the usual paths.
    app.downloads.iter().any(|entry| entry.active && !entry.paused)
}

/// Run the 10 Hz downloads ticker only while a transfer is active. No
/// transfers, no timer.
unsafe fn sync_download_timer(app: &mut App) {
    let want = downloads_need_live_tick(app);
    if want == app.download_timer_on {
        return;
    }
    app.download_timer_on = want;
    if want {
        SetTimer(app.hwnd, TIMER_DOWNLOAD, DOWNLOAD_TICK_MS, ptr::null_mut());
    } else {
        KillTimer(app.hwnd, TIMER_DOWNLOAD);
    }
}

unsafe fn drain_retired_download_ops(app: &mut App) {
    for operation in app.retired_ops.drain(..) {
        webview2::com_release(operation as *mut c_void);
    }
}

/// Repaint the downloads panel and the toolbar button after a download
/// starts, progresses or changes state.
unsafe fn refresh_download_ui(app: &mut App) {
    downloads_panel::refresh(app);
    InvalidateRect(app.hwnd, ptr::null(), 0);
    sync_download_timer(app);
}

/// Download state callback (`state`: 0 in progress, 1 interrupted,
/// 2 completed, -1 tracking unavailable): update the entry, its speed, size
/// and controls, then repaint every downloads view.
unsafe fn on_download_state(app: &mut App, id: usize, operation: *mut c_void, state: i32) {
    let now = GetTickCount64();
    let mut changed = false;
    let mut name = String::new();
    let mut active = false;
    let mut retire = 0usize;
    let mut paused_event = false;
    let mut interrupt_label = "Interrupted";
    let open_types = &app.open_types;
    let mut auto_open: Option<(usize, bool)> = None;
    let mut refused_name: Option<String> = None;
    if let Some(entry) = app.downloads.iter_mut().find(|entry| entry.id == id) {
        let was_active = entry.active;
        let was_interrupted = entry.interrupted;
        let was_paused = entry.paused;
        let mut reason_code = 0i32;
        if !operation.is_null() {
            let (bytes, total) = webview2::download_bytes(operation);
            download_apply_bytes(entry, bytes, total, now);
            if entry.uri.is_empty() {
                entry.uri = webview2::download_uri(operation);
            }
            entry.can_resume = webview2::download_can_resume(operation);
            reason_code = webview2::download_interrupt_reason(operation);
        }
        match state {
            0 => {
                entry.active = true;
                entry.interrupted = false;
                entry.paused = false;
                entry.interrupt_reason = 0;
            }
            1 if reason_code == 28 => {
                // WebView2 reports a user pause as INTERRUPTED with
                // USER_PAUSED. Keep the row active and paused so Resume and
                // Cancel stay available and the toolbar keeps its progress.
                entry.active = true;
                entry.interrupted = false;
                entry.paused = true;
                entry.can_resume = true;
                paused_event = true;
            }
            1 => {
                entry.active = false;
                entry.interrupted = true;
                entry.paused = false;
                entry.ended_at = now;
                entry.speed_bps = 0.0;
                entry.interrupt_reason = reason_code;
                interrupt_label = download_interrupt_label(reason_code);
            }
            2 => {
                entry.active = false;
                entry.interrupted = false;
                entry.paused = false;
                entry.ended_at = now;
                entry.speed_bps = 0.0;
                entry.can_resume = false;
                entry.interrupt_reason = 0;
                if let Ok(meta) = fs::metadata(&entry.path) {
                    let len = meta.len();
                    if len > 0 {
                        entry.received = len;
                        entry.total = if entry.total > 0 {
                            entry.total.max(len)
                        } else {
                            len
                        };
                    }
                }
                if entry.received == 0 && entry.total > 0 {
                    entry.received = entry.total;
                }
                // Open when done (per download) or Always open files of this
                // type (saved list). The per-download toggle is the user's
                // explicit choice for this file, so it opens whatever the
                // type is; the saved type list stays refused for dangerous
                // types, and that refusal is logged instead of silent.
                // This branch is the DONE state only: a failed, paused or
                // canceled transfer never reaches it and never auto-opens.
                match done_auto_open(entry.open_when_done, &entry.name, open_types) {
                    AutoOpenChoice::OpenWhenDone => auto_open = Some((id, false)),
                    AutoOpenChoice::AlwaysOpen => auto_open = Some((id, true)),
                    AutoOpenChoice::Refused => refused_name = Some(entry.name.clone()),
                    AutoOpenChoice::None => {}
                }
            }
            _ => {
                entry.active = false;
                entry.interrupted = false;
                entry.paused = false;
                entry.ended_at = now;
                entry.speed_bps = 0.0;
            }
        }
        // Completed, canceled and non-resumable interrupted operations no
        // longer need the COM pointer. Release after the callback returns.
        if !entry.active && !(state == 1 && entry.can_resume) {
            retire = std::mem::replace(&mut entry.operation, 0);
        }
        active = entry.active;
        changed = was_active != active
            || was_interrupted != entry.interrupted
            || was_paused != entry.paused;
        if changed {
            name = entry.name.clone();
        }
        if state == 2 && entry.received > 0 {
            let size = format_bytes(entry.received);
            let elapsed = entry.ended_at.saturating_sub(entry.started_at);
            if changed {
                log(&format!(
                    "download stats · {name} · {size} · {elapsed} ms"
                ));
            }
        }
    }
    if let Some(name) = &refused_name {
        log(&format!("download auto-open refused · {name} · dangerous type"));
    }
    if retire != 0 {
        app.retired_ops.push(retire);
    }
    if let Some((id, by_type)) = auto_open {
        app.auto_open.push((id, by_type));
        PostMessageW(app.hwnd, WM_APP_DOWNLOAD_OPEN, 0, 0);
    }
    prune_old_downloads(app);
    if !app.retired_ops.is_empty() && !app.download_tick_posted {
        // Release retired operations just outside the engine callback.
        app.download_tick_posted = true;
        PostMessageW(app.hwnd, WM_APP_DOWNLOAD_TICK, 0, 0);
    }
    if paused_event {
        if changed {
            refresh_download_ui(app);
        }
        return;
    }
    if !changed {
        return;
    }
    let reason = if active {
        "download"
    } else if state == 2 {
        "complete"
    } else if state == 1 {
        "interrupted"
    } else {
        "untracked"
    };
    if active {
        log(&format!("download resumed · {name}"));
    } else if state == 2 {
        log(&format!("download complete · {name}"));
    } else if state == 1 {
        log(&format!("download interrupted · {name} · {interrupt_label}"));
    } else {
        log(&format!("download state unknown · {name}"));
    }
    log_download_icon(app, reason);
    refresh_download_ui(app);
    if !active && !app.orphan_tabs.is_empty() {
        // Release kept views outside the engine callback that reported this.
        PostMessageW(app.hwnd, WM_APP_ORPHAN_DONE, 0, 0);
    }
}

/// BytesReceivedChanged callback: update the sample and coalesce one repaint
/// on the window queue, so a fast link cannot flood the UI thread.
unsafe fn on_download_progress(app: &mut App, id: usize, operation: *mut c_void) {
    let now = GetTickCount64();
    if let Some(entry) = app.downloads.iter_mut().find(|entry| entry.id == id) {
        if !entry.active {
            return;
        }
        let (bytes, total) = webview2::download_bytes(operation);
        download_apply_bytes(entry, bytes, total, now);
        log_download_milestone(entry, now);
    }
    // While the 10 Hz timer runs it repaints on its own; a progress event
    // between ticks would only duplicate that repaint.
    if !app.download_tick_posted && !app.download_timer_on {
        app.download_tick_posted = true;
        PostMessageW(app.hwnd, WM_APP_DOWNLOAD_TICK, 0, 0);
    }
}

/// 10 Hz downloads tick. Polls bytes and state as a safety net beside the
/// engine events, decays speed when bytes stop, retires finished COM objects
/// and repaints live views.
unsafe fn download_tick(app: &mut App) {
    let now = GetTickCount64();
    drain_retired_download_ops(app);
    let mut transitions: Vec<(usize, *mut c_void, i32)> = Vec::new();
    for entry in &mut app.downloads {
        if !entry.active {
            continue;
        }
        if entry.operation != 0 {
            let operation = entry.operation as *mut c_void;
            let (bytes, total) = webview2::download_bytes(operation);
            download_apply_bytes(entry, bytes, total, now);
            log_download_milestone(entry, now);
            let state = webview2::download_state(operation);
            if state == 0 {
                if entry.paused {
                    // Paused transfers report state 0 only after an external
                    // resume; WebView2 keeps them in INTERRUPTED/USER_PAUSED.
                    // Nothing to do here; the Pause state is already shown.
                } else if entry.total > 0
                    && entry.received >= entry.total
                    && now.saturating_sub(entry.progress_at) >= DOWNLOAD_COMPLETE_FALLBACK_MS
                {
                    // WebView2 sometimes never raises StateChanged after a
                    // tiny or script-started download reaches 100%. All bytes
                    // are in and the count has not moved for the grace
                    // period, so finish the entry through the normal path
                    // (the real StateChanged is ignored as a duplicate).
                    transitions.push((entry.id, ptr::null_mut(), 2));
                }
            } else if state == 1 {
                let reason = webview2::download_interrupt_reason(operation);
                // A paused transfer keeps reporting INTERRUPTED/USER_PAUSED;
                // do not replay that transition every tick.
                if !(entry.paused && reason == 28) {
                    transitions.push((entry.id, operation, state));
                }
            } else {
                transitions.push((entry.id, operation, state));
            }
        } else {
            // Untracked transfers still age out their speed/stall state.
            if !entry.paused {
                let dt = now.saturating_sub(entry.sample_at);
                if dt >= 180 {
                    let delta = entry.received.saturating_sub(entry.sample_bytes);
                    let instant = delta as f64 * 1000.0 / dt as f64;
                    entry.speed_bps = entry.speed_bps * 0.62 + instant * 0.38;
                    if now.saturating_sub(entry.progress_at) >= DOWNLOAD_STALL_MS {
                        entry.speed_bps = 0.0;
                    }
                    entry.sample_at = now;
                    entry.sample_bytes = entry.received;
                }
            }
        }
    }
    if transitions.is_empty() {
        refresh_download_ui(app);
    } else {
        for (id, operation, state) in transitions {
            on_download_state(app, id, operation, state);
        }
    }
    drain_retired_download_ops(app);
    sync_download_timer(app);
}

/// Run a Windows shell verb (`open`) on a folder, file or URI. True when the
/// handler started (`ShellExecuteW` returns a value above 32).
fn shell_execute(verb: &str, target: &str) -> bool {
    let verb = wide(verb);
    let target = wide(target);
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    result as isize > 32
}

/// Run a Windows shell verb with parameters. True when the handler started.
fn shell_execute_params(verb: &str, target: &str, params: &str) -> bool {
    let verb = wide(verb);
    let target = wide(target);
    let params = wide(params);
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            params.as_ptr(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    result as isize > 32
}

/// Open a folder or file with the system handler. True when the handler
/// actually started, so callers never mark a file opened when nothing ran.
fn shell_open(path: &str) -> bool {
    shell_execute("open", path)
}

/// Start the app registered for an external URI scheme (the Roblox launcher
/// for `roblox:` and `roblox-player:` links).
fn open_external_app(uri: &str) -> bool {
    shell_execute("open", uri)
}

/// Open the Downloads folder in the system file manager and log it.
fn open_download_folder() {
    let dir = download_dir();
    let _ = fs::create_dir_all(&dir);
    log(&format!("download folder opened · {}", dir.to_string_lossy()));
    shell_open(&dir.to_string_lossy());
}

/// Select one saved file in Explorer (Show in folder). Falls back to opening
/// the downloads folder when the file is gone or Explorer refuses the call.
fn reveal_in_folder(path: &str) -> bool {
    if !std::path::Path::new(path).is_file() {
        return false;
    }
    shell_execute_params("open", "explorer.exe", &format!("/select,\"{path}\""))
}

fn reveal_download_entry(app: &App, id: usize) -> bool {
    let Some(entry) = app.downloads.iter().find(|entry| entry.id == id) else {
        return false;
    };
    let name = entry.name.clone();
    let path = entry.path.clone();
    if reveal_in_folder(&path) {
        log(&format!("download revealed · {name} · {path}"));
    } else {
        log(&format!("download missing · {name} · {path}"));
        open_download_folder();
    }
    true
}

/// Release the COM operations of entries that leave the list. Only inactive
/// entries are removed, so no callback is using these objects.
fn release_entry_operation(entry: &DownloadEntry) -> usize {
    entry.operation
}

/// Clear the in-memory download list, hide the button when nothing is pending
/// and refresh an open panel, which stays open in its empty state. Files on
/// disk stay untouched. Active
/// transfers stay tracked: dropping them would hide the toolbar icon, freeze
/// the panel and let a kept view of a closed tab be released before its file
/// is written.
unsafe fn clear_downloads(app: &mut App) {
    let mut released = Vec::new();
    app.downloads.retain(|entry| {
        if entry.active {
            true
        } else {
            let op = release_entry_operation(entry);
            if op != 0 {
                released.push(op);
            }
            false
        }
    });
    for operation in released {
        webview2::com_release(operation as *mut c_void);
    }
    if !downloads_active(app) {
        if !app.orphan_tabs.is_empty() {
            PostMessageW(app.hwnd, WM_APP_ORPHAN_DONE, 0, 0);
        }
    }
    log("downloads cleared");
    log_download_icon(app, "clear");
    refresh_download_ui(app);
}

/// Drop the oldest finished entries past `MAX_DOWNLOADS`. Their COM
/// operations join `retired_ops` (drained outside engine callbacks);
/// active transfers are never pruned.
fn prune_old_downloads(app: &mut App) {
    while app.downloads.len() > MAX_DOWNLOADS {
        // Queued auto-opens keep their entry until the file has opened.
        let queued: Vec<usize> = app.auto_open.iter().map(|(id, _)| *id).collect();
        let Some(index) = app
            .downloads
            .iter()
            .position(|entry| !entry.active && !queued.contains(&entry.id))
        else {
            break;
        };
        let entry = app.downloads.remove(index);
        if entry.operation != 0 {
            app.retired_ops.push(entry.operation);
        }
    }
}

/// Remove one finished, interrupted or canceled entry from the list.
unsafe fn dismiss_download(app: &mut App, id: usize) {
    let removed = app
        .downloads
        .iter()
        .position(|entry| entry.id == id && !entry.active);
    if let Some(index) = removed {
        let entry = app.downloads.remove(index);
        if entry.operation != 0 {
            webview2::com_release(entry.operation as *mut c_void);
        }
        log(&format!("download dismissed · {}", entry.name));
        log_download_icon(app, "dismiss");
        refresh_download_ui(app);
    }
}

/// Open a completed download with the system handler, mark it checked and log
/// it. An active, interrupted or canceled transfer is never opened or checked,
/// so a partial file cannot hide the button before it is complete. A file
/// removed from disk opens its folder instead. True when the file handler
/// was started.
unsafe fn open_download_entry(app: &mut App, id: usize) -> bool {
    let found = app
        .downloads
        .iter()
        .find(|entry| entry.id == id && !entry.active && !entry.interrupted)
        .map(|entry| (entry.name.clone(), entry.path.clone(), entry.checked));
    let Some((name, path, checked)) = found else {
        return false;
    };
    if !std::path::Path::new(&path).is_file() {
        log(&format!("download missing · {name} · {path}"));
        open_download_folder();
        return false;
    }
    if !shell_open(&path) {
        // No handler started: stay unchecked so the toolbar button keeps
        // the finished download visible instead of hiding a file that
        // never opened.
        log(&format!("download open failed · {name} · {path}"));
        return false;
    }
    if let Some(entry) = app.downloads.iter_mut().find(|entry| entry.id == id) {
        entry.checked = true;
    }
    log(&format!("download checked · {name} · {path}"));
    if !checked {
        log_download_icon(app, "checked");
    }
    true
}

/// Copy the source address of a download, like Helium's download menu.
fn copy_download_link(app: &App, id: usize) {
    let Some(entry) = app.downloads.iter().find(|entry| entry.id == id) else {
        return;
    };
    if entry.uri.is_empty() {
        return;
    }
    if bookmark_ui::copy_to_clipboard(&entry.uri) {
        log(&format!("download link copied · {}", entry.name));
    } else {
        log("download link copy failed · clipboard busy");
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DownloadAction {
    Pause,
    Resume,
    Cancel,
}

/// Pause, resume or cancel one running download through its retained COM
/// operation. Pause and Resume keep the operation and update the row at once
/// because WebView2 does not raise StateChanged for a pause.
unsafe fn change_download_state(app: &mut App, id: usize, action: DownloadAction) {
    let now = GetTickCount64();
    match action {
        DownloadAction::Pause => {
            let mut paused_name = None;
            if let Some(entry) = app
                .downloads
                .iter_mut()
                .find(|entry| entry.id == id && entry.active && !entry.paused)
            {
                if entry.operation == 0 {
                    log(&format!("download pause unavailable · {}", entry.name));
                } else {
                    let hr = webview2::download_pause(entry.operation as *mut c_void);
                    if hr >= 0 {
                        entry.paused = true;
                        entry.speed_bps = 0.0;
                        entry.sample_at = now;
                        entry.sample_bytes = entry.received;
                        paused_name = Some(entry.name.clone());
                    } else {
                        log(&format!("download pause failed · {} · 0x{:08X}", entry.name, hr as u32));
                    }
                }
            }
            if let Some(name) = paused_name {
                log(&format!("download paused · {name}"));
            }
        }
        DownloadAction::Resume => {
            let mut resumed_name = None;
            if let Some(entry) = app.downloads.iter_mut().find(|entry| {
                entry.id == id
                    && entry.operation != 0
                    && ((entry.active && entry.paused) || (entry.interrupted && entry.can_resume))
            }) {
                let was_active = entry.active;
                let was_paused = entry.paused;
                let hr = webview2::download_resume(entry.operation as *mut c_void);
                if hr >= 0 {
                    // A synchronous StateChanged callback already flips the
                    // state and logs the resume; otherwise log it here.
                    let logged_by_callback =
                        (!was_active && entry.active) || (was_paused && !entry.paused);
                    entry.paused = false;
                    entry.interrupted = false;
                    entry.active = true;
                    entry.ended_at = 0;
                    entry.progress_at = now;
                    entry.sample_at = now;
                    entry.sample_bytes = entry.received;
                    entry.speed_bps = 0.0;
                    entry.interrupt_reason = 0;
                    if !logged_by_callback {
                        resumed_name = Some(entry.name.clone());
                    }
                } else {
                    log(&format!("download resume failed · {} · 0x{:08X}", entry.name, hr as u32));
                }
            }
            if let Some(name) = resumed_name {
                log(&format!("download resumed · {name}"));
            }
        }
        DownloadAction::Cancel => {
            let mut name = None;
            if let Some(entry) = app
                .downloads
                .iter_mut()
                .find(|entry| entry.id == id && entry.active && entry.operation != 0)
            {
                let hr = webview2::download_cancel(entry.operation as *mut c_void);
                if hr >= 0 {
                    name = Some(entry.name.clone());
                } else {
                    log(&format!("download cancel failed · {} · 0x{:08X}", entry.name, hr as u32));
                }
            }
            if let Some(name) = name {
                log(&format!("download canceled · {name}"));
            }
        }
    }
    refresh_download_ui(app);
}

/// Run an action chosen in the downloads panel after the popup closed (or,
/// for pause/resume/cancel, while it stays open).
unsafe fn handle_downloads_panel_command(app: &mut App, code: usize, id: usize) {
    match code {
        DL_PANEL_FOLDER => {
            open_download_folder();
            refresh_download_ui(app);
        }
        DL_PANEL_CLEAR => clear_downloads(app),
        DL_PANEL_OPEN => {
            open_download_entry(app, id);
            refresh_download_ui(app);
        }
        DL_PANEL_PAUSE => change_download_state(app, id, DownloadAction::Pause),
        DL_PANEL_RESUME => change_download_state(app, id, DownloadAction::Resume),
        DL_PANEL_CANCEL => change_download_state(app, id, DownloadAction::Cancel),
        DL_PANEL_REVEAL => {
            reveal_download_entry(app, id);
            refresh_download_ui(app);
        }
        _ => {}
    }
}

unsafe fn open_internal(app: &mut App, page: &str) {
    downloads_panel::close(app, false);
    let id = new_tab(app, page.to_string(), true);
    if id == 0 {
        log(&format!("could not open internal page {page}"));
    }
}

/// Open the downloads panel (the only downloads UI) under the toolbar button.
unsafe fn show_downloads_panel(app: &mut App) {
    if app.downloads_panel.is_some() {
        downloads_panel::refresh(app);
    } else {
        downloads_panel::show(app);
    }
}

/// Ctrl+J, the main menu Downloads row and the toolbar button toggle the
/// downloads panel.
unsafe fn toggle_downloads_panel(app: &mut App) {
    if app.downloads_panel.is_some() {
        downloads_panel::close(app, true);
    } else {
        downloads_panel::show(app);
    }
}

/// Open downloads that finished with "Open when done" or a saved file type.
/// What a finished (DONE) download does next, from the user's auto-open
/// choices. Only evaluated for state 2, so a download that failed, paused or
/// was canceled never auto-opens.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum AutoOpenChoice {
    None,
    OpenWhenDone,
    AlwaysOpen,
    Refused,
}

fn done_auto_open(open_when_done: bool, name: &str, open_types: &[String]) -> AutoOpenChoice {
    if open_when_done {
        return AutoOpenChoice::OpenWhenDone;
    }
    let Some(ext) = download_extension(name) else {
        return AutoOpenChoice::None;
    };
    if !open_types.iter().any(|known| known == &ext) {
        return AutoOpenChoice::None;
    }
    if always_open_allowed(name) {
        AutoOpenChoice::AlwaysOpen
    } else {
        AutoOpenChoice::Refused
    }
}

/// Runs on the window queue from WM_APP_DOWNLOAD_OPEN, so the file handler
/// never starts inside an engine callback.
unsafe fn handle_auto_open(app: &mut App) {
    let pending = std::mem::take(&mut app.auto_open);
    for (id, by_type) in pending {
        let Some((name, ext)) = app
            .downloads
            .iter()
            .find(|entry| {
                entry.id == id && !entry.active && !entry.interrupted && !entry.checked
            })
            .map(|entry| (entry.name.clone(), download_extension(&entry.name)))
        else {
            continue;
        };
        if open_download_entry(app, id) {
            let reason = if by_type {
                match ext {
                    Some(ext) => format!("always open .{ext}"),
                    None => "always open".to_string(),
                }
            } else {
                "open when done".to_string()
            };
            log(&format!("download auto-opened · {name} · {reason}"));
        }
    }
    refresh_download_ui(app);
}

fn save_settings_action(app: &mut App) {
    save_preferences(app.settings, app.bookmarks_bar, app.default_zoom);
    app.session = Session::new(app.settings);
    if let Some(index) = active_index(app) {
        if let Some(url) = Url::parse(&app.tabs[index].url) {
            app.session.set_top_level(&url.host.to_string());
        }
    }
}

unsafe fn handle_menu_command(app: &mut App, command: usize) {
    match command {
        MENU_NEW_TAB => {
            new_tab(app, String::new(), true);
        }
        MENU_BOOKMARK => toggle_bookmark(app),
        MENU_BOOKMARKS => open_internal(app, "alice:bookmarks"),
        MENU_DOWNLOADS => toggle_downloads_panel(app),
        MENU_UPDATE => {
            if let Some(path) = app.update_ready.clone() {
                if update::install_and_restart(&path) {
                    app.update_ready = None;
                    PostMessageW(app.hwnd, WM_CLOSE, 0, 0);
                    return;
                }
            }
        }
        MENU_DEVTOOLS => open_devtools(app),
        MENU_ZOOM => zoom_control(app, 0),
        MENU_TOGGLE_ADS => {
            app.settings.block_ads = !app.settings.block_ads;
            save_settings_action(app);
        }
        MENU_TOGGLE_HTTPS => {
            app.settings.https_upgrade = !app.settings.https_upgrade;
            save_settings_action(app);
        }
        MENU_TOGGLE_TRACKERS => {
            app.settings.strip_trackers = !app.settings.strip_trackers;
            save_settings_action(app);
        }
        MENU_SETTINGS => open_internal(app, "alice:settings"),
        MENU_FIND => find_in_page(app),
        MENU_DEFAULT => {
            register_default_browser();
            open_default_apps();
        }
        _ => {}
    }
}

/// The always-on bookmarks bar is drawn by the same paint pass that owns the
/// tabs, so it never adds a child window or a layout pass of its own.
/// The bookmarks strip only takes space when there is a bookmark to show.
/// An empty browser gets the full content area with no placeholder row.
fn books_height(app: &App) -> i32 {
    if !app.bookmarks_bar || app.bookmarks.is_empty() {
        0
    } else {
        scaled(app, BOOKS)
    }
}

/// One chip layout shared by width math, hit tests and paint, so the pill
/// never grows apart from the icon and label it draws.
struct ChipMetrics {
    icon_left: i32,
    text_left: i32,
    text_right: i32,
}

fn chip_metrics(has_icon: bool, dpi: u32) -> ChipMetrics {
    // No chip background at rest: icon and label sit closer to the left edge
    // and the label keeps only a small right pad before the hover pill ends.
    ChipMetrics {
        icon_left: sc(dpi, if has_icon { 5 } else { 11 }),
        text_left: sc(dpi, 24),
        text_right: sc(dpi, 7),
    }
}

/// Chip width from the measured label width. A named chip is only as wide as
/// its icon, text and padding need, up to the 208 px cap; an unnamed chip is
/// a compact round icon-only chip.
fn bookmark_chip_width_for(label_width: i32, has_icon: bool, dpi: u32) -> i32 {
    if label_width <= 0 {
        return sc(dpi, 26);
    }
    let metrics = chip_metrics(has_icon, dpi);
    // 1 px slack keeps GDI ellipsis from clipping a label that fits exactly.
    (metrics.text_left + label_width + metrics.text_right + sc(dpi, 1)).min(sc(dpi, 208))
}

/// Measured pixel width of a bookmark label with the chrome font, on an
/// already-selected DC shared by the whole `book_hits` pass.
unsafe fn bookmark_text_width(app: &App, dc: HDC, label: &str) -> i32 {
    if label.is_empty() {
        return 0;
    }
    unsafe {
        if dc.is_null() {
            return label.chars().count() as i32 * scaled(app, 7);
        }
        let text = wide(label);
        let mut size = SIZE { cx: 0, cy: 0 };
        let length = label.encode_utf16().count() as i32;
        let measured = GetTextExtentPoint32W(dc, text.as_ptr(), length, &mut size);
        if measured != 0 {
            size.cx.max(1)
        } else {
            label.chars().count() as i32 * scaled(app, 7)
        }
    }
}

fn book_hits(app: &App, width: i32) -> Vec<BookHit> {
    let pad = scaled(app, PAD);
    let gap = scaled(app, 2);
    let top = scaled(app, BAR_H + 2);
    let bottom = top + scaled(app, BOOKS - 4);
    let mut hits = Vec::with_capacity(app.bookmarks.len());
    let mut x = pad;
    // One DC for the whole row instead of a GetDC/ReleaseDC per bookmark.
    let dc = unsafe { GetDC(app.hwnd) };
    let old_font = if dc.is_null() {
        ptr::null_mut()
    } else {
        unsafe { SelectObject(dc, app.font_ui as *mut c_void) }
    };
    for (index, bookmark) in app.bookmarks.iter().take(bookmark_ui::SHOWN_BOOKMARKS).enumerate() {
        let label = bookmark.title.trim();
        let text_width = unsafe { bookmark_text_width(app, dc, label) };
        let host = bookmark_ui::url_host(&bookmark.url);
        let has_icon = app
            .favicons
            .get(&host)
            .map_or(false, |icon| !icon.is_null());
        let item_width = bookmark_chip_width_for(text_width, has_icon, app.dpi);
        if x + item_width > width - pad {
            break;
        }
        hits.push(BookHit {
            index,
            rect: RECT {
                left: x,
                top,
                right: x + item_width,
                bottom,
            },
        });
        x += item_width + gap;
    }
    if !dc.is_null() {
        unsafe {
            if !old_font.is_null() {
                SelectObject(dc, old_font);
            }
            ReleaseDC(app.hwnd, dc);
        }
    }
    hits
}

unsafe fn open_bookmark(app: &mut App, index: usize) {
    let Some(bookmark) = app.bookmarks.get(index) else {
        return;
    };
    let Some(resolution) = resolve(&bookmark.url) else {
        return;
    };
    let url = match resolution {
        Resolution::Navigate(url) => url,
        Resolution::Search { url, .. } => url,
    };
    navigate_url(app, &url);
}

/// Insertion slot for a drag pointer at `x`, measured against visible chip
/// midpoints: 0 before the first chip, `hits.len()` after the last.
fn bookmark_drop_slot(hits: &[BookHit], x: i32) -> usize {
    for hit in hits {
        if x < (hit.rect.left + hit.rect.right) / 2 {
            return hit.index;
        }
    }
    hits.last().map_or(0, |hit| hit.index + 1)
}

/// Move bookmark `from` into drop `slot` (a position in the pre-move list).
/// Returns the new index, or `None` when the move would not change order.
fn reorder_bookmarks(bookmarks: &mut Vec<Bookmark>, from: usize, slot: usize) -> Option<usize> {
    if from >= bookmarks.len() {
        return None;
    }
    let target = (if slot > from { slot - 1 } else { slot }).min(bookmarks.len() - 1);
    if target == from {
        return None;
    }
    let bookmark = bookmarks.remove(from);
    bookmarks.insert(target, bookmark);
    Some(target)
}

unsafe fn find_in_page(app: &App) {
    let Some(index) = active_index(app) else {
        return;
    };
    let controller = app.tabs[index].controller;
    let core = app.tabs[index].core;
    if controller.is_null() || core.is_null() {
        return;
    }
    unsafe {
        webview2::controller_move_focus(controller, 0);
        webview2::core_execute_script(core, FIND_SCRIPT);
    }
}

/// Zoom from a menu bar control (the toolbar zoom pill or the main menu
/// stepper). The level becomes the default for new tabs and is saved to
/// settings.conf. Zoom from keyboard shortcuts or inside the page
/// (Ctrl+wheel) stays per-tab and is not remembered.
unsafe fn zoom_control(app: &mut App, direction: i32) {
    let Some(index) = active_index(app) else {
        return;
    };
    let before = app.tabs[index].zoom.web;
    unsafe { zoom_active(app, direction) };
    let after = app.tabs[index].zoom.web;
    if (after - before).abs() > 0.0001 {
        app.default_zoom = after;
        save_preferences(app.settings, app.bookmarks_bar, after);
        log(&format!("zoom remembered {}%", zoom_percent(after)));
    }
}

/// Change the active tab zoom: +1 zooms in, -1 zooms out, 0 resets (to 100%
/// on an internal page, to the 90% default on a web page).
/// The new factor is stored on the tab only when the controller accepts it,
/// so a rebuilt view keeps it, and the toolbar is laid out again because the
/// zoom pill can appear or disappear.
unsafe fn zoom_active(app: &mut App, direction: i32) {
    let Some(index) = active_index(app) else {
        return;
    };
    let current = unsafe { active_zoom(app) };
    let mut zoom = app.tabs[index].zoom;
    let target = if direction == 0 {
        zoom.reset()
    } else {
        let target = zoom_step(current, direction);
        zoom.zoom_to(target);
        target
    };
    if (target - current).abs() < 0.0001 {
        return;
    }
    let controller = app.tabs[index].controller;
    if !controller.is_null() && unsafe { webview2::controller_put_zoom(controller, target) } < 0 {
        log(&format!("tab {} zoom change failed", app.tabs[index].id));
        return;
    }
    app.tabs[index].zoom = zoom;
    app.zoom_until = unsafe { GetTickCount64() } + ZOOM_SHOW_MS;
    log(&format!(
        "tab {} zoom {}%",
        app.tabs[index].id,
        zoom_percent(target)
    ));
    unsafe { layout(app) };
}

/// Reconcile a tab's stored zoom after ZoomFactorChanged. This is how zoom
/// done inside the page (Ctrl+wheel) reaches the toolbar pill and the EDIT
/// geometry even though no toolbar button was pressed.
unsafe fn sync_zoom(app: &mut App, tag: usize) {
    let Some(index) = tab_index(app, tag) else {
        return;
    };
    let controller = app.tabs[index].controller;
    if controller.is_null() {
        return;
    }
    let live = webview2::controller_zoom(controller);
    // A live factor that matches what the tab shows is no user change: it is
    // Alice's own pin of an internal page at 100%, so the tab keeps its web
    // zoom for the next site.
    if app.tabs[index].zoom.note_live(live) == ZoomNote::Same {
        if active_index(app) == Some(index) {
            unsafe { layout(app) };
        }
        return;
    }
    if active_index(app) == Some(index) {
        app.zoom_until = unsafe { GetTickCount64() } + ZOOM_SHOW_MS;
        log(&format!(
            "tab {} zoom {}% (page)",
            app.tabs[index].id,
            zoom_percent(live)
        ));
        unsafe { layout(app) };
    }
}

fn fatal(message: &str) {
    log(&format!("fatal: {message}"));
    let text = wide(message);
    let title = wide("Alice");
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

unsafe fn build_chrome(app: &mut App) {
    let instance = GetModuleHandleW(ptr::null());
    let edit_class = wide("EDIT");
    let empty = wide("");

    app.edit = CreateWindowExW(
        0,
        edit_class.as_ptr(),
        empty.as_ptr(),
        // The edit is a plain single-line control; layout() centers its text
        // band in the painted field.
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL | WS_CLIPSIBLINGS,
        0,
        0,
        10,
        10,
        app.hwnd,
        4 as HMENU,
        instance,
        ptr::null_mut(),
    );

    if !app.edit.is_null() {
        SendMessageW(app.edit, WM_SETFONT, app.font_ui as WPARAM, 1);
        let old = SetWindowLongPtrW(app.edit, GWLP_WNDPROC, edit_proc as *const () as isize);
        OLD_EDIT_PROC = std::mem::transmute::<isize, WNDPROC>(old);
        show_address(app, &app.initial);
    }
}

fn tab_capacity(span: i32, min_width: i32, gap: i32) -> i32 {
    if span <= 0 {
        0
    } else if span < min_width {
        1
    } else {
        ((span + gap) / (min_width + gap)).max(1)
    }
}

fn tab_rect(left: i32, width: i32, top: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right: left + width,
        bottom,
    }
}

fn tab_close_rect(rect: &RECT, dpi: u32, field: i32, top: i32) -> RECT {
    let close_size = sc(dpi, CLOSE);
    let close_margin = sc(dpi, 4);
    if rect.right - rect.left < close_size + 2 * close_margin {
        return RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
    }
    RECT {
        left: rect.right - close_margin - close_size,
        top: top + (field - close_size) / 2,
        right: rect.right - close_margin,
        bottom: top + (field + close_size) / 2,
    }
}

/// Speaker button on a tab. It sits left of the close cross and only exists
/// when the tab is wide enough for both glyphs.
fn tab_mute_rect(rect: &RECT, dpi: u32, field: i32, top: i32) -> RECT {
    let mute = sc(dpi, MUTE);
    let close = sc(dpi, CLOSE);
    let margin = sc(dpi, 4);
    let gap = sc(dpi, 2);
    if rect.right - rect.left < margin + close + gap + mute + margin {
        return RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
    }
    let right = rect.right - margin - close - gap;
    RECT {
        left: right - mute,
        top: top + (field - mute) / 2,
        right,
        bottom: top + (field + mute) / 2,
    }
}

/// Pure compact-bar geometry, unit-tested across widths, DPI scales and tab
/// counts. Order: back, forward, reload, compact address field with the star
/// inside its right end, tabs, overflow chip (when tabs do not fit at
/// TAB_MIN), new-tab button directly after the last tab, and the menu. The
/// space between the new-tab button and the menu stays free for dragging.
fn chrome_geometry<I>(
    width: i32,
    dpi: u32,
    ids: I,
    active: Option<usize>,
    show_zoom: bool,
    show_download: bool,
) -> ChromeLayout
where
    I: ExactSizeIterator<Item = usize>,
{
    let width = width.max(1);
    let button = sc(dpi, BUTTON);
    let field = sc(dpi, FIELD);
    let gap = sc(dpi, GAP);
    let pad = sc(dpi, PAD);
    let bar_h = sc(dpi, BAR_H);
    let top = ((bar_h - field) / 2).max(0);
    let bottom = top + field;
    let mut x = pad;
    let back = tab_rect(x, button, top, bottom);
    x += button + gap;
    let forward = tab_rect(x, button, top, bottom);
    x += button + gap;
    let reload = tab_rect(x, button, top, bottom);
    let left_end = reload.right + gap;
    let menu = RECT {
        left: width - pad - button,
        top,
        right: width - pad,
        bottom,
    };
    let mut right_end = menu.left - gap;
    // The download button sits directly left of the menu and only takes space
    // while a download is active or an unchecked finished download exists.
    let mut download = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if show_download {
        download = tab_rect(menu.left - gap - button, button, top, bottom);
        right_end = download.left - gap;
    }
    // A zoom change briefly shows one compact `− value% +` pill before the
    // menu. The pill hides when the timer passes and when the bar is too
    // narrow to keep the field usable, so it never overlaps tabs.
    let mut zoom = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let mut zoom_minus = zoom;
    let mut zoom_value = zoom;
    let mut zoom_plus = zoom;
    if show_zoom {
        let zpad = sc(dpi, ZOOM_PAD);
        let minus_w = sc(dpi, ZOOM_MINUS);
        let value_w = sc(dpi, ZOOM_VALUE);
        let plus_w = sc(dpi, ZOOM_PLUS);
        let zoom_w = minus_w + value_w + plus_w + zpad * 2;
        let left = right_end - zoom_w;
        if right_end - gap - zoom_w - left_end >= sc(dpi, 180) {
            zoom = RECT {
                left,
                top,
                right: right_end,
                bottom,
            };
            let inner_top = top + zpad;
            let parts = zoom_segments(
                left + zpad,
                inner_top,
                bottom - zpad - inner_top,
                [minus_w, value_w, plus_w],
            );
            zoom_minus = parts[0];
            zoom_value = parts[1];
            zoom_plus = parts[2];
            right_end = left - gap;
        }
    }
    let available = (right_end - left_end).max(0);

    let new_width = sc(dpi, NEW_TAB);
    let count = ids.len() as i32;
    let max_tab = sc(dpi, TAB_MAX);
    let natural_tabs = if count > 0 {
        count * max_tab + count * gap + new_width
    } else {
        new_width
    };
    let min_field = sc(dpi, 150).min((available / 2).max(1));
    let field_width = if available >= natural_tabs + gap + min_field {
        (available - gap - natural_tabs).min(sc(dpi, FIELD_MAX))
    } else {
        // Ratio mode for crowded bars: two fifths of the free space, never
        // below 120 px and never above the FIELD_MAX cap. Without the cap a
        // 1920 px window with ten tabs grew the pill to 700 px and snapped
        // back to 300 px on the next tab change.
        ((available - gap) * 2 / 5)
            .max(sc(dpi, 120))
            .min((available - gap - new_width).max(1))
            .min(sc(dpi, FIELD_MAX))
            .max(1)
    };
    let edit = RECT {
        left: left_end,
        top,
        right: left_end + field_width,
        bottom,
    };
    let star_size = sc(dpi, STAR).min(field_width.max(1));
    let star_inset = sc(dpi, 3);
    let star_left = (edit.right - star_inset - star_size).max(edit.left);
    let star = RECT {
        left: star_left,
        top: top + (field - star_size) / 2,
        right: star_left + star_size,
        bottom: top + (field + star_size) / 2,
    };
    let tabs_left = edit.right + gap;
    let tabs_span = (right_end - tabs_left).max(0);

    let mut hits = Vec::new();
    let mut overflow = None;
    let mut last_right: Option<i32> = None;
    if count > 0 {
        let reserve = if tabs_span > new_width + gap {
            new_width + gap
        } else {
            0
        };
        let usable = (tabs_span - reserve).max(0);
        if usable > 0 {
            let tab_min = sc(dpi, TAB_MIN);
            let full = tab_capacity(usable, tab_min, gap);
            if count <= full {
                let visible = count as usize;
                let tab_width = ((usable - gap * (count - 1)) / count).clamp(1, max_tab);
                hits.reserve(visible);
                let mut tx = tabs_left;
                for id in ids.take(visible) {
                    let rect = tab_rect(tx, tab_width, top, bottom);
                    let close = tab_close_rect(&rect, dpi, field, top);
                    let mute = tab_mute_rect(&rect, dpi, field, top);
                    hits.push(TabHit {
                        id,
                        rect,
                        close,
                        mute,
                    });
                    last_right = Some(rect.right);
                    tx += tab_width + gap;
                }
            } else {
                let chip = sc(dpi, OVERFLOW).min((usable / 2).max(0));
                let span = (usable - chip - gap).max(0);
                let capacity = tab_capacity(span, tab_min, gap);
                if capacity > 0 && chip > 0 {
                    let visible = (count as usize).min(capacity as usize);
                    let tab_width = ((span - gap * (visible as i32 - 1)) / visible as i32)
                        .clamp(1, max_tab);
                    let active = active.unwrap_or(0).min(count as usize - 1);
                    let start = active
                        .saturating_sub(visible / 2)
                        .min(count as usize - visible);
                    hits.reserve(visible);
                    let mut tx = tabs_left;
                    for id in ids.skip(start).take(visible) {
                        let rect = tab_rect(tx, tab_width, top, bottom);
                        let close = tab_close_rect(&rect, dpi, field, top);
                        let mute = tab_mute_rect(&rect, dpi, field, top);
                        hits.push(TabHit {
                            id,
                            rect,
                            close,
                            mute,
                        });
                        tx += tab_width + gap;
                    }
                    let chip_left = tabs_left + usable - chip;
                    overflow = Some(TabOverflow {
                        rect: RECT {
                            left: chip_left,
                            top,
                            right: chip_left + chip,
                            bottom,
                        },
                        hidden: count as usize - visible,
                    });
                    last_right = Some(chip_left + chip);
                }
            }
        }
    }
    let new_left = match last_right {
        Some(right) => right + gap,
        None => tabs_left,
    };
    let new_right = (new_left + new_width).min(right_end.max(new_left));
    let new_tab = RECT {
        left: new_left,
        top,
        right: new_right,
        bottom,
    };
    ChromeLayout {
        bar: Toolbar {
            back,
            forward,
            reload,
            edit,
            star,
            zoom,
            zoom_minus,
            zoom_value,
            zoom_plus,
            download,
            menu,
        },
        tabs: hits,
        new_tab,
        overflow,
    }
}

/// Zoom factor as a rounded percentage, for labels and the toolbar pill.
fn zoom_percent(zoom: f64) -> i32 {
    (zoom * 100.0).round() as i32
}

/// True while the transient toolbar zoom pill is visible.
fn zoom_indicator(now: u64, until: u64) -> bool {
    now < until
}

/// Split a `− value% +` stepper into its three side-by-side segment rects.
fn zoom_segments(left: i32, top: i32, height: i32, widths: [i32; 3]) -> [RECT; 3] {
    let mut x = left;
    let mut rects = [RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    }; 3];
    for (slot, width) in widths.into_iter().enumerate() {
        rects[slot] = RECT {
            left: x,
            top,
            right: x + width,
            bottom: top + height,
        };
        x += width;
    }
    rects
}

/// Paint one combined `− value% +` stepper. The toolbar uses it with an
/// outline and the Main Menu row without one, so both share the same
/// anti-aliased pill, segment hover fills and labels.
unsafe fn paint_zoom_stepper(
    app: &App,
    dc: HDC,
    container: &RECT,
    parts: &[RECT; 3],
    percent: i32,
    hot: Option<ZoomPart>,
    pressed: Option<ZoomPart>,
    outline: bool,
) {
    unsafe {
        let height = (container.bottom - container.top).max(1);
        let painted = if outline {
            icons::pill(dc, container, FIELD_BG, FIELD_LINE, scaled(app, 1) as f32)
        } else {
            icons::fill_round_aa(dc, container, FIELD_BG, height as f32 / 2.0)
        };
        if !painted {
            if outline {
                fill_round(dc, container, app.brush_field_line, scaled(app, FIELD_RADIUS));
                let inner = RECT {
                    left: container.left + 1,
                    top: container.top + 1,
                    right: container.right - 1,
                    bottom: container.bottom - 1,
                };
                fill_round(dc, &inner, app.brush_field, scaled(app, FIELD_RADIUS - 1));
            } else {
                fill_round(dc, container, app.brush_field, height / 2);
            }
        }
        let labels = [wide("−"), wide(&format!("{}%", percent)), wide("+")];
        let kinds = [ZoomPart::Minus, ZoomPart::Value, ZoomPart::Plus];
        for slot in 0..3 {
            let rect = parts[slot];
            let part = kinds[slot];
            let is_pressed = pressed == Some(part);
            let is_hot = is_pressed || hot == Some(part);
            if is_hot {
                let fill = if is_pressed { BUTTON_HOT } else { BUTTON_BG };
                let radius = (rect.bottom - rect.top) as f32 / 2.0;
                if !icons::fill_round_aa(dc, &rect, fill, radius) {
                    fill_round(
                        dc,
                        &rect,
                        if is_pressed {
                            app.brush_hot
                        } else {
                            app.brush_button
                        },
                        (rect.bottom - rect.top) / 2,
                    );
                }
            }
            let mut label_rect = rect;
            SetTextColor(dc, if is_hot { TEXT } else { ICON_TEXT });
            DrawTextW(
                dc,
                labels[slot].as_ptr(),
                -1,
                &mut label_rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        }
    }
}

/// Next zoom level in `direction`: +1 zooms in, -1 zooms out and 0 resets to
/// the 90% default. Off-step values (for example from Ctrl+wheel) snap to the
/// next standard level above or below, so repeated steps always feel the same.
/// At the ends of the range (25% or 500% from the web view) a step that would
/// reverse direction leaves the zoom unchanged.
/// Result of comparing a live controller zoom with the zoom a tab shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ZoomNote {
    /// The live factor is what the tab already shows (a pin or no change).
    Same,
    /// A zoom made inside the page (Ctrl+wheel) and stored on the tab.
    User,
}

/// Per-tab zoom. Web pages show `web`. Alice's own `alice:` pages (New Tab,
/// Settings, Bookmarks, Downloads, the blocked page) are laid out for 100%
/// rendering so ClearType type and vector icons stay on the pixel grid: they
/// show `pinned` 100% while `web` is the untouched 90% default, and a
/// remembered or chosen zoom other than the default applies to every page.
#[derive(Clone, Copy, Debug)]
struct TabZoom {
    /// Zoom for web pages: the remembered default, toolbar zoom or Ctrl+wheel.
    web: f64,
    /// Fixed zoom of the internal page on screen while `web` waits for the
    /// next web page.
    pinned: Option<f64>,
    /// The page on screen is an internal `alice:` page.
    internal: bool,
}

impl TabZoom {
    fn new(web: f64) -> Self {
        Self {
            web,
            pinned: None,
            internal: false,
        }
    }

    /// Zoom the page on screen shows right now.
    fn shown(&self) -> f64 {
        self.pinned.unwrap_or(self.web)
    }

    /// Factor the page at `internal` needs now, and move the state to it.
    fn show_page(&mut self, internal: bool) -> f64 {
        if internal {
            // Pin only when coming from a web page at the untouched default,
            // so a refresh or reload of an internal page keeps the zoom the
            // user chose there.
            if !self.internal
                && self.pinned.is_none()
                && (self.web - DEFAULT_ZOOM).abs() <= 0.0001
            {
                self.pinned = Some(1.0);
            }
        } else {
            self.pinned = None;
        }
        self.internal = internal;
        self.shown()
    }

    /// Store a zoom the user stepped to; the page shows it from now on.
    fn zoom_to(&mut self, zoom: f64) {
        self.web = zoom;
        self.pinned = None;
    }

    /// Reset (Ctrl+0, the zoom pill percentage or the menu stepper). An
    /// internal page returns to 100% and leaves the web zoom at the default.
    fn reset(&mut self) -> f64 {
        self.web = DEFAULT_ZOOM;
        if self.internal {
            self.pinned = Some(1.0);
            1.0
        } else {
            self.pinned = None;
            DEFAULT_ZOOM
        }
    }

    /// Reconcile a live ZoomFactorChanged value with the state.
    fn note_live(&mut self, live: f64) -> ZoomNote {
        if (live - self.shown()).abs() <= 0.0001 {
            return ZoomNote::Same;
        }
        self.web = live;
        self.pinned = None;
        ZoomNote::User
    }
}

/// Bring a live controller to the zoom its current page needs. A controller
/// already at the wanted factor is left alone, so no ZoomFactorChanged event
/// is raised for an ordinary navigation.
unsafe fn apply_tab_zoom(app: &mut App, index: usize, url: &str) {
    let Some(tab) = app.tabs.get_mut(index) else {
        return;
    };
    let want = tab.zoom.show_page(url.starts_with("alice:"));
    if tab.controller.is_null() {
        return;
    }
    let live = webview2::controller_zoom(tab.controller);
    if (live - want).abs() > 0.0001 {
        webview2::controller_put_zoom(tab.controller, want);
    }
}

fn zoom_step(current: f64, direction: i32) -> f64 {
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

/// Live zoom of the active tab. WebView2 keeps the real factor, so zoom
/// changes made inside the page (Ctrl+wheel) update the indicator too. A
/// released tab has no controller and falls back to its stored factor.
unsafe fn active_zoom(app: &App) -> f64 {
    let Some(index) = active_index(app) else {
        return DEFAULT_ZOOM;
    };
    let tab = &app.tabs[index];
    if tab.controller.is_null() {
        tab.zoom.shown()
    } else {
        webview2::controller_zoom(tab.controller)
    }
}

/// One geometry source for the compact bar, shared by layout, paint and hit
/// tests. The zoom pill is visible only for a short time after a change.
unsafe fn chrome_layout(app: &App, width: i32) -> ChromeLayout {
    let show_zoom = zoom_indicator(GetTickCount64(), app.zoom_until);
    chrome_geometry(
        width,
        app.dpi,
        app.tabs.iter().map(|tab| tab.id),
        active_index(app),
        show_zoom,
        downloads_visible(app),
    )
}

/// Every tab wide enough for the site icon shows it in the close button slot;
/// pressing the icon closes the tab, exactly like the previous cross.
fn close_visible(app: &App, hit: &TabHit, _active: Option<usize>, _hovered: bool) -> bool {
    hit.close.right > hit.close.left
        && hit.close.bottom > hit.close.top
        && hit.rect.right - hit.rect.left >= scaled(app, TAB_ICON_MIN)
}

/// Move the child EDIT into the painted address pill, ending before the inline
/// star. Runs from `layout` and from every chrome paint, so a pill whose width
/// changed (tab count, zoom pill, download button) can never leave the EDIT
/// wider than the pill or under the star. The left edge is inset past the
/// pill's curved border and focus ring so the square EDIT background never
/// covers the rounded end or spills outside it.
/// Client rect for the address EDIT inside `bar`: the centered text band, inset
/// from the pill's curved left end and ending one pixel before the star.
fn edit_rect(bar: &Toolbar, dpi: u32) -> RECT {
    let field = bar.edit.bottom - bar.edit.top;
    let band = sc(dpi, EDIT_BAND).min(field);
    let top = bar.edit.top + (field - band) / 2;
    let edit_right = if bar.star.right > bar.star.left {
        bar.star.left - sc(dpi, 1)
    } else {
        bar.edit.right
    };
    let inset = sc(dpi, 8).min((edit_right - bar.edit.left).max(2) / 4);
    let edit_left = bar.edit.left + inset;
    let width = (edit_right - edit_left).max(1);
    RECT {
        left: edit_left,
        top,
        right: edit_left + width,
        bottom: top + band,
    }
}

unsafe fn place_edit(app: &mut App, bar: &Toolbar) {
    if app.edit.is_null() {
        return;
    }
    let rect = edit_rect(bar, app.dpi);
    if rect.left == app.edit_rect.left
        && rect.top == app.edit_rect.top
        && rect.right == app.edit_rect.right
        && rect.bottom == app.edit_rect.bottom
    {
        return;
    }
    app.edit_rect = rect;
    MoveWindow(
        app.edit,
        rect.left,
        rect.top,
        rect.right - rect.left,
        rect.bottom - rect.top,
        1,
    );
    // Margins are relative to the inset EDIT: 8 + 2 keeps text 10 px from the
    // pill edge. The right margin keeps a long address clear of the star.
    let margin = scaled(app, 2);
    let margins = margin as isize | ((margin as isize) << 16);
    SendMessageW(app.edit, EM_SETMARGINS, 3, margins);
}

unsafe fn layout(app: &mut App) {
    let mut client: RECT = std::mem::zeroed();
    if GetClientRect(app.hwnd, &mut client) == 0 {
        return;
    }
    if app.fullscreen {
        // Fullscreen: no toolbar or bookmark bar; the page covers the client.
        if let Some(index) = active_index(app) {
            let controller = app.tabs[index].controller;
            if !controller.is_null() {
                let bounds = RECT {
                    left: 0,
                    top: 0,
                    right: client.right,
                    bottom: client.bottom,
                };
                webview2::controller_put_bounds(controller, bounds);
            }
        }
        InvalidateRect(app.hwnd, ptr::null(), 1);
        return;
    }
    let bar = chrome_layout(app, client.right).bar;
    let bar_h = scaled(app, BAR_H);
    place_edit(app, &bar);

    if let Some(index) = active_index(app) {
        let controller = app.tabs[index].controller;
        if !controller.is_null() {
            let bounds = RECT {
                left: 0,
                top: bar_h + books_height(app),
                right: client.right,
                bottom: client.bottom,
            };
            webview2::controller_put_bounds(controller, bounds);
        }
    }
    InvalidateRect(app.hwnd, ptr::null(), 1);
}

unsafe fn fill_round(dc: HDC, rect: &RECT, brush: HBRUSH, radius: i32) {
    let width = (rect.right - rect.left).max(1);
    let height = (rect.bottom - rect.top).max(1);
    let limit = width.min(height) / 2;
    if limit <= 0 {
        FillRect(dc, rect, brush);
        return;
    }
    let radius = radius.clamp(1, limit);
    let region = CreateRoundRectRgn(
        rect.left,
        rect.top,
        rect.right + 1,
        rect.bottom + 1,
        radius * 2,
        radius * 2,
    );
    if !region.is_null() {
        FillRgn(dc, region, brush);
        DeleteObject(region);
    }
}

fn centered_rect(rect: &RECT, size: i32) -> RECT {
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    let left = rect.left + (width - size).max(0) / 2;
    let top = rect.top + (height - size).max(0) / 2;
    RECT {
        left,
        top,
        right: left + size,
        bottom: top + size,
    }
}

/// Paint into an off-screen bitmap, then copy only the dirty rect to the
/// window in one BitBlt. Drawing background, rounded shapes, icons and text
/// straight to the window flickers on hover and resize; one blit keeps every
/// edge clean. Returns false when GDI cannot create the bitmap, so the caller
/// paints straight to the window DC. Used by the short-lived menu and dialog;
/// the main window keeps a cached `BackBuffer` instead.
unsafe fn buffered_paint(hwnd: HWND, paint: &PAINTSTRUCT, draw: impl FnOnce(HDC)) -> bool {
    unsafe {
        let mut client: RECT = std::mem::zeroed();
        if GetClientRect(hwnd, &mut client) == 0 || client.right <= 0 || client.bottom <= 0 {
            return false;
        }
        let memory = CreateCompatibleDC(paint.hdc);
        if memory.is_null() {
            return false;
        }
        let bitmap = CreateCompatibleBitmap(paint.hdc, client.right, client.bottom);
        if bitmap.is_null() {
            DeleteDC(memory);
            return false;
        }
        let old = SelectObject(memory, bitmap);
        if old.is_null() {
            DeleteObject(bitmap);
            DeleteDC(memory);
            return false;
        }
        draw(memory);
        let dirty = paint.rc_paint;
        let width = (dirty.right - dirty.left).max(0);
        let height = (dirty.bottom - dirty.top).max(0);
        if width > 0 && height > 0 {
            BitBlt(
                paint.hdc,
                dirty.left,
                dirty.top,
                width,
                height,
                memory,
                dirty.left,
                dirty.top,
                SRCCOPY,
            );
        }
        SelectObject(memory, old);
        DeleteObject(bitmap);
        DeleteDC(memory);
        true
    }
}

/// Reusable off-screen surface for the main window. The toolbar repaints on
/// every hover change; keeping one memory DC and bitmap avoids creating a
/// multi-megabyte bitmap per frame and only rebuilds it when the client size
/// changes. Touched only on the UI thread.
struct BackBuffer {
    memory: HDC,
    bitmap: *mut c_void,
    old: *mut c_void,
    width: i32,
    height: i32,
}

impl BackBuffer {
    const fn new() -> Self {
        Self {
            memory: ptr::null_mut(),
            bitmap: ptr::null_mut(),
            old: ptr::null_mut(),
            width: 0,
            height: 0,
        }
    }

    unsafe fn release(&mut self) {
        if !self.memory.is_null() {
            if !self.old.is_null() {
                SelectObject(self.memory, self.old);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            DeleteDC(self.memory);
        }
        self.memory = ptr::null_mut();
        self.bitmap = ptr::null_mut();
        self.old = ptr::null_mut();
        self.width = 0;
        self.height = 0;
    }

    unsafe fn paint(
        &mut self,
        hwnd: HWND,
        paint: &PAINTSTRUCT,
        draw: impl FnOnce(HDC),
    ) -> bool {
        unsafe {
            let mut client: RECT = std::mem::zeroed();
            if GetClientRect(hwnd, &mut client) == 0 || client.right <= 0 || client.bottom <= 0 {
                return false;
            }
            if self.memory.is_null() || self.width != client.right || self.height != client.bottom {
                self.release();
                let memory = CreateCompatibleDC(paint.hdc);
                if memory.is_null() {
                    return false;
                }
                let bitmap = CreateCompatibleBitmap(paint.hdc, client.right, client.bottom);
                if bitmap.is_null() {
                    DeleteDC(memory);
                    return false;
                }
                let old = SelectObject(memory, bitmap);
                if old.is_null() {
                    DeleteObject(bitmap);
                    DeleteDC(memory);
                    return false;
                }
                self.memory = memory;
                self.bitmap = bitmap;
                self.old = old;
                self.width = client.right;
                self.height = client.bottom;
            }
            draw(self.memory);
            let dirty = paint.rc_paint;
            let width = (dirty.right - dirty.left).max(0).min(self.width);
            let height = (dirty.bottom - dirty.top).max(0).min(self.height);
            if width > 0 && height > 0 {
                BitBlt(
                    paint.hdc,
                    dirty.left,
                    dirty.top,
                    width,
                    height,
                    self.memory,
                    dirty.left,
                    dirty.top,
                    SRCCOPY,
                );
            }
            true
        }
    }
}

impl Drop for BackBuffer {
    fn drop(&mut self) {
        unsafe { self.release() }
    }
}

static mut MAIN_BUFFER: BackBuffer = BackBuffer::new();

unsafe fn paint(hwnd: HWND) {
    let mut paint: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(hwnd, &mut paint);
    if dc.is_null() {
        return;
    }
    if APP.is_null() {
        EndPaint(hwnd, &paint);
        return;
    }
    let app: &mut App = &mut *APP;
    let buffer = &mut *std::ptr::addr_of_mut!(MAIN_BUFFER);
    if !buffer.paint(hwnd, &paint, |memory| paint_chrome(app, memory)) {
        paint_chrome(app, dc);
    }
    EndPaint(hwnd, &paint);
}

unsafe fn paint_chrome(app: &mut App, dc: HDC) {
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(app.hwnd, &mut client);
    if client.right <= 0 || client.bottom <= 0 {
        return;
    }
    FillRect(dc, &client, app.brush_bg);
    if app.fullscreen {
        // Fullscreen: the page covers the client and no chrome is drawn.
        return;
    }

    let bar_h = scaled(app, BAR_H);
    let top_bar = RECT {
        left: 0,
        top: 0,
        right: client.right,
        bottom: bar_h,
    };
    FillRect(dc, &top_bar, app.brush_bar);
    let line = RECT {
        left: 0,
        top: bar_h - 1,
        right: client.right,
        bottom: bar_h,
    };
    FillRect(dc, &line, app.brush_line);

    let chrome = chrome_layout(app, client.right);
    let bar = chrome.bar;
    // The pill, star and tabs are laid out from scratch on every paint; keep
    // the EDIT on the same rect so a stale width can never cover the star.
    place_edit(app, &bar);
    let icon_size = scaled(app, GLYPH);
    // The parent paints the full pill behind the centered edit band. GDI+
    // draws the outline and fill anti-aliased with true circular ends; the
    // border sits inside the field so focus thickens the ring without moving
    // the field or its text.
    if !app.edit.is_null() {
        let ring = scaled(app, if app.edit_focused { 2 } else { 1 }) as f32;
        let border = if app.edit_focused { ACCENT } else { FIELD_LINE };
        if !icons::pill(dc, &bar.edit, FIELD_BG, border, ring) {
            let ring = ring as i32;
            let outline = RECT {
                left: bar.edit.left - ring,
                top: bar.edit.top - ring,
                right: bar.edit.right + ring,
                bottom: bar.edit.bottom + ring,
            };
            let brush = if app.edit_focused {
                app.brush_accent
            } else {
                app.brush_field_line
            };
            fill_round(dc, &outline, brush, scaled(app, FIELD_RADIUS) + ring);
            fill_round(dc, &bar.edit, app.brush_field, scaled(app, FIELD_RADIUS));
        }
    }
    let show_download = downloads_visible(app);
    let download_active = downloads_active(app);
    // One bookmark check per paint: it parses the active URL and scans the list.
    let bookmarked = page_is_bookmarked(app);
    for (tool, icon) in [
        (Tool::Back, Icon::Back),
        (Tool::Forward, Icon::Forward),
        (Tool::Reload, Icon::Reload),
        (
            Tool::Star,
            if bookmarked {
                Icon::StarFilled
            } else {
                Icon::Star
            },
        ),
        (Tool::Download, Icon::Download),
        (Tool::Menu, Icon::More),
    ] {
        if tool == Tool::Download && !show_download {
            continue;
        }
        let rect = bar.rect(tool);
        let enabled = tool_enabled(app, tool);
        let pressed = app.pressed == Some(tool);
        let hot = enabled && (app.hover == Some(tool) || pressed);
        let accent = tool == Tool::Download && download_active;
        // No fill behind the glyph at rest, active download included: the
        // accent glyph carries the state. Progress lives only in the panel.
        let fill = if hot {
            Some(if pressed { BUTTON_PRESS } else { BUTTON_HOT })
        } else {
            None
        };
        if let Some(fill) = fill {
            let radius = scaled(app, BUTTON) as f32 / 2.0;
            if !icons::fill_round_aa(dc, &rect, fill, radius) {
                fill_round(dc, &rect, app.brush_hot, radius as i32);
            }
        }
        let star_bookmarked = tool == Tool::Star && bookmarked;
        let color = if !enabled {
            TEXT_OFF
        } else if star_bookmarked || accent {
            ACCENT
        } else if hot {
            TEXT
        } else {
            ICON_TEXT
        };
        icons::draw(dc, icon, &centered_rect(&rect, icon_size), color);
    }

    let active = active_id(app);
    let old_font = SelectObject(dc, app.font_ui as *mut c_void);
    SetBkMode(dc, 1);

    // Transient zoom control: one pill with `−`, the live percentage and `+`.
    // It appears only after a zoom change; the percentage resets to 90%.
    if bar.zoom.right > bar.zoom.left {
        paint_zoom_stepper(
            app,
            dc,
            &bar.zoom,
            &[bar.zoom_minus, bar.zoom_value, bar.zoom_plus],
            zoom_percent(active_zoom(app)),
            app.hover_zoom,
            app.pressed_zoom,
            true,
        );
    }

    for hit in &chrome.tabs {
        let is_active = active == Some(hit.id);
        let hovered = app.hover_tab == Some(hit.id);
        let show_close = close_visible(app, hit, active, hovered);
        let tab = app.tabs.iter().find(|tab| tab.id == hit.id);
        let show_mute = tab_show_mute(app, hit);
        if is_active {
            if !icons::fill_round_aa(dc, &hit.rect, ACTIVE_TAB, scaled(app, TAB_RADIUS) as f32) {
                fill_round(dc, &hit.rect, app.brush_tab, scaled(app, TAB_RADIUS));
            }
        } else if hovered {
            if !icons::fill_round_aa(dc, &hit.rect, BUTTON_BG, scaled(app, TAB_RADIUS) as f32) {
                fill_round(dc, &hit.rect, app.brush_button, scaled(app, TAB_RADIUS));
            }
        }
        let close_hot = show_close && app.hover_close == Some(hit.id);
        let mute_hot = show_mute && app.hover_mute == Some(hit.id);
        if mute_hot {
            let radius = ((hit.mute.bottom - hit.mute.top) as f32 / 2.0).max(1.0);
            if !icons::fill_round_aa(dc, &hit.mute, BUTTON_HOT, radius) {
                fill_round(dc, &hit.mute, app.brush_hot, radius as i32);
            }
        }
        if close_hot {
            let radius = ((hit.close.bottom - hit.close.top) as f32 / 2.0).max(1.0);
            if !icons::fill_round_aa(dc, &hit.close, BUTTON_HOT, radius) {
                fill_round(dc, &hit.close, app.brush_hot, radius as i32);
            }
        }
        let title = tab
            .map(|tab| {
                if tab.title.is_empty() {
                    "New Tab"
                } else {
                    tab.title.as_str()
                }
            })
            .unwrap_or("New Tab");
        let text_left = hit.rect.left + scaled(app, 8);
        let text_right = if show_mute {
            hit.mute.left - scaled(app, 2)
        } else if show_close {
            hit.close.left - scaled(app, 2)
        } else {
            hit.rect.right - scaled(app, 6)
        };
        if text_right - text_left >= scaled(app, 6) {
            let text = wide(title);
            let mut text_rect = RECT {
                left: text_left,
                top: hit.rect.top,
                right: text_right,
                bottom: hit.rect.bottom,
            };
            SetTextColor(dc, if is_active { TEXT } else { TEXT_DIM });
            DrawTextW(
                dc,
                text.as_ptr(),
                -1,
                &mut text_rect,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }
        if show_mute {
            if let Some(tab) = tab {
                icons::draw(
                    dc,
                    if tab.muted { Icon::Mute } else { Icon::Volume },
                    &hit.mute,
                    if tab.muted {
                        ACCENT
                    } else if mute_hot {
                        TEXT
                    } else if is_active {
                        ICON_TEXT
                    } else {
                        TEXT_DIM
                    },
                );
            }
        }
        if show_close {
            // Site icon in the close button slot: press it to close the tab.
            let host = tab.map(|tab| tab.host.as_str()).unwrap_or("");
            let favicon = app
                .favicons
                .get(host)
                .copied()
                .filter(|icon| !icon.is_null());
            let size = scaled(app, FAVICON);
            let left = hit.close.left + ((hit.close.right - hit.close.left) - size) / 2;
            let top = hit.close.top + ((hit.close.bottom - hit.close.top) - size) / 2;
            let drew = favicon
                .is_some_and(|icon| icons::draw_favicon(dc, icon, left, top, size));
            if !drew {
                icons::draw(
                    dc,
                    Icon::Globe,
                    &hit.close,
                    if close_hot {
                        TEXT
                    } else if is_active {
                        ICON_TEXT
                    } else {
                        TEXT_DIM
                    },
                );
            }
        }
    }

    if let Some(ov) = chrome.overflow {
        if !icons::fill_round_aa(dc, &ov.rect, BUTTON_BG, scaled(app, TAB_RADIUS) as f32) {
            fill_round(dc, &ov.rect, app.brush_button, scaled(app, TAB_RADIUS));
        }
        let label = wide(&format!("+{}", ov.hidden));
        let mut text_rect = ov.rect;
        SetTextColor(dc, TEXT_DIM);
        DrawTextW(
            dc,
            label.as_ptr(),
            -1,
            &mut text_rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }

    if app.hover_new_tab {
        if !icons::fill_round_aa(
            dc,
            &chrome.new_tab,
            BUTTON_HOT,
            scaled(app, NEW_TAB) as f32 / 2.0,
        ) {
            fill_round(
                dc,
                &chrome.new_tab,
                app.brush_hot,
                scaled(app, NEW_TAB) / 2,
            );
        }
    }
    icons::draw(
        dc,
        Icon::Plus,
        &centered_rect(&chrome.new_tab, icon_size),
        ICON_TEXT,
    );
    SelectObject(dc, old_font);

    let books_h = books_height(app);
    if books_h > 0 {
        // The bookmarks row has no strip fill and no divider line: icons and
        // thin labels sit directly on the window background. Only a hovered
        // or dragged chip gets a soft pill behind it.
        let books = book_hits(app, client.right);
        let old_font = SelectObject(dc, app.font_ui as *mut c_void);
        for hit in &books {
            let Some(bookmark) = app.bookmarks.get(hit.index) else {
                continue;
            };
            let label = bookmark.title.trim();
            let host = bookmark_ui::url_host(&bookmark.url);
            let book_hot = app.hover_bookmark == Some(hit.index);
            let book_drag = app
                .drag_bookmark
                .is_some_and(|drag| drag.dragging && drag.index == hit.index);
            if book_drag || book_hot {
                let fill = if book_drag { BUTTON_HOT } else { BUTTON_BG };
                let radius = (hit.rect.bottom - hit.rect.top) as f32 / 2.0;
                if !icons::fill_round_aa(dc, &hit.rect, fill, radius) {
                    fill_round(
                        dc,
                        &hit.rect,
                        if book_drag {
                            app.brush_hot
                        } else {
                            app.brush_button
                        },
                        radius as i32,
                    );
                }
            }
            let middle = (hit.rect.top + hit.rect.bottom) / 2;
            let icon = app
                .favicons
                .get(&host)
                .copied()
                .filter(|icon| !icon.is_null());
            let chip_width = hit.rect.right - hit.rect.left;
            let metrics = chip_metrics(icon.is_some(), app.dpi);
            let text_left = if let Some(icon) = icon {
                let size = scaled(app, FAVICON);
                let icon_left = if label.is_empty() {
                    hit.rect.left + (chip_width - size).max(0) / 2
                } else {
                    hit.rect.left + metrics.icon_left
                };
                // One exact-size blit of the icon pre-scaled at load time.
                let _ = icons::draw_favicon(dc, icon, icon_left, middle - size / 2, size);
                hit.rect.left + metrics.text_left
            } else {
                let dot = scaled(app, 4);
                let dot_left = if label.is_empty() {
                    hit.rect.left + (chip_width - dot).max(0) / 2
                } else {
                    hit.rect.left + metrics.icon_left
                };
                let dot_rect = RECT {
                    left: dot_left,
                    top: middle - dot / 2,
                    right: dot_left + dot,
                    bottom: middle - dot / 2 + dot,
                };
                if !icons::fill_round_aa(dc, &dot_rect, ACCENT, dot as f32 / 2.0) {
                    fill_round(dc, &dot_rect, app.brush_accent, dot / 2);
                }
                hit.rect.left + metrics.text_left
            };
            if !label.is_empty() {
                let text = wide(label);
                let mut text_rect = RECT {
                    left: text_left,
                    top: hit.rect.top,
                    right: hit.rect.right - metrics.text_right,
                    bottom: hit.rect.bottom,
                };
                SetTextColor(dc, TEXT);
                DrawTextW(
                    dc,
                    text.as_ptr(),
                    -1,
                    &mut text_rect,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
        }
        if let Some(drag) = app.drag_bookmark.filter(|drag| drag.dragging) {
            let slot = bookmark_drop_slot(&books, drag.x);
            let gap = scaled(app, 2);
            let marker_x = if books.is_empty() {
                scaled(app, PAD + 2)
            } else if slot == 0 {
                books[0].rect.left - gap / 2
            } else if let Some(hit) = books.iter().find(|hit| hit.index == slot) {
                hit.rect.left - gap / 2
            } else {
                books.last().map_or(scaled(app, PAD), |hit| hit.rect.right + gap / 2)
            };
            let width = scaled(app, 3).max(2);
            let top = scaled(app, BAR_H + 4);
            let bottom = top + scaled(app, BOOKS - 8);
            let marker = RECT {
                left: marker_x - width / 2,
                top,
                right: marker_x - width / 2 + width,
                bottom,
            };
            if !icons::fill_round_aa(dc, &marker, ACCENT, width as f32 / 2.0) {
                fill_round(dc, &marker, app.brush_accent, width / 2);
            }
        }
        SelectObject(dc, old_font);
    }

    // Loading bar: a 3 px iris pill on the bottom edge of the chrome (under
    // the bookmark bar when shown). It fades into the edge on completion.
    if app.loader.progress > 0.0 {
        let bottom = bar_h + books_h;
        let height = scaled(app, 3).max(2);
        let full = RECT {
            left: 0,
            top: bottom - height,
            right: client.right,
            bottom,
        };
        let width = ((client.right as f32) * app.loader.progress).round() as i32;
        if width > 0 {
            let color = if app.loader.done_at != 0 {
                let left = app.loader.done_at.saturating_sub(GetTickCount64());
                let t = (left as f32 / LOAD_FADE_MS as f32).clamp(0.0, 1.0);
                mix_color(ACCENT, if books_h > 0 { BG } else { BAR }, t)
            } else {
                ACCENT
            };
            let bar = RECT {
                right: (full.left + width.max(height)).min(client.right),
                ..full
            };
            if !icons::fill_round_aa(dc, &bar, color, height as f32 / 2.0) {
                fill_round(dc, &bar, app.brush_accent, height / 2);
            }
            // A brighter head makes short loads easy to spot.
            if width > height * 2 {
                let head = RECT {
                    left: bar.right - height,
                    right: bar.right,
                    ..full
                };
                let bright = mix_color(color, 0xffffff, 0.45);
                if !icons::fill_round_aa(dc, &head, bright, height as f32 / 2.0) {
                    fill_round(dc, &head, app.brush_accent, height / 2);
                }
            }
        }
    }
}

fn inside(rect: &RECT, x: i32, y: i32) -> bool {
    x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_GETMINMAXINFO => {
                let info = l as *mut MinMaxInfo;
                if !info.is_null() {
                    let dpi = if APP.is_null() { 96 } else { app().dpi };
                    (*info).min_track_size = POINT {
                        x: sc(dpi, MIN_CLIENT_W),
                        y: sc(dpi, MIN_CLIENT_H),
                    };
                }
                0
            }
            WM_DPICHANGED => {
                // Moving between monitors with different scale factors or
                // changing display scale: rebuild fonts, window icons and
                // favicons for the new DPI and take the suggested window rect.
                if !APP.is_null() {
                    let app = app();
                    rebuild_for_dpi(app, (w & 0xffff) as u32);
                    if app.fullscreen {
                        // Fullscreen fills the monitor at the new scale; the
                        // suggested normal rect must not shrink it.
                        if let Some(rect) = window_monitor_rect(app.hwnd) {
                            SetWindowPos(
                                app.hwnd,
                                HWND_TOPMOST,
                                rect.left,
                                rect.top,
                                rect.right - rect.left,
                                rect.bottom - rect.top,
                                SWP_NOACTIVATE,
                            );
                        }
                    } else {
                        let suggested = l as *const RECT;
                        if !suggested.is_null() {
                            let rect = *suggested;
                            SetWindowPos(
                                app.hwnd,
                                ptr::null_mut(),
                                rect.left,
                                rect.top,
                                rect.right - rect.left,
                                rect.bottom - rect.top,
                                SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                        }
                    }
                    layout(app);
                    InvalidateRect(app.hwnd, ptr::null(), 1);
                }
                0
            }
            WM_SIZE => {
                if !APP.is_null() {
                    let app = app();
                    if w != SIZE_MINIMIZED && (app.resting || app.moderate) {
                        idle_tick(app);
                    }
                    layout(app);
                    if w == SIZE_MINIMIZED {
                        idle_tick(app);
                    }
                }
                0
            }
            WM_TIMER => {
                if !APP.is_null() {
                    let app = app();
                    if w == TIMER_IDLE {
                        idle_tick(app);
                    } else if w == TIMER_LOAD {
                        loader_tick(app);
                    } else if w == TIMER_DEVTOOLS {
                        style_devtools_tick(app);
                    } else if w == TIMER_DOWNLOAD {
                        download_tick(app);
                    } else if w == hid_chooser::TIMER_HID {
                        if app.hid_chooser.is_some() || !hid_chooser::poll(app) {
                            KillTimer(app.hwnd, hid_chooser::TIMER_HID);
                        }
                    } else if w == check::TIMER_CHECK {
                        check::on_tick(app);
                    }
                }
                0
            }
            WM_ACTIVATE => {
                let result = DefWindowProcW(hwnd, msg, w, l);
                if !APP.is_null() {
                    // Focus gain wakes at once and focus loss starts the
                    // background probe at once. The governor still decides
                    // from the real foreground window, so WebView2 focus
                    // changes cannot bounce Alice in and out of rest.
                    let app = app();
                    let activated = (w & 0xffff) != 0;
                    idle_tick(app);
                    // Every return to the window (Alt-Tab, taskbar, another
                    // app closing) puts the keyboard straight into the active
                    // page, so typing and scrolling work at once with no
                    // priming click. The address bar keeps focus when it was
                    // in use, and an open popup keeps its own.
                    let floating = app.menu.is_some()
                        || app.downloads_panel.is_some()
                        || app.context_menu.is_some()
                        || app.hid_chooser.is_some();
                    if !activated {
                        if !floating && (app.edit_focused || GetFocus() == app.edit) {
                            app.edit_was_focused = true;
                        }
                    } else {
                        // Consume the remembered state on every activation so a
                        // stale flag can never steal focus later.
                        let restore_edit = app.edit_was_focused && !app.edit.is_null();
                        app.edit_was_focused = false;
                        if !floating {
                            if restore_edit {
                                if GetFocus() != app.edit {
                                    SetFocus(app.edit);
                                }
                            } else if GetFocus() != app.edit {
                                // Every tab, New Tab included, hands the
                                // keyboard to its page.
                                focus_page(app);
                            }
                        }
                    }
                }
                result
            }
            WM_APP_REOPEN_TAB => {
                if !APP.is_null() {
                    reopen_closed_tab(app());
                }
                0
            }
            WM_PAINT => {
                paint(hwnd);
                0
            }
            // The buffered paint covers the whole client; skipping the class
            // brush erase removes a full-window flash before every repaint.
            WM_ERASEBKGND => 1,
            WM_CTLCOLOREDIT => {
                if APP.is_null() {
                    return DefWindowProcW(hwnd, msg, w, l);
                }
                let dc = w as HDC;
                let hint = get_text(app().edit) == ADDRESS_HINT;
                SetTextColor(dc, if hint { TEXT_DIM } else { TEXT });
                SetBkColor(dc, FIELD_BG);
                app().brush_field as LRESULT
            }
            WM_LBUTTONDOWN => {
                if !APP.is_null() {
                    let x = (l as u32 & 0xffff) as i16 as i32;
                    let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                    let app = app();
                    if app.resting {
                        wake_rest(app);
                    }
                    let mut client: RECT = std::mem::zeroed();
                    GetClientRect(app.hwnd, &mut client);
                    let bar = chrome_layout(app, client.right).bar;
                    if let Some(tool) = bar.tool_at(x, y) {
                        app.pressed = Some(tool);
                        app.pressed_zoom = None;
                        InvalidateRect(app.hwnd, ptr::null(), 0);
                    } else if let Some(part) = bar.zoom_at(x, y) {
                        app.pressed = None;
                        app.pressed_zoom = Some(part);
                        InvalidateRect(app.hwnd, ptr::null(), 0);
                    } else {
                        app.pressed = None;
                        app.pressed_zoom = None;
                        if let Some(index) =
                            bookmark_ui::bookmark_index_at(app, x, y, client.right)
                        {
                            app.drag_bookmark = Some(BookmarkDrag {
                                index,
                                start_x: x,
                                start_y: y,
                                x,
                                dragging: false,
                            });
                            // Keyboard focus must sit on the window so Escape
                            // reaches the drag handler even when the address
                            // bar or the page had focus.
                            SetFocus(app.hwnd);
                            SetCapture(app.hwnd);
                            InvalidateRect(app.hwnd, ptr::null(), 0);
                        } else {
                            tab_click(x, y);
                        }
                    }
                }
                0
            }
            WM_LBUTTONUP => {
                if !APP.is_null() {
                    let x = (l as u32 & 0xffff) as i16 as i32;
                    let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                    let app = app();
                    if let Some(drag) = app.drag_bookmark.take() {
                        ReleaseCapture();
                        let mut client: RECT = std::mem::zeroed();
                        GetClientRect(app.hwnd, &mut client);
                        if drag.dragging {
                            let hits = book_hits(app, client.right);
                            let slot = bookmark_drop_slot(&hits, x);
                            let moved = reorder_bookmarks(&mut app.bookmarks, drag.index, slot);
                            if let Some(target) = moved {
                                save_bookmarks(&app.bookmarks);
                                log(&format!(
                                    "bookmark moved · {} · position {}",
                                    app.bookmarks[target].url,
                                    target + 1
                                ));
                                for index in 0..app.tabs.len() {
                                    if app.tabs[index].url.starts_with("alice:bookmarks") {
                                        refresh_internal_page(app, index, "alice:bookmarks");
                                    }
                                }
                            }
                        } else if bookmark_ui::bookmark_index_at(app, x, y, client.right)
                            == Some(drag.index)
                        {
                            open_bookmark(app, drag.index);
                        }
                        app.hover_bookmark = None;
                        InvalidateRect(app.hwnd, ptr::null(), 0);
                        return 0;
                    }
                    if let Some(tool) = app.pressed.take() {
                        let mut client: RECT = std::mem::zeroed();
                        GetClientRect(app.hwnd, &mut client);
                        if chrome_layout(app, client.right).bar.tool_at(x, y) == Some(tool) {
                            activate_tool(app, tool);
                        }
                        InvalidateRect(app.hwnd, ptr::null(), 0);
                    } else if let Some(part) = app.pressed_zoom.take() {
                        let mut client: RECT = std::mem::zeroed();
                        GetClientRect(app.hwnd, &mut client);
                        if chrome_layout(app, client.right).bar.zoom_at(x, y) == Some(part) {
                            match part {
                                ZoomPart::Minus => zoom_control(app, -1),
                                ZoomPart::Value => zoom_control(app, 0),
                                ZoomPart::Plus => zoom_control(app, 1),
                            }
                        }
                        InvalidateRect(app.hwnd, ptr::null(), 0);
                    }
                }
                0
            }
            WM_MOUSEMOVE => {
                if !APP.is_null() {
                    let x = (l as u32 & 0xffff) as i16 as i32;
                    let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                    let app = app();
                    let mut client: RECT = std::mem::zeroed();
                    GetClientRect(app.hwnd, &mut client);
                    if let Some(mut drag) = app.drag_bookmark {
                        // Only moves with the left button held belong to the
                        // press; stray moves after capture changes are ignored.
                        if w as u32 & MK_LBUTTON != 0 {
                            drag.x = x;
                            if !drag.dragging
                                && ((x - drag.start_x).abs() >= scaled(app, 5)
                                    || (y - drag.start_y).abs() >= scaled(app, 5))
                            {
                                drag.dragging = true;
                            }
                            let dragging = drag.dragging;
                            app.drag_bookmark = Some(drag);
                            if dragging {
                                app.hover_bookmark = None;
                                InvalidateRect(app.hwnd, ptr::null(), 0);
                                return 0;
                            }
                        }
                    }
                    let bar_h = scaled(app, BAR_H);
                    let chrome = chrome_layout(app, client.right);
                    let tool = if y < bar_h {
                        chrome.bar.tool_at(x, y)
                    } else {
                        None
                    };
                    let hover_zoom = if y < bar_h {
                        chrome.bar.zoom_at(x, y)
                    } else {
                        None
                    };
                    let hover_tab = if y < bar_h {
                        chrome
                            .tabs
                            .iter()
                            .find(|hit| inside(&hit.rect, x, y))
                            .map(|hit| hit.id)
                    } else {
                        None
                    };
                    let hover_new_tab = inside(&chrome.new_tab, x, y);
                    let active = active_id(app);
                    let mut hover_close = None;
                    let mut hover_mute = None;
                    if let Some(hit) = chrome
                        .tabs
                        .iter()
                        .find(|hit| hover_tab == Some(hit.id))
                    {
                        if close_visible(app, hit, active, true) && inside(&hit.close, x, y) {
                            hover_close = Some(hit.id);
                        }
                        if tab_show_mute(app, hit) && inside(&hit.mute, x, y) {
                            hover_mute = Some(hit.id);
                        }
                    }
                    let hover_bookmark = if y >= bar_h {
                        bookmark_ui::bookmark_index_at(app, x, y, client.right)
                    } else {
                        None
                    };
                    if app.hover != tool
                        || app.hover_zoom != hover_zoom
                        || app.hover_tab != hover_tab
                        || app.hover_new_tab != hover_new_tab
                        || app.hover_close != hover_close
                        || app.hover_mute != hover_mute
                        || app.hover_bookmark != hover_bookmark
                    {
                        app.hover = tool;
                        app.hover_zoom = hover_zoom;
                        app.hover_tab = hover_tab;
                        app.hover_new_tab = hover_new_tab;
                        app.hover_close = hover_close;
                        app.hover_mute = hover_mute;
                        app.hover_bookmark = hover_bookmark;
                        InvalidateRect(app.hwnd, ptr::null(), 0);
                    }
                    if !app.mouse_tracked {
                        app.mouse_tracked = true;
                        let mut track = TRACKMOUSEEVENT {
                            cb_size: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            flags: TME_LEAVE,
                            hwnd: hwnd,
                            hover_time: 0,
                        };
                        TrackMouseEvent(&mut track);
                    }
                }
                0
            }
            WM_MOUSELEAVE => {
                if !APP.is_null() {
                    let app = app();
                    app.mouse_tracked = false;
                    if app.hover.is_some()
                        || app.hover_zoom.is_some()
                        || app.hover_tab.is_some()
                        || app.hover_close.is_some()
                        || app.hover_mute.is_some()
                        || app.hover_bookmark.is_some()
                        || app.hover_new_tab
                    {
                        app.hover = None;
                        app.hover_zoom = None;
                        app.hover_tab = None;
                        app.hover_close = None;
                        app.hover_mute = None;
                        app.hover_bookmark = None;
                        app.hover_new_tab = false;
                        InvalidateRect(app.hwnd, ptr::null(), 0);
                    }
                }
                0
            }
            WM_MBUTTONDOWN => {
                if !APP.is_null() {
                    if app().resting {
                        wake_rest(app());
                    }
                    let x = (l as u32 & 0xffff) as i16 as i32;
                    let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                    middle_click(x, y);
                }
                0
            }
            WM_RBUTTONUP => {
                if !APP.is_null() {
                    let x = (l as u32 & 0xffff) as i16 as i32;
                    let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                    let app = app();
                    if app.resting {
                        wake_rest(app);
                    }
                    if app.drag_bookmark.is_some() {
                        return 0;
                    }
                    let mut client: RECT = std::mem::zeroed();
                    GetClientRect(app.hwnd, &mut client);
                    if let Some(index) = bookmark_ui::bookmark_index_at(app, x, y, client.right) {
                        let mut point = POINT { x, y };
                        ClientToScreen(app.hwnd, &mut point);
                        bookmark_ui::show_bookmark_menu(app, index, point.x, point.y);
                    }
                }
                0
            }
            WM_KEYDOWN => {
                if !APP.is_null() {
                    let app = app();
                    if !(w as i32 == VK_ESCAPE && cancel_bookmark_drag(app)) {
                        if app.resting {
                            wake_rest(app);
                        }
                        handle_shortcut(app, w as i32, false, (l as usize & (1 << 30)) != 0);
                    }
                }
                0
            }
            WM_CAPTURECHANGED => {
                if !APP.is_null() && app().drag_bookmark.take().is_some() {
                    InvalidateRect(app().hwnd, ptr::null(), 0);
                }
                0
            }
            WM_APP_NEW_TAB => {
                if !APP.is_null() {
                    let app = app();
                    new_tab(app, String::new(), true);
                }
                0
            }
            WM_APP_CLOSE_TAB => {
                if !APP.is_null() {
                    let app = app();
                    close_tab(app, w);
                }
                0
            }
            WM_APP_CYCLE_TAB => {
                if !APP.is_null() {
                    let app = app();
                    cycle_tab(app, w as isize as i32);
                }
                0
            }
            WM_APP_BOOKMARKS => {
                if !APP.is_null() {
                    open_internal(app(), "alice:bookmarks");
                }
                0
            }
            WM_APP_UPDATE => {
                if !APP.is_null() {
                    handle_update_message(app(), w);
                }
                0
            }
            WM_APP_WEBVIEW_REPAIR => {
                if !APP.is_null() {
                    let app = app();
                    app.webview_repair_pending = false;
                    if !app.webview_repair && app.env.is_null() && app.tabs.is_empty() {
                        app.webview_repair = true;
                        match webview2_setup::repair_after_failure() {
                            Some(path) => start_engine(app, Some(path)),
                            None => fatal(
                                "Alice could not repair WebView2.\n\nInstall it from https://developer.microsoft.com/microsoft-edge/webview2/ and start Alice again.",
                            ),
                        }
                    }
                }
                0
            }
            WM_APP_MENU => {
                if !APP.is_null() && w != 0 {
                    handle_menu_command(app(), w);
                }
                0
            }
            WM_APP_ICONS => {
                if !APP.is_null() {
                    bookmark_ui::refresh_favicons(app());
                }
                0
            }
            WM_APP_BOOKMARKS_BAR => {
                if !APP.is_null() {
                    let app = app();
                    toggle_bookmarks_bar(app);
                    refresh_settings_if_open(app);
                }
                0
            }
            WM_APP_SELECT_TAB => {
                if !APP.is_null() {
                    select_tab_shortcut(app(), w);
                }
                0
            }
            WM_APP_ZOOM => {
                if !APP.is_null() {
                    sync_zoom(app(), w);
                }
                0
            }
            WM_APP_EDIT_BOOKMARK => {
                if !APP.is_null() {
                    let app = app();
                    let tab_index = w;
                    let bookmark_index = l as usize;
                    if bookmark_index < app.bookmarks.len() && tab_index < app.tabs.len() {
                        bookmark_ui::edit_bookmark_dialog(app, bookmark_index, 0, 0);
                        if app.tabs[tab_index].url.starts_with("alice:bookmarks") {
                            refresh_internal_page(app, tab_index, "alice:bookmarks");
                        }
                    }
                }
                0
            }
            WM_APP_DOWNLOADS => {
                if !APP.is_null() {
                    toggle_downloads_panel(app());
                }
                0
            }
            WM_APP_DOWNLOAD_OPEN => {
                if !APP.is_null() {
                    handle_auto_open(app());
                }
                0
            }
            WM_APP_DOWNLOAD_PANEL_OPEN => {
                if !APP.is_null() {
                    downloads_panel::open_for_download(app());
                }
                0
            }
            WM_APP_DOWNLOADS_PANEL => {
                if !APP.is_null() {
                    handle_downloads_panel_command(app(), w, l as usize);
                }
                0
            }
            WM_APP_DOWNLOAD_TICK => {
                if !APP.is_null() {
                    let app = app();
                    app.download_tick_posted = false;
                    download_tick(app);
                }
                0
            }
            WM_APP_ORPHAN_DONE => {
                if !APP.is_null() {
                    release_finished_orphans(app());
                }
                0
            }
            WM_APP_CONTEXT_MENU => {
                if !APP.is_null() && w != 0 {
                    handle_context_menu_command(app(), w);
                }
                0
            }
            WM_APP_IMAGE_SAVED => {
                if !APP.is_null() && w != 0 {
                    handle_image_saved(app(), w);
                }
                0
            }
            WM_APP_WALLPAPER => {
                if !APP.is_null() && w != 0 {
                    handle_wallpaper(app(), w);
                }
                0
            }
            WM_APP_MEDIA => {
                if w != 0 {
                    handle_media_resolve(w);
                }
                0
            }
            WM_COPYDATA => {
                let data = l as *const COPYDATASTRUCT;
                if !data.is_null() && !APP.is_null() {
                    let copy = &*data;
                    // Only the documented URL message (dwData == 1), bounded
                    // to 8 KiB of NUL-terminated UTF-16.
                    if copy.dw_data == 1
                        && !copy.lp_data.is_null()
                        && copy.cb_data >= 2
                        && copy.cb_data <= 8192
                        && copy.cb_data % 2 == 0
                    {
                        let units = copy.cb_data as usize / 2;
                        let slice = std::slice::from_raw_parts(copy.lp_data as *const u16, units);
                        let len = slice.iter().position(|&ch| ch == 0).unwrap_or(units);
                        let url = String::from_utf16_lossy(&slice[..len]);
                        if !url.is_empty() {
                            let app = app();
                            if app.resting {
                                wake_rest(app);
                            }
                            ShowWindow(app.hwnd, SW_RESTORE);
                            new_tab(app, url, true);
                            SetForegroundWindow(app.hwnd);
                        }
                    }
                }
                1
            }
            WM_CLOSE => {
                // The close button ends the process at once. A verified update
                // helper is started first when one is waiting to install.
                if !APP.is_null() {
                    fast_exit();
                } else {
                    DestroyWindow(hwnd);
                }
                0
            }
            WM_DESTROY => {
                shutdown();
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

unsafe fn tab_click(x: i32, y: i32) {
    let app = app();
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(app.hwnd, &mut client);
    let bar_h = scaled(app, BAR_H);
    if y >= bar_h {
        return;
    }
    let chrome = chrome_layout(app, client.right);
    let active = active_id(app);
    for hit in &chrome.tabs {
        let hovered = app.hover_tab == Some(hit.id);
        if close_visible(app, hit, active, hovered) && inside(&hit.close, x, y) {
            close_tab(app, hit.id);
            return;
        }
    }
    for hit in &chrome.tabs {
        if tab_show_mute(app, hit) && inside(&hit.mute, x, y) {
            toggle_mute_tab(app, hit.id);
            return;
        }
    }
    for hit in &chrome.tabs {
        if inside(&hit.rect, x, y) {
            activate_tab(app, hit.id);
            return;
        }
    }
    if let Some(ov) = chrome.overflow {
        if inside(&ov.rect, x, y) {
            cycle_tab(app, 1);
            return;
        }
    }
    if inside(&chrome.new_tab, x, y) {
        new_tab(app, String::new(), true);
    }
}

unsafe fn middle_click(x: i32, y: i32) {
    let app = app();
    let bar_h = scaled(app, BAR_H);
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(app.hwnd, &mut client);
    if y >= bar_h {
        // Middle-click a bookmark opens it in a background tab, as in other
        // Chromium browsers. The current page stays in front.
        let books_h = books_height(app);
        if books_h > 0 && y < bar_h + books_h {
            if let Some(index) = bookmark_ui::bookmark_index_at(app, x, y, client.right) {
                if let Some(bookmark) = app.bookmarks.get(index) {
                    if let Some(Resolution::Navigate(url)) = resolve(&bookmark.url) {
                        new_tab(app, url.to_string(), false);
                    }
                }
            }
        }
        return;
    }
    let chrome = chrome_layout(app, client.right);
    for hit in &chrome.tabs {
        if inside(&hit.rect, x, y) {
            close_tab(app, hit.id);
            return;
        }
    }
}

/// Tab index for Ctrl+1..Ctrl+9: digits 1–8 pick that tab (clamped to the
/// last tab when fewer exist) and 9 always picks the last tab.
fn selected_tab_index(count: usize, key: i32) -> Option<usize> {
    if count == 0 {
        return None;
    }
    match key {
        0x31..=0x38 => Some(((key - 0x31) as usize).min(count - 1)),
        0x39 => Some(count - 1),
        _ => None,
    }
}

unsafe fn select_tab_shortcut(app: &mut App, index: usize) {
    let Some(tab) = app.tabs.get(index) else {
        return;
    };
    let id = tab.id;
    activate_tab(app, id);
}

unsafe fn new_tab(app: &mut App, url: String, activate: bool) -> usize {
    new_tab_ex(app, url, activate, None)
}

/// Close a pending NewWindowRequested request without hosting it (the view
/// could not be created or the tab closed first).
unsafe fn finish_pending_window(pending: PendingWindow) {
    webview2::new_window_handled(pending.args, true);
    webview2::deferral_complete(pending.deferral);
    webview2::com_release(pending.deferral);
    webview2::com_release(pending.args);
}

unsafe fn new_tab_ex(
    app: &mut App,
    url: String,
    activate: bool,
    pending_window: Option<PendingWindow>,
) -> usize {
    if app.env.is_null() {
        if let Some(pending) = pending_window {
            finish_pending_window(pending);
        }
        return 0;
    }
    let id = app.next_tab;
    app.next_tab += 1;
    let host = host_of(&url);
    let new_window = pending_window.is_some();
    app.tabs.push(Tab {
        id,
        controller: ptr::null_mut(),
        core: ptr::null_mut(),
        pending_window,
        title: "New Tab".to_string(),
        url,
        host,
        pending_document: String::new(),
        last_active: GetTickCount64(),
        suspended: false,
        suspend_pending: false,
        memory_low: false,
        sleep_since: None,
        discarded: false,
        rebuilding: false,
        loading: false,
        audible: false,
        muted: false,
        media_capture: false,
        media_playing: false,
        media_hold_until: 0,
        websocket_live: false,
        media_probe_pending: false,
        media_probe_at: 0,
        media_probe_gen: 0,
        frames: Vec::new(),
        media_probe_results: 0,
        media_probe_expected: 0,
        media_probe_count: 0,
        media_probe_playing: 0,
        media_probe_live: 0,
        zoom: TabZoom::new(app.default_zoom),
        ad_script_id: String::new(),
        ad_script_gen: 0,
        ad_reload_pending: false,
        navigate_pending: false,
        media_script_pending: false,
        ad_script_pending: false,
    });
    if id == 1 {
        boot_mark("tab_opened");
    }
    log(&format!(
        "tab {id} opened{}",
        if new_window { " · new window" } else { "" }
    ));
    let index = app.tabs.len() - 1;
    if activate || active_index(app).is_none() {
        app.active = index;
    }
    let handler =
        webview2::controller_handler(app as *mut App as *mut c_void, id, controller_created);
    let hr = webview2::env_create_controller(app.env, app.hwnd, handler);
    if id == 1 {
        boot_mark("controller_requested");
    }
    if hr < 0 {
        log(&format!(
            "tab {id} could not be created (0x{:08X})",
            hr as u32
        ));
        if app.tabs.len() > 1 {
            let mut removed = app.tabs.remove(index);
            if let Some(pending) = removed.pending_window.take() {
                finish_pending_window(pending);
            }
        } else if let Some(pending) = app.tabs[index].pending_window.take() {
            finish_pending_window(pending);
        }
        return 0;
    }
    if activate {
        activate_tab(app, id);
    } else {
        // The chrome geometry changes as soon as the tab is in the list. Layout
        // moves the address EDIT to match the new field width even though the
        // new tab stays in the background.
        layout(app);
    }
    id
}

/// Ask the renderer for its normal or low memory target and remember the
/// state only when the engine accepted the change.
unsafe fn set_tab_memory_low(tab: &mut Tab, low: bool) {
    if low != tab.memory_low
        && !tab.core.is_null()
        && webview2::core_set_memory_low(tab.core, low)
    {
        tab.memory_low = low;
    }
}

unsafe extern "system" fn on_media_script(
    app_ptr: *mut c_void,
    tag: usize,
    generation: u64,
    hr: i32,
    _id: *const u16,
) {
    if hr < 0 {
        log(&format!(
            "media guard registration failed for tab {tag} (0x{:08X})",
            hr as u32
        ));
    }
    if app_ptr.is_null() {
        return;
    }
    let app = unsafe { &mut *(app_ptr as *mut App) };
    let Some(index) = tab_index(app, tag) else {
        return;
    };
    if app.tabs[index].ad_script_gen != generation {
        return;
    }
    app.tabs[index].media_script_pending = false;
    unsafe { start_tab_navigation_if_ready(app, tag) };
}

/// Start the initial navigation of a fresh controller once its document-start
/// scripts are registered. Registration is asynchronous in WebView2; a fast
/// commit (for example Discord) can finish before it completes, which would
/// leave the media guard out of that document. Called from the script
/// registration callbacks and at the end of controller setup.
unsafe fn start_tab_navigation_if_ready(app: &mut App, tag: usize) {
    let Some(index) = tab_index(app, tag) else {
        return;
    };
    {
        let tab = &app.tabs[index];
        if !tab.navigate_pending
            || tab.media_script_pending
            || tab.ad_script_pending
            || tab.controller.is_null()
            || tab.core.is_null()
        {
            return;
        }
    }
    app.tabs[index].navigate_pending = false;
    let core = app.tabs[index].core;
    let is_active = active_id(app) == Some(tag);
    let url = app.tabs[index].url.clone();
    apply_tab_zoom(app, index, &url);
    if url.starts_with("alice:") {
        let html = internal_page_html(app, &url);
        app.tabs[index].title = internal_title(&url).to_string();
        app.tabs[index].pending_document.clear();
        webview2::core_navigate_to_string(core, &html);
        if is_active {
            show_address(app, &url);
            update_star(app);
            update_window_title(app);
        }
    } else if url.is_empty() {
        let html = new_tab_html(engine("ddg"));
        webview2::core_navigate_to_string(core, &html);
        if is_active {
            show_address(app, "");
            update_star(app);
            update_window_title(app);
            // Opening Alice or a new tab lands the caret in the compact
            // top search bar, so typing searches without a click.
            focus_address(app);
        }
    } else {
        app.tabs[index].pending_document = url.clone();
        webview2::core_navigate(core, &url);
        if is_active {
            show_address(app, &url);
            update_star(app);
            update_window_title(app);
        }
    }
    if tag == 1 {
        boot_mark("navigated");
        boot_flush();
    }
    log(&format!("tab {tag} ready · {url}"));
}

/// Set a tab's capture state and log only real changes.
fn set_media_capture(tab: &mut Tab, active: bool) {
    if tab.media_capture != active {
        tab.media_capture = active;
        let id = tab.id;
        log(&format!(
            "tab {id} capture {}",
            if active { "active" } else { "stopped" }
        ));
    }
}

/// Cancel a bookmark drag in progress: clear the state, release mouse capture
/// and repaint the bar without the dragged chip or drop marker. Returns true
/// when a drag was active.
fn cancel_bookmark_drag(app: &mut App) -> bool {
    if app.drag_bookmark.take().is_some() {
        unsafe {
            ReleaseCapture();
            InvalidateRect(app.hwnd, ptr::null(), 0);
        }
        true
    } else {
        false
    }
}

/// True when a tab's media state should hold the session awake: audible,
/// live capture or a connected call from any tab, or playing media in the
/// active tab only, so hidden muted video tabs sleep and rest. A tab whose
/// media just stopped keeps the hold through the media-end grace window so a
/// site can loop the track or start the next one before the governor acts.
fn tab_holds_media(tab: &Tab, is_active: bool, now: u64) -> bool {
    if tab.controller.is_null() {
        return false;
    }
    if tab.audible || tab.media_capture || (tab.media_playing && is_active) {
        return true;
    }
    tab.media_hold_until != 0 && now < tab.media_hold_until
}

/// Arm the media-end grace for a tab that live media holds right now.
fn refresh_media_hold(tab: &mut Tab, is_active: bool, now: u64) {
    if !tab.controller.is_null()
        && (tab.audible || tab.media_capture || (tab.media_playing && is_active))
    {
        tab.media_hold_until = now.saturating_add(MEDIA_END_GRACE_MS);
    }
}

/// Set a tab's playing-media state and log only real changes.
fn set_media_playing(tab: &mut Tab, playing: bool) {
    if tab.media_playing != playing {
        tab.media_playing = playing;
        let id = tab.id;
        log(&format!(
            "tab {id} media {}",
            if playing { "playing" } else { "stopped" }
        ));
    }
}

/// Set a tab's live-socket state and log only real changes.
fn set_websocket_live(tab: &mut Tab, live: bool) {
    if tab.websocket_live != live {
        tab.websocket_live = live;
        let id = tab.id;
        log(&format!(
            "tab {id} socket {}",
            if live { "live" } else { "closed" }
        ));
    }
}

/// Hosts of chat and team web apps. A tab on one of these hosts uses moderate
/// idle even before its socket probe reports, so it never restarts.
fn is_chat_host(host: &str) -> bool {
    const SUFFIXES: &[&str] = &[
        "discord.com",
        "whatsapp.com",
        "whatsapp.net",
        "telegram.org",
        "web.telegram.org",
        "messenger.com",
        "slack.com",
        "teams.microsoft.com",
        "teams.live.com",
        "element.io",
        "matrix.org",
        "zulipchat.com",
        "rocket.chat",
        "mattermost.com",
    ];
    SUFFIXES
        .iter()
        .any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")))
}

/// True when a tab needs the session in moderate idle: it holds an open
/// WebSocket or it is a chat app. The session stays awake at 1 Hz and this
/// tab is never hidden, suspended or released.
fn tab_keeps_moderate(tab: &Tab) -> bool {
    !tab.controller.is_null() && (tab.websocket_live || is_chat_host(&tab.host))
}

/// True when the tab has a live document the probe can inspect.
fn tab_is_probeable(tab: &Tab) -> bool {
    !tab.controller.is_null()
        && !tab.core.is_null()
        && !tab.suspended
        && !tab.suspend_pending
        && !tab.url.is_empty()
        && !tab.url.starts_with("alice:")
}

/// True when this tab needs another probe before rest: no probe has started
/// after the short settle window that follows the background transition.
fn tab_needs_fresh_background_probe(tab: &Tab, since: u64) -> bool {
    tab_is_probeable(tab) && tab.media_probe_at <= since.saturating_add(MEDIA_PROBE_SETTLE_MS)
}

/// True when some probeable tab has not been probed since the background
/// transition. A second probe before rest closes the gap where capture starts
/// right after the transition probe has answered.
fn needs_fresh_background_probe(app: &App, since: u64) -> bool {
    app.tabs
        .iter()
        .any(|tab| tab_needs_fresh_background_probe(tab, since))
}

/// Finish a probe that outlived the stale limit using the answers received so
/// far. A stalled or destroyed frame must not keep a probe open forever.
fn finalize_stale_media_probe(tab: &mut Tab, now: u64) {
    if !tab.media_probe_pending || now.saturating_sub(tab.media_probe_at) < MEDIA_PROBE_STALE_MS {
        return;
    }
    tab.media_probe_pending = false;
    set_media_capture(tab, tab.media_probe_count > 0);
    set_media_playing(tab, tab.media_probe_playing > 0);
    set_websocket_live(tab, tab.media_probe_live > 0);
}

/// Record one answer to the media probe. The value packs three counts: live
/// capture tracks plus active peers (`__aliceCaptureActive`) in bits 16 and
/// up, playing audio/video elements (`__aliceMediaPlaying`) in bits 8–15 and
/// open WebSockets (`__aliceLiveSockets`) in the low byte. A positive count
/// sets its flag at once, so a later stalled frame cannot hide live media.
/// Clearing waits for the top-level page and every tracked iframe.
unsafe fn complete_media_probe_unit(
    app: &mut App,
    tag: usize,
    generation: u64,
    count: u32,
) {
    let Some(index) = tab_index(app, tag) else {
        return;
    };
    let tab = &mut app.tabs[index];
    if tab.media_probe_gen != generation || !tab.media_probe_pending {
        return;
    }
    if tab.media_probe_results >= tab.media_probe_expected {
        return;
    }
    let captures = (count >> 16).min(64);
    let playing = ((count >> 8) & 0xff).min(64);
    let live = (count & 0xff).min(64);
    tab.media_probe_results += 1;
    tab.media_probe_count = tab.media_probe_count.saturating_add(captures);
    tab.media_probe_playing = tab.media_probe_playing.saturating_add(playing);
    tab.media_probe_live = tab.media_probe_live.saturating_add(live);
    if captures > 0 {
        set_media_capture(tab, true);
    }
    if playing > 0 {
        set_media_playing(tab, true);
    }
    if live > 0 {
        set_websocket_live(tab, true);
    }
    if tab.media_probe_results < tab.media_probe_expected {
        return;
    }
    tab.media_probe_pending = false;
    set_media_capture(tab, tab.media_probe_count > 0);
    set_media_playing(tab, tab.media_probe_playing > 0);
    set_websocket_live(tab, tab.media_probe_live > 0);
}

/// Result of one media probe answer, packed as
/// `captures * 65536 + playing * 256 + sockets` (see `MEDIA_PROBE_SCRIPT`):
/// the high part counts live microphone, camera and screen tracks plus
/// connected calls, then playing audio/video elements, then open WebSockets.
unsafe extern "system" fn on_media_result(
    app_ptr: *mut c_void,
    tag: usize,
    generation: u64,
    hr: i32,
    result: *const u16,
) {
    if app_ptr.is_null() {
        return;
    }
    unsafe {
        let app = &mut *(app_ptr as *mut App);
        let count = if hr >= 0 {
            let text = webview2::read_wide(result);
            text.trim()
                .trim_matches('"')
                .parse::<u32>()
                .unwrap_or(0)
                .min(MEDIA_PROBE_MAX)
        } else {
            0
        };
        complete_media_probe_unit(app, tag, generation, count);
    }
}

/// Ask the top-level page and every tracked top-level iframe how many
/// capture tracks they hold. Cheap: one tiny expression per frame, at most
/// once per grace interval or media poll. Nested cross-origin frames are not
/// exposed by the WebView2 Frame API and are not probed. Tabs without a
/// document, internal pages and suspended views are skipped.
unsafe fn probe_all_tabs(app: &mut App, now: u64) {
    for index in 0..app.tabs.len() {
        probe_one_tab(app, index, now);
    }
}

/// Probe one tab: its top page and every tracked iframe.
unsafe fn probe_one_tab(app: &mut App, index: usize, now: u64) {
    if index >= app.tabs.len() {
        return;
    }
    app.media_probe_last = now;
    let app_ptr = app as *mut App as *mut c_void;
    {
        let (tag, generation, frame2s, top_hr) = {
            let tab = &mut app.tabs[index];
            if !tab_is_probeable(tab) {
                return;
            }
            tab.media_probe_gen = tab.media_probe_gen.wrapping_add(1);
            let generation = tab.media_probe_gen;
            tab.media_probe_pending = true;
            tab.media_probe_at = now;
            tab.media_probe_results = 0;
            tab.media_probe_count = 0;
            tab.media_probe_playing = 0;
            tab.media_probe_live = 0;
            let frame2s: Vec<*mut c_void> =
                tab.frames.iter().map(|entry| entry.frame2).collect();
            tab.media_probe_expected = 1 + frame2s.len() as u32;
            let tag = tab.id;
            let top_hr = webview2::core_execute_script_result(
                tab.core,
                MEDIA_PROBE_SCRIPT,
                app_ptr,
                tag,
                generation,
                on_media_result,
            );
            (tag, generation, frame2s, top_hr)
        };
        if top_hr < 0 {
            complete_media_probe_unit(app, tag, generation, 0);
        }
        for frame2 in frame2s {
            let hr = webview2::frame_execute_script_result(
                frame2,
                MEDIA_PROBE_SCRIPT,
                app_ptr,
                tag,
                generation,
                on_media_result,
            );
            if hr < 0 {
                complete_media_probe_unit(app, tag, generation, 0);
            }
        }
    }
}

unsafe fn activate_tab(app: &mut App, id: usize) {
    let Some(index) = tab_index(app, id) else {
        return;
    };
    // A page fullscreen belongs to the tab that entered it; leaving the tab
    // leaves the page fullscreen too. F11 fullscreen stays across tab switches.
    if app.fullscreen && app.fullscreen_from_page {
        exit_fullscreen(app, true);
    }
    if app.resting {
        wake_rest(app);
    }
    app.background_since = None;
    let now = GetTickCount64();
    let previous = app.active;
    app.active = index;
    for position in 0..app.tabs.len() {
        let tab = &mut app.tabs[position];
        if tab.controller.is_null() {
            continue;
        }
        if position == index {
            if tab.suspended || tab.suspend_pending {
                if webview2::core_resume(tab.core) {
                    if tab.suspended {
                        log(&format!("tab {} resumed", tab.id));
                    }
                    tab.suspended = false;
                    tab.suspend_pending = false;
                    tab.sleep_since = None;
                }
            }
            webview2::controller_put_visible(tab.controller, true);
            set_tab_memory_low(tab, false);
            tab.last_active = now;
        } else {
            webview2::controller_put_visible(tab.controller, false);
            set_tab_memory_low(tab, true);
            // The tab that just lost visibility begins its grace period now;
            // otherwise a long-lived tab would sleep on the very next tick.
            if position == previous {
                tab.last_active = now;
            }
        }
    }
    // A released tab kept its title and address; build a fresh view for it.
    if app.tabs[index].discarded && app.tabs[index].core.is_null() {
        rebuild_tab(app, index);
    }
    let url = app.tabs[index].url.clone();
    show_address(app, &url);
    update_star(app);
    update_window_title(app);
    layout(app);
    let empty = app.tabs[index].url.is_empty();
    let loading = app.tabs[index].loading;
    if empty {
        // New tabs focus the compact top search bar, not the centre of the
        // page, so typing starts a search at once.
        focus_address(app);
        loader_reset(app);
    } else {
        if loading {
            loader_start(app);
        } else {
            loader_reset(app);
        }
        // Hand the keyboard to the new page now, so the first click or key
        // lands in the page without a priming click on the window. Never take
        // focus from an open downloads bubble (a download that just started
        // keeps it in front) or from the HID chooser dialog.
        let fg = GetForegroundWindow();
        let floating = app.downloads_panel.is_some() || app.hid_chooser.is_some();
        if !floating && (fg == app.hwnd || GetWindow(fg, GW_OWNER) == app.hwnd) {
            focus_page(app);
        }
    }
    // A newly hidden tab may already hold a call; refresh camera/microphone
    // state for that tab now so it is protected before its grace period
    // ends. Other hidden tabs were probed when they hid.
    if previous != index {
        probe_one_tab(app, previous, now);
    }
    InvalidateRect(app.hwnd, ptr::null(), 1);
}

/// Build a fresh WebView2 view for a tab whose renderer was released while it
/// sat hidden. The controller callback restores the stored address or New Tab.
unsafe fn rebuild_tab(app: &mut App, index: usize) {
    if app.env.is_null()
        || !app.tabs[index].controller.is_null()
        || app.tabs[index].rebuilding
    {
        return;
    }
    let id = app.tabs[index].id;
    let handler =
        webview2::controller_handler(app as *mut App as *mut c_void, id, controller_created);
    let hr = webview2::env_create_controller(app.env, app.hwnd, handler);
    if hr < 0 {
        log(&format!(
            "tab {id} could not rebuild (0x{:08X})",
            hr as u32
        ));
        return;
    }
    // Keep `discarded` set until the controller callback succeeds so a failed
    // rebuild can be retried by the next activation.
    app.tabs[index].rebuilding = true;
}

/// Release owned probe references for every tracked iframe of one tab.
unsafe fn clear_tab_frames(tab: &mut Tab) {
    for entry in tab.frames.drain(..) {
        if !entry.frame2.is_null() {
            webview2::com_release(entry.frame2);
        }
        if !entry.frame.is_null() {
            webview2::com_release(entry.frame);
        }
    }
}

/// Close the WebView2 view of a long-hidden tab and keep only its address and
/// title. Its renderer process exits, which is the largest per-tab memory cost.
unsafe fn release_tab_view(tab: &mut Tab) {
    if tab.controller.is_null() && tab.core.is_null() {
        clear_tab_frames(tab);
        return;
    }
    clear_tab_frames(tab);
    if !tab.controller.is_null() {
        // Keep the live zoom (including Ctrl+wheel changes) for the rebuild.
        // On a pinned internal page this leaves the tab's web zoom alone.
        let live = webview2::controller_zoom(tab.controller);
        let _ = tab.zoom.note_live(live);
        webview2::controller_close(tab.controller);
    }
    if !tab.core.is_null() {
        webview2::com_release(tab.core);
        tab.core = ptr::null_mut();
    }
    if !tab.controller.is_null() {
        webview2::com_release(tab.controller);
        tab.controller = ptr::null_mut();
    }
    if let Some(pending) = tab.pending_window.take() {
        finish_pending_window(pending);
    }
    tab.suspended = false;
    tab.suspend_pending = false;
    tab.memory_low = false;
    tab.sleep_since = None;
    tab.rebuilding = false;
    tab.discarded = true;
    tab.ad_script_id.clear();
    tab.ad_script_gen = tab.ad_script_gen.wrapping_add(1);
    tab.ad_reload_pending = false;
    tab.navigate_pending = false;
    tab.media_script_pending = false;
    tab.ad_script_pending = false;
    tab.audible = false;
    tab.media_capture = false;
    tab.media_playing = false;
    tab.websocket_live = false;
    tab.media_probe_playing = 0;
    tab.media_probe_live = 0;
    tab.media_probe_pending = false;
    tab.media_probe_gen = tab.media_probe_gen.wrapping_add(1);
    // Keep tab.muted so a muted tab stays muted after its view is rebuilt.
    log(&format!("tab {} released", tab.id));
}

/// True when a tab shows its speaker button (playing audio or muted).
fn tab_show_mute(app: &App, hit: &TabHit) -> bool {
    if hit.mute.right <= hit.mute.left {
        return false;
    }
    app.tabs
        .iter()
        .find(|tab| tab.id == hit.id)
        .is_some_and(|tab| tab.audible || tab.muted)
}

/// Toggle the whole view's audio output through ICoreWebView2_8::put_IsMuted.
unsafe fn toggle_mute_tab(app: &mut App, id: usize) {
    let Some(index) = tab_index(app, id) else {
        return;
    };
    let target = !app.tabs[index].muted;
    let core = app.tabs[index].core;
    if core.is_null() {
        return;
    }
    if webview2::core_set_muted(core, target) {
        app.tabs[index].muted = target;
        log(&format!(
            "tab {id} {}",
            if target { "muted" } else { "unmuted" }
        ));
        unsafe { InvalidateRect(app.hwnd, ptr::null(), 0) };
    }
}

unsafe fn close_tab(app: &mut App, id: usize) {
    let Some(index) = tab_index(app, id) else {
        return;
    };
    let was_active = active_index(app) == Some(index);
    if was_active && app.fullscreen && app.fullscreen_from_page {
        exit_fullscreen(app, true);
    }
    let mut tab = app.tabs.remove(index);
    log(&format!("tab {id} closed"));
    if let Some(pending) = tab.pending_window.take() {
        finish_pending_window(pending);
    }
    clear_tab_frames(&mut tab);

    // Closing the last tab exits Alice at once, so it cannot keep a download:
    // hold the view only while another tab keeps the window open.
    if app.tabs.len() > 1
        && !tab.controller.is_null()
        && downloads_active_in_tab(&app.downloads, tab.id)
    {
        // Keep the view alive but hidden and muted until its downloads settle.
        // Closing the controller stops the download state events, which would
        // leave the panel and toolbar icon on "Downloading…" for a finished
        // file; a hidden WebView2 keeps playing audio without the mute.
        webview2::controller_put_visible(tab.controller, false);
        if !tab.core.is_null() {
            webview2::core_set_muted(tab.core, true);
        }
        app.orphan_tabs.push(OrphanTab {
            tab: tab.id,
            controller: tab.controller,
            core: tab.core,
        });
        tab.controller = ptr::null_mut();
        tab.core = ptr::null_mut();
        log(&format!("tab {id} view kept for download"));
    }
    if !tab.controller.is_null() {
        webview2::controller_close(tab.controller);
    }
    if !tab.core.is_null() {
        webview2::com_release(tab.core);
    }
    if !tab.controller.is_null() {
        webview2::com_release(tab.controller);
    }

    if app.tabs.is_empty() {
        app.active = usize::MAX;
        // Closing the last tab closes Alice at once.
        unsafe { fast_exit() }
    }

    // Ctrl+Shift+T reopens the tab that was closed last.
    if !tab.url.is_empty() && !tab.url.starts_with("alice:") {
        app.closed.push(tab.url.clone());
        if app.closed.len() > 24 {
            app.closed.remove(0);
        }
    }

    if was_active {
        let next = index.min(app.tabs.len() - 1);
        let next_id = app.tabs[next].id;
        activate_tab(app, next_id);
    } else {
        if index < app.active {
            app.active -= 1;
        }
        update_window_title(app);
        // A tab count change can move the field cap; keep the EDIT and page
        // bounds on the new bar geometry even when the closed tab was in the
        // background.
        layout(app);
    }
    bookmark_ui::prune_favicons(app);
}

/// Close kept views of closed tabs that have no active download left.
unsafe fn release_finished_orphans(app: &mut App) {
    let mut at = 0;
    while at < app.orphan_tabs.len() {
        let tab = app.orphan_tabs[at].tab;
        if downloads_active_in_tab(&app.downloads, tab) {
            at += 1;
            continue;
        }
        let orphan = app.orphan_tabs.remove(at);
        webview2::controller_close(orphan.controller);
        webview2::com_release(orphan.core);
        webview2::com_release(orphan.controller);
        log(&format!("tab {tab} view released"));
    }
}

unsafe fn cycle_tab(app: &mut App, delta: i32) {
    if app.tabs.is_empty() {
        return;
    }
    let current = active_index(app).unwrap_or(0) as isize;
    let count = app.tabs.len() as isize;
    let next = (current + delta as isize).rem_euclid(count) as usize;
    let id = app.tabs[next].id;
    activate_tab(app, id);
}

unsafe fn reopen_closed_tab(app: &mut App) {
    let Some(url) = app.closed.pop() else {
        return;
    };
    log("reopen closed tab");
    new_tab(app, url, true);
}

/// True when Alice is minimized or another window has focus. The active
/// foreground tab stays visible while being read; there is no short
/// foreground-idle blank. Thresholds are pure so the policy is unit-testable.
fn is_background(minimized: bool, foreground: bool) -> bool {
    minimized || !foreground
}

fn sleep_threshold_ms(background: bool) -> u64 {
    if background {
        SLEEP_BACKGROUND_MS
    } else {
        SLEEP_FOREGROUND_MS
    }
}

/// True when a hidden tab has been confirmed asleep for long enough to release
/// its WebView2 view and renderer process.
fn should_release(now: u64, asleep_since: Option<u64>) -> bool {
    asleep_since.is_some_and(|since| now.saturating_sub(since) >= RELEASE_AFTER_MS)
}

/// Restart the awake release clock of hidden sleeping tabs when full rest
/// ends. Time spent resting never releases a page view; `None` marks a tab
/// that is not asleep and is not queued for release.
fn reset_hidden_sleeps(tabs: &mut [Tab], active: Option<usize>, now: u64) {
    for (index, tab) in tabs.iter_mut().enumerate() {
        if active == Some(index) {
            tab.sleep_since = None;
        } else if tab.suspended {
            tab.sleep_since = Some(now);
        }
    }
}

/// Process energy state for Windows efficiency mode (EcoQoS). Efficiency
/// mode is always on, awake or not, so the scheduler prefers low-power cores
/// at every moment. Moderate idle (a chat tab holds a live socket) and full
/// rest keep timers untouched as before; full rest also lets Windows ignore
/// timer-resolution requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Energy {
    Awake,
    Moderate,
    Rest,
}

impl Energy {
    /// `PROCESS_POWER_THROTTLING_STATE.StateMask` for this state.
    fn flags(self) -> u32 {
        match self {
            Energy::Awake | Energy::Moderate => PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            Energy::Rest => {
                PROCESS_POWER_THROTTLING_EXECUTION_SPEED
                    | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION
            }
        }
    }

    fn label(self) -> &'static str {
        match self {
            Energy::Awake => "efficiency",
            Energy::Moderate => "efficiency · moderate",
            Energy::Rest => "efficiency · rest",
        }
    }
}

/// Ask Windows for the current efficiency mode (EcoQoS) state for Alice and
/// every WebView2 child process. A failed call logs once per change.
unsafe fn apply_energy(app: &mut App, state: Energy) {
    if app.energy == state {
        return;
    }
    app.energy = state;
    if unsafe { set_power_throttling(GetCurrentProcess(), state.flags()) } {
        log(&format!("energy {}", state.label()));
    } else {
        log("energy mode unavailable");
    }
    unsafe { apply_energy_tree(app, true) };
}

/// Put Alice in efficiency mode at launch. `apply_energy` skips the first
/// call because the state starts as Awake, so this sets the process and
/// sweeps the tree once when the engine starts.
unsafe fn init_energy(app: &mut App) {
    if set_power_throttling(GetCurrentProcess(), Energy::Awake.flags()) {
        log("energy efficiency");
    } else {
        log("energy mode unavailable");
    }
    unsafe { apply_energy_tree(app, true) };
}

/// Give every descendant process the current energy state (`app.energy`).
/// Awake and moderate set execution-speed throttling only; rest also ignores
/// timer resolution. With `announce`, log how many child processes accepted it.
unsafe fn apply_energy_tree(app: &mut App, announce: bool) {
    let state = app.energy;
    let applied = unsafe { set_tree_power_throttling(std::process::id(), state.flags()) };
    if announce && applied > 0 {
        log(&format!("energy tree · {applied} processes · efficiency"));
    }
    app.energy_scan_at = GetTickCount64();
}

/// Idle timer period for the current governor state. A quiet foreground
/// window ticks at 1 Hz; full rest ticks once per 2 s; moderate idle stays at
/// 1 Hz; a transition, pending probe, pending suspend or the zoom pill uses
/// the fast 4 Hz pace.
fn idle_interval_ms(resting: bool, moderate: bool, busy: bool) -> u32 {
    if resting {
        REST_TICK_MS
    } else if moderate {
        MODERATE_TICK_MS
    } else if busy {
        FAST_TICK_MS
    } else {
        IDLE_TICK_MS
    }
}

fn idle_pace(app: &App) -> u32 {
    let busy = app.background_since.is_some()
        || app.zoom_until != 0
        || app
            .tabs
            .iter()
            .any(|tab| tab.media_probe_pending || tab.suspend_pending);
    idle_interval_ms(app.resting, app.moderate, busy)
}

/// Retime the idle timer only when the wanted pace changes.
unsafe fn sync_idle_timer(app: &mut App) {
    let want = idle_pace(app);
    if app.idle_ms != want {
        app.idle_ms = want;
        unsafe { SetTimer(app.hwnd, TIMER_IDLE, want, ptr::null_mut()) };
    }
}

/// Bottom strip the loading bar paints into.
unsafe fn loader_rect(app: &App) -> RECT {
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(app.hwnd, &mut client);
    let bottom = scaled(app, BAR_H) + books_height(app);
    let height = scaled(app, 3).max(2);
    RECT {
        left: 0,
        top: bottom - height,
        right: client.right,
        bottom,
    }
}

unsafe fn loader_start(app: &mut App) {
    if app.loader.done_at != 0 || app.loader.progress <= 0.0 {
        app.loader.progress = 0.08;
    }
    app.loader.done_at = 0;
    if !app.loader.running {
        app.loader.running = true;
        SetTimer(app.hwnd, TIMER_LOAD, LOAD_TICK_MS, ptr::null_mut());
    }
    let rect = loader_rect(app);
    InvalidateRect(app.hwnd, &rect, 0);
}

unsafe fn loader_finish(app: &mut App) {
    if app.loader.done_at != 0 || app.loader.progress <= 0.0 {
        return;
    }
    app.loader.progress = 1.0;
    app.loader.done_at = GetTickCount64() + LOAD_FADE_MS;
    let rect = loader_rect(app);
    InvalidateRect(app.hwnd, &rect, 0);
}

/// Hide the bar at once and stop its timer (rest, empty tab, or a tab switch
/// to a page that is not loading).
unsafe fn loader_reset(app: &mut App) {
    let dirty = app.loader.progress > 0.0 || app.loader.running;
    app.loader.progress = 0.0;
    app.loader.done_at = 0;
    if app.loader.running {
        app.loader.running = false;
        KillTimer(app.hwnd, TIMER_LOAD);
    }
    if dirty {
        let rect = loader_rect(app);
        InvalidateRect(app.hwnd, &rect, 0);
    }
}

unsafe fn loader_tick(app: &mut App) {
    let now = GetTickCount64();
    if app.loader.done_at != 0 {
        if now >= app.loader.done_at {
            app.loader.progress = 0.0;
            app.loader.done_at = 0;
            app.loader.running = false;
            KillTimer(app.hwnd, TIMER_LOAD);
        }
    } else {
        // Ease toward 94% and stall there until the page reports completion.
        let p = app.loader.progress;
        let step = ((0.94 - p) * 0.012).max(0.0012);
        app.loader.progress = (p + step).min(0.94);
    }
    let rect = loader_rect(app);
    InvalidateRect(app.hwnd, &rect, 0);
}

/// Mix two Alice colors (`0x00BBGGRR` from `rgb`) by `t` in 0..=1.
fn mix_color(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let channel = |shift: u32| {
        let x = ((a >> shift) & 0xff) as f32;
        let y = ((b >> shift) & 0xff) as f32;
        (x + (y - x) * t).round() as u32
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

/// Return keyboard focus to the page after a popup command, so the next
/// click, wheel or key lands on the web content.
unsafe fn restore_page_focus(app: &App) {
    if !app.hwnd.is_null() && IsWindow(app.hwnd) != 0 {
        SetForegroundWindow(app.hwnd);
    }
    focus_page(app);
}

/// Smooth popup corners: DWM rounds the window on Windows 11 with
/// anti-aliasing. Older Windows falls back to a window region.
pub(super) unsafe fn round_popup(hwnd: HWND, width: i32, height: i32, radius: i32) {
    // DWMWA_WINDOW_CORNER_PREFERENCE (33) = DWMWCP_ROUND (2) on Windows 11.
    // The symbol is looked up at runtime so older Windows builds fall back to
    // a window region without a load-time dependency.
    let mut rounded = false;
    let dwm = wide("dwmapi.dll");
    let module = GetModuleHandleW(dwm.as_ptr());
    if !module.is_null() {
        let address = GetProcAddress(module, b"DwmSetWindowAttribute\0".as_ptr());
        if !address.is_null() {
            let set_attribute: unsafe extern "system" fn(HWND, u32, *const c_void, u32) -> i32 =
                std::mem::transmute(address);
            let pref: i32 = 2;
            rounded = set_attribute(hwnd, 33, &pref as *const i32 as *const c_void, 4) >= 0;
        }
    }
    if !rounded {
        let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, radius * 2, radius * 2);
        if !region.is_null() {
            SetWindowRgn(hwnd, region, 1);
        }
    }
}

/// Monitor rectangle of a window in physical pixels: the whole monitor, not
/// the work area, so fullscreen covers the taskbar too.
fn window_monitor_rect(hwnd: HWND) -> Option<RECT> {
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if monitor.is_null() {
            return None;
        }
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cb_size = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        Some(info.rc_monitor)
    }
}

/// Window style for fullscreen: a borderless popup keeps the client area
/// equal to the window, so the page reaches every edge of the monitor. The
/// maximize/minimize bits are dropped so the popup is not treated as a
/// maximized window while it covers the monitor.
fn fullscreen_style(style: isize) -> isize {
    let drop = (WS_OVERLAPPEDWINDOW | WS_BORDER | WS_MAXIMIZE | WS_MINIMIZE) as isize;
    (style & !drop) | (WS_POPUP | WS_VISIBLE) as isize
}

/// Extended style for fullscreen: no 3D or dialog edges around the frame.
fn fullscreen_exstyle(exstyle: isize) -> isize {
    exstyle & !(WS_EX_WINDOWEDGE | WS_EX_CLIENTEDGE | WS_EX_DLGMODALFRAME) as isize
}

/// DWM frame settings for fullscreen (no rounded corners, no border line) or
/// the normal rounded, bordered window. Unknown attributes on older Windows
/// are ignored by DWM.
unsafe fn set_window_frame(hwnd: HWND, fullscreen: bool) {
    unsafe {
        let name = wide("dwmapi.dll");
        let module = GetModuleHandleW(name.as_ptr());
        if module.is_null() {
            return;
        }
        let symbol = GetProcAddress(module, b"DwmSetWindowAttribute\0".as_ptr());
        if symbol.is_null() {
            return;
        }
        let set: unsafe extern "system" fn(HWND, u32, *const c_void, u32) -> i32 =
            std::mem::transmute(symbol);
        // DWMWA_WINDOW_CORNER_PREFERENCE (33): DONOTROUND (1) / ROUND (2).
        let corner: i32 = if fullscreen { 1 } else { 2 };
        set(hwnd, 33, &corner as *const i32 as *const c_void, 4);
        // DWMWA_BORDER_COLOR (34): DWMWA_COLOR_NONE in fullscreen, else LINE.
        let border: u32 = if fullscreen { 0xFFFF_FFFE } else { LINE };
        set(hwnd, 34, &border as *const u32 as *const c_void, 4);
    }
}

/// Enter fullscreen: cover the whole monitor with a borderless topmost window,
/// hide the toolbar and address bar and let the page fill the client area.
unsafe fn enter_fullscreen(app: &mut App, from_page: bool) {
    if app.fullscreen {
        return;
    }
    let hwnd = app.hwnd;
    let Some(monitor) = window_monitor_rect(hwnd) else {
        return;
    };
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
    let exstyle = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    let mut rect: RECT = std::mem::zeroed();
    GetWindowRect(hwnd, &mut rect);
    let zoomed = IsZoomed(hwnd) != 0;
    app.fullscreen_restore = Some(FullscreenRestore {
        style,
        exstyle,
        rect,
        zoomed,
    });
    app.fullscreen = true;
    app.fullscreen_from_page = from_page;
    // Floating chrome would hang over the video.
    downloads_panel::close(app, false);
    context_menu::close(app, false);
    if !app.edit.is_null() {
        ShowWindow(app.edit, SW_HIDE);
    }
    SetWindowLongPtrW(hwnd, GWL_STYLE, fullscreen_style(style));
    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, fullscreen_exstyle(exstyle));
    set_window_frame(hwnd, true);
    SetWindowPos(
        hwnd,
        HWND_TOPMOST,
        monitor.left,
        monitor.top,
        monitor.right - monitor.left,
        monitor.bottom - monitor.top,
        SWP_FRAMECHANGED | SWP_SHOWWINDOW,
    );
    layout(app);
    focus_page(app);
    InvalidateRect(hwnd, ptr::null(), 1);
    log(if from_page {
        "fullscreen · on · page"
    } else {
        "fullscreen · on · f11"
    });
}

/// Leave fullscreen: put back the saved frame, rectangle and maximized state.
/// With `exit_page`, a page that still holds a fullscreen element is asked to
/// drop it too (F11, Escape, tab switch or tab close).
unsafe fn exit_fullscreen(app: &mut App, exit_page: bool) {
    if !app.fullscreen {
        return;
    }
    let hwnd = app.hwnd;
    let restore = app.fullscreen_restore.take();
    app.fullscreen = false;
    app.fullscreen_from_page = false;
    // Any exit with `exit_page` also drops a page fullscreen element (for
    // example a player promoted by the cinema button, or an element still in
    // fullscreen when F11 left window fullscreen), so the page cannot stay
    // stretched over the restored window.
    if exit_page {
        let core = active_core(app);
        if !core.is_null() {
            webview2::core_execute_script(core, EXIT_FULLSCREEN_SCRIPT);
        }
    }
    if let Some(saved) = restore {
        SetWindowLongPtrW(hwnd, GWL_STYLE, saved.style);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, saved.exstyle);
        set_window_frame(hwnd, false);
        if !app.edit.is_null() {
            ShowWindow(app.edit, SW_SHOW);
        }
        SetWindowPos(
            hwnd,
            HWND_NOTOPMOST,
            saved.rect.left,
            saved.rect.top,
            saved.rect.right - saved.rect.left,
            saved.rect.bottom - saved.rect.top,
            SWP_FRAMECHANGED,
        );
        if saved.zoomed {
            ShowWindow(hwnd, SW_MAXIMIZE);
        }
    }
    layout(app);
    InvalidateRect(hwnd, ptr::null(), 1);
    log("fullscreen · off");
}

/// F11: enter fullscreen, or leave it (including a page's video fullscreen).
unsafe fn toggle_fullscreen(app: &mut App) {
    if app.fullscreen {
        exit_fullscreen(app, true);
    } else {
        enter_fullscreen(app, false);
    }
}

/// Open the WebView2 Developer Tools window for the active tab. The engine
/// creates that window a moment later in its own process, so a short timer
/// finds it and dresses it in Alice's frame, icon and layout.
unsafe fn open_devtools(app: &mut App) {
    let core = active_core(app);
    if core.is_null() {
        return;
    }
    let hr = webview2::core_open_devtools(core);
    log(&format!("developer tools · 0x{:08X}", hr as u32));
    if hr >= 0 {
        app.devtools_tries = 0;
        unsafe { SetTimer(app.hwnd, TIMER_DEVTOOLS, 60, ptr::null_mut()) };
    }
}

/// Top-level windows of this Alice process tree that are visible DevTools
/// windows (`Chrome_WidgetWin*` titled `DevTools ...`).
struct DevtoolsSearch {
    pids: Vec<u32>,
    out: Vec<HWND>,
}

unsafe extern "system" fn collect_devtools(hwnd: HWND, lparam: LPARAM) -> i32 {
    let search = unsafe { &mut *(lparam as *mut DevtoolsSearch) };
    if unsafe { IsWindowVisible(hwnd) } == 0 {
        return 1;
    }
    let mut class = [0u16; 32];
    let len = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
    if len <= 0 {
        return 1;
    }
    let class = String::from_utf16_lossy(&class[..len as usize]);
    if !class.starts_with("Chrome_WidgetWin") {
        return 1;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid == 0 || !search.pids.contains(&pid) {
        return 1;
    }
    let title = unsafe { window_title(hwnd) };
    if title.starts_with("DevTools") {
        search.out.push(hwnd);
    }
    1
}

unsafe fn window_title(hwnd: HWND) -> String {
    let mut buffer = [0u16; 128];
    let len = unsafe { GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
    if len <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..len as usize])
}

/// One 60 ms step while a DevTools window is opening: style each new window
/// once, then stop the timer when it appeared or after about two seconds.
unsafe fn style_devtools_tick(app: &mut App) {
    let mut search = DevtoolsSearch {
        pids: unsafe { descendant_pids(std::process::id()) },
        out: Vec::new(),
    };
    unsafe { EnumWindows(collect_devtools, &mut search as *mut DevtoolsSearch as LPARAM) };
    let found = search.out;
    app.devtools_styled.retain(|key| found.iter().any(|w| *w as isize == *key));
    for &hwnd in &found {
        let key = hwnd as isize;
        if app.devtools_styled.contains(&key) {
            continue;
        }
        unsafe { style_devtools_window(hwnd) };
        app.devtools_styled.push(key);
    }
    app.devtools_tries += 1;
    if !found.is_empty() || app.devtools_tries >= 100 {
        unsafe { KillTimer(app.hwnd, TIMER_DEVTOOLS) };
    }
}

/// Visible frame insets of a window: the DWM extended frame bounds minus the
/// Win32 rectangle, which includes invisible resize borders.
unsafe fn visible_frame_insets(hwnd: HWND) -> (i32, i32, i32, i32) {
    unsafe {
        let name = wide("dwmapi.dll");
        let module = LoadLibraryW(name.as_ptr());
        if module.is_null() {
            return (0, 0, 0, 0);
        }
        let symbol = GetProcAddress(module, b"DwmGetWindowAttribute\0".as_ptr());
        if symbol.is_null() {
            return (0, 0, 0, 0);
        }
        let get: unsafe extern "system" fn(HWND, u32, *mut c_void, u32) -> i32 =
            std::mem::transmute(symbol);
        let mut window: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut window) == 0 {
            return (0, 0, 0, 0);
        }
        let mut frame: RECT = std::mem::zeroed();
        // DWMWA_EXTENDED_FRAME_BOUNDS (9) leaves out the invisible borders.
        if get(
            hwnd,
            9,
            &mut frame as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        ) < 0
        {
            return (0, 0, 0, 0);
        }
        (
            (frame.left - window.left).max(0),
            (window.right - frame.right).max(0),
            (frame.top - window.top).max(0),
            (window.bottom - frame.bottom).max(0),
        )
    }
}

/// Dress a DevTools window like Alice: dark caption in the toolbar colour,
/// hairline border, rounded corners, the Alice icon and a tall right-aligned
/// panel on the work area of Alice's monitor with even 12 px margins.
unsafe fn style_devtools_window(hwnd: HWND) {
    unsafe { dark_frame(hwnd) };
    if let Some(path) = ensure_icon() {
        let (big, small) = window_icon_sizes();
        let icon_big = unsafe { load_icon(Some(path.as_path()), big) };
        let icon_small = unsafe { load_icon(Some(path.as_path()), small) };
        unsafe {
            if !icon_big.is_null() {
                SendMessageW(hwnd, WM_SETICON, ICON_BIG, icon_big as isize);
            }
            if !icon_small.is_null() {
                SendMessageW(hwnd, WM_SETICON, ICON_SMALL, icon_small as isize);
            }
        }
    }
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cb_size = std::mem::size_of::<MONITORINFO>() as u32;
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return;
    }
    let work = info.rc_work;
    let work_w = (work.right - work.left).max(320);
    let work_h = (work.bottom - work.top).max(320);
    // Size the panel on the DevTools window's own monitor and DPI.
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let margin = sc(dpi, 12);
    let width = (work_w * 38 / 100)
        .clamp(sc(dpi, 640), sc(dpi, 980))
        .min((work_w - 2 * margin).max(sc(dpi, 320)));
    let height = (work_h - 2 * margin).max(sc(dpi, 420));
    let x = work.right - width - margin;
    let y = work.top + margin;
    // Win32 rectangles include invisible resize borders; size the visible
    // frame (DWM extended bounds) so the margins look even on screen.
    let (inset_left, inset_right, inset_top, inset_bottom) = unsafe { visible_frame_insets(hwnd) };
    unsafe {
        if IsZoomed(hwnd) != 0 || IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetWindowPos(
            hwnd,
            ptr::null_mut(),
            x - inset_left,
            y - inset_top,
            width + inset_left + inset_right,
            height + inset_top + inset_bottom,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    let mut placed: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetWindowRect(hwnd, &mut placed) };
    log(&format!(
        "developer tools · styled · {}x{} at {},{} · {}",
        placed.right - placed.left,
        placed.bottom - placed.top,
        placed.left,
        placed.top,
        unsafe { window_title(hwnd) }
    ));
}

/// Enter full rest: mark the session asleep, ask Windows for efficiency mode
/// and slow the governor to one tick per 2 s. The idle tick then hides every
/// controller, lowers its memory target, suspends each tab through TrySuspend
/// and trims working sets once all tabs confirm suspension.
unsafe fn enter_rest(app: &mut App) {
    if app.resting {
        return;
    }
    app.resting = true;
    app.moderate = false;
    app.rest_trimmed = false;
    app.resting_since = Some(GetTickCount64());
    // A page that is still loading stops its bar ticker while asleep.
    unsafe { loader_reset(app) };
    unsafe { apply_energy(app, Energy::Rest) };
    unsafe { sync_idle_timer(app) };
    log("session resting");
}

/// Leave rest, return to normal speed and restore only the active tab. Hidden
/// tabs stay suspended until the user activates them; page state and history
/// are kept.
unsafe fn wake_rest(app: &mut App) {
    if !app.resting {
        return;
    }
    app.resting = false;
    app.rest_trimmed = false;
    app.resting_since = None;
    app.background_since = None;
    unsafe { apply_energy(app, Energy::Awake) };
    unsafe { sync_idle_timer(app) };
    let now = GetTickCount64();
    let active = active_index(app);
    for index in 0..app.tabs.len() {
        if active != Some(index) {
            continue;
        }
        let tab = &mut app.tabs[index];
        if tab.controller.is_null() {
            continue;
        }
        if tab.suspended || tab.suspend_pending {
            if webview2::core_resume(tab.core) {
                if tab.suspended {
                    log(&format!("tab {} resumed", tab.id));
                }
                tab.suspended = false;
                tab.suspend_pending = false;
                tab.sleep_since = None;
            }
        }
        webview2::controller_put_visible(tab.controller, true);
        set_tab_memory_low(tab, false);
        tab.last_active = now;
    }
    reset_hidden_sleeps(&mut app.tabs, active, now);
    // Resume the loading bar if the active tab was still loading at rest.
    if active.is_some_and(|index| app.tabs[index].loading) {
        loader_start(app);
    }
    log("session awake");
    InvalidateRect(app.hwnd, ptr::null(), 1);
}

/// Enter moderate idle: a chat tab holds a live socket, so Alice stays awake
/// at 1 Hz, never suspends that tab and asks Windows for efficiency mode
/// without changing timer resolution, so chat sockets and page timers behave
/// as before. Returning to the window leaves this state at once, so the chat
/// never reloads or freezes.
unsafe fn enter_moderate(app: &mut App) {
    if app.moderate || app.resting {
        return;
    }
    app.moderate = true;
    unsafe { apply_energy(app, Energy::Moderate) };
    unsafe { sync_idle_timer(app) };
    log("session moderate");
}

/// Leave moderate idle, return to normal speed and the normal awake pace.
unsafe fn leave_moderate(app: &mut App) {
    if !app.moderate {
        return;
    }
    app.moderate = false;
    unsafe { apply_energy(app, Energy::Awake) };
    unsafe { sync_idle_timer(app) };
    log("session awake");
}

/// True when `fg` is a WebView2 top-level window of this Alice process tree,
/// such as the Developer Tools window. Other browsers belong to other process
/// trees and never match.
unsafe fn webview_window_belongs(fg: HWND) -> bool {
    if fg.is_null() {
        return false;
    }
    let mut class = [0u16; 32];
    let len = GetClassNameW(fg, class.as_mut_ptr(), class.len() as i32);
    if len <= 0 {
        return false;
    }
    let name = String::from_utf16_lossy(&class[..len as usize]);
    if !name.starts_with("Chrome_WidgetWin") {
        return false;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(fg, &mut pid);
    pid != 0 && descendant_pids(std::process::id()).contains(&pid)
}

/// The idle governor. Every tick it:
/// - keeps hidden tabs on the low memory target and suspends them after the
///   grace period (8 s foreground, at once in the background),
/// - enters full rest on the first tick after Alice is minimized or another
///   window takes focus (no grace period, <= 0.25 s): every controller is
///   hidden and suspended, so scripts stop and renderer resources are
///   released,
/// - keeps the visible foreground tab live so reading never blanks it, and
///   resumes the active tab in place as soon as input or activation returns.
unsafe fn idle_tick(app: &mut App) {
    let now = GetTickCount64();
    let minimized = IsIconic(app.hwnd) != 0;
    // The main menu popup and WebView2 dialogs are part of Alice. WebView2's
    // WebHID, WebUSB and WebSerial device choosers are separate windows owned
    // by Alice's window: if they counted as background, full rest would hide
    // the controller, dismiss the chooser and resolve requestDevice with no
    // devices. Owned foreground windows therefore keep Alice awake.
    let fg = GetForegroundWindow();
    let owned_dialog = !fg.is_null() && GetWindow(fg, GW_OWNER) == app.hwnd;
    // The Developer Tools window is a WebView2 top-level window with no owner.
    // While it is in front Alice stays awake, so the inspected page keeps
    // running and never suspends mid-debug.
    let webview_window = fg != app.hwnd && !owned_dialog && webview_window_belongs(fg);
    let foreground = fg == app.hwnd
        || owned_dialog
        || webview_window
        || app.menu.is_some()
        || app.downloads_panel.is_some()
        || app.hid_chooser.is_some();
    // A WebHID chooser is a native dialog owned by Alice. Take it over with
    // the Alice-styled overlay as soon as it appears; the short retry timer
    // covers a dialog whose window exists before its title is set. Polling
    // enumerates every top-level window, so only look while Alice (or a
    // dialog of hers) is in front instead of on every tick forever.
    if app.hid_chooser.is_none()
        && (fg == app.hwnd || owned_dialog)
        && hid_chooser::poll(app)
    {
        SetTimer(app.hwnd, hid_chooser::TIMER_HID, hid_chooser::TITLE_WAIT_MS, ptr::null_mut());
    }
    // Isolated check runs and unattended proof scripts hold a foreground-like
    // state so an unfocused test window does not enter full rest before the
    // check can observe its fixtures.
    let hold_awake = app.check.is_idle() || no_rest_env();
    let background = !hold_awake && is_background(minimized, foreground);
    let threshold = if hold_awake {
        SLEEP_FOREGROUND_MS
    } else {
        sleep_threshold_ms(background)
    };
    let active = active_index(app);
    let app_ptr = app as *mut App as *mut c_void;
    // The transient zoom pill hides itself once its timer passes.
    if app.zoom_until != 0 && now >= app.zoom_until {
        app.zoom_until = 0;
        layout(app);
    }

    // Capture and calls hold from any tab. Playing media holds only for the
    // active tab, so a hidden muted video tab cannot pin the session awake.
    // Every held tab gets the media-end grace, so the first tick after a
    // track ends still counts as held while the site loops or loads the next.
    for (index, tab) in app.tabs.iter_mut().enumerate() {
        refresh_media_hold(tab, Some(index) == active, now);
    }
    let media_hold = app
        .tabs
        .iter()
        .enumerate()
        .any(|(index, tab)| tab_holds_media(tab, Some(index) == active, now));
    // A live chat socket uses moderate idle instead of full rest, so Discord
    // and other chat apps stay connected and never restart on return.
    let chat_live = app.tabs.iter().any(tab_keeps_moderate);
    if !background {
        if app.resting {
            wake_rest(app);
        }
        leave_moderate(app);
        app.background_since = None;
    } else {
        if app.background_since.is_none() {
            app.background_since = Some(now);
            // Probe once on the way to rest so a call or stream that began
            // while Alice was visible is known before any tab is suspended.
            probe_all_tabs(app, now);
        }
        for tab in &mut app.tabs {
            finalize_stale_media_probe(tab, now);
        }
        let probes_pending = app.tabs.iter().any(|tab| tab.media_probe_pending);
        let since = app.background_since.unwrap_or(now);
        let elapsed = now.saturating_sub(since);
        // A live call, stream or audio tab (or one inside the media-end
        // grace window) holds rest off without touching the page. Other
        // hidden tabs still lower their memory target and sleep, so the
        // session stays light. Rest starts once media has been quiet for the
        // whole grace window.
        if !app.resting
            && elapsed >= threshold
            && active.is_some()
            && !media_hold
            && !probes_pending
        {
            if chat_live {
                enter_moderate(app);
            } else if needs_fresh_background_probe(app, since) {
                // Keep probing through the settle window so capture that
                // resolves just after minimize is seen before rest.
                probe_all_tabs(app, now);
            } else {
                enter_rest(app);
            }
        }
    }
    // While something is audible, capturing, or holding a chat socket, poll
    // once per interval to see when it ends; otherwise no probe runs, so rest
    // and moderate idle stay at 1 Hz.
    if background
        && (media_hold || chat_live)
        && now.saturating_sub(app.media_probe_last) >= MEDIA_PROBE_MS
    {
        probe_all_tabs(app, now);
    }

    idle_update(app, now);
    let resting = app.resting;
    let mut released_view = false;
    for index in 0..app.tabs.len() {
        let core = app.tabs[index].core;
        if core.is_null() || app.tabs[index].controller.is_null() {
            continue;
        }
        let is_active = Some(index) == active;
        if resting {
            let tab = &mut app.tabs[index];
            // Already asleep: do no COM work at all on later rest ticks.
            if tab.suspended || tab.suspend_pending {
                continue;
            }
            webview2::controller_put_visible(tab.controller, false);
            set_tab_memory_low(tab, true);
            let tag = tab.id;
            if webview2::core_try_suspend(core, app_ptr, tag, on_suspend_result) {
                tab.suspend_pending = true;
            }
        } else {
            let tab = &mut app.tabs[index];
            let keep = tab_keeps_moderate(tab);
            // The media-end grace also keeps a hidden player awake between
            // tracks, so a looping or auto-advancing playlist never sleeps.
            let quiet = !tab_holds_media(tab, is_active, now) && !keep;
            // Hidden media and chat tabs keep the normal memory target and
            // never sleep or release, so calls, streams, music and chats never
            // stutter or reconnect. Other hidden tabs lower their target at
            // once as before.
            set_tab_memory_low(tab, !is_active && quiet);
            if !is_active
                && quiet
                && !tab.suspended
                && !tab.suspend_pending
                && now.saturating_sub(tab.last_active) >= threshold
            {
                let tag = tab.id;
                if webview2::core_try_suspend(core, app_ptr, tag, on_suspend_result) {
                    tab.suspend_pending = true;
                }
            } else if !is_active && quiet && should_release(now, tab.sleep_since) {
                release_tab_view(tab);
                released_view = true;
            }
        }
    }
    if released_view {
        // The released view's heap pages are cold; trim them out of physical
        // RAM right away instead of waiting for rest.
        unsafe { trim_own_working_set() };
    }
    if resting && !app.rest_trimmed {
        let mut has_controller = false;
        let mut all_suspended = true;
        for tab in &app.tabs {
            if tab.controller.is_null() {
                continue;
            }
            has_controller = true;
            if !tab.suspended {
                all_suspended = false;
                break;
            }
        }
        if has_controller && all_suspended {
            let trimmed = trim_process_tree(std::process::id());
            app.rest_trimmed = true;
            log(&format!("rest trim · {trimmed} processes"));
        }
    }
    if now.saturating_sub(app.energy_scan_at) >= ENERGY_RESCAN_MS {
        unsafe { apply_energy_tree(app, false) };
    }
    unsafe { sync_idle_timer(app) };
}

/// Auto-update footer for the idle tick: recheck every six hours, and install
/// a verified download once Alice has rested for four seconds.
unsafe fn idle_update(app: &mut App, now: u64) {
    if !app.auto_update {
        return;
    }
    if !app.update_checking
        && app.last_update_check != 0
        && now.saturating_sub(app.last_update_check) >= UPDATE_RECHECK_MS
    {
        spawn_update_check(app);
    }
    if !app.resting {
        return;
    }
    let Some(since) = app.resting_since else {
        return;
    };
    if now.saturating_sub(since) < UPDATE_INSTALL_REST_MS || now < app.update_retry_after {
        return;
    }
    let Some(path) = app.update_ready.clone() else {
        return;
    };
    log("installing downloaded update");
    update::write_log(&app_dir().join("update"), "installing update after rest");
    if update::install_and_restart(&path) {
        app.update_ready = None;
        PostMessageW(app.hwnd, WM_CLOSE, 0, 0);
    } else {
        // Keep the verified setup and retry later instead of waiting for the
        // next six-hour release check.
        update::write_log(
            &app_dir().join("update"),
            "update install helper did not start",
        );
        app.update_status = "Update install could not start.".to_string();
        app.update_retry_after = now + 60_000;
    }
}

/// Completion handler for `TrySuspend`. A tab that became active while the
/// request was in flight is resumed at once, unless Alice is in full rest.
unsafe extern "system" fn on_suspend_result(app_ptr: *mut c_void, tag: usize, ok: bool) {
    if app_ptr.is_null() {
        return;
    }
    unsafe {
        let app = &mut *(app_ptr as *mut App);
        let Some(index) = tab_index(app, tag) else {
            return;
        };
        app.tabs[index].suspend_pending = false;
        if !ok {
            log(&format!("tab {tag} suspend failed"));
            return;
        }
        let resume_now = active_id(app) == Some(tag) && !app.resting;
        let tab = &mut app.tabs[index];
        if resume_now {
            if webview2::core_resume(tab.core) {
                if tab.suspended {
                    log(&format!("tab {tag} resumed"));
                }
                tab.suspended = false;
                tab.sleep_since = None;
            } else {
                // The view is still suspended; keep the state so the next
                // activation retries Resume.
                tab.suspended = true;
                if tab.sleep_since.is_none() {
                    tab.sleep_since = Some(GetTickCount64());
                }
            }
            return;
        }
        tab.suspended = true;
        tab.sleep_since = Some(GetTickCount64());
        log(&format!("tab {tag} sleeping"));
    }
}

/// Check the latest GitHub release on a worker thread so the window never
/// blocks on the network. Installed builds also download and verify the setup.
/// The check runs on launch and every six hours; there is no manual button.
/// Point a Discord-proxied Medal video request at Medal's H.264 source. A
/// cached signed CDN URL is applied at once; otherwise the request waits on a
/// WebView2 deferral while the worker resolves the origin redirect. On any
/// failure the request continues to Discord's proxy unchanged.
unsafe fn rewrite_medal_video(hwnd: HWND, args: *mut c_void, original: String) {
    if let Some(cdn) = media_fix::cached(&original, media_fix::now_secs()) {
        let request = webview2::web_resource_request(args);
        if !request.is_null() {
            webview2::web_resource_put_uri(request, &cdn);
            webview2::com_release(request);
        }
        return;
    }
    let request = webview2::web_resource_request(args);
    let deferral = webview2::web_resource_deferral(args);
    if request.is_null() || deferral.is_null() {
        webview2::com_release(request);
        webview2::deferral_complete(deferral);
        webview2::com_release(deferral);
        return;
    }
    let hwnd = hwnd as usize;
    let request_ptr = request;
    let deferral_ptr = deferral;
    let request_addr = request as usize;
    let deferral_addr = deferral as usize;
    let spawned = std::thread::Builder::new()
        .name("alice-media".to_string())
        .spawn(move || {
            let started = GetTickCount64();
            let cdn = update::resolve_redirect(&original)
                .ok()
                .filter(|url| media_fix::valid_cdn(url));
            let ms = GetTickCount64().saturating_sub(started);
            let message = Box::new(MediaResolve {
                request: request_addr,
                deferral: deferral_addr,
                cdn,
                original,
                ms,
            });
            let raw = Box::into_raw(message);
            if PostMessageW(hwnd as HWND, WM_APP_MEDIA, raw as usize, 0) == 0 {
                // The window is gone (shutdown). Do not touch WebView2 objects
                // from this thread; drop the message and let shutdown clean up.
                unsafe { drop(Box::from_raw(raw)) };
            }
        });
    if spawned.is_err() {
        // The worker could not start: let the request continue unchanged.
        webview2::deferral_complete(deferral_ptr);
        webview2::com_release(deferral_ptr);
        webview2::com_release(request_ptr);
    }
}

/// Finish a deferred Medal video request on the window thread: rewrite the URI
/// to the resolved H.264 source when there is one, then release the request.
unsafe fn handle_media_resolve(raw: usize) {
    let message = *Box::from_raw(raw as *mut MediaResolve);
    let request = message.request as *mut c_void;
    let deferral = message.deferral as *mut c_void;
    let mut outcome = "kept proxy";
    if let Some(cdn) = message.cdn {
        if webview2::web_resource_put_uri(request, &cdn) {
            media_fix::remember(&message.original, &cdn, media_fix::now_secs());
            outcome = "h264 source";
        }
    }
    log(&format!(
        "discord medal · {outcome} · {} · {} ms",
        media_fix::clip_id(&message.original),
        message.ms
    ));
    webview2::deferral_complete(deferral);
    webview2::com_release(deferral);
    webview2::com_release(request);
}

unsafe fn spawn_update_check(app: &mut App) {
    if app.update_checking {
        return;
    }
    app.update_checking = true;
    let hwnd = app.hwnd as usize;
    let dir = app_dir().join("update");
    let prepare = app.auto_update;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        if prepare {
            update::write_log(&dir, "checking latest release");
        }
        let result = update::check();
        if prepare {
            let line = match &result {
                update::CheckResult::UpToDate(version) => format!("up-to-date {version}"),
                update::CheckResult::Available(info) => format!("available {}", info.tag),
                update::CheckResult::Error(error) => format!("check failed: {error}"),
            };
            update::write_log(&dir, &line);
        }
        let prepared = match (&result, prepare) {
            (update::CheckResult::Available(info), true) => {
                Some(update::prepare_update(info, &dir))
            }
            _ => None,
        };
        let message = Box::new(UpdateMessage { result, prepared });
        let raw = Box::into_raw(message);
        PostMessageW(hwnd as HWND, WM_APP_UPDATE, raw as usize, 0);
    });
}

unsafe fn handle_update_message(app: &mut App, raw: usize) {
    if raw == 0 {
        return;
    }
    let UpdateMessage { result, prepared } = *Box::from_raw(raw as *mut UpdateMessage);
    app.update_checking = false;
    app.last_update_check = GetTickCount64();
    log(&format!("update check · {}", result.summary()));
    match result {
        update::CheckResult::UpToDate(version) => {
            app.update_status = format!("Up to date · {version}");
        }
        update::CheckResult::Available(info) => {
            let version = info.tag.trim_start_matches(['v', 'V']).to_string();
            match prepared {
                Some(Ok(path)) => {
                    app.update_ready = Some(path);
                    app.update_status = format!("Update {version} installs while Alice rests");
                }
                Some(Err(error)) => {
                    app.update_status = format!("Update {version} download failed: {error}");
                }
                None => {
                    app.update_status = format!("Update {version} available");
                }
            }
        }
        update::CheckResult::Error(error) => {
            app.update_status = format!("Update check failed: {error}");
        }
    }
    // A background check can finish while Settings is open; re-render it so
    // the Updates row shows the new status without reopening the page.
    if let Some(index) = active_index(app) {
        if app.tabs[index].url.starts_with("alice:settings") {
            refresh_internal_page(app, index, "alice:settings");
        }
    }
}

unsafe fn focus_address(app: &App) {
    unsafe {
        if get_text(app.edit) == ADDRESS_HINT {
            set_text(app.edit, "");
        }
        SetFocus(app.edit);
        SendMessageW(app.edit, EM_SETSEL, 0, -1);
    }
}

/// Text the address bar shows for a tab. A tab with no URL (New Tab) always
/// clears any text left from the previous tab, even when focus stayed in the
/// bar while Ctrl+T opened the tab. The placeholder hint only appears while
/// the bar is unfocused, so the next keystroke never edits placeholder text.
fn address_display(url: &str, edit_focused: bool) -> &str {
    if url.is_empty() {
        if edit_focused {
            ""
        } else {
            ADDRESS_HINT
        }
    } else {
        url
    }
}

unsafe fn show_address(app: &App, url: &str) {
    unsafe {
        let text = address_display(url, app.edit_focused);
        set_text(app.edit, text);
    }
}

unsafe fn reload_active(app: &mut App) {
    let core = active_core(app);
    if core.is_null() {
        return;
    }
    let Some(index) = active_index(app) else {
        return;
    };
    log(&format!("reload tab {}", app.tabs[index].id));
    let url = app.tabs[index].url.clone();
    apply_tab_zoom(app, index, &url);
    if url.starts_with("alice:") {
        let html = internal_page_html(app, &url);
        app.tabs[index].title = internal_title(&url).to_string();
        app.tabs[index].pending_document.clear();
        unsafe { webview2::core_navigate_to_string(core, &html) };
        unsafe { update_window_title(app) };
        return;
    }
    unsafe { webview2::core_reload(core) };
}

unsafe fn close_active(app: &mut App, deferred: bool) {
    let Some(index) = active_index(app) else {
        return;
    };
    let id = app.tabs[index].id;
    if deferred {
        unsafe { PostMessageW(app.hwnd, WM_APP_CLOSE_TAB, id, 0) };
    } else {
        close_tab(app, id);
    }
}

unsafe fn restore_address(app: &App) {
    if let Some(index) = active_index(app) {
        let url = app.tabs[index].url.clone();
        // Esc on a New Tab clears a typed query in a focused bar; an unfocused
        // bar shows the placeholder hint again.
        show_address(app, &url);
    }
}

unsafe fn handle_shortcut(app: &mut App, key: i32, page_focus: bool, repeat: bool) -> bool {
    // Escape cancels a bookmark drag whichever control holds focus.
    if key == VK_ESCAPE && cancel_bookmark_drag(app) {
        return true;
    }
    // F11 toggles fullscreen; Escape leaves a page's video fullscreen. A held
    // key auto-repeats: toggle once per press and swallow the repeats.
    if key == VK_F11 {
        if !repeat {
            toggle_fullscreen(app);
        }
        return true;
    }
    if key == VK_ESCAPE && page_focus && app.fullscreen && app.fullscreen_from_page {
        exit_fullscreen(app, true);
        return true;
    }
    let ctrl = unsafe { GetKeyState(VK_CONTROL) } < 0;
    let alt = unsafe { GetKeyState(VK_MENU) } < 0;
    let shift = unsafe { GetKeyState(VK_SHIFT) } < 0;

    if ctrl && (key == VK_L || key == 0x4B) {
        focus_address(app);
        return true;
    }
    if ctrl && key == 0x46 {
        find_in_page(app);
        return true;
    }
    if ctrl && key == 0x44 {
        toggle_bookmark(app);
        return true;
    }
    if ctrl && key == 0x4A {
        unsafe { PostMessageW(app.hwnd, WM_APP_DOWNLOADS, 0, 0) };
        return true;
    }
    if ctrl && shift && key == 0x4F {
        if page_focus {
            unsafe { PostMessageW(app.hwnd, WM_APP_BOOKMARKS, 0, 0) };
        } else {
            open_internal(app, "alice:bookmarks");
        }
        return true;
    }
    if ctrl && shift && key == 0x42 {
        if page_focus {
            unsafe { PostMessageW(app.hwnd, WM_APP_BOOKMARKS_BAR, 0, 0) };
        } else {
            toggle_bookmarks_bar(app);
            refresh_settings_if_open(app);
        }
        return true;
    }
    if ctrl && (key == 0xBB || key == 0x6B) {
        zoom_active(app, 1);
        return true;
    }
    if ctrl && (key == 0xBD || key == 0x6D) {
        zoom_active(app, -1);
        return true;
    }
    if ctrl && (key == 0x30 || key == 0x60) {
        zoom_active(app, 0);
        return true;
    }
    if key == VK_F5 || (ctrl && key == VK_R) {
        reload_active(app);
        return true;
    }
    // F12 or Ctrl+Shift+I opens WebView2 Developer Tools for the active tab.
    if key == 0x7B || (ctrl && shift && key == 0x49) {
        open_devtools(app);
        return true;
    }
    if ctrl && shift && key == VK_T {
        if page_focus {
            unsafe { PostMessageW(app.hwnd, WM_APP_REOPEN_TAB, 0, 0) };
        } else {
            reopen_closed_tab(app);
        }
        return true;
    }
    if ctrl && key == VK_T {
        if page_focus {
            unsafe { PostMessageW(app.hwnd, WM_APP_NEW_TAB, 0, 0) };
        } else {
            new_tab(app, String::new(), true);
        }
        return true;
    }
    if ctrl && key == VK_W {
        close_active(app, page_focus);
        return true;
    }
    if ctrl && (key == VK_TAB || key == 0x21 || key == 0x22) {
        // Ctrl+Tab and Ctrl+Shift+Tab cycle; Ctrl+PageDown and Ctrl+PageUp do
        // the same, as in other browsers.
        let delta = if key == VK_TAB {
            if shift { -1 } else { 1 }
        } else if key == 0x21 {
            -1
        } else {
            1
        };
        if page_focus {
            unsafe { PostMessageW(app.hwnd, WM_APP_CYCLE_TAB, delta as usize, 0) };
        } else {
            cycle_tab(app, delta);
        }
        return true;
    }
    if ctrl && !alt {
        if let Some(index) = selected_tab_index(app.tabs.len(), key) {
            if page_focus {
                unsafe { PostMessageW(app.hwnd, WM_APP_SELECT_TAB, index, 0) };
            } else {
                select_tab_shortcut(app, index);
            }
            return true;
        }
    }
    if alt && key == VK_LEFT {
        let core = active_core(app);
        if !core.is_null() {
            unsafe { webview2::core_go_back(core) };
        }
        return true;
    }
    if alt && key == VK_RIGHT {
        let core = active_core(app);
        if !core.is_null() {
            unsafe { webview2::core_go_forward(core) };
        }
        return true;
    }
    if key == VK_ESCAPE && !page_focus {
        restore_address(app);
        return true;
    }
    false
}

/// Navigation buttons dim when the page has no history in that direction.
unsafe fn tool_enabled(app: &App, tool: Tool) -> bool {
    let core = active_core(app);
    if core.is_null() {
        return !matches!(tool, Tool::Back | Tool::Forward | Tool::Reload);
    }
    match tool {
        Tool::Back => unsafe { webview2::core_can_go_back(core) },
        Tool::Forward => unsafe { webview2::core_can_go_forward(core) },
        _ => true,
    }
}

/// Popup kinds tracked by `App.popup_dismissed`.
const POPUP_MENU: u8 = 1;
const POPUP_DOWNLOADS: u8 = 2;
/// A popup that closed itself because its window was deactivated swallows the
/// next click on its own toolbar button within this window (ms). Without
/// this, the click that dismissed the popup would open it again at once.
const POPUP_DISMISS_MS: u64 = 600;

/// Pure rule behind `popup_dismiss_swallows`: the mark is for `kind` and is
/// at most `POPUP_DISMISS_MS` old.
fn dismiss_swallows(mark: Option<(u64, u8)>, kind: u8, now: u64) -> bool {
    mark.is_some_and(|(at, closed)| {
        closed == kind && now.saturating_sub(at) <= POPUP_DISMISS_MS
    })
}

#[cfg(test)]
#[test]
fn popup_dismiss_mark_swallows_only_its_own_button_once() {
    assert!(dismiss_swallows(Some((1_000, POPUP_MENU)), POPUP_MENU, 1_400));
    assert!(!dismiss_swallows(Some((1_000, POPUP_MENU)), POPUP_DOWNLOADS, 1_100));
    assert!(!dismiss_swallows(Some((1_000, POPUP_MENU)), POPUP_MENU, 1_601));
    assert!(!dismiss_swallows(None, POPUP_MENU, 1_100));
}

/// True when the popup of `kind` just closed itself because the user clicked
/// away, so the click that dismissed it must not reopen the popup. Always
/// consumes the mark, so an unrelated click never gets swallowed later.
fn popup_dismiss_swallows(app: &mut App, kind: u8) -> bool {
    let now = unsafe { GetTickCount64() };
    dismiss_swallows(app.popup_dismissed.take(), kind, now)
}

unsafe fn activate_tool(app: &mut App, tool: Tool) {
    if !tool_enabled(app, tool) {
        return;
    }
    match tool {
        Tool::Back => {
            let core = active_core(app);
            if !core.is_null() {
                unsafe { webview2::core_go_back(core) };
            }
        }
        Tool::Forward => {
            let core = active_core(app);
            if !core.is_null() {
                unsafe { webview2::core_go_forward(core) };
            }
        }
        Tool::Reload => reload_active(app),
        Tool::Star => toggle_bookmark(app),
        Tool::Download => {
            log("download button · clicked");
            if popup_dismiss_swallows(app, POPUP_DOWNLOADS) {
                return;
            }
            if app.downloads_panel.is_some() {
                downloads_panel::close(app, true);
            } else {
                downloads_panel::show(app);
            }
        }
        Tool::Menu => {
            if !popup_dismiss_swallows(app, POPUP_MENU) {
                menu::show(app);
            }
        }
    }
}

/// One row with a line icon for a context menu.
fn menu_row(id: usize, label: &str, icon: Icon, enabled: bool) -> Option<context_menu::Item> {
    let mut row = context_menu::item(id, label);
    row.icon = Some(icon);
    row.enabled = enabled;
    Some(row)
}

/// Decode one `encodeURIComponent` field from the page right-click message.
fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            let high = (bytes[at + 1] as char).to_digit(16);
            let low = (bytes[at + 2] as char).to_digit(16);
            if let (Some(high), Some(low)) = (high, low) {
                out.push((high * 16 + low) as u8);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Read the clipboard as text; `None` when the clipboard is busy or holds no
/// text.
unsafe fn clipboard_text() -> Option<String> {
    unsafe {
        if OpenClipboard(ptr::null_mut()) == 0 {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        let mut text = None;
        if !handle.is_null() {
            let units = GlobalLock(handle) as *const u16;
            if !units.is_null() {
                let mut len = 0usize;
                while len < 1_000_000 && *units.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(units, len);
                text = Some(String::from_utf16_lossy(slice));
                GlobalUnlock(handle);
            }
        }
        CloseClipboard();
        text
    }
}

/// Largest page menu message the host accepts. The page script caps the
/// selection at 8192 chars; even worst-case UTF-8 percent encoding stays
/// below this limit, and a hostile page cannot send unbounded data.
const PAGE_MENU_PAYLOAD_MAX: usize = 128 * 1024;

/// Rows for the page right-click menu. Pure so unit tests can check which
/// rows a right-click on a link, an image, a selection or an editable field
/// gets.
fn page_menu_rows(
    selection: &str,
    link: &str,
    image: &str,
    editable: bool,
    can_back: bool,
    can_forward: bool,
    live: bool,
) -> Vec<Option<context_menu::Item>> {
    let mut rows: Vec<Option<context_menu::Item>> = vec![
        menu_row(context_menu::CMD_BACK, "Back", Icon::Back, can_back),
        menu_row(context_menu::CMD_FORWARD, "Forward", Icon::Forward, can_forward),
        menu_row(context_menu::CMD_RELOAD, "Reload", Icon::Reload, live),
    ];
    if !link.is_empty() {
        rows.push(None);
        rows.push(menu_row(
            context_menu::CMD_OPEN_LINK,
            "Open link in new tab",
            Icon::Plus,
            true,
        ));
        rows.push(menu_row(
            context_menu::CMD_COPY_LINK,
            "Copy link address",
            Icon::Globe,
            true,
        ));
    }
    if !image.is_empty() {
        rows.push(None);
        rows.push(menu_row(
            context_menu::CMD_OPEN_IMAGE,
            "Open image in new tab",
            Icon::Plus,
            true,
        ));
        rows.push(menu_row(
            context_menu::CMD_SAVE_IMAGE,
            "Save image",
            Icon::Download,
            true,
        ));
        rows.push(menu_row(
            context_menu::CMD_SET_WALLPAPER,
            "Set as desktop wallpaper",
            Icon::Image,
            true,
        ));
        rows.push(menu_row(
            context_menu::CMD_COPY_IMAGE,
            "Copy image address",
            Icon::Globe,
            true,
        ));
    }
    let can_copy = !selection.is_empty();
    if editable || can_copy {
        rows.push(None);
        if editable {
            let mut cut = context_menu::item(context_menu::CMD_CUT, "Cut");
            cut.shortcut = "Ctrl+X";
            cut.icon = Some(Icon::Cut);
            cut.enabled = can_copy;
            rows.push(Some(cut));
        }
        if can_copy {
            let mut copy = context_menu::item(context_menu::CMD_COPY, "Copy");
            copy.shortcut = "Ctrl+C";
            copy.icon = Some(Icon::Copy);
            rows.push(Some(copy));
        }
        if editable {
            let mut paste = context_menu::item(context_menu::CMD_PASTE, "Paste");
            paste.shortcut = "Ctrl+V";
            paste.icon = Some(Icon::Paste);
            rows.push(Some(paste));
            rows.push(None);
            let mut select_all = context_menu::item(context_menu::CMD_SELECT_ALL, "Select all");
            select_all.shortcut = "Ctrl+A";
            select_all.icon = Some(Icon::SelectAll);
            rows.push(Some(select_all));
        }
    }
    rows
}

/// Build and open the page right-click menu from the script payload
/// `selection|link|image|editable`.
unsafe fn show_page_menu(app: &mut App, payload: &str) {
    if payload.len() > PAGE_MENU_PAYLOAD_MAX {
        return;
    }
    let mut parts = payload.splitn(4, '|');
    let selection = percent_decode(parts.next().unwrap_or(""));
    let link = percent_decode(parts.next().unwrap_or(""));
    let image = percent_decode(parts.next().unwrap_or(""));
    let editable = parts.next() == Some("1");
    app.page_menu = PageMenuContext {
        selection: selection.clone(),
        link: link.clone(),
        image: image.clone(),
    };
    let core = active_core(app);
    let live = !core.is_null();
    let can_back = live && unsafe { webview2::core_can_go_back(core) };
    let can_forward = live && unsafe { webview2::core_can_go_forward(core) };
    let rows = page_menu_rows(
        &selection, &link, &image, editable, can_back, can_forward, live,
    );
    let mut point = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut point) };
    unsafe { context_menu::show(app, context_menu::Target::Page, rows, point.x, point.y) };
}

/// Run one page menu command on the active tab.
unsafe fn page_menu_command(app: &mut App, id: usize) {
    let Some(index) = active_index(app) else {
        return;
    };
    let ctx = std::mem::take(&mut app.page_menu);
    let core = app.tabs[index].core;
    match id {
        context_menu::CMD_BACK => {
            if !core.is_null() {
                unsafe { webview2::core_go_back(core) };
            }
        }
        context_menu::CMD_FORWARD => {
            if !core.is_null() {
                unsafe { webview2::core_go_forward(core) };
            }
        }
        context_menu::CMD_RELOAD => reload_active(app),
        context_menu::CMD_OPEN_LINK => open_in_new_tab(app, &ctx.link),
        context_menu::CMD_COPY_LINK => {
            if bookmark_ui::copy_to_clipboard(&ctx.link) {
                log("page menu · link copied");
            } else {
                log("page menu copy failed · clipboard busy");
            }
        }
        context_menu::CMD_OPEN_IMAGE => open_in_new_tab(app, &ctx.image),
        context_menu::CMD_SAVE_IMAGE => save_page_image(app, &ctx.image),
        context_menu::CMD_SET_WALLPAPER => set_page_wallpaper(app, &ctx.image),
        context_menu::CMD_COPY_IMAGE => {
            if bookmark_ui::copy_to_clipboard(&ctx.image) {
                log("page menu · image link copied");
            } else {
                log("page menu copy failed · clipboard busy");
            }
        }
        context_menu::CMD_CUT => {
            if bookmark_ui::copy_to_clipboard(&ctx.selection) && !core.is_null() {
                unsafe {
                    focus_page(app);
                    webview2::core_execute_script(
                        core,
                        "window.__aliceCtxMenu && window.__aliceCtxMenu('cut')",
                    );
                }
            }
        }
        context_menu::CMD_COPY => {
            if bookmark_ui::copy_to_clipboard(&ctx.selection) {
                log("page menu · text copied");
            } else {
                log("page menu copy failed · clipboard busy");
            }
        }
        context_menu::CMD_PASTE => {
            if let Some(text) = unsafe { clipboard_text() } {
                if !core.is_null() {
                    let script = format!(
                        "window.__aliceCtxMenu && window.__aliceCtxMenu('insert', {})",
                        pages::js_string(&text)
                    );
                    unsafe {
                        focus_page(app);
                        webview2::core_execute_script(core, &script);
                    }
                }
            }
        }
        context_menu::CMD_SELECT_ALL => {
            if !core.is_null() {
                unsafe {
                    focus_page(app);
                    webview2::core_execute_script(
                        core,
                        "window.__aliceCtxMenu && window.__aliceCtxMenu('selectAll')",
                    );
                }
            }
        }
        _ => {}
    }
}

/// Save an image chosen in the page menu into the Downloads folder. The
/// transfer runs on a worker thread so the window never blocks; the result
/// comes back as `WM_APP_IMAGE_SAVED` and joins the session Downloads list.
/// What the worker should do for a **Save image** click after Alice's request
/// policy has looked at the image address.
enum ImageRequest {
    /// `data:` URL: decoded by the worker, no network.
    Data,
    /// http(s) URL after Alice's policy: the final URL and the referrer.
    Fetch { url: String, referer: String },
    /// The host filter refuses the image host.
    Blocked,
    /// Not a URL the worker can fetch; it reports the error itself.
    Other,
}

/// Apply Alice's own request policy to an image address before the worker
/// fetches it: a blocked host is refused, plain `http://` is upgraded,
/// tracking parameters are stripped, and the Referer is the page origin for
/// same-site images and empty for cross-site images.
fn image_request(session: &mut Session, raw: &str, page: &str, top: &str) -> ImageRequest {
    if raw.starts_with("data:") {
        return ImageRequest::Data;
    }
    let Some(parsed) = Url::parse(raw) else {
        return ImageRequest::Other;
    };
    if parsed.scheme != "http" && parsed.scheme != "https" {
        return ImageRequest::Other;
    }
    let decision = session.intercept(&parsed, ResourceType::Image, Some(top));
    if decision.is_blocked() {
        return ImageRequest::Blocked;
    }
    let referer = match Url::parse(page) {
        Some(from) => alice_core::privacy::referrer_for(&from, &decision.url).unwrap_or_default(),
        None => String::new(),
    };
    ImageRequest::Fetch {
        url: decision.url.to_string(),
        referer,
    }
}

/// Apply Alice's request policy to a page menu image address and give the
/// worker thread its fetch plan: the final URL, the referer, or why the host
/// was refused.
fn image_worker_plan(app: &mut App, raw: &str) -> (String, String, Option<String>) {
    let (page, host) = match active_index(app) {
        Some(index) => (app.tabs[index].url.clone(), app.tabs[index].host.clone()),
        None => (String::new(), String::new()),
    };
    match image_request(&mut app.session, raw, &page, &host) {
        ImageRequest::Fetch { url, referer } => (url, referer, None),
        ImageRequest::Blocked => (
            raw.to_string(),
            String::new(),
            Some("blocked host".to_string()),
        ),
        ImageRequest::Data | ImageRequest::Other => {
            (raw.to_string(), String::new(), None)
        }
    }
}

fn save_page_image(app: &mut App, raw: &str) {
    let raw = raw.trim().to_string();
    if raw.is_empty() {
        return;
    }
    let (target, referer, refused) = image_worker_plan(app, &raw);
    let hwnd = app.hwnd as usize;
    let dir = download_dir();
    log(&format!("page menu · saving image · {raw}"));
    let spawned = std::thread::Builder::new()
        .name("alice-image-save".to_string())
        .spawn(move || {
            let fallback = image_save::image_name(&raw, "");
            let result = match refused {
                Some(error) => Err(error),
                None => image_save::save_image(&target, &referer, &dir),
            };
            let message = Box::new(ImageSaveMessage {
                url: raw,
                fallback,
                result,
            });
            let boxed = Box::into_raw(message);
            if unsafe { PostMessageW(hwnd as HWND, WM_APP_IMAGE_SAVED, boxed as usize, 0) } == 0 {
                // The window is gone; reclaim the box so nothing leaks.
                drop(unsafe { Box::from_raw(boxed) });
            }
        });
    if spawned.is_err() {
        log("image save failed · could not start the download worker");
    }
}

/// Turn an image chosen in the page menu into the desktop wallpaper. The
/// worker fetches the image, decodes it with GDI+ and writes a BMP under the
/// app data folder; `WM_APP_WALLPAPER` finishes the switch on the window
/// thread. The isolated menu check window only prepares the BMP, so a proof
/// run never changes the desktop of the real session.
fn set_page_wallpaper(app: &mut App, raw: &str) {
    let raw = raw.trim().to_string();
    if raw.is_empty() {
        return;
    }
    let (target, referer, refused) = image_worker_plan(app, &raw);
    let hwnd = app.hwnd as usize;
    let dir = app_dir();
    log(&format!("page menu · wallpaper · {raw}"));
    let spawned = std::thread::Builder::new()
        .name("alice-wallpaper".to_string())
        .spawn(move || {
            let result = match refused {
                Some(error) => Err(error),
                None => image_save::fetch_image(&target, &referer)
                    .and_then(|image| wallpaper::prepare(&image.bytes, &dir)),
            };
            let message = Box::new(WallpaperMessage { url: raw, result });
            let boxed = Box::into_raw(message);
            if unsafe { PostMessageW(hwnd as HWND, WM_APP_WALLPAPER, boxed as usize, 0) } == 0 {
                drop(unsafe { Box::from_raw(boxed) });
            }
        });
    if spawned.is_err() {
        log("wallpaper failed · could not start the worker");
    }
}

/// Finish a wallpaper request on the window thread: switch the desktop to the
/// prepared BMP. A failure is logged and shown once in a small warning box,
/// because unlike Save image there is no Downloads row that would show it.
unsafe fn handle_wallpaper(app: &mut App, raw: usize) {
    if raw == 0 {
        return;
    }
    let message = unsafe { Box::from_raw(raw as *mut WallpaperMessage) };
    let failure = match message.result {
        Ok((width, height, path)) => {
            let bytes = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
            if app.check.is_menu() {
                log(&format!(
                    "wallpaper ready · {width}x{height} · {bytes} bytes · {}",
                    message.url
                ));
                None
            } else if wallpaper::set_desktop_wallpaper(&path) {
                log(&format!("wallpaper set · {width}x{height} · {}", message.url));
                None
            } else {
                log(&format!(
                    "wallpaper failed · Windows refused the image · {}",
                    message.url
                ));
                Some("Windows refused the image.".to_string())
            }
        }
        Err(error) => {
            log(&format!("wallpaper failed · {error} · {}", message.url));
            Some(error)
        }
    };
    if let Some(reason) = failure {
        if !app.check.is_menu() {
            let text = wide(&format!("Alice could not set this image as the wallpaper.\n\n{reason}"));
            let title = wide("Alice");
            unsafe {
                MessageBoxW(
                    app.hwnd,
                    text.as_ptr(),
                    title.as_ptr(),
                    MB_OK | MB_ICONWARNING,
                );
            }
        }
    }
}

/// Finish an image save from the page menu: add the saved file to the session
/// Downloads list, or record a failed save as Interrupted so the downloads
/// panel shows what happened.
unsafe fn handle_image_saved(app: &mut App, raw: usize) {
    if raw == 0 {
        return;
    }
    let message = unsafe { Box::from_raw(raw as *mut ImageSaveMessage) };
    let source_url = message.url.clone();
    let (name, path, ok, bytes) = match message.result {
        Ok((path, bytes)) => {
            let path_text = path.to_string_lossy().to_string();
            let name = path
                .file_name()
                .map(|value| value.to_string_lossy().to_string())
                .unwrap_or_else(|| path_text.clone());
            log(&format!("image saved · {name} · {bytes} bytes"));
            (name, path_text, true, bytes as u64)
        }
        Err(error) => {
            log(&format!("image save failed · {error} · {}", message.url));
            let path = download_dir().join(&message.fallback);
            (message.fallback, path.to_string_lossy().to_string(), false, 0)
        }
    };
    let now = unsafe { GetTickCount64() };
    let id = app.next_download;
    app.next_download += 1;
    let mut entry = DownloadEntry::new(id, name.clone(), path.clone(), 0, false, now);
    entry.interrupted = !ok;
    entry.interrupt_reason = if ok { 0 } else { 1 };
    entry.received = bytes;
    entry.total = bytes;
    entry.ended_at = now;
    entry.uri = source_url;
    app.downloads.push(entry);
    prune_old_downloads(app);
    drain_retired_download_ops(app);
    if ok {
        log(&format!("download · {name} · {path}"));
        log_download_icon(app, "complete");
        // A saved type opens image saves too, on the same safe-type rule.
        let by_type = download_extension(&name)
            .map_or(false, |ext| app.open_types.iter().any(|known| *known == ext));
        if by_type && always_open_allowed(&name) {
            app.auto_open.push((id, true));
            PostMessageW(app.hwnd, WM_APP_DOWNLOAD_OPEN, 0, 0);
        }
    } else {
        log(&format!("download interrupted · {name}"));
        log_download_icon(app, "interrupted");
    }
    refresh_download_ui(app);
}

/// Open a link or image address from the page menu in a new active tab.
/// Only web addresses open; other schemes are ignored.
fn open_in_new_tab(app: &mut App, address: &str) {
    let address = address.trim();
    let http = address
        .get(..7)
        .is_some_and(|head| head.eq_ignore_ascii_case("http://"));
    let https = address
        .get(..8)
        .is_some_and(|head| head.eq_ignore_ascii_case("https://"));
    if !(http || https) {
        return;
    }
    let Some(resolution) = resolve(address) else {
        return;
    };
    let url = match resolution {
        Resolution::Navigate(url) => url,
        Resolution::Search { url, .. } => url,
    };
    let url = url.to_string();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return;
    }
    unsafe {
        new_tab(app, url, true);
    }
}

/// Run one chosen right-click menu row on the target it was built for.
unsafe fn handle_context_menu_command(app: &mut App, id: usize) {
    match app.menu_target {
        context_menu::Target::Page => unsafe { page_menu_command(app, id) },
        context_menu::Target::Bookmark(index) => unsafe {
            bookmark_ui::bookmark_menu_command(app, index, id)
        },
        context_menu::Target::Edit => unsafe { edit_menu_command(app, id) },
        context_menu::Target::Download(index) => unsafe {
            downloads_panel::download_menu_command(app, index, id)
        },
    }
}

/// Rounded right-click menu for the address bar: undo, cut, copy, paste,
/// delete and select all. Clipboard actions go through the native EDIT
/// control, so they behave exactly like its keyboard shortcuts.
unsafe fn show_edit_context_menu(app: &mut App, x: i32, y: i32) {
    let row = |id: usize, label: &str, shortcut: &'static str| {
        let mut entry = context_menu::item(id, label);
        entry.shortcut = shortcut;
        Some(entry)
    };
    let rows = vec![
        row(context_menu::CMD_EDIT_UNDO, "Undo", "Ctrl+Z"),
        None,
        row(context_menu::CMD_EDIT_CUT, "Cut", "Ctrl+X"),
        row(context_menu::CMD_EDIT_COPY, "Copy", "Ctrl+C"),
        row(context_menu::CMD_EDIT_PASTE, "Paste", "Ctrl+V"),
        row(context_menu::CMD_EDIT_DELETE, "Delete", "Del"),
        None,
        row(context_menu::CMD_EDIT_SELECT_ALL, "Select all", "Ctrl+A"),
    ];
    unsafe { context_menu::show(app, context_menu::Target::Edit, rows, x, y) };
}

/// Run an address bar menu command. Right-click does not focus the EDIT
/// control, so focus and select its text first: the hint clears and Paste
/// replaces the address instead of inserting in front of the placeholder.
unsafe fn edit_menu_command(app: &mut App, command: usize) {
    let edit = app.edit;
    unsafe {
        focus_address(app);
        match command {
            context_menu::CMD_EDIT_UNDO => {
                SendMessageW(edit, WM_UNDO, 0, 0);
            }
            context_menu::CMD_EDIT_CUT => {
                SendMessageW(edit, WM_CUT, 0, 0);
            }
            context_menu::CMD_EDIT_COPY => {
                SendMessageW(edit, WM_COPY, 0, 0);
            }
            context_menu::CMD_EDIT_PASTE => {
                SendMessageW(edit, WM_PASTE, 0, 0);
            }
            context_menu::CMD_EDIT_DELETE => {
                SendMessageW(edit, WM_CLEAR, 0, 0);
            }
            context_menu::CMD_EDIT_SELECT_ALL => {
                SendMessageW(edit, EM_SETSEL, 0, -1);
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if !APP.is_null()
            && app().resting
            && matches!(msg, WM_KEYDOWN | WM_LBUTTONDOWN | WM_RBUTTONDOWN)
        {
            wake_rest(app());
        }
        // A click that brings focus to the address bar selects the whole
        // address at once (as Ctrl+L does); dragging then trims the
        // selection from the clicked character. A click while the bar is
        // already focused goes to the native EDIT, which places the caret at
        // the clicked character and owns drag, double-click and hover, so one
        // spot in the address can be edited and a partial selection stays
        // partial. Nothing selects on hover.
        if msg == WM_LBUTTONDOWN && !APP.is_null() && GetFocus() != hwnd {
            let x = (l as u32 & 0xffff) as i16 as i32;
            let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
            let len = GetWindowTextLengthW(hwnd);
            let hit = SendMessageW(hwnd, EM_CHARFROMPOS, 0, l) as i32;
            let anchor = if hit < 0 {
                0
            } else {
                (hit & 0xffff).clamp(0, len)
            };
            app().edit_press = Some((x, y, anchor));
            SetFocus(hwnd);
            SendMessageW(hwnd, EM_SETSEL, 0, -1);
            SetCapture(hwnd);
            return 0;
        }
        if msg == WM_MOUSEMOVE && !APP.is_null() {
            if let Some((start_x, start_y, anchor)) = app().edit_press {
                if w as u32 & MK_LBUTTON == 0 {
                    // The release was missed: no press is in progress, so the
                    // move is plain hover and goes to the native EDIT, which
                    // never selects on hover.
                    app().edit_press = None;
                    ReleaseCapture();
                } else {
                    let x = (l as u32 & 0xffff) as i16 as i32;
                    let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                    if (x - start_x).abs() >= 3 || (y - start_y).abs() >= 3 {
                        let len = GetWindowTextLengthW(hwnd);
                        let hit = SendMessageW(hwnd, EM_CHARFROMPOS, 0, l) as i32;
                        if hit >= 0 {
                            let current = (hit & 0xffff).clamp(0, len);
                            SendMessageW(
                                hwnd,
                                EM_SETSEL,
                                anchor.min(current) as usize,
                                anchor.max(current) as isize,
                            );
                        }
                    }
                    return 0;
                }
            }
        }
        if msg == WM_LBUTTONUP && !APP.is_null() && app().edit_press.take().is_some() {
            ReleaseCapture();
            return 0;
        }
        if msg == WM_CAPTURECHANGED && !APP.is_null() {
            app().edit_press = None;
        }
        if msg == WM_KEYDOWN {
            let key = w as i32;
            if key == VK_RETURN {
                if !APP.is_null() {
                    navigate_from_edit(app());
                }
                return 0;
            }
            let ctrl = GetKeyState(VK_CONTROL) < 0;
            if ctrl && key == 0x41 {
                SendMessageW(hwnd, EM_SETSEL, 0, -1);
                return 0;
            }
            if !APP.is_null() && handle_shortcut(app(), key, false, (l as usize & (1 << 30)) != 0) {
                return 0;
            }
        }
        if msg == WM_RBUTTONUP || msg == WM_CONTEXTMENU {
            if !APP.is_null() {
                let mut point = POINT { x: 0, y: 0 };
                if msg == WM_CONTEXTMENU && l != -1 {
                    point.x = (l as u32 & 0xffff) as i16 as i32;
                    point.y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                } else if msg == WM_RBUTTONUP {
                    point.x = (l as u32 & 0xffff) as i16 as i32;
                    point.y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                    ClientToScreen(hwnd, &mut point);
                } else {
                    GetCursorPos(&mut point);
                }
                show_edit_context_menu(app(), point.x, point.y);
            }
            return 0;
        }
        let result = CallWindowProcW(OLD_EDIT_PROC, hwnd, msg, w, l);
        if msg == WM_SETFOCUS {
            if get_text(hwnd) == ADDRESS_HINT {
                set_text(hwnd, "");
            }
            SendMessageW(hwnd, EM_SETSEL, 0, -1);
            if !APP.is_null() {
                let app = app();
                app.edit_focused = true;
                InvalidateRect(app.hwnd, ptr::null(), 0);
            }
        }
        if msg == WM_KILLFOCUS && !APP.is_null() {
            let app = app();
            app.edit_focused = false;
            // Deactivating the whole window (Alt-Tab, taskbar, another app)
            // is not an abandoned edit: keep the typed address and the fact
            // that the bar was in use, so activation puts focus back in it.
            // Focus moving to Alice's own popup or page (same process) is a
            // normal blur and abandons the edit as before.
            let foreground = GetForegroundWindow();
            let mut foreground_pid = 0u32;
            if !foreground.is_null() {
                GetWindowThreadProcessId(foreground, &mut foreground_pid);
            }
            if foreground_pid != std::process::id() {
                app.edit_was_focused = true;
                InvalidateRect(app.hwnd, ptr::null(), 0);
                return result;
            }
            // Abandoned edits never linger: blur shows the tab's own address
            // (or the hint on a New Tab), exactly like Escape does.
            match active_index(app) {
                Some(index) => {
                    let url = app.tabs[index].url.clone();
                    show_address(app, &url);
                }
                None => {
                    if get_text(hwnd).is_empty() {
                        set_text(hwnd, ADDRESS_HINT);
                    }
                }
            }
            InvalidateRect(app.hwnd, ptr::null(), 0);
        }
        result
    }
}

/// True for a typed `alice:downloads` address and for old links in the form
/// `alice:downloads?...`. Compares bytes, so text with a multibyte character
/// at the prefix length never slices inside a character (a slice at byte 15
/// panics and, with `panic = "abort"`, closes the window).
fn is_downloads_address(typed: &str) -> bool {
    const PREFIX: &[u8] = b"alice:downloads";
    let bytes = typed.as_bytes();
    bytes.len() >= PREFIX.len()
        && bytes[..PREFIX.len()].eq_ignore_ascii_case(PREFIX)
        && matches!(bytes.get(PREFIX.len()), None | Some(b'?'))
}

unsafe fn navigate_from_edit(app: &mut App) {
    let input = get_text(app.edit);
    if input == ADDRESS_HINT {
        return;
    }
    let typed = input.trim();
    if is_downloads_address(typed) {
        // The downloads panel is the only downloads UI. A typed alice:downloads
        // (or an old alice:downloads?... link) opens it and puts the address
        // bar back to the tab's own URL.
        let current = active_index(app)
            .map(|index| app.tabs[index].url.clone())
            .unwrap_or_default();
        show_address(app, &current);
        show_downloads_panel(app);
        return;
    }
    if typed.eq_ignore_ascii_case("alice:bookmarks") {
        open_internal(app, "alice:bookmarks");
        focus_page(app);
        return;
    }
    if typed.eq_ignore_ascii_case("alice:settings") {
        open_internal(app, "alice:settings");
        focus_page(app);
        return;
    }
    // Internal page links use a query form (for example
    // alice:settings?toggle=ads), so a typed link runs the same action.
    if let Some((page, query)) = typed.split_once('?') {
        let page = page.to_ascii_lowercase();
        let uri = format!("{page}?{query}");
        if matches!(page.as_str(), "alice:bookmarks" | "alice:settings") {
            if let Some(index) = active_index(app) {
                match page.as_str() {
                    "alice:settings" => apply_settings_command(app, index, &uri),
                    _ => apply_bookmarks_command(app, index, &uri),
                }
            }
            focus_page(app);
            return;
        }
    }
    // Unknown alice: pages (for example the removed alice:history) have no
    // WebView2 scheme handler, so open a New Tab instead of a dead address.
    if typed.len() >= 6 && typed.as_bytes()[..6].eq_ignore_ascii_case(b"alice:") {
        new_tab(app, String::new(), true);
        focus_page(app);
        return;
    }
    let Some(resolution) = resolve(typed) else {
        return;
    };
    let url = match resolution {
        Resolution::Navigate(url) => url,
        Resolution::Search { url, .. } => url,
    };
    navigate_url(app, &url);
    focus_page(app);
}

/// Hand keyboard focus back to the page after a search or address jump, so
/// typing and scrolling reach the document instead of staying in the bar.
unsafe fn focus_page(app: &App) {
    let controller = active_index(app)
        .map(|index| app.tabs[index].controller)
        .unwrap_or(ptr::null_mut());
    if controller.is_null() {
        unsafe { SetFocus(app.hwnd) };
    } else {
        unsafe { webview2::controller_move_focus(controller, 0) };
    }
}

unsafe fn navigate_url(app: &mut App, url: &Url) {
    if is_downloads_address(&url.to_string()) {
        // Old alice:downloads bookmarks and links open the panel; there is no
        // downloads page any more.
        show_downloads_panel(app);
        return;
    }
    let Some(index) = active_index(app) else {
        return;
    };
    let decision = app.session.intercept(url, ResourceType::Document, None);
    if decision.is_blocked() {
        let original = url.to_string();
        app.tabs[index].set_url(original.clone());
        app.tabs[index].pending_document.clear();
        show_address(app, &original);
        show_blocked(app, index, &url.host);
        return;
    }
    let destination = decision.url.to_string();
    app.session.set_top_level(&decision.url.host);
    app.tabs[index].set_url(destination.clone());
    app.tabs[index].pending_document = destination.clone();
    show_address(app, &destination);
    unsafe { update_star(app) };
    let core = app.tabs[index].core;
    if core.is_null() {
        return;
    }
    apply_tab_zoom(app, index, &destination);
    webview2::core_navigate(core, &destination);
}

unsafe fn show_blocked(app: &mut App, index: usize, host: &str) {
    let html = blocked_html(host);
    app.tabs[index].title = "Blocked".to_string();
    if active_index(app) == Some(index) {
        update_window_title(app);
    }
    apply_tab_zoom(app, index, "alice:blocked");
    let core = app.tabs[index].core;
    if !core.is_null() {
        webview2::core_navigate_to_string(core, &html);
    }
}

unsafe fn get_text(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buffer = vec![0u16; len as usize + 1];
    let read = unsafe { GetWindowTextW(hwnd, buffer.as_mut_ptr(), len + 1) };
    String::from_utf16_lossy(&buffer[..read.max(0) as usize])
}

unsafe fn set_text(hwnd: HWND, text: &str) {
    let text = wide(text);
    unsafe {
        SetWindowTextW(hwnd, text.as_ptr());
    }
}

unsafe fn update_window_title(app: &App) {
    let title = active_index(app)
        .map(|index| app.tabs[index].title.as_str())
        .unwrap_or("Alice");
    let full = if title.is_empty() || title == "Alice" {
        "Alice".to_string()
    } else {
        format!("{title} — Alice")
    };
    let wide_title = wide(&full);
    unsafe {
        SetWindowTextW(app.hwnd, wide_title.as_ptr());
    }
}

/// Draw a dark Windows frame around the dark page chrome.
unsafe fn dark_frame(hwnd: HWND) {
    unsafe {
        let name = wide("dwmapi.dll");
        let module = LoadLibraryW(name.as_ptr());
        if module.is_null() {
            return;
        }
        let symbol = GetProcAddress(module, b"DwmSetWindowAttribute\0".as_ptr());
        if symbol.is_null() {
            return;
        }
        let set: unsafe extern "system" fn(HWND, u32, *const c_void, u32) -> i32 =
            std::mem::transmute(symbol);
        let enabled: i32 = 1;
        // Immersive dark mode (20) and its pre-20H1 attribute (19).
        set(hwnd, 20, &enabled as *const i32 as *const c_void, 4);
        set(hwnd, 19, &enabled as *const i32 as *const c_void, 4);
        // Rounded window corners and caption colors that match the chrome.
        // Windows 11 honours these; older versions ignore unknown attributes.
        let round: i32 = 2; // DWMWCP_ROUND
        set(hwnd, 33, &round as *const i32 as *const c_void, 4);
        let border: u32 = LINE;
        set(hwnd, 34, &border as *const u32 as *const c_void, 4);
        let caption: u32 = BAR;
        set(hwnd, 35, &caption as *const u32 as *const c_void, 4);
        let text: u32 = TEXT;
        set(hwnd, 36, &text as *const u32 as *const c_void, 4);
    }
}

/// Find a complete installed WebView2 runtime. Some runtimes are installed
/// without the EdgeUpdate registry entry the loader normally reads, and some
/// are partial copies; Alice passes a complete runtime folder explicitly.
fn find_runtime() -> Option<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(base) = std::env::var_os("ProgramFiles(x86)") {
        roots.push(PathBuf::from(base).join(r"Microsoft\EdgeWebView\Application"));
    }
    if let Some(base) = std::env::var_os("ProgramFiles") {
        roots.push(PathBuf::from(base).join(r"Microsoft\EdgeWebView\Application"));
    }
    if let Some(base) = std::env::var_os("LOCALAPPDATA") {
        roots.push(PathBuf::from(base).join(r"Microsoft\EdgeWebView\Application"));
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    for root in roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.join("msedgewebview2.exe").is_file()
                && path.join("resources.pak").is_file()
                && path.join("msedge.dll").is_file()
            {
                candidates.push(path);
            }
        }
    }
    candidates.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    candidates.pop()
}

/// Rebuild the ICO file bytes from the executable's own `RT_GROUP_ICON` and
/// `RT_ICON` resources (the frames `crates/alice-icon-resource` embeds). The
/// exe already carries the icon once as a resource, so this replaces a second
/// embedded copy and makes the exe 36,628 bytes smaller; the written
/// `alice.ico` is byte for byte `runtime/alice.ico`.
fn icon_bytes() -> Option<Vec<u8>> {
    unsafe {
        let module = GetModuleHandleW(ptr::null());
        let res_name = APP_ICON_ID as *const u16;
        let group_kind = RT_GROUP_ICON as usize as *const u16;
        let group_res = FindResourceW(module, res_name, group_kind);
        if group_res.is_null() {
            return None;
        }
        let group_size = SizeofResource(module, group_res) as usize;
        let group_ptr = LockResource(LoadResource(module, group_res)) as *const u8;
        if group_ptr.is_null() || group_size < 6 {
            return None;
        }
        let group = std::slice::from_raw_parts(group_ptr, group_size);
        let count = u16::from_le_bytes([group[4], group[5]]) as usize;
        if count == 0 || count > 64 || group_size < 6 + count * 14 {
            return None;
        }
        let mut out = Vec::new();
        out.extend_from_slice(&[0, 0, 1, 0]);
        out.extend_from_slice(&(count as u16).to_le_bytes());
        let mut frames: Vec<&[u8]> = Vec::with_capacity(count);
        let mut offset = 6 + count * 16;
        let icon_kind = RT_ICON as usize as *const u16;
        for index in 0..count {
            let entry = &group[6 + index * 14..6 + index * 14 + 14];
            let id = u16::from_le_bytes([entry[12], entry[13]]) as usize;
            let res = FindResourceW(module, id as *const u16, icon_kind);
            if res.is_null() {
                return None;
            }
            let size = SizeofResource(module, res) as usize;
            let data = LockResource(LoadResource(module, res)) as *const u8;
            let declared = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
            if data.is_null() || size == 0 || size != declared {
                return None;
            }
            out.extend_from_slice(&entry[..12]);
            out.extend_from_slice(&(offset as u32).to_le_bytes());
            offset += size;
            frames.push(std::slice::from_raw_parts(data, size));
        }
        for frame in frames {
            out.extend_from_slice(frame);
        }
        Some(out)
    }
}

fn ensure_icon() -> Option<PathBuf> {
    let dir = app_dir();
    fs::create_dir_all(&dir).ok()?;
    let path = dir.join("alice.ico");
    let icon = icon_bytes()?;
    if !path.exists() || fs::metadata(&path).map(|m| m.len()).ok() != Some(icon.len() as u64) {
        fs::write(&path, icon).ok()?;
    }
    Some(path)
}

unsafe fn load_icon(path: Option<&std::path::Path>, size: i32) -> HICON {
    let Some(path) = path else {
        return ptr::null_mut();
    };
    let path = wide(&path.to_string_lossy());
    unsafe {
        LoadImageW(
            ptr::null_mut(),
            path.as_ptr(),
            IMAGE_ICON,
            size,
            size,
            LR_LOADFROMFILE,
        ) as HICON
    }
}

/// Pixel sizes Windows asks a window for: the Alt+Tab and taskbar icon and
/// the title bar icon follow the system DPI, so the matching ICO frame is
/// loaded instead of a fixed 32/16 that Windows would have to rescale.
fn window_icon_sizes() -> (i32, i32) {
    let big = unsafe { GetSystemMetrics(SM_CXICON) };
    let small = unsafe { GetSystemMetrics(SM_CXSMICON) };
    (
        if big >= 16 { big } else { 32 },
        if small >= 16 { small } else { 16 },
    )
}

/// Load the window icons for the current system DPI and hand them to Windows.
/// An icon replaced by `WM_SETICON` is destroyed: the window does not own it.
unsafe fn apply_window_icons(hwnd: HWND, path: Option<&std::path::Path>) {
    let (big, small) = window_icon_sizes();
    let icon_big = unsafe { load_icon(path, big) };
    let icon_small = unsafe { load_icon(path, small) };
    unsafe {
        if !icon_big.is_null() {
            let old = SendMessageW(hwnd, WM_SETICON, ICON_BIG, icon_big as isize);
            if old != 0 {
                DestroyIcon(old as HICON);
            }
        }
        if !icon_small.is_null() {
            let old = SendMessageW(hwnd, WM_SETICON, ICON_SMALL, icon_small as isize);
            if old != 0 {
                DestroyIcon(old as HICON);
            }
        }
    }
}

/// Create a chrome font at a DPI-scaled, pixel-rounded height with the thin
/// weight, so 11 px text at 125% is 14 px instead of being cut to 13.
unsafe fn ui_font(face: &[u16], dpi: u32, px: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -sc(dpi, px),
            0,
            0,
            0,
            UI_FONT_WEIGHT,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            0,
            0,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH | FF_DONTCARE,
            face.as_ptr(),
        )
    }
}

/// Rebuild the UI fonts for a new DPI. The address edit gets the new font
/// immediately.
unsafe fn apply_dpi(app: &mut App, dpi: u32) {
    app.dpi = dpi;
    let face = wide("Segoe UI");
    let new_ui = unsafe { ui_font(&face, dpi, 13) };
    if !new_ui.is_null() {
        let old = app.font_ui;
        app.font_ui = new_ui;
        if !app.edit.is_null() {
            unsafe { SendMessageW(app.edit, WM_SETFONT, app.font_ui as WPARAM, 1) };
        }
        if !old.is_null() {
            unsafe { DeleteObject(old as *mut c_void) };
        }
    }
    let new_small = unsafe { ui_font(&face, dpi, 11) };
    if !new_small.is_null() {
        let old = app.font_small;
        app.font_small = new_small;
        if !old.is_null() {
            unsafe { DeleteObject(old as *mut c_void) };
        }
    }
}

/// Rebuild everything measured in pixels for a new window DPI: fonts, the
/// window icons and the cached favicons. A DPI below 96 or the current DPI
/// leaves the window alone.
unsafe fn rebuild_for_dpi(app: &mut App, dpi: u32) {
    if dpi < 96 || dpi == app.dpi {
        return;
    }
    unsafe { apply_dpi(app, dpi) };
    let icon_path = ensure_icon();
    unsafe { apply_window_icons(app.hwnd, icon_path.as_deref()) };
    // Cached favicons are HICONs for the old pixel size; reload the same
    // cached ICO files for the new size.
    for (_, icon) in app.favicons.drain() {
        if !icon.is_null() {
            unsafe { DestroyIcon(icon) };
        }
    }
    bookmark_ui::refresh_favicons(app);
}

/// Unpack an LZ4 block (raw block, no frame). The build script packs the
/// loader and verifies the round trip, so a size mismatch here means a broken
/// embedded file; the caller refuses to write it.
fn unpack_loader(packed: &[u8], raw_len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw_len);
    let mut i = 0usize;
    while i < packed.len() {
        let token = packed[i];
        i += 1;
        let mut literals = (token >> 4) as usize;
        if literals == 15 {
            loop {
                let extra = packed[i] as usize;
                i += 1;
                literals += extra;
                if extra != 255 {
                    break;
                }
            }
        }
        out.extend_from_slice(&packed[i..i + literals]);
        i += literals;
        if i >= packed.len() {
            break;
        }
        let distance = u16::from_le_bytes([packed[i], packed[i + 1]]) as usize;
        i += 2;
        let mut length = (token & 15) as usize + 4;
        if (token & 15) == 15 {
            loop {
                let extra = packed[i] as usize;
                i += 1;
                length += extra;
                if extra != 255 {
                    break;
                }
            }
        }
        let start = out.len() - distance;
        for step in 0..length {
            let byte = out[start + step];
            out.push(byte);
        }
    }
    out
}

fn ensure_loader() -> Option<PathBuf> {
    let dir = app_dir();
    fs::create_dir_all(&dir).ok()?;
    let path = dir.join("WebView2Loader-1.0.4314.35.dll");
    if !path.exists() || fs::metadata(&path).map(|m| m.len()).ok() != Some(LOADER_LEN as u64) {
        let loader = unpack_loader(LOADER_PACKED, LOADER_LEN);
        if loader.len() != LOADER_LEN {
            return None;
        }
        fs::write(&path, &loader).ok()?;
    }
    Some(path)
}

unsafe fn start_engine(app: &mut App, runtime_dir: Option<PathBuf>) {
    let Some(loader_path) = ensure_loader() else {
        fatal("Alice could not prepare its WebView2 loader.");
        return;
    };
    let loader_wide = wide(&loader_path.to_string_lossy());
    let module = LoadLibraryW(loader_wide.as_ptr());
    if module.is_null() {
        fatal("Alice could not load the WebView2 loader.");
        return;
    }
    let symbol = GetProcAddress(
        module,
        b"CreateCoreWebView2EnvironmentWithOptions\0".as_ptr(),
    );
    if symbol.is_null() {
        fatal("The WebView2 loader is missing its environment entry point.");
        return;
    }
    let create: webview2::CreateEnvironment = std::mem::transmute(symbol);

    let data = app_dir().join("WebView2");
    if fs::create_dir_all(&data).is_err() {
        fatal("Alice could not create its profile directory.");
        return;
    }
    let data = wide(&data.to_string_lossy());
    let runtime = runtime_dir.or_else(find_runtime);
    if runtime.is_none() {
        fatal(
            "Alice could not find the Microsoft Edge WebView2 Runtime.\n\nConnect to the internet and start Alice again.",
        );
        return;
    }
    let runtime_wide = runtime.as_ref().map(|path| wide(&path.to_string_lossy()));
    let runtime_ptr = runtime_wide
        .as_ref()
        .map_or(ptr::null(), |path| path.as_ptr());
    log(&format!(
        "runtime · {}",
        runtime
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "system default".to_string())
    ));
    let handler = webview2::env_handler(app as *mut App as *mut c_void, env_created);
    // The runtime folder is named after its version; the loader wants a target
    // compatible browser version and rejects a missing one. Using the exact
    // runtime on disk keeps the target valid on every machine.
    let target_version = runtime
        .as_ref()
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .filter(|name| {
            !name.is_empty() && name.chars().all(|c| c.is_ascii_digit() || c == '.')
        })
        .unwrap_or("100.0.0.0");
    let arguments = app.check.engine_arguments();
    let options = webview2::env_options(&arguments, target_version);
    boot_mark("env_requested");
    let hr = create(runtime_ptr, data.as_ptr(), options as *mut c_void, handler);
    boot_mark("env_call_returned");
    webview2::com_release(options as *mut c_void);
    if hr < 0 {
        engine_start_failed(app, hr);
    }
}

/// A runtime that looked ready but failed when the engine started is repaired
/// once; the window thread retries the engine after the repair. A second
/// failure is final and shows a clear message instead of looping.
fn engine_start_failed(app: &mut App, hr: i32) {
    log(&format!("engine start failed (0x{:08X})", hr as u32));
    if app.webview_repair {
        fatal(&format!(
            "Alice could not start WebView2 (0x{:08X}).\n\nInstall WebView2 from https://developer.microsoft.com/microsoft-edge/webview2/ and start Alice again.",
            hr as u32
        ));
        return;
    }
    if app.webview_repair_pending {
        return;
    }
    app.webview_repair_pending = true;
    unsafe { PostMessageW(app.hwnd, WM_APP_WEBVIEW_REPAIR, 0, 0) };
}

unsafe extern "system" fn env_created(app_ptr: *mut c_void, hr: i32, env: *mut c_void) {
    if hr < 0 || env.is_null() {
        if app_ptr.is_null() {
            fatal(&format!(
                "Alice could not create its browser environment (0x{:08X}).",
                hr as u32
            ));
        } else {
            let app = unsafe { &mut *(app_ptr as *mut App) };
            engine_start_failed(app, hr);
        }
        return;
    }
    unsafe {
        let app = &mut *(app_ptr as *mut App);
        boot_mark("env_ready");
        webview2::com_add_ref(env);
        app.env = env;
        let initial = app.initial.clone();
        new_tab(app, initial, true);
    }
}

unsafe extern "system" fn controller_created(
    app_ptr: *mut c_void,
    tag: usize,
    hr: i32,
    controller: *mut c_void,
) {
        if hr < 0 || controller.is_null() {
        log(&format!("controller {tag} failed (0x{:08X})", hr as u32));
        if !app_ptr.is_null() {
            let app = &mut *(app_ptr as *mut App);
            if let Some(index) = tab_index(app, tag) {
                // Keep the tab discarded so the next activation retries.
                app.tabs[index].rebuilding = false;
                if let Some(pending) = app.tabs[index].pending_window.take() {
                    finish_pending_window(pending);
                }
            }
        }
        return;
    }
    unsafe {
        let app = &mut *(app_ptr as *mut App);
        if tag == 1 {
            boot_mark("controller_ready_callback");
        }
        let Some(index) = tab_index(app, tag) else {
            webview2::controller_close(controller);
            webview2::com_release(controller);
            return;
        };

        clear_tab_frames(&mut app.tabs[index]);
        app.tabs[index].media_probe_results = 0;
        app.tabs[index].media_probe_expected = 0;
        app.tabs[index].media_probe_count = 0;
        app.tabs[index].media_probe_playing = 0;
        app.tabs[index].media_probe_live = 0;
        webview2::com_add_ref(controller);
        let core = webview2::controller_get_core(controller);
        if core.is_null() {
            log(&format!("tab {tag} returned no page view"));
            webview2::controller_close(controller);
            webview2::com_release(controller);
            app.tabs[index].rebuilding = false;
            // Keep the tab retryable on its next activation and never leave a
            // NewWindowRequested deferral or argument reference behind.
            app.tabs[index].discarded = true;
            if let Some(pending) = app.tabs[index].pending_window.take() {
                finish_pending_window(pending);
            }
            return;
        }
        webview2::com_add_ref(core);
        app.tabs[index].controller = controller;
        app.tabs[index].core = core;
        app.tabs[index].discarded = false;
        app.tabs[index].rebuilding = false;
        app.tabs[index].sleep_since = None;

        let settings = webview2::core_get_settings(core);
        if !settings.is_null() {
            webview2::settings_harden(settings);
            webview2::com_release(settings);
        }

        // Every page sees a dark color scheme and a dark default background,
        // and no white flash can appear before first paint.
        if !webview2::controller_set_dark_background(controller) {
            log(&format!("tab {tag} dark background unavailable"));
        }
        // The profile color scheme is set on the controller before the first
        // navigation starts, so the first document already sees dark with no
        // settle delay.
        if !webview2::core_set_dark_scheme(core) {
            log(&format!("tab {tag} dark color scheme unavailable"));
        }
        app.tabs[index].media_capture = false;
        app.tabs[index].media_playing = false;
        app.tabs[index].websocket_live = false;
        app.tabs[index].media_probe_pending = false;
        app.tabs[index].media_probe_gen = app.tabs[index].media_probe_gen.wrapping_add(1);

        // Restore the zoom the tab's page needs on a new or rebuilt
        // controller; Alice's own pages stay at 100%.
        let url = app.tabs[index].url.clone();
        apply_tab_zoom(app, index, &url);

        // A tab opened by NewWindowRequested: hand this fresh view to the
        // engine before document scripts and the request filter are added, so
        // both apply to the first document. The deferral completes at the end
        // of this function after every handler is wired; the engine then runs
        // the original request itself (POST body included).
        let mut pending_window = app.tabs[index].pending_window.take();
        let mut adopted = false;
        if let Some(pending) = pending_window.as_ref() {
            adopted = webview2::new_window_set(pending.args, core);
            if !adopted {
                log(&format!(
                    "tab {tag} new window could not attach; opening normally"
                ));
            }
        }

        // Register the YouTube response filter before the first navigation so
        // it runs before any page script on the initial document too.
        app.tabs[index].ad_script_gen = app.tabs[index].ad_script_gen.wrapping_add(1);
        let script_gen = app.tabs[index].ad_script_gen;
        app.tabs[index].ad_script_id.clear();
        app.tabs[index].ad_reload_pending = false;
        app.tabs[index].navigate_pending = true;
        app.tabs[index].media_script_pending = true;
        app.tabs[index].ad_script_pending = app.settings.block_ads;
        if app.settings.block_ads {
            let ad_hr = webview2::core_add_document_script(
                core,
                YOUTUBE_AD_SCRIPT,
                app_ptr,
                tag,
                script_gen,
                on_ad_script,
            );
            if ad_hr < 0 {
                log(&format!(
                    "ad script registration failed for tab {tag} (0x{:08X})",
                    ad_hr as u32
                ));
                app.tabs[index].ad_script_pending = false;
            }
        }
        // Always-on guard that reports live microphone, camera and capture
        // tracks to the idle governor without changing page behaviour. It is
        // injected into every document and frame before page scripts.
        let media_hr = webview2::core_add_document_script(
            core,
            page_guard_script(),
            app_ptr,
            tag,
            script_gen,
            on_media_script,
        );
        if media_hr < 0 {
            log(&format!(
                "media guard registration failed for tab {tag} (0x{:08X})",
                media_hr as u32
            ));
            app.tabs[index].media_script_pending = false;
        }
        // Track top-level iframes before the first navigation so their own
        // capture probes and permission requests are covered.
        let frame_hr = webview2::core_add_frame_created(core, app_ptr, tag, on_event);
        if frame_hr < 0 {
            log(&format!("tab {tag} frame tracking unavailable"));
        }
        // Downloads save into the Downloads folder without an engine prompt.
        let download_hr = webview2::core_add_download_starting(core, app_ptr, tag, on_event);
        if download_hr < 0 {
            log(&format!("tab {tag} download tracking unavailable"));
        }
        // HTML fullscreen (video players) drives the window's fullscreen.
        let screen_hr = webview2::core_add_fullscreen_changed(core, app_ptr, tag, on_event);
        if screen_hr < 0 {
            log(&format!("tab {tag} fullscreen tracking unavailable"));
        }

        for kind in [
            webview2::EVENT_NAVIGATION_STARTING,
            webview2::EVENT_SOURCE_CHANGED,
            webview2::EVENT_NAVIGATION_COMPLETED,
            webview2::EVENT_TITLE_CHANGED,
            webview2::EVENT_NEW_WINDOW,
        ] {
            webview2::add_event(core, kind, app_ptr, tag, on_event);
        }
        let accelerator =
            webview2::event_handler(app_ptr, tag, webview2::EVENT_ACCELERATOR_KEY, on_event);
        webview2::controller_add_accelerator(controller, accelerator);
        // Zoom done inside the page (Ctrl+wheel) raises ZoomFactorChanged on
        // the controller; the main window reconciles the pill and layout.
        webview2::controller_add_zoom_changed(controller, app_ptr, tag, on_event);

        // Every request, not just the document, passes through the engine.
        // The filter must be installed before the first navigation so the
        // initial page load is covered too.
        webview2::core_add_web_resource_filter(core, "*", 0);
        let web_resource =
            webview2::event_handler(app_ptr, tag, webview2::EVENT_WEB_RESOURCE, on_event);
        webview2::core_add_web_resource_requested(core, web_resource);

        // Location, notifications, camera, microphone, clipboard and sensors
        // are denied at the engine boundary, before Chromium can prompt.
        let permission =
            webview2::event_handler(app_ptr, tag, webview2::EVENT_PERMISSION_REQUESTED, on_event);
        webview2::core_add_permission_requested(core, permission);

        // Internal pages send their alice: action links as web messages, so
        // Clear list, Open Downloads folder, file open, bookmark edit/delete
        // and settings toggles work even though NavigateToString pages have an
        // about:blank origin. Other pages are ignored in the handler.
        webview2::core_add_web_message_received(core, app_ptr, tag, on_event);

        // No page may raise the engine's blocking "open this app?" prompt over
        // its own content. The handler cancels every launch and starts only
        // the Roblox launcher for a Roblox Play link (see external_app.rs).
        webview2::core_add_external_uri_handler(core, app_ptr, tag, on_event);

        // Tab audio state drives the speaker button that toggles mute.
        webview2::core_add_audio_events(core, app_ptr, tag, on_event);
        let keep_muted = app.tabs[index].muted;
        let core_muted = webview2::core_is_muted(core).unwrap_or(false);
        if keep_muted && !core_muted {
            webview2::core_set_muted(core, true);
        }
        app.tabs[index].audible = webview2::core_is_playing_audio(core).unwrap_or(false);
        app.tabs[index].muted = keep_muted || core_muted;

        let is_active = active_id(app) == Some(tag);
        webview2::controller_put_visible(controller, is_active);
        if is_active {
            layout(app);
        } else {
            set_tab_memory_low(&mut app.tabs[index], true);
        }

        if tag == 1 {
            boot_mark("controller_handlers");
        }
        if let Some(pending) = pending_window.take() {
            if adopted {
                webview2::new_window_handled(pending.args, true);
                webview2::deferral_complete(pending.deferral);
                webview2::com_release(pending.deferral);
                webview2::com_release(pending.args);
                // The engine drives this view; never start a second GET load.
                app.tabs[index].navigate_pending = false;
                log(&format!("tab {tag} adopted new window · {}", pending.uri));
            } else {
                finish_pending_window(pending);
            }
        }
        start_tab_navigation_if_ready(app, tag);
    }
}

/// DownloadStarting: save straight into the Downloads folder, suppress the
/// engine dialog, list the file in this session's Downloads page and watch
/// the download operation so the downloads panel and toolbar icon report live
/// progress and the end of the transfer. `tag` is the id of the tab that
/// started it.
unsafe fn on_download_starting(app: &mut App, tag: usize, args: *mut c_void) {
    let app_ptr = app as *mut App as *mut c_void;
    let suggested = webview2::download_starting_path(args);
    let dir = download_dir();
    let _ = fs::create_dir_all(&dir);
    let target = unique_download_path(&dir, &suggested);
    let target_text = native_path_text(&target);
    if !webview2::download_start_path(args, &target_text) {
        return;
    }
    webview2::download_start_handled(args, true);
    let name = target
        .file_name()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| target_text.clone());
    let id = app.next_download;
    app.next_download += 1;
    let now = GetTickCount64();
    app.downloads.push(DownloadEntry::new(
        id,
        name.clone(),
        target_text.clone(),
        tag,
        true,
        now,
    ));
    log(&format!("download · {name} · {target_text}"));
    log_download_icon(app, "start");
    let operation = webview2::download_starting_operation(args);
    let mut state = -1i32;
    let mut tracked: *mut c_void = ptr::null_mut();
    if !operation.is_null() {
        let state_hr = webview2::download_add_state_changed(operation, app_ptr, id, on_event);
        let progress_hr =
            webview2::download_add_progress_changed(operation, app_ptr, id, on_event);
        if progress_hr < 0 {
            log(&format!("download progress tracking unavailable · {name}"));
        }
        if state_hr >= 0 {
            // Keep the operation reference from get_DownloadOperation for
            // pause, resume and cancel; it is released when the transfer ends
            // or leaves the list.
            tracked = operation;
            if let Some(entry) = app.downloads.iter_mut().find(|entry| entry.id == id) {
                entry.operation = operation as usize;
                entry.uri = webview2::download_uri(operation);
                let (bytes, total) = webview2::download_bytes(operation);
                download_apply_bytes(entry, bytes, total, now);
                entry.can_resume = webview2::download_can_resume(operation);
            }
            // Read the state before returning; this catches a transfer that
            // ended before the handler attached (for example a tiny cached file).
            state = webview2::download_state(operation);
        } else {
            log(&format!("download state tracking unavailable · {name}"));
            webview2::com_release(operation);
        }
    } else {
        log(&format!("download state tracking unavailable · {name}"));
    }
    if state != 0 {
        // Completed, interrupted, or untracked: clear active so the button
        // cannot stay in the accent color forever.
        on_download_state(app, id, tracked, state);
    }
    // Open the downloads bubble on the next window message instead of inside
    // this engine callback: creating the panel takes about 3 ms, and the
    // engine waits for this handler before the transfer starts. The bubble
    // carries live progress, speed, ETA and its Pause and Cancel buttons, and
    // stays open when the file ends.
    if PostMessageW(app.hwnd, WM_APP_DOWNLOAD_PANEL_OPEN, 0, 0) == 0 {
        downloads_panel::open_for_download(app);
    }
    refresh_download_ui(app);
}

unsafe extern "system" fn on_event(
    app_ptr: *mut c_void,
    tag: usize,
    kind: u32,
    sender: *mut c_void,
    args: *mut c_void,
) {
    if app_ptr.is_null() {
        return;
    }
    unsafe {
        let app = &mut *(app_ptr as *mut App);
        if kind == webview2::EVENT_DOWNLOAD_STATE {
            let state = webview2::download_state(sender);
            on_download_state(app, tag, sender, state);
            return;
        }
        if kind == webview2::EVENT_DOWNLOAD_PROGRESS {
            on_download_progress(app, tag, sender);
            return;
        }
        // A download can also start from a kept view whose tab was closed.
        // It needs no live tab, so handle it before the tab lookup.
        if kind == webview2::EVENT_DOWNLOAD_STARTING {
            on_download_starting(app, tag, args);
            return;
        }
        let Some(index) = tab_index(app, tag) else {
            return;
        };
        let is_active = active_id(app) == Some(tag);

        match kind {
            webview2::EVENT_WEB_MESSAGE => {
                let uri = webview2::web_message_string(args);
                if let Some(payload) = uri.strip_prefix("alice-ctx|") {
                    // Right click reported by the page script: open Alice's
                    // rounded menu for the active tab at the pointer. The
                    // payload size is capped in show_page_menu.
                    if is_active {
                        show_page_menu(app, payload);
                    }
                    return;
                }
                if !app.tabs[index].url.starts_with("alice:") || !uri.starts_with("alice:") {
                    return;
                }
                log(&format!("web message · {uri}"));
                if uri.starts_with("alice:settings?") {
                    apply_settings_command(app, index, &uri);
                } else if uri.starts_with("alice:bookmarks?") {
                    apply_bookmarks_command(app, index, &uri);
                }
            }
            webview2::EVENT_NAVIGATION_STARTING => {
                let uri = webview2::nav_starting_uri(args);
                // Internal action links are accepted only from an internal
                // page. A normal website cannot drive settings or bookmarks
                // actions with an alice: link; typed links go through
                // navigate_from_edit instead.
                if uri.starts_with("alice:") && !app.tabs[index].url.starts_with("alice:") {
                    webview2::nav_starting_cancel(args, true);
                    return;
                }
                if uri.starts_with("alice:settings?") {
                    webview2::nav_starting_cancel(args, true);
                    apply_settings_command(app, index, &uri);
                    return;
                }
                if uri.starts_with("alice:bookmarks?") {
                    webview2::nav_starting_cancel(args, true);
                    apply_bookmarks_command(app, index, &uri);
                    return;
                }
                let tab = &mut app.tabs[index];
                clear_tab_frames(tab);
                tab.media_capture = false;
                tab.media_playing = false;
                tab.media_hold_until = 0;
                tab.websocket_live = false;
                tab.media_probe_pending = false;
                tab.media_probe_gen = tab.media_probe_gen.wrapping_add(1);
                tab.media_probe_results = 0;
                tab.media_probe_expected = 0;
                tab.media_probe_count = 0;
                tab.media_probe_playing = 0;
                tab.media_probe_live = 0;
                match top_level_policy(&mut app.session, &uri) {
                    NavPolicy::Allow => {
                        // A typed search or link from an internal page moves to
                        // a web page: give it the tab's web zoom.
                        apply_tab_zoom(app, index, &uri);
                        let web = uri.starts_with("http") || uri.starts_with("file:");
                        app.tabs[index].loading = web;
                        app.tabs[index].pending_document = uri;
                        if is_active && web {
                            loader_start(app);
                        }
                    }
                    NavPolicy::Rewrite(destination) => {
                        app.tabs[index].set_url(destination.clone());
                        app.tabs[index].loading = true;
                        if is_active {
                            loader_start(app);
                        }
                        app.tabs[index].pending_document = destination.clone();
                        if is_active {
                            show_address(app, &destination);
                        }
                        webview2::nav_starting_cancel(args, true);
                        apply_tab_zoom(app, index, &destination);
                        let core = app.tabs[index].core;
                        if !core.is_null() {
                            webview2::core_navigate(core, &destination);
                        }
                        log(&format!("rewrote navigation · {uri} → {destination}"));
                    }
                    NavPolicy::Block { host, reason } => {
                        app.tabs[index].pending_document.clear();
                        app.tabs[index].loading = false;
                        webview2::nav_starting_cancel(args, true);
                        if is_active {
                            loader_finish(app);
                        }
                        show_blocked(app, index, &host);
                        log(&format!("blocked document · {host} · {reason:?}"));
                    }
                }
            }
            webview2::EVENT_WEB_RESOURCE => {
                let uri = webview2::web_resource_uri(args);
                if uri.is_empty() {
                    return;
                }
                let Some(url) = Url::parse(&uri) else {
                    return;
                };
                if url.scheme != "http" && url.scheme != "https" {
                    return;
                }
                let top = app.tabs[index].host.as_str();
                if app.tabs[index].pending_document == uri {
                    // Top-level document: strip client hints and (when the
                    // switch is on and the target is cross-site) the referrer.
                    let plan = app.session.document_headers(&url.host, &top);
                    webview2::web_resource_shape(args, &plan);
                    return;
                }
                match subresource_policy(&mut app.session, &url, &top) {
                    SubresourcePolicy::Block(reason) => {
                        webview2::web_resource_block(args, app.env);
                        log(&format!("blocked subresource · {} · {reason:?}", url.host));
                    }
                    SubresourcePolicy::Allow(plan) => {
                        webview2::web_resource_shape(args, &plan);
                        if media_fix::is_discord_top(top) {
                            if let Some(original) = media_fix::medal_social_url(&uri) {
                                rewrite_medal_video(app.hwnd, args, original);
                            }
                        }
                    }
                }
            }
            webview2::EVENT_NAVIGATION_COMPLETED => {
                app.tabs[index].pending_document.clear();
                app.tabs[index].loading = false;
                if is_active {
                    loader_finish(app);
                }
                update_star(app);
                check::on_navigation(app, tag);
                let core = app.tabs[index].core;
                if !core.is_null() {
                    let css = app.session.cosmetic_css_for(&app.tabs[index].host);
                    if !css.is_empty() {
                        webview2::core_execute_script(core, &cosmetic_script(&css));
                    }
                    check::inject(app, core);
                }
                if is_active {
                    // A finished navigation leaves freed WebView2 working
                    // memory in the app process; move it out of RAM while
                    // the page settles instead of holding it for the session.
                    trim_own_working_set();
                }
            }
            webview2::EVENT_SOURCE_CHANGED => {
                let source = webview2::core_source(sender);
                if !source.is_empty() && source != "about:blank" {
                    app.tabs[index].set_url(source.clone());
                    bookmark_ui::refresh_tab_icons(app);
                    if is_active {
                        if !app.edit_focused {
                            show_address(app, &source);
                        }
                        update_star(app);
                    }
                    InvalidateRect(app.hwnd, ptr::null(), 1);
                }
            }
            webview2::EVENT_TITLE_CHANGED => {
                let title = webview2::core_title(sender);
                let result = check::title_result(app, &title);
                if let Some((file, payload)) = result {
                    let _ = fs::create_dir_all(app_dir());
                    let _ = fs::write(app_dir().join(file), payload);
                    PostMessageW(app.hwnd, WM_CLOSE, 0, 0);
                    return;
                }
                app.tabs[index].title = if title.is_empty() {
                    "New Tab".to_string()
                } else {
                    title
                };
                if is_active {
                    update_star(app);
                    update_window_title(app);
                }
                InvalidateRect(app.hwnd, ptr::null(), 1);
            }
            webview2::EVENT_NEW_WINDOW => {
                let uri = webview2::new_window_uri(args);
                let user_initiated = webview2::new_window_is_user_initiated(args);
                let host_blocked = Url::parse(&uri)
                    .map(|url| app.session.blocked_host(&url.host).is_some())
                    .unwrap_or(false);
                if let Some(reason) = popup_blocked(&uri, user_initiated, host_blocked) {
                    // The Edge popup blocker is off inside WebView2, so Alice
                    // applies the rule itself: script popups without a click,
                    // non-web targets and listed ad hosts never open a tab.
                    webview2::new_window_handled(args, true);
                    log(&format!(
                        "blocked popup \u{b7} {} \u{b7} {reason}",
                        popup_target_label(&uri)
                    ));
                    return;
                }
                let deferral = webview2::new_window_deferral(args);
                if deferral.is_null() {
                    // No deferral: open the address in a normal tab.
                    webview2::new_window_handled(args, true);
                    if !uri.is_empty() {
                        new_tab(app, uri, true);
                    }
                    return;
                }
                // Hold the request open while the new tab's view is created.
                // The engine then navigates that view itself, so a form POST
                // body and its cookies survive (OBS Studio needs this).
                webview2::com_add_ref(args as *mut c_void);
                log(&format!("new window · {uri}"));
                let id = new_tab_ex(
                    app,
                    uri.clone(),
                    true,
                    Some(PendingWindow {
                        args,
                        deferral,
                        uri,
                    }),
                );
                if id == 0 {
                    log("new window request could not open a tab");
                }
            }
            webview2::EVENT_FRAME_CREATED => {
                let frame = webview2::frame_created_frame(args);
                if frame.is_null() {
                    return;
                }
                let frame2 = webview2::frame_query_frame2(frame);
                if frame2.is_null() {
                    webview2::com_release(frame);
                    return;
                }
                let frame3 = webview2::frame_query_frame3(frame);
                if !frame3.is_null() {
                    webview2::frame_add_permission_requested(frame3, app_ptr, tag, on_event);
                    webview2::com_release(frame3);
                }
                webview2::frame_add_destroyed(frame, app_ptr, tag, on_event);
                app.tabs[index].frames.push(FrameEntry { frame, frame2 });
            }
            webview2::EVENT_FRAME_DESTROYED => {
                let mut at = 0usize;
                while at < app.tabs[index].frames.len() {
                    let gone = {
                        let entry = &app.tabs[index].frames[at];
                        entry.frame == sender || webview2::frame_is_destroyed(entry.frame)
                    };
                    if gone {
                        let entry = app.tabs[index].frames.remove(at);
                        webview2::com_release(entry.frame2);
                        webview2::com_release(entry.frame);
                    } else {
                        at += 1;
                    }
                }
            }
            webview2::EVENT_PERMISSION_REQUESTED => {
                let kind = webview2::permission_kind(args);
                let user_initiated = webview2::permission_user_initiated(args);
                let fake_media = std::env::var_os("ALICE_FAKE_MEDIA").is_some();
                if permission_allowed(kind, user_initiated, fake_media) {
                    // Autoplay always; microphone and camera only after a user
                    // gesture. Every other kind stays denied below.
                    webview2::permission_allow(args);
                    log(&format!("permission allowed · tab {tag} · kind {kind}"));
                } else {
                    webview2::permission_deny(args);
                    log(&format!("permission denied · tab {tag} · kind {kind}"));
                }
            }
            webview2::EVENT_ZOOM_CHANGED => {
                if !app.hwnd.is_null() {
                    PostMessageW(app.hwnd, WM_APP_ZOOM, tag, 0);
                }
            }
            webview2::EVENT_AUDIO => {
                let core = app.tabs[index].core;
                if !core.is_null() {
                    let audible = webview2::core_is_playing_audio(core);
                    let muted = webview2::core_is_muted(core);
                    let tab = &mut app.tabs[index];
                    let was_audible = tab.audible;
                    let was_muted = tab.muted;
                    if let Some(value) = audible {
                        tab.audible = value;
                    }
                    if let Some(value) = muted {
                        tab.muted = value;
                    }
                    // Duplicate audio events arrive in bursts; log only when
                    // the state the UI and idle governor use really changes.
                    if tab.audible != was_audible || tab.muted != was_muted {
                        log(&format!(
                            "tab {} audio audible={} muted={}",
                            tab.id, tab.audible, tab.muted
                        ));
                        InvalidateRect(app.hwnd, ptr::null(), 0);
                    }
                }
            }
            webview2::EVENT_ACCELERATOR_KEY => {
                let kind = webview2::accelerator_key_kind(args);
                if kind == 0 || kind == 2 {
                    let key = webview2::accelerator_key(args) as i32;
                    if handle_shortcut(app, key, true, webview2::accelerator_key_repeat(args)) {
                        webview2::accelerator_handled(args, true);
                    }
                }
            }
            webview2::EVENT_FULLSCREEN => {
                // The page entered or left HTML fullscreen (a video player's
                // fullscreen button): match the window to it. A background
                // tab never takes the window fullscreen.
                if is_active {
                    let wants = webview2::core_contains_fullscreen(app.tabs[index].core);
                    if wants && !app.fullscreen {
                        enter_fullscreen(app, true);
                    } else if !wants && app.fullscreen && app.fullscreen_from_page {
                        exit_fullscreen(app, false);
                    }
                }
            }
            webview2::EVENT_EXTERNAL_URI => {
                // Cancel the engine launch and its blocking "open this app?"
                // prompt in every case. A Roblox Play link from a roblox.com
                // page starts the user's Roblox launcher directly; every other
                // scheme and origin is blocked.
                let request = webview2::external_uri_request(args);
                webview2::external_uri_cancel(args);
                if external_app::roblox_launch(&request.uri, &request.origin) {
                    if open_external_app(&request.uri) {
                        log(&format!(
                            "launched external app · {} · from {} · user={}",
                            request.uri, request.origin, request.user_initiated
                        ));
                    } else {
                        log(&format!("external app launch failed · {}", request.uri));
                    }
                } else {
                    log(&format!(
                        "blocked external app · {} · from {}",
                        request.uri, request.origin
                    ));
                }
            }
            _ => {}
        }
    }
}

/// Why a NewWindowRequested must be dropped instead of opening a tab. The
/// Edge popup blocker is off in WebView2, so Alice applies the rule itself:
/// a request without a user gesture, a non-web target or a listed ad host is
/// blocked; a clicked link or form (including the OBS Studio download POST)
/// passes.
fn popup_blocked(uri: &str, user_initiated: bool, host_blocked: bool) -> Option<&'static str> {
    if !user_initiated {
        return Some("no user gesture");
    }
    if uri.is_empty() || uri == "about:blank" {
        return None;
    }
    let Some(url) = Url::parse(uri) else {
        return Some("invalid target");
    };
    if url.scheme != "http" && url.scheme != "https" {
        return Some("unsupported scheme");
    }
    if host_blocked {
        return Some("listed host");
    }
    None
}

/// Short, query-free target shown in the popup log line.
fn popup_target_label(uri: &str) -> String {
    if uri.is_empty() {
        return "about:blank".to_string();
    }
    let base = uri.split(['?', '#']).next().unwrap_or(uri);
    if base.chars().count() <= 90 {
        base.to_string()
    } else {
        let mut out: String = base.chars().take(89).collect();
        out.push('\u{2026}');
        out
    }
}

enum NavPolicy {
    Allow,
    Rewrite(String),
    Block { host: String, reason: BlockReason },
}

fn top_level_policy(session: &mut Session, uri: &str) -> NavPolicy {
    let Some(url) = Url::parse(uri) else {
        return NavPolicy::Allow;
    };
    if url.scheme != "http" && url.scheme != "https" {
        return NavPolicy::Allow;
    }
    let decision = session.intercept(&url, ResourceType::Document, None);
    if let Verdict::Block(reason) = decision.verdict {
        return NavPolicy::Block {
            host: url.host.to_string(),
            reason,
        };
    }
    session.set_top_level(&decision.url.host);
    let destination = decision.url.to_string();
    if destination == uri {
        NavPolicy::Allow
    } else {
        NavPolicy::Rewrite(destination)
    }
}

enum SubresourcePolicy {
    Allow(HeaderPlan),
    Block(BlockReason),
}

fn subresource_policy(session: &mut Session, url: &Url, top_level: &str) -> SubresourcePolicy {
    // The session already tracks the top-level site from navigation; the
    // initiator argument carries the same value for referral and partition
    // decisions without copying it on every subresource request. `decide`
    // skips the URL rewrites this caller cannot apply anyway.
    match session.decide(url, ResourceType::Other, Some(top_level)) {
        (Verdict::Block(reason), _) => SubresourcePolicy::Block(reason),
        (Verdict::Allow, headers) => SubresourcePolicy::Allow(headers),
    }
}

fn host_of(uri: &str) -> String {
    Url::parse(uri)
        .map(|url| url.host.to_string())
        .unwrap_or_else(|| uri.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::pages::MEDIA_GUARD_SCRIPT;
    use alice_core::header_plan;

    #[test]
    fn popups_need_a_user_gesture_and_a_clean_web_target() {
        assert_eq!(
            popup_blocked("https://ads.example/x", false, false),
            Some("no user gesture")
        );
        assert_eq!(popup_blocked("about:blank", false, true), Some("no user gesture"));
        assert_eq!(popup_blocked("about:blank", true, false), None);
        assert_eq!(popup_blocked("", true, false), None);
        assert_eq!(popup_blocked("https://news.example/a", true, false), None);
        assert_eq!(
            popup_blocked("https://ads.example/x", true, true),
            Some("listed host")
        );
        assert!(popup_blocked("javascript:alert(1)", true, false).is_some());
        assert!(popup_blocked("file:///C:/secret.txt", true, false).is_some());
        assert!(popup_blocked("ftp://example.com/x", true, false).is_some());
        assert!(popup_blocked("not a url", true, false).is_some());
        assert_eq!(popup_target_label(""), "about:blank");
        assert_eq!(
            popup_target_label("https://ads.example/x?pb=verylong&pbc=2#frag"),
            "https://ads.example/x"
        );
        let long = format!("https://ads.example/{}", "a".repeat(140));
        let label = popup_target_label(&long);
        assert_eq!(label.chars().count(), 90);
        assert!(label.ends_with('\u{2026}'));
    }

    #[test]
    fn engine_arguments_keep_iframes_in_process_for_filtering() {
        assert!(webview2::ENGINE_ARGUMENTS.contains("--disable-site-isolation-trials"));
        assert!(webview2::ENGINE_ARGUMENTS.contains("--disable-background-networking"));
    }

    #[test]
    fn download_target_uses_native_separators() {
        assert_eq!(
            native_path_text(std::path::Path::new("C:/Users/x/dl/file.bin")),
            "C:\\Users\\x\\dl\\file.bin"
        );
        assert_eq!(
            native_path_text(std::path::Path::new("C:\\Users\\x\\dl\\file.bin")),
            "C:\\Users\\x\\dl\\file.bin"
        );
    }

    #[test]
    fn ad_guard_blocks_popups_and_removes_adblock_walls() {
        for needle in [
            "userActivation",
            "insidePlayer",
            "actionable",
            "BlockAdBlock",
            "FuckAdBlock",
            "anti-adblock",
            "continue with ad",
            "MutationObserver",
            "overflow",
            "looksOverlay",
            "guarded",
            "watched",
            "scheduleFrames",
            "are you 18",
        ] {
            assert!(YOUTUBE_AD_SCRIPT.contains(needle), "missing {needle}");
        }
    }

    #[test]
    fn cinema_mode_button_opens_real_fullscreen() {
        let guard = page_guard_script();
        for needle in [
            "episode-cinema",
            "cinema-toggle",
            "player-iframe",
            "requestFullscreen",
            "exitFullscreen",
            "fullscreenchange",
            "episodeCinema",
            "userActivation",
        ] {
            assert!(guard.contains(needle), "missing {needle}");
        }
    }

    fn blocked(policy: SubresourcePolicy) -> Option<BlockReason> {
        match policy {
            SubresourcePolicy::Block(reason) => Some(reason),
            SubresourcePolicy::Allow(_) => None,
        }
    }

    #[test]
    fn native_policy_blocks_ad_tracker_and_telemetry_subresources() {
        let mut session = Session::new(Settings::strict());
        for uri in [
            "https://securepubads.g.doubleclick.net/tag/js/gpt.js",
            "https://www.google-analytics.com/collect?v=1",
            "https://incoming.telemetry.mozilla.org/x",
        ] {
            let url = Url::parse(uri).unwrap();
            let reason = blocked(subresource_policy(&mut session, &url, "news.example"));
            assert!(reason.is_some(), "expected native policy to block {uri}");
        }
        let clean = Url::parse("https://cdn.example.net/app.js").unwrap();
        assert!(blocked(subresource_policy(&mut session, &clean, "news.example")).is_none());
    }

    #[test]
    fn native_policy_shapes_subresource_headers() {
        let mut session = Session::new(Settings::strict());
        let same = Url::parse("https://cdn.news.example/app.js").unwrap();
        let SubresourcePolicy::Allow(same_plan) =
            subresource_policy(&mut session, &same, "news.example")
        else {
            panic!("same-site subresource must be allowed");
        };
        assert_eq!(same_plan.set, header_plan(false).set);
        assert!(same_plan.remove.contains(&"sec-ch-ua"));
        assert!(!same_plan.remove.contains(&"referer"));

        let cross = Url::parse("https://cdn.other.test/app.js").unwrap();
        let SubresourcePolicy::Allow(cross_plan) =
            subresource_policy(&mut session, &cross, "news.example")
        else {
            panic!("clean cross-site subresource must be allowed");
        };
        assert!(cross_plan.remove.contains(&"referer"));
        assert!(cross_plan.remove.contains(&"sec-ch-prefers-color-scheme"));
    }

    #[test]
    fn new_tab_form_uses_only_duckduckgo_and_leaves_focus_to_the_top_bar() {
        let html = new_tab_html(engine("ddg"));
        assert!(html.contains("action=\"https://duckduckgo.com/\""));
        assert!(html.contains("name=\"q\""));
        assert!(!html.contains("private search"));
        assert!(!html.contains("Nothing between you and the page"));
        assert!(!html.contains("autofocus"));
        assert!(!html.contains("input.focus()"));
        assert!(!html.contains("focusSearch"));
        assert!(!html.contains("search.brave.com"));
        assert!(!html.contains("startpage.com"));
        assert!(!html.contains("google.com"));
        assert!(!html.contains("bing.com"));
        assert!(!html.contains("<b>"));
        assert!(html.contains("Search or enter address"));
        assert!(html.contains("<span class=\"wordmark\">Alice</span>"));
        assert!(!html.contains("Alice Browser"));
        assert!(!html.contains("class=\"links\""));
        assert!(!html.contains("https://github.com/fuvji/alice\""));
    }

    #[test]
    fn bookmark_addresses_are_normalized_for_editing() {
        assert_eq!(
            bookmark_ui::normalize_bookmark_url("example.com/docs"),
            Some("https://example.com/docs".to_string())
        );
        assert_eq!(
            bookmark_ui::normalize_bookmark_url("  https://example.com/a  ").as_deref(),
            Some("https://example.com/a")
        );
        assert_eq!(bookmark_ui::normalize_bookmark_url("two words"), None);
        assert_eq!(bookmark_ui::normalize_bookmark_url("javascript:alert(1)"), None);
        assert_eq!(bookmark_ui::normalize_bookmark_url(""), None);
        let _ = resolve("example.com");
    }

    #[test]
    fn bookmark_dialog_position_stays_inside_the_work_area() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1050,
        };
        for (x, y) in [(1900, 40), (0, 0), (10, 1040), (960, 200), (85, 110)] {
            let (left, top) = bookmark_ui::dialog_position(&work, 470, 218, x, y);
            assert!(
                left >= work.left && left + 470 <= work.right,
                "left {left} for click {x},{y}"
            );
            assert!(
                top >= work.top && top + 218 <= work.bottom,
                "top {top} for click {x},{y}"
            );
        }
    }

    #[test]
    fn idle_policy_rests_aggressively_without_spinning() {
        assert_eq!(SLEEP_FOREGROUND_MS, 8_000);
        assert_eq!(SLEEP_BACKGROUND_MS, 0);
        assert_eq!(FAST_TICK_MS, 250);
        assert_eq!(IDLE_TICK_MS, 1_000);
        assert_eq!(MODERATE_TICK_MS, 1_000);
        assert_eq!(REST_TICK_MS, 2_000);
        assert!(FAST_TICK_MS < IDLE_TICK_MS && IDLE_TICK_MS <= MODERATE_TICK_MS);
        assert!(REST_TICK_MS > IDLE_TICK_MS);
        // A quiet foreground window and moderate idle tick at 1 Hz, full rest
        // at one tick per 2 s, and transitions or probes use the 4 Hz pace.
        assert_eq!(idle_interval_ms(false, false, false), 1_000);
        assert_eq!(idle_interval_ms(false, true, false), 1_000);
        assert_eq!(idle_interval_ms(true, false, false), 2_000);
        assert_eq!(idle_interval_ms(false, false, true), 250);
        assert_eq!(idle_interval_ms(false, true, true), 1_000);
        assert_eq!(idle_interval_ms(true, false, true), 2_000);
        // Efficiency mode is always on; full rest also ignores timer
        // resolution.
        assert_eq!(
            Energy::Awake.flags(),
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED
        );
        assert_eq!(
            Energy::Moderate.flags(),
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED
        );
        assert_eq!(
            Energy::Rest.flags(),
            PROCESS_POWER_THROTTLING_EXECUTION_SPEED
                | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION
        );
        assert_ne!(Energy::Moderate, Energy::Rest);
    }

    #[test]
    fn idle_policy_sleeps_hidden_tabs_sooner_in_the_background() {
        assert!(sleep_threshold_ms(true) < sleep_threshold_ms(false));
        assert!(is_background(true, true));
        assert!(is_background(false, false));
        assert!(!is_background(false, true));
    }

    fn test_tab(id: usize, suspended: bool, sleep_since: Option<u64>) -> Tab {
        Tab {
            id,
            controller: ptr::null_mut(),
            core: ptr::null_mut(),
            pending_window: None,
            title: String::new(),
            url: String::new(),
            host: String::new(),
            pending_document: String::new(),
            last_active: 0,
            suspended,
            suspend_pending: false,
            memory_low: false,
            sleep_since,
            discarded: false,
            rebuilding: false,
            loading: false,
            audible: false,
            muted: false,
            media_capture: false,
            media_playing: false,
            media_hold_until: 0,
            websocket_live: false,
            media_probe_pending: false,
            media_probe_at: 0,
            media_probe_gen: 0,
            frames: Vec::new(),
            media_probe_results: 0,
            media_probe_expected: 0,
            media_probe_count: 0,
            media_probe_playing: 0,
            media_probe_live: 0,
            zoom: TabZoom::new(1.0),
            ad_script_id: String::new(),
            ad_script_gen: 0,
            ad_reload_pending: false,
            navigate_pending: false,
            media_script_pending: false,
            ad_script_pending: false,
        }
    }

    #[test]
    fn youtube_hosts_recognized_for_ad_script_toggle() {
        for host in [
            "youtube.com",
            "www.youtube.com",
            "m.youtube.com",
            "music.youtube.com",
            "www.youtube-nocookie.com",
        ] {
            assert!(is_youtube_host(host), "expected YouTube host: {host}");
        }
        for host in ["notyoutube.com", "youtu.be", "example.com", ""] {
            assert!(!is_youtube_host(host), "expected non-YouTube host: {host}");
        }
    }

    #[test]
    fn youtube_ad_script_targets_youtube_and_removes_ad_keys() {
        for needle in [
            "youtube\\.com",
            "youtube-nocookie",
            "adPlacements",
            "playerAds",
            "adSlots",
            "adBreakHeartbeatParams",
            "ytInitialPlayerResponse",
            "XMLHttpRequest",
            "window.fetch",
        ] {
            assert!(YOUTUBE_AD_SCRIPT.contains(needle), "missing {needle}");
        }
    }

    #[test]
    fn media_tabs_are_never_treated_as_quiet() {
        let tab = test_tab(1, false, None);
        assert!(!tab.audible && !tab.media_capture);
        assert!(MEDIA_PROBE_MS >= 1_000 && MEDIA_PROBE_MS <= 3_000);
        assert!(MEDIA_PROBE_STALE_MS < MEDIA_PROBE_MS);
        assert!(MEDIA_PROBE_SETTLE_MS >= 250 && MEDIA_PROBE_SETTLE_MS <= 1_500);
        assert!(MEDIA_PROBE_SCRIPT.contains("__aliceCaptureActive"));
        assert!(MEDIA_PROBE_SCRIPT.contains("__aliceMediaPlaying"));
        for needle in [
            "getUserMedia",
            "getDisplayMedia",
            "readyState",
            "Reflect.construct",
            "!el.loop",
            "__aliceCaptureActive",
            "__aliceMediaPlaying",
            "Object.defineProperty",
            "configurable: false",
            "writable: false",
            "MediaDevices",
            "MediaStreamTrack",
            "Reflect.apply",
        ] {
            assert!(MEDIA_GUARD_SCRIPT.contains(needle), "missing {needle}");
        }
    }

    #[test]
    fn stale_probe_keeps_answers_already_received() {
        let mut tab = test_tab(1, false, None);
        tab.media_probe_pending = true;
        tab.media_probe_at = 100;
        tab.media_probe_count = 1;
        finalize_stale_media_probe(&mut tab, 100 + MEDIA_PROBE_STALE_MS - 1);
        assert!(tab.media_probe_pending);
        assert!(!tab.media_capture);
        finalize_stale_media_probe(&mut tab, 100 + MEDIA_PROBE_STALE_MS);
        assert!(!tab.media_probe_pending);
        assert!(tab.media_capture);

        let mut quiet = test_tab(2, false, None);
        quiet.media_probe_pending = true;
        quiet.media_probe_at = 100;
        finalize_stale_media_probe(&mut quiet, 100 + MEDIA_PROBE_STALE_MS);
        assert!(!quiet.media_probe_pending);
        assert!(!quiet.media_capture);
    }

    #[test]
    fn playing_media_holds_only_the_active_tab_but_calls_hold_from_any_tab() {
        let now = 100_000;
        let mut video = test_tab(1, false, None);
        video.controller = 1 as *mut c_void;
        video.media_playing = true;
        assert!(tab_holds_media(&video, true, now));
        assert!(!tab_holds_media(&video, false, now));

        // A connected call or live capture (media_capture) holds from a
        // hidden tab too, and audible tabs hold everywhere.
        let mut call = test_tab(2, false, None);
        call.controller = 1 as *mut c_void;
        call.media_capture = true;
        assert!(tab_holds_media(&call, false, now));
        let mut music = test_tab(3, false, None);
        music.controller = 1 as *mut c_void;
        music.audible = true;
        assert!(tab_holds_media(&music, false, now));

        // A released view holds nothing until it is rebuilt.
        let mut released = test_tab(4, false, None);
        released.media_playing = true;
        released.media_capture = true;
        assert!(!tab_holds_media(&released, true, now));
    }

    #[test]
    fn media_end_grace_keeps_a_stopped_player_held_for_the_loop() {
        // A hidden music tab that just went quiet stays held for the grace
        // window, so a looping or auto-advancing player is not slept before
        // its next track starts.
        let now = 200_000;
        let mut tab = test_tab(1, false, None);
        tab.controller = 1 as *mut c_void;
        tab.audible = true;
        refresh_media_hold(&mut tab, true, now);
        assert_eq!(tab.media_hold_until, now + MEDIA_END_GRACE_MS);
        tab.audible = false;
        assert!(tab_holds_media(&tab, false, now + 500));
        assert!(tab_holds_media(&tab, false, now + MEDIA_END_GRACE_MS - 1));
        assert!(!tab_holds_media(&tab, false, now + MEDIA_END_GRACE_MS));
        // Media playing again re-arms the grace from that tick.
        tab.media_playing = true;
        refresh_media_hold(&mut tab, true, now + 4_000);
        tab.media_playing = false;
        assert_eq!(tab.media_hold_until, now + 4_000 + MEDIA_END_GRACE_MS);
        assert!(tab_holds_media(&tab, false, now + MEDIA_END_GRACE_MS + 100));
        // A tab with no live media gets no grace.
        let mut idle = test_tab(2, false, None);
        idle.controller = 1 as *mut c_void;
        refresh_media_hold(&mut idle, true, now);
        assert_eq!(idle.media_hold_until, 0);
        assert!(!tab_holds_media(&idle, true, now));
        // The grace covers the active muted-video case too (probe state).
        let mut muted = test_tab(3, false, None);
        muted.controller = 1 as *mut c_void;
        muted.media_playing = true;
        refresh_media_hold(&mut muted, true, now);
        muted.media_playing = false;
        assert!(tab_holds_media(&muted, true, now + 1_000));
        assert!(!tab_holds_media(&muted, true, now + MEDIA_END_GRACE_MS));
        assert!(MEDIA_END_GRACE_MS >= 5_000 && MEDIA_END_GRACE_MS <= 15_000);
    }

    #[test]
    fn embedded_loader_unpacks_to_the_shipped_dll() {
        let raw = unpack_loader(LOADER_PACKED, LOADER_LEN);
        let shipped: &[u8] = include_bytes!("../../../runtime/WebView2Loader.dll");
        assert_eq!(shipped.len(), LOADER_LEN);
        assert_eq!(raw.len(), LOADER_LEN);
        assert!(raw == shipped, "embedded loader differs from the shipped DLL");
    }

    #[test]
    fn caches_are_erased_but_cookies_and_storage_stay() {
        let dir = std::env::temp_dir().join(format!("alice-cache-purge-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let profile = dir.join("WebView2").join("EBWebView");
        let cookie = profile.join("Default").join("Network").join("Cookies");
        let storage = profile.join("Default").join("Local Storage").join("state");
        let cache = profile
            .join("Default")
            .join("Cache")
            .join("Cache_Data")
            .join("data_0");
        let gpu = profile.join("GPUPersistentCache").join("DawnGraphiteCache").join("x");
        let shader = profile.join("Default").join("GPUCache").join("index");
        let top = profile.join("ShaderCache").join("data");
        for file in [&cookie, &storage, &cache, &gpu, &shader, &top] {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"x").unwrap();
        }
        let keep = profile.join("Default").join("Preferences");
        fs::write(&keep, b"x").unwrap();
        purge_cache_dirs(&profile);
        assert!(!cache.exists());
        assert!(!gpu.exists());
        assert!(!shader.exists());
        assert!(!top.exists());
        assert!(cookie.exists());
        assert!(storage.exists());
        assert!(keep.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fullscreen_opt_out_keeps_other_layer_flags() {
        assert_eq!(
            layer_value_with_flag("").as_deref(),
            Some("~ DISABLEDXMAXIMIZEDWINDOWEDMODE")
        );
        assert_eq!(
            layer_value_with_flag("~ RUNASADMIN").as_deref(),
            Some("~ RUNASADMIN DISABLEDXMAXIMIZEDWINDOWEDMODE")
        );
        assert_eq!(
            layer_value_with_flag("DISABLEDXMAXIMIZEDWINDOWEDMODE").as_deref(),
            Some("~ DISABLEDXMAXIMIZEDWINDOWEDMODE")
        );
        assert_eq!(
            layer_value_with_flag("~ DISABLEDXMAXIMIZEDWINDOWEDMODE RUNASADMIN"),
            None
        );
        assert_eq!(
            layer_value_with_flag("~ HIGHDPIAWARE").as_deref(),
            Some("~ HIGHDPIAWARE DISABLEDXMAXIMIZEDWINDOWEDMODE")
        );
    }

    #[test]
    fn fullscreen_style_is_a_borderless_popup_and_restores_cleanly() {
        let style = (WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_VISIBLE) as isize;
        let full = fullscreen_style(style);
        assert_ne!(full & WS_POPUP as isize, 0);
        assert_ne!(full & WS_VISIBLE as isize, 0);
        assert_eq!(full & WS_OVERLAPPEDWINDOW as isize, 0);
        assert_eq!(full & WS_BORDER as isize, 0);
        assert_ne!(full & WS_CLIPCHILDREN as isize, 0);
        // A maximized window drops the maximize bit while fullscreen; the
        // saved style (with the bit) is put back on exit.
        let zoomed = style | WS_MAXIMIZE as isize;
        let full = fullscreen_style(zoomed);
        assert_eq!(full & WS_MAXIMIZE as isize, 0);
        assert_eq!(full & WS_MINIMIZE as isize, 0);
        assert_ne!(zoomed & WS_MAXIMIZE as isize, 0);
        let exstyle = (WS_EX_CLIENTEDGE | WS_EX_DLGMODALFRAME | WS_EX_TOOLWINDOW) as isize;
        let ex = fullscreen_exstyle(exstyle);
        assert_eq!(ex & (WS_EX_CLIENTEDGE | WS_EX_DLGMODALFRAME) as isize, 0);
        assert_ne!(ex & WS_EX_TOOLWINDOW as isize, 0);
        assert!(EXIT_FULLSCREEN_SCRIPT.contains("exitFullscreen"));
    }

    #[test]
    fn downloads_are_released_only_after_their_own_tab_finishes() {
        let entry = |id: usize, tab: usize, active: bool| {
            DownloadEntry::new(id, format!("file-{id}.bin"), String::new(), tab, active, 0)
        };
        let list = vec![entry(1, 7, true), entry(2, 8, false)];
        assert!(downloads_active_in_tab(&list, 7));
        assert!(!downloads_active_in_tab(&list, 8));
        let done = vec![entry(1, 7, false)];
        assert!(!downloads_active_in_tab(&done, 7));
    }

    #[test]
    fn download_formatting_covers_bytes_speed_and_eta() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(1048576), "1.0 MB");
        assert_eq!(format_bytes(15_000_000), "14.3 MB");
        assert_eq!(format_speed(0.0), "0 B/s");
        assert_eq!(format_speed(2_500_000.0), "2.4 MB/s");
        assert_eq!(format_eta(0), "almost done");
        assert_eq!(format_eta(45), "45 s left");
        assert_eq!(format_eta(125), "2 min 5 s left");
        assert_eq!(format_eta(7200), "2 h 0 min left");
    }

    #[test]
    fn download_speed_smoothing_stall_and_overall_progress() {
        let mut entry = DownloadEntry::new(1, "file.bin".to_string(), "file.bin".to_string(), 0, true, 1000);
        download_apply_bytes(&mut entry, 1000, 10000, 1000);
        assert_eq!(entry.speed_bps, 0.0);
        download_apply_bytes(&mut entry, 11000, 10000, 1200);
        assert!((entry.speed_bps - 50000.0).abs() < 0.01, "{}", entry.speed_bps);
        assert_eq!(entry.percent(), Some(100));
        let mut entry = DownloadEntry::new(2, "file.bin".to_string(), "file.bin".to_string(), 0, true, 1000);
        download_apply_bytes(&mut entry, 8000, 100000, 1000);
        download_apply_bytes(&mut entry, 28000, 100000, 1200);
        let first = entry.speed_bps;
        assert!((first - 100000.0).abs() < 0.01, "{first}");
        download_apply_bytes(&mut entry, 48000, 100000, 1400);
        let smoothed = entry.speed_bps;
        assert!((smoothed - first).abs() < 0.01, "{smoothed}");
        assert_eq!(download_eta_secs(&entry, 1400), Some(1));
        assert!(!download_is_stalled(&entry, 5399));
        download_apply_bytes(&mut entry, 48000, 100000, 5400);
        assert!(download_is_stalled(&entry, 5400));
        assert_eq!(download_speed_at(&entry, 5400), 0.0);
        assert_eq!(download_eta_secs(&entry, 5400), None);
        entry.paused = true;
        assert!(!download_is_stalled(&entry, 6000));

        let mut a = DownloadEntry::new(3, "a".to_string(), "a".to_string(), 0, true, 0);
        a.total = 100;
        a.received = 25;
        let mut b = DownloadEntry::new(4, "b".to_string(), "b".to_string(), 0, true, 0);
        b.total = 200;
        b.received = 75;
        let (fraction, paused) = download_overall_progress(&[a.clone(), b.clone()]);
        assert!((fraction.unwrap() - (100.0 / 300.0)).abs() < 0.0001);
        assert!(!paused);
        let mut unknown = b.clone();
        unknown.total = 0;
        assert_eq!(download_overall_progress(&[a.clone(), unknown]).0, None);
        a.paused = true;
        b.paused = true;
        let (_, paused) = download_overall_progress(&[a, b]);
        assert!(paused);
        assert_eq!(download_overall_progress(&[]).0, None);
    }

    #[test]
    fn background_rest_waits_for_a_probe_after_transition() {
        let mut tab = test_tab(1, false, None);
        tab.controller = 1 as *mut c_void;
        tab.core = 1 as *mut c_void;
        tab.url = "https://example.test/".to_string();
        let cutoff = 500 + MEDIA_PROBE_SETTLE_MS;
        tab.media_probe_at = cutoff;
        assert!(tab_needs_fresh_background_probe(&tab, 500));
        tab.media_probe_at = cutoff + 1;
        assert!(!tab_needs_fresh_background_probe(&tab, 500));
        tab.suspended = true;
        tab.media_probe_at = 0;
        assert!(!tab_needs_fresh_background_probe(&tab, 500));
        tab.suspended = false;
        tab.url = "alice:settings".to_string();
        assert!(!tab_needs_fresh_background_probe(&tab, 500));
    }

    #[test]
    fn bookmark_dialog_reads_notification_from_wparam() {
        assert_eq!(bookmark_ui::command_parts(1usize), (1, BN_CLICKED));
        assert_eq!(bookmark_ui::command_parts(2 | (BN_CLICKED as usize) << 16), (2, BN_CLICKED));
        assert_eq!(bookmark_ui::command_parts(7 | (5usize << 16)), (7, 5));
    }

    #[test]
    fn permissions_require_a_user_gesture_for_capture() {
        use webview2::{PERMISSION_AUTOPLAY, PERMISSION_CAMERA, PERMISSION_MICROPHONE};
        assert!(!permission_allowed(PERMISSION_MICROPHONE, false, false));
        assert!(permission_allowed(PERMISSION_MICROPHONE, true, false));
        assert!(!permission_allowed(PERMISSION_CAMERA, false, false));
        assert!(permission_allowed(PERMISSION_CAMERA, true, false));
        assert!(permission_allowed(PERMISSION_AUTOPLAY, false, false));
        assert!(permission_allowed(PERMISSION_MICROPHONE, false, true));
        assert!(!permission_allowed(3, true, true)); // geolocation
    }

    #[test]
    fn idle_policy_releases_long_hidden_tabs_after_they_sleep() {
        assert!(RELEASE_AFTER_MS > SLEEP_FOREGROUND_MS);
        assert!(!should_release(RELEASE_AFTER_MS - 1, Some(0)));
        assert!(!should_release(RELEASE_AFTER_MS, None));
        assert!(!should_release(RELEASE_AFTER_MS, Some(1)));
        assert!(should_release(RELEASE_AFTER_MS, Some(0)));
        assert_eq!(RELEASE_AFTER_MS, 30_000);
    }

    #[test]
    fn idle_policy_resets_hidden_sleep_clock_on_wake_from_rest() {
        let mut tabs = vec![
            test_tab(1, true, Some(10)),
            test_tab(2, true, Some(12)),
            test_tab(3, false, None),
        ];
        reset_hidden_sleeps(&mut tabs, Some(0), 500);
        assert_eq!(tabs[0].sleep_since, None);
        assert_eq!(tabs[1].sleep_since, Some(500));
        assert_eq!(tabs[2].sleep_since, None);
        assert!(!should_release(30_499, tabs[1].sleep_since));
        assert!(should_release(30_500, tabs[1].sleep_since));
    }

    #[test]
    fn native_policy_rewrites_clicked_links_before_webview2_sees_them() {
        let mut session = Session::new(Settings::strict());
        let policy = top_level_policy(
            &mut session,
            "http://news.example/story?utm_source=mail&fbclid=x&id=7",
        );
        match policy {
            NavPolicy::Rewrite(destination) => {
                assert_eq!(destination, "https://news.example/story?id=7");
            }
            _ => panic!("clicked link was not rewritten"),
        }
    }

    #[test]
    fn ui_type_is_thin_and_native_controls_use_pill_radii() {
        assert_eq!(UI_FONT_WEIGHT, FW_THIN);
        assert_eq!(UI_FONT_WEIGHT, 100);
        assert_eq!(FIELD_RADIUS * 2, FIELD);
        assert_eq!(TAB_RADIUS * 2, FIELD);
        assert_eq!(BOOKS, 24);
        assert!(BOOKS < FIELD);
        assert!(EDIT_BAND < FIELD);
        assert_eq!((FIELD - EDIT_BAND) % 2, 0);
        let html = new_tab_html(engine("ddg"));
        assert!(html.contains("font-weight:100"));
        assert!(html.contains("border-radius:999px"));
        assert!(!html.contains("font-weight:400"));
        assert!(!html.contains("font-weight:500"));
        assert!(!html.contains("font:400"));
        assert!(!html.contains("font:500"));
        assert!(FIND_SCRIPT.contains("font:100 13px"));
        assert!(!FIND_SCRIPT.contains("font-weight:400"));
    }

    #[test]
    fn native_policy_leaves_clean_links_alone() {
        let mut session = Session::new(Settings::strict());
        assert!(matches!(
            top_level_policy(&mut session, "https://news.example/story?id=7"),
            NavPolicy::Allow
        ));
    }

    #[test]
    fn legacy_settings_reset_erase_session_to_off() {
        let legacy = "block_ads=1\nstrip_trackers=1\nhttps_upgrade=1\nstrict_referrer=1\nephemeral=1\ncosmetic_css=1\n";
        let prefs = parse_preferences(legacy);
        assert!(!prefs.settings.ephemeral);
        assert!(prefs.settings.block_ads);
        assert!(prefs.settings.cosmetic_css);
        assert!(parse_preferences("settings_version=2\nephemeral=1\n").settings.ephemeral);
        assert!(!parse_preferences("settings_version=2\nephemeral=0\n").settings.ephemeral);
        assert!(!parse_preferences("").settings.ephemeral);
    }

    #[test]
    fn bookmarks_bar_preference_defaults_on_and_saves_off() {
        assert!(parse_preferences("").bookmarks_bar);
        assert!(parse_preferences("settings_version=2\n").bookmarks_bar);
        assert!(!parse_preferences("bookmarks_bar=0\n").bookmarks_bar);
        assert!(parse_preferences("bookmarks_bar=1\n").bookmarks_bar);
    }

    #[test]
    fn zoom_preference_defaults_to_ninety_and_rejects_bad_values() {
        assert_eq!(parse_preferences("").zoom, DEFAULT_ZOOM);
        assert_eq!(parse_preferences("zoom=1.2500\n").zoom, 1.25);
        assert_eq!(parse_preferences("zoom=0.5000\n").zoom, 0.5);
        assert_eq!(parse_preferences("zoom=0\n").zoom, DEFAULT_ZOOM);
        assert_eq!(parse_preferences("zoom=9\n").zoom, DEFAULT_ZOOM);
        assert_eq!(parse_preferences("zoom=abc\n").zoom, DEFAULT_ZOOM);
        assert_eq!(parse_preferences("zoom=NaN\n").zoom, DEFAULT_ZOOM);
        assert_eq!(sanitize_zoom(f64::INFINITY), DEFAULT_ZOOM);
    }

    #[test]
    fn page_menu_payload_decodes_percent_fields() {
        assert_eq!(percent_decode("hello%20world%7C%25"), "hello world|%");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%E2%9C%93"), "\u{2713}");
        assert_eq!(percent_decode("bad%2"), "bad%2");
        let mut parts = "a%20b|https%3A%2F%2Fexample.com%2F%3Fa%3D1%7C2||1".splitn(4, '|');
        assert_eq!(percent_decode(parts.next().unwrap()), "a b");
        assert_eq!(
            percent_decode(parts.next().unwrap()),
            "https://example.com/?a=1|2"
        );
        assert_eq!(percent_decode(parts.next().unwrap()), "");
        assert_eq!(parts.next(), Some("1"));
    }

    #[test]
    fn image_save_request_follows_alice_policy() {
        let mut session = Session::new(Settings::strict());
        // A blocked ad host is refused and never reaches the network.
        assert!(matches!(
            image_request(
                &mut session,
                "https://securepubads.g.doubleclick.net/ad.png",
                "https://news.example/",
                "news.example"
            ),
            ImageRequest::Blocked
        ));
        // Plain http is upgraded, tracking parameters are stripped, and a
        // same-site Referer is only the page origin.
        match image_request(
            &mut session,
            "http://cdn.news.example/pic.png?utm_source=mail&id=2",
            "https://news.example/story?q=1",
            "news.example",
        ) {
            ImageRequest::Fetch { url, referer } => {
                assert_eq!(url, "https://cdn.news.example/pic.png?id=2");
                assert_eq!(referer, "https://news.example");
            }
            _ => panic!("a clean image must be fetched"),
        }
        // A cross-site image gets no Referer at all.
        match image_request(
            &mut session,
            "https://img.other.test/a.png",
            "https://news.example/story",
            "news.example",
        ) {
            ImageRequest::Fetch { url, referer } => {
                assert_eq!(url, "https://img.other.test/a.png");
                assert_eq!(referer, "");
            }
            _ => panic!("a clean cross-site image must be fetched"),
        }
        // Local loopback images stay on http; data: and other schemes need no policy.
        match image_request(
            &mut session,
            "http://127.0.0.1:8787/art/pixel.png",
            "http://127.0.0.1:8787/page",
            "127.0.0.1",
        ) {
            ImageRequest::Fetch { url, referer } => {
                assert_eq!(url, "http://127.0.0.1:8787/art/pixel.png");
                assert_eq!(referer, "http://127.0.0.1:8787");
            }
            _ => panic!("a loopback image must be fetched"),
        }
        assert!(matches!(
            image_request(&mut session, "data:image/png;base64,aGVsbG8=", "", ""),
            ImageRequest::Data
        ));
        assert!(matches!(
            image_request(&mut session, "javascript:alert(1)", "", ""),
            ImageRequest::Other
        ));
    }

    #[test]
    fn page_menu_offers_save_image_for_images() {
        let rows = |selection: &str, link: &str, image: &str| -> Vec<(usize, String)> {
            page_menu_rows(selection, link, image, false, true, true, true)
                .iter()
                .flatten()
                .map(|row| (row.id, row.label.clone()))
                .collect()
        };
        let plain: Vec<usize> = rows("", "", "").iter().map(|(id, _)| *id).collect();
        assert_eq!(
            plain,
            vec![
                context_menu::CMD_BACK,
                context_menu::CMD_FORWARD,
                context_menu::CMD_RELOAD
            ]
        );
        let image = rows("", "", "https://example.com/a.png");
        let labels: Vec<&str> = image.iter().map(|(_, label)| label.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "Back",
                "Forward",
                "Reload",
                "Open image in new tab",
                "Save image",
                "Set as desktop wallpaper",
                "Copy image address"
            ]
        );
        assert!(image
            .iter()
            .any(|(id, _)| *id == context_menu::CMD_SAVE_IMAGE));
        assert!(image
            .iter()
            .any(|(id, _)| *id == context_menu::CMD_SET_WALLPAPER));
        let link_and_image = rows("", "https://example.com/", "https://example.com/a.png");
        let both: Vec<&str> = link_and_image
            .iter()
            .map(|(_, label)| label.as_str())
            .collect();
        assert_eq!(
            both,
            vec![
                "Back",
                "Forward",
                "Reload",
                "Open link in new tab",
                "Copy link address",
                "Open image in new tab",
                "Save image",
                "Set as desktop wallpaper",
                "Copy image address"
            ]
        );
        let text = rows("picked words", "", "");
        assert!(text
            .iter()
            .all(|(id, _)| *id != context_menu::CMD_SAVE_IMAGE));
        assert!(text
            .iter()
            .any(|(id, label)| *id == context_menu::CMD_COPY && label == "Copy"));
    }

    #[test]
    fn page_script_recognizes_image_cards_and_background_images() {
        assert!(MEDIA_GUARD_SCRIPT.contains("node.tagName === 'INPUT' && node.type === 'image'"));
        assert!(MEDIA_GUARD_SCRIPT.contains("getComputedStyle(node).backgroundImage"));
        assert!(MEDIA_GUARD_SCRIPT.contains("tag === 'BODY' || tag === 'HTML'"));
    }

    #[test]
    fn internal_pages_render_at_full_zoom_and_metrics_round_to_pixels() {
        let mut default = TabZoom::new(DEFAULT_ZOOM);
        assert_eq!(default.show_page(true), 1.0);
        assert_eq!(default.web, DEFAULT_ZOOM);
        assert_eq!(default.show_page(true), 1.0);
        assert_eq!(default.show_page(false), DEFAULT_ZOOM);
        let mut remembered = TabZoom::new(1.25);
        assert_eq!(remembered.show_page(false), 1.25);
        assert_eq!(remembered.show_page(true), 1.25);
        assert_eq!(sc(96, 13), 13);
        assert_eq!(sc(120, 11), 14);
        assert_eq!(sc(120, 15), 19);
        assert_eq!(sc(144, 13), 20);
    }

    #[test]
    fn tab_zoom_keeps_web_zoom_on_blocked_pages_and_resets_internal_pages_to_full() {
        // Default zoom: internal pages pin 100%, the blocked page and web
        // pages keep the tab's 90% web zoom, and a released view keeps it too.
        let mut z = TabZoom::new(DEFAULT_ZOOM);
        assert_eq!(z.show_page(true), 1.0);
        assert_eq!(z.note_live(1.0), ZoomNote::Same);
        assert_eq!(z.web, DEFAULT_ZOOM);
        assert_eq!(z.show_page(false), DEFAULT_ZOOM);
        assert_eq!(z.show_page(true), 1.0);
        assert_eq!(z.reset(), 1.0);
        assert_eq!(z.web, DEFAULT_ZOOM);
        // Ctrl+wheel on an internal page becomes that page's zoom and stays
        // through an internal refresh until it is reset.
        let mut z = TabZoom::new(DEFAULT_ZOOM);
        z.show_page(true);
        assert_eq!(z.note_live(1.1), ZoomNote::User);
        assert_eq!(z.web, 1.1);
        assert_eq!(z.shown(), 1.1);
        assert_eq!(z.show_page(true), 1.1);
        assert_eq!(z.reset(), 1.0);
        assert_eq!(z.web, DEFAULT_ZOOM);
        // Zooming out on the pinned page is not undone by a refresh.
        let mut z = TabZoom::new(DEFAULT_ZOOM);
        z.show_page(true);
        z.zoom_to(DEFAULT_ZOOM);
        assert_eq!(z.show_page(true), DEFAULT_ZOOM);
        assert_eq!(z.show_page(false), DEFAULT_ZOOM);
        // A remembered zoom other than the default applies to internal pages;
        // reset returns the tab to 100% on an internal page and 90% on the web.
        let mut z = TabZoom::new(1.25);
        assert_eq!(z.show_page(true), 1.25);
        assert_eq!(z.reset(), 1.0);
        assert_eq!(z.web, DEFAULT_ZOOM);
        let mut z = TabZoom::new(1.25);
        z.show_page(false);
        assert_eq!(z.reset(), DEFAULT_ZOOM);
        assert_eq!(z.shown(), DEFAULT_ZOOM);
    }

    #[test]
    fn bookmark_tsv_keeps_empty_titles_and_round_trips() {
        let parsed = parse_bookmarks(
            "https://example.com/\tExample\nhttps://icon.example/\t\n",
        );
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].title, "Example");
        assert_eq!(parsed[1].title, "");
        assert_eq!(parsed[1].url, "https://icon.example/");
        assert_eq!(
            format_bookmarks(&parsed),
            "https://example.com/\tExample\nhttps://icon.example/\t\n"
        );
    }

    #[test]
    fn bookmark_chip_width_shrinks_with_text_and_is_compact_when_unnamed() {
        assert_eq!(bookmark_chip_width_for(0, true, 96), 26);
        assert_eq!(bookmark_chip_width_for(0, false, 96), 26);
        let short = bookmark_chip_width_for(18, true, 96);
        let medium = bookmark_chip_width_for(60, true, 96);
        let long = bookmark_chip_width_for(400, true, 96);
        assert!(short < medium && medium < long);
        assert_eq!(short, 24 + 18 + 7 + 1);
        assert_eq!(long, 208);
        assert_eq!(bookmark_chip_width_for(18, false, 96), short);
        assert_eq!(bookmark_chip_width_for(0, true, 144), 39);
    }

    #[test]
    fn bookmark_drag_reorders_chips_around_the_drop_slot() {
        let bookmarks = |names: &[&str]| -> Vec<Bookmark> {
            names
                .iter()
                .map(|name| Bookmark {
                    title: name.to_string(),
                    url: format!("https://{name}.example/"),
                })
                .collect()
        };
        let hits = vec![
            BookHit {
                index: 0,
                rect: RECT {
                    left: 14,
                    top: 39,
                    right: 60,
                    bottom: 63,
                },
            },
            BookHit {
                index: 1,
                rect: RECT {
                    left: 64,
                    top: 39,
                    right: 120,
                    bottom: 63,
                },
            },
            BookHit {
                index: 2,
                rect: RECT {
                    left: 124,
                    top: 39,
                    right: 170,
                    bottom: 63,
                },
            },
        ];
        assert_eq!(bookmark_drop_slot(&hits, 10), 0);
        assert_eq!(bookmark_drop_slot(&hits, 36), 0);
        assert_eq!(bookmark_drop_slot(&hits, 37), 1);
        assert_eq!(bookmark_drop_slot(&hits, 40), 1);
        assert_eq!(bookmark_drop_slot(&hits, 100), 2);
        assert_eq!(bookmark_drop_slot(&hits, 200), 3);
        assert_eq!(bookmark_drop_slot(&[], 50), 0);

        let titles = |list: &[Bookmark]| -> Vec<String> {
            list.iter().map(|bookmark| bookmark.title.clone()).collect()
        };
        let mut list = bookmarks(&["a", "b", "c"]);
        assert_eq!(reorder_bookmarks(&mut list, 0, 3), Some(2));
        assert_eq!(titles(&list), vec!["b", "c", "a"]);
        let mut list = bookmarks(&["a", "b", "c"]);
        assert_eq!(reorder_bookmarks(&mut list, 2, 0), Some(0));
        assert_eq!(titles(&list), vec!["c", "a", "b"]);
        assert_eq!(reorder_bookmarks(&mut list, 1, 2), None);
        assert_eq!(reorder_bookmarks(&mut list, 1, 1), None);
        assert_eq!(reorder_bookmarks(&mut list, 9, 0), None);
        let mut single = bookmarks(&["only"]);
        assert_eq!(reorder_bookmarks(&mut single, 0, 0), None);
        assert_eq!(reorder_bookmarks(&mut single, 0, 5), None);
    }

    #[test]
    fn new_tab_address_clears_stale_text_even_when_bar_stays_focused() {
        // Ctrl+T from the focused address bar used to leave the old URL text
        // selected in the bar on the New Tab.
        assert_eq!(address_display("", true), "");
        assert_eq!(address_display("", false), ADDRESS_HINT);
        assert_eq!(
            address_display("https://example.com/", true),
            "https://example.com/"
        );
        assert_eq!(
            address_display("https://example.com/", false),
            "https://example.com/"
        );
    }

    fn rects_overlap(a: &RECT, b: &RECT) -> bool {
        a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
    }

    #[test]
    fn compact_bar_embeds_star_and_places_new_tab_after_the_last_tab() {
        let layout = chrome_geometry(1184, 96, [1, 2].into_iter(), Some(0), false, false);
        assert_eq!(layout.bar.edit.right - layout.bar.edit.left, FIELD_MAX);
        assert_eq!(FIELD_MAX, 300);
        assert!(layout.bar.star.left >= layout.bar.edit.left);
        assert!(layout.bar.star.right <= layout.bar.edit.right);
        assert_eq!(layout.tabs.len(), 2);
        assert_eq!(layout.tabs[0].rect.left, layout.bar.edit.right + GAP);
        assert_eq!(layout.tabs[1].rect.left, layout.tabs[0].rect.right + GAP);
        assert_eq!(layout.new_tab.left, layout.tabs[1].rect.right + GAP);
        assert!(layout.new_tab.right < layout.bar.menu.left);
        let empty = chrome_geometry(1184, 96, std::iter::empty::<usize>(), None, false, false);
        assert_eq!(empty.bar.edit.right - empty.bar.edit.left, FIELD_MAX);
        assert_eq!(empty.new_tab.left, empty.bar.edit.right + GAP);
        assert!(empty.bar.zoom.right == empty.bar.zoom.left);
    }

    #[test]
    fn crowded_bars_cap_the_field_and_keep_the_edit_clear_of_the_star() {
        for dpi in [96u32, 120, 144, 192] {
            let cap = sc(dpi, FIELD_MAX);
            for width in [560, 800, 1184, 1400, 1600, 1920] {
                for count in 0..=16usize {
                    let ids: Vec<usize> = (1..=count).collect();
                    for (zoom, download) in [(false, false), (true, true)] {
                        let layout = chrome_geometry(
                            width,
                            dpi,
                            ids.iter().copied(),
                            Some(0),
                            zoom,
                            download,
                        );
                        let bar = &layout.bar;
                        let field = bar.edit.right - bar.edit.left;
                        assert!(
                            field <= cap,
                            "field {field} over cap {cap} at {dpi} dpi, width {width} tabs {count}"
                        );
                        let edit = edit_rect(bar, dpi);
                        assert!(
                            edit.right < bar.star.left,
                            "edit {} reaches star {} at {dpi} dpi, width {width} tabs {count}",
                            edit.right,
                            bar.star.left
                        );
                        assert!(edit.left >= bar.edit.left && edit.right <= bar.edit.right);
                        assert!(edit.top >= bar.edit.top && edit.bottom <= bar.edit.bottom);
                        assert!(bar.star.right <= bar.edit.right);
                    }
                }
            }
        }
    }

    #[test]
    fn zoom_steps_snap_to_standard_levels() {
        assert_eq!(zoom_step(1.0, 1), 1.1);
        assert_eq!(zoom_step(1.0, -1), 0.9);
        assert_eq!(zoom_step(1.1, 1), 1.25);
        assert_eq!(zoom_step(1.25, -1), 1.1);
        assert_eq!(zoom_step(1.15, 1), 1.25);
        assert_eq!(zoom_step(1.15, -1), 1.1);
        assert_eq!(zoom_step(3.0, 1), 3.0);
        assert_eq!(zoom_step(0.5, -1), 0.5);
        // WebView2 allows 25% to 500%: stepping past the standard range must
        // never reverse direction.
        assert_eq!(zoom_step(0.25, 1), 0.5);
        assert_eq!(zoom_step(0.25, -1), 0.25);
        assert_eq!(zoom_step(5.0, 1), 5.0);
        assert_eq!(zoom_step(5.0, -1), 3.0);
        assert_eq!(zoom_step(0.67, 0), DEFAULT_ZOOM);
        assert_eq!(DEFAULT_ZOOM, 0.9);
        assert_eq!(zoom_percent(DEFAULT_ZOOM), 90);
        assert_eq!(zoom_percent(0.67), 67);
        assert_eq!(zoom_percent(2.5), 250);
        assert_eq!(ZOOM_STEPS.len(), 13);
        for pair in ZOOM_STEPS.windows(2) {
            assert!(pair[0] < pair[1]);
        }
    }

    #[test]
    fn zoom_pill_is_combined_and_only_shows_while_zooming() {
        assert_eq!(ZOOM_MINUS + ZOOM_VALUE + ZOOM_PLUS + ZOOM_PAD * 2, 104);
        // The pill is hidden at the 90% default until a zoom change sets the
        // timer that shows it.
        let base = chrome_geometry(1184, 96, [1, 2].into_iter(), Some(0), false, false);
        assert_eq!(base.bar.zoom.right, base.bar.zoom.left);
        assert_eq!(
            base.bar.zoom_at(base.bar.zoom.left, base.bar.zoom.top),
            None
        );
        assert!(zoom_indicator(100, 0) == false);
        assert!(zoom_indicator(99, 100));
        assert!(!zoom_indicator(100, 100));
        assert!(ZOOM_SHOW_MS >= 1_000 && ZOOM_SHOW_MS <= 3_000);
        let shown = chrome_geometry(1184, 96, [1, 2].into_iter(), Some(0), true, false);
        assert!(shown.bar.zoom.right > shown.bar.zoom.left);
        assert_eq!(shown.bar.zoom.right, shown.bar.menu.left - GAP);
        assert!(shown.bar.zoom_minus.left >= shown.bar.zoom.left);
        assert_eq!(shown.bar.zoom_minus.right, shown.bar.zoom_value.left);
        assert_eq!(shown.bar.zoom_value.right, shown.bar.zoom_plus.left);
        assert!(shown.bar.zoom_plus.right <= shown.bar.zoom.right);
        let minus = shown.bar.zoom_minus;
        let value = shown.bar.zoom_value;
        let plus = shown.bar.zoom_plus;
        assert_eq!(
            shown
                .bar
                .zoom_at((minus.left + minus.right) / 2, (minus.top + minus.bottom) / 2),
            Some(ZoomPart::Minus)
        );
        assert_eq!(
            shown
                .bar
                .zoom_at((value.left + value.right) / 2, (value.top + value.bottom) / 2),
            Some(ZoomPart::Value)
        );
        assert_eq!(
            shown
                .bar
                .zoom_at((plus.left + plus.right) / 2, (plus.top + plus.bottom) / 2),
            Some(ZoomPart::Plus)
        );
        assert!(shown.bar.zoom.left >= shown.bar.edit.right);
        assert!(shown.new_tab.right <= shown.bar.zoom.left);
        let mut rects: Vec<RECT> = vec![
            shown.bar.zoom,
            shown.bar.edit,
            shown.bar.menu,
            shown.new_tab,
        ];
        for hit in &shown.tabs {
            rects.push(hit.rect);
        }
        for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                assert!(
                    !rects_overlap(&rects[i], &rects[j]),
                    "zoom overlaps rect {i} and {j}"
                );
            }
        }
        let narrow = chrome_geometry(300, 96, [1, 2].into_iter(), Some(0), true, false);
        assert_eq!(narrow.bar.zoom.right, narrow.bar.zoom.left);
    }

    #[test]
    fn tab_mute_button_hides_when_the_tab_is_too_narrow() {
        let narrow = RECT {
            left: 0,
            top: 4,
            right: 40,
            bottom: 32,
        };
        let hide = tab_mute_rect(&narrow, 96, FIELD, 4);
        assert_eq!(hide.right, hide.left);
        let wide = RECT {
            left: 0,
            top: 4,
            right: 120,
            bottom: 32,
        };
        let mute = tab_mute_rect(&wide, 96, FIELD, 4);
        let close = tab_close_rect(&wide, 96, FIELD, 4);
        assert!(mute.right > mute.left);
        assert!(mute.right <= close.left);
        assert!(mute.left >= wide.left);
    }

    #[test]
    fn ctrl_digit_selects_tabs_and_clamps_to_the_last_tab() {
        assert_eq!(selected_tab_index(0, 0x31), None);
        assert_eq!(selected_tab_index(3, 0x31), Some(0));
        assert_eq!(selected_tab_index(3, 0x33), Some(2));
        assert_eq!(selected_tab_index(3, 0x35), Some(2));
        assert_eq!(selected_tab_index(3, 0x39), Some(2));
        assert_eq!(selected_tab_index(12, 0x38), Some(7));
        assert_eq!(selected_tab_index(12, 0x39), Some(11));
        assert_eq!(selected_tab_index(3, 0x30), None);
        assert_eq!(selected_tab_index(3, 0x41), None);
    }

    #[test]
    fn bookmark_favicons_use_bounded_candidates_and_complete_ico_files() {
        // High-resolution Apple touch icon first, then the root favicon.
        assert_eq!(
            bookmark_ui::favicon_urls("example.com"),
            vec![
                "https://example.com/apple-touch-icon.png".to_string(),
                "https://example.com/favicon.ico".to_string(),
                "https://www.example.com/favicon.ico".to_string()
            ]
        );
        assert_eq!(
            bookmark_ui::favicon_urls("www.example.com"),
            vec![
                "https://www.example.com/apple-touch-icon.png".to_string(),
                "https://www.example.com/favicon.ico".to_string()
            ]
        );
        assert_eq!(
            bookmark_ui::favicon_urls("127.0.0.1"),
            vec![
                "https://127.0.0.1/apple-touch-icon.png".to_string(),
                "https://127.0.0.1/favicon.ico".to_string()
            ]
        );
        assert_eq!(
            bookmark_ui::favicon_urls("blog.example.com"),
            vec![
                "https://blog.example.com/apple-touch-icon.png".to_string(),
                "https://blog.example.com/favicon.ico".to_string()
            ]
        );
        assert_eq!(
            bookmark_ui::favicon_urls("example.co.uk"),
            vec![
                "https://example.co.uk/apple-touch-icon.png".to_string(),
                "https://example.co.uk/favicon.ico".to_string()
            ]
        );
        assert!(!bookmark_ui::valid_ico(b"<html></html>"));
        let mut ico = vec![0u8, 0, 1, 0, 1, 0];
        ico.extend_from_slice(&[16, 16, 0, 0, 1, 0, 32, 0, 4, 0, 0, 0, 22, 0, 0, 0]);
        assert!(!bookmark_ui::valid_ico(&ico));
        ico.extend_from_slice(&[0x89, b'P', b'N', b'G']);
        assert!(bookmark_ui::valid_ico(&ico));
        ico.pop();
        assert!(!bookmark_ui::valid_ico(&ico));
    }

    #[test]
    fn bookmark_icons_accept_png_and_page_head_links() {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        png.extend_from_slice(&[0, 0, 0, 13]);
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&64u32.to_be_bytes());
        png.extend_from_slice(&48u32.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(bookmark_ui::png_size(&png), Some((64, 48)));
        assert_eq!(bookmark_ui::png_size(b"<html></html>"), None);
        let ico = bookmark_ui::png_to_ico(&png).expect("png wraps into ico");
        assert!(bookmark_ui::valid_ico(&ico));
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 1, 0]);
        assert_eq!(&ico[6..10], &[64, 48, 0, 0]);
        assert_eq!(
            u32::from_le_bytes(ico[14..18].try_into().unwrap()) as usize,
            png.len()
        );
        assert_eq!(u32::from_le_bytes(ico[18..22].try_into().unwrap()), 22);
        assert_eq!(&ico[22..], png.as_slice());
        assert_eq!(
            bookmark_ui::icon_container(&png).map(|data| data.len()),
            Some(22 + png.len())
        );
        assert!(bookmark_ui::icon_container(b"<html></html>").is_none());
        let mut large = png.clone();
        large[16..20].copy_from_slice(&512u32.to_be_bytes());
        large[20..24].copy_from_slice(&256u32.to_be_bytes());
        let big = bookmark_ui::png_to_ico(&large).expect("256 and larger use the 0 size byte");
        assert_eq!(&big[6..10], &[0, 0, 0, 0]);

        let html = "<html><head>\
            <link href=\"https://cdn.example/icon.png\" rel=\"shortcut icon\" type=\"image/x-icon\"/>\
            <link rel=\"apple-touch-icon\" href=\"/apple.png\">\
            <link rel=\"icon\" sizes=\"32x32\" href=\"/small.png\">\
            <link rel=\"icon\" type=\"image/svg+xml\" href=\"/logo.svg\">\
            <link rel=\"mask-icon\" href=\"/mask.svg\">\
            <link rel=\"manifest\" href=\"/app/manifest.json\">\
            <link rel=\"stylesheet\" href=\"/site.css\"></head></html>";
        let (icons, manifest) = bookmark_ui::parse_icon_links(html, "discord.com");
        // Apple touch art first, then declared sizes largest first; SVG skipped.
        assert_eq!(
            icons,
            vec![
                "https://discord.com/apple.png".to_string(),
                "https://discord.com/small.png".to_string(),
                "https://cdn.example/icon.png".to_string()
            ]
        );
        assert_eq!(
            manifest.as_deref(),
            Some("https://discord.com/app/manifest.json")
        );
        assert_eq!(
            bookmark_ui::resolve_icon_url(
                "https://gemini.google.com/",
                "https://www.gstatic.com/icon.png"
            )
            .as_deref(),
            Some("https://www.gstatic.com/icon.png")
        );
        assert_eq!(
            bookmark_ui::resolve_icon_url("https://example.com/", "//cdn.example/a.png")
                .as_deref(),
            Some("https://cdn.example/a.png")
        );
        assert_eq!(
            bookmark_ui::resolve_icon_url("https://example.com/", "data:image/png;base64,AA")
                .as_deref(),
            None
        );
        let manifest_json = r#"{"short_name":"Example","icons":[{"src":"icon-192.png","sizes":"192x192"},{"src":"https://cdn.example/a.ico","sizes":"32x32"}]}"#;
        assert_eq!(
            bookmark_ui::manifest_icons(manifest_json, "https://example.com/app/manifest.json"),
            vec![
                "https://example.com/app/icon-192.png".to_string(),
                "https://cdn.example/a.ico".to_string()
            ]
        );
    }

    #[test]
    fn bookmark_hosts_are_lowercase_and_ignore_bad_input() {
        assert_eq!(
            bookmark_ui::url_host("https://WWW.YouTube.com/watch?v=1"),
            "www.youtube.com"
        );
        assert_eq!(bookmark_ui::url_host("alice:settings"), "");
        assert_eq!(bookmark_ui::url_host("file:///C:/x"), "");
        assert_eq!(bookmark_ui::url_host("not a url"), "");
        assert_eq!(bookmark_ui::url_host("https://exa mple.com/"), "");
    }

    #[test]
    fn new_bookmarks_append_at_the_right_end() {
        let mut list = vec![Bookmark {
            title: "First".to_string(),
            url: "https://first.example/".to_string(),
        }];
        add_bookmark(
            &mut list,
            "https://second.example/".to_string(),
            "Second".to_string(),
        );
        let titles: Vec<&str> = list.iter().map(|bookmark| bookmark.title.as_str()).collect();
        assert_eq!(titles, vec!["First", "Second"]);
    }

    #[test]
    fn download_names_stay_inside_the_download_folder() {
        let dir = std::env::temp_dir().join(format!("alice-download-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let first = unique_download_path(&dir, r"C:\Users\Someone\Downloads\report.pdf");
        assert_eq!(first, dir.join("report.pdf"));
        fs::write(&first, b"one").unwrap();
        let second = unique_download_path(&dir, "report.pdf");
        assert_eq!(second, dir.join("report (1).pdf"));
        fs::write(&second, b"two").unwrap();
        let third = unique_download_path(&dir, "report.pdf");
        assert_eq!(third, dir.join("report (2).pdf"));
        assert_eq!(
            unique_download_path(&dir, "../../etc/passwd"),
            dir.join("passwd")
        );
        assert_eq!(
            unique_download_path(&dir, r"..\evil\bad:name?.txt"),
            dir.join("badname.txt")
        );
        assert_eq!(unique_download_path(&dir, ""), dir.join("download"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn chat_apps_and_live_sockets_use_moderate_idle() {
        for host in [
            "discord.com",
            "www.discord.com",
            "web.whatsapp.com",
            "app.slack.com",
            "teams.microsoft.com",
            "matrix.org",
            "chat.rocket.chat",
        ] {
            assert!(is_chat_host(host), "expected chat host: {host}");
        }
        for host in ["notdiscord.com", "discord.com.evil.test", "example.com", ""] {
            assert!(!is_chat_host(host), "expected non-chat host: {host}");
        }
        let mut chat = test_tab(1, false, None);
        chat.controller = 1 as *mut c_void;
        chat.host = "discord.com".to_string();
        assert!(tab_keeps_moderate(&chat));
        let mut live = test_tab(2, false, None);
        live.controller = 1 as *mut c_void;
        live.host = "example.test".to_string();
        assert!(!tab_keeps_moderate(&live));
        live.websocket_live = true;
        assert!(tab_keeps_moderate(&live));
        live.controller = ptr::null_mut();
        assert!(!tab_keeps_moderate(&live));
        assert!(!tab_keeps_moderate(&test_tab(3, false, None)));
    }

    #[test]
    fn probe_packs_capture_playing_and_live_sockets() {
        assert!(MEDIA_PROBE_SCRIPT.contains("__aliceLiveSockets"));
        assert!(MEDIA_PROBE_SCRIPT.contains("65536"));
        assert_eq!(MEDIA_PROBE_MAX, (64 << 16) + (64 << 8) + 64);
        let count = (2u32 << 16) + (3u32 << 8) + 1;
        assert_eq!(count >> 16, 2);
        assert_eq!((count >> 8) & 0xff, 3);
        assert_eq!(count & 0xff, 1);
        assert!(MEDIA_GUARD_SCRIPT.contains("__aliceLiveSockets"));
        assert!(MEDIA_GUARD_SCRIPT.contains("WebSocket"));
        assert!(MEDIA_GUARD_SCRIPT.contains("Reflect.construct"));
        assert_eq!(REST_TICK_MS, 2_000);
        assert!(REST_TICK_MS > IDLE_TICK_MS);
    }

    #[test]
    fn compact_chrome_geometry_never_overlaps_or_escapes_the_window() {
        let scales: &[(u32, &[i32])] = &[
            (
                96,
                &[300, 360, 420, 504, 560, 640, 800, 1000, 1184, 1400, 1600],
            ),
            (120, &[560, 640, 800, 1000, 1184, 1400, 1600]),
            (144, &[560, 640, 800, 1000, 1184, 1400, 1600]),
        ];
        for &(dpi, widths) in scales {
            for &width in widths {
                for count in 0..=40usize {
                    let ids: Vec<usize> = (1..=count).collect();
                    let actives = [
                        None,
                        Some(0),
                        Some(count / 2),
                        Some(count.saturating_sub(1)),
                    ];
                    for active in actives {
                        if count == 0 && active.is_some() {
                            continue;
                        }
                        let layout = chrome_geometry(width, dpi, ids.iter().copied(), active, true, true);
                        let mut rects: Vec<(&str, RECT)> = vec![
                            ("back", layout.bar.back),
                            ("forward", layout.bar.forward),
                            ("reload", layout.bar.reload),
                            ("edit", layout.bar.edit),
                            ("download", layout.bar.download),
                            ("menu", layout.bar.menu),
                            ("new_tab", layout.new_tab),
                        ];
                        if layout.bar.zoom.right > layout.bar.zoom.left {
                            rects.push(("zoom", layout.bar.zoom));
                        }
                        for hit in &layout.tabs {
                            rects.push(("tab", hit.rect));
                        }
                        if let Some(ov) = layout.overflow {
                            rects.push(("overflow", ov.rect));
                        }
                        // The star sits inside the address field on its right.
                        assert!(
                            layout.bar.star.left >= layout.bar.edit.left
                                && layout.bar.star.right <= layout.bar.edit.right
                                && layout.bar.star.top >= layout.bar.edit.top
                                && layout.bar.star.bottom <= layout.bar.edit.bottom,
                            "star escapes field at width {width} dpi {dpi}"
                        );
                        for (name, rect) in &rects {
                            assert!(
                                rect.left >= 0 && rect.right <= width && rect.right >= rect.left,
                                "{name} out of bounds at width {width} dpi {dpi} tabs {count}: {:?}..{:?}",
                                (rect.left, rect.right),
                                (rect.top, rect.bottom)
                            );
                            assert!(
                                rect.top >= 0 && rect.bottom > rect.top,
                                "{name} bad height at width {width} dpi {dpi}: {:?}..{:?}",
                                (rect.left, rect.right),
                                (rect.top, rect.bottom)
                            );
                        }
                        for i in 0..rects.len() {
                            for j in (i + 1)..rects.len() {
                                assert!(
                                    !rects_overlap(&rects[i].1, &rects[j].1),
                                    "{} overlaps {} at width {width} dpi {dpi} tabs {count} active {active:?}",
                                    rects[i].0,
                                    rects[j].0
                                );
                            }
                        }
                        for hit in &layout.tabs {
                            if hit.close.right > hit.close.left {
                                assert!(
                                    hit.close.left >= hit.rect.left && hit.close.right <= hit.rect.right,
                                    "close escapes its tab at width {width} dpi {dpi} tabs {count}"
                                );
                                if hit.mute.right > hit.mute.left {
                                    assert!(
                                        hit.mute.left >= hit.rect.left
                                            && hit.mute.right <= hit.close.left
                                            && !rects_overlap(&hit.mute, &hit.close),
                                        "mute overlaps close at width {width} dpi {dpi} tabs {count}"
                                    );
                                }
                            }
                        }
                        if count > 0 {
                            assert!(layout.tabs.len() <= count);
                            if let Some(ov) = layout.overflow {
                                assert_eq!(layout.tabs.len() + ov.hidden, count);
                                assert!(ov.hidden > 0);
                            }
                            if let Some(index) = active {
                                if !layout.tabs.is_empty() {
                                    assert!(
                                        layout.tabs.iter().any(|hit| hit.id == ids[index]),
                                        "active tab hidden at width {width} dpi {dpi} tabs {count} active {index}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn download_button_shows_next_to_menu_and_tracks_download_state() {
        let entry = |id: usize, active: bool, checked: bool| {
            let mut entry = DownloadEntry::new(
                id,
                format!("file-{id}.bin"),
                format!("C:\\Downloads\\file-{id}.bin"),
                0,
                active,
                0,
            );
            entry.checked = checked;
            entry
        };
        assert!(!downloads_visible_in(&[]));
        assert!(!downloads_active_in(&[]));
        let active = [entry(1, true, false)];
        assert!(downloads_visible_in(&active) && downloads_active_in(&active));
        let done = [entry(1, false, false)];
        assert!(downloads_visible_in(&done) && !downloads_active_in(&done));
        let checked = [entry(1, false, true)];
        assert!(!downloads_visible_in(&checked) && !downloads_active_in(&checked));

        let hidden = chrome_geometry(1184, 96, [1, 2].into_iter(), Some(0), false, false);
        assert_eq!(hidden.bar.download.right, hidden.bar.download.left);
        let hidden_x = 1184 - PAD - BUTTON - GAP - BUTTON / 2;
        assert!(hidden.bar.tool_at(hidden_x, 18).is_none());
        let shown = chrome_geometry(1184, 96, [1, 2].into_iter(), Some(0), false, true);
        assert_eq!(shown.bar.download.right, shown.bar.menu.left - GAP);
        assert_eq!(shown.bar.download.right - shown.bar.download.left, BUTTON);
        assert_eq!(shown.bar.download.top, shown.bar.menu.top);
        assert_eq!(shown.bar.download.bottom, shown.bar.menu.bottom);
        assert!(shown.new_tab.right <= shown.bar.download.left);
        let center = (
            (shown.bar.download.left + shown.bar.download.right) / 2,
            (shown.bar.download.top + shown.bar.download.bottom) / 2,
        );
        assert!(matches!(
            shown.bar.tool_at(center.0, center.1),
            Some(Tool::Download)
        ));
        let zoomed = chrome_geometry(1184, 96, [1, 2].into_iter(), Some(0), true, true);
        if zoomed.bar.zoom.right > zoomed.bar.zoom.left {
            assert_eq!(zoomed.bar.zoom.right, zoomed.bar.download.left - GAP);
            assert!(zoomed.new_tab.right <= zoomed.bar.zoom.left);
        }
    }

    #[test]
    fn downloads_have_one_panel_ui_and_safe_auto_open_rules() {
        // The old full Downloads page is gone: the panel is the only UI.
        let pages = include_str!("app/pages.rs");
        assert!(!pages.contains("downloads_page_body"));
        assert!(!pages.contains("DOWNLOADS_PAGE_SCRIPT"));
        assert!(!pages.contains(".dl-row"));
        let panel = include_str!("app/downloads_panel.rs");
        assert!(panel.contains("No downloads yet"));
        assert!(panel.contains("\"Open when done\""));
        assert!(panel.contains("\"Always open files of this type\""));
        assert!(panel.contains("\"Copy link\""));
        assert!(panel.contains("\"Remove from list\""));
        // Auto-open rules: plain extensions only, dangerous types refused.
        assert_eq!(download_extension("notes.PDF").as_deref(), Some("pdf"));
        assert_eq!(download_extension("archive.tar.gz").as_deref(), Some("gz"));
        assert_eq!(download_extension("README"), None);
        assert_eq!(download_extension(".bashrc"), None);
        assert_eq!(download_extension("trailing."), None);
        assert_eq!(download_extension("weird.ex-tn"), None);
        for safe in [
            "notes.pdf",
            "sheet.xlsx",
            "clip.mp4",
            "photo.PNG",
            "song.mp3",
            "data.zip",
            "book.epub",
        ] {
            assert!(always_open_allowed(safe), "{safe} should be allowed");
        }
        for risky in [
            "setup.exe",
            "run.BAT",
            "script.ps1",
            "install.msi",
            "page.js",
            "trick.lnk",
            "macro.vbs",
            "script.vb",
            "job.ws",
            "job.wsc",
            "code.sct",
            "old.shb",
            "help.chm",
            "old.hlp",
            "site.crt",
            "fix.diagcab",
            "disk.iso",
            "app.msix",
            "noext",
        ] {
            assert!(!always_open_allowed(risky), "{risky} must never auto-open");
        }
        // alice:downloads matching is byte-safe and strict: only the address
        // itself or an old ?query link counts, never text with a multibyte
        // character where the prefix ends.
        assert!(is_downloads_address("alice:downloads"));
        assert!(is_downloads_address("ALICE:Downloads?open=3"));
        assert!(!is_downloads_address("alice:downloadsx"));
        assert!(!is_downloads_address("alice:downloads file"));
        assert!(!is_downloads_address("how are you 😀"));
        assert!(!is_downloads_address("alice:downloa😀"));
        // Saved types: bare lowercase extensions, deduplicated, safe only.
        assert_eq!(
            parse_open_types(".PDF\npdf\ntxt\nexe\nbat\n\n..\nlongextension1\nzip\n"),
            vec!["pdf".to_string(), "txt".to_string(), "zip".to_string()]
        );
        assert_eq!(parse_open_types(""), Vec::<String>::new());
    }

    #[test]
    fn done_download_opens_only_on_done_and_obeys_auto_open_rules() {
        // on_download_state calls done_auto_open only in the state 2 (DONE)
        // branch; state 1 (interrupted/paused) and cancel never reach it, and
        // handle_auto_open opens through open_download_entry -> shell_open ->
        // shell_execute -> ShellExecuteW("open").
        let types = vec!["pdf".to_string(), "exe".to_string()];
        // Per-download Open when done is explicit: it opens the finished file
        // whatever its type.
        assert_eq!(
            done_auto_open(true, "setup.exe", &types),
            AutoOpenChoice::OpenWhenDone
        );
        assert_eq!(
            done_auto_open(true, "notes.pdf", &[]),
            AutoOpenChoice::OpenWhenDone
        );
        // Saved type list: safe types open, dangerous types are refused.
        assert_eq!(
            done_auto_open(false, "notes.pdf", &types),
            AutoOpenChoice::AlwaysOpen
        );
        assert_eq!(
            done_auto_open(false, "setup.exe", &types),
            AutoOpenChoice::Refused
        );
        assert_eq!(done_auto_open(false, "clip.mp4", &types), AutoOpenChoice::None);
        assert_eq!(done_auto_open(false, "README", &types), AutoOpenChoice::None);
    }
}

/// Start the hidden install helper for a verified update that is waiting on
/// an installed auto-update build. Returns true when the helper started.
fn start_pending_update(app: &mut App) -> bool {
    let Some(path) = app.update_ready.take() else {
        return false;
    };
    if !app.auto_update {
        return false;
    }
    log("installing downloaded update on exit");
    update::write_log(&app_dir().join("update"), "installing update on exit");
    if update::install_and_restart(&path) {
        true
    } else {
        update::write_log(
            &app_dir().join("update"),
            "update install helper did not start on exit",
        );
        false
    }
}

/// End the process when the user closes Alice. Open files are already flushed
/// on every change. A verified update helper starts first when an update is
/// waiting. Every view and the environment are closed first so WebView2 lets
/// go of its cache files, then the cache and GPU shader cache folders are erased
/// for up to 300 ms before the process ends.
unsafe fn fast_exit() -> ! {
    if !APP.is_null() {
        let app = app();
        log("fast exit");
        start_pending_update(app);
        unsafe {
            while let Some(mut tab) = app.tabs.pop() {
                if let Some(pending) = tab.pending_window.take() {
                    finish_pending_window(pending);
                }
                if !tab.controller.is_null() {
                    webview2::controller_close(tab.controller);
                }
                if !tab.core.is_null() {
                    webview2::com_release(tab.core);
                }
                if !tab.controller.is_null() {
                    webview2::com_release(tab.controller);
                }
            }
            if !app.env.is_null() {
                webview2::com_release(app.env);
                app.env = ptr::null_mut();
            }
        }
        purge_caches_until_released(300);
    }
    unsafe { ExitProcess(0) }
}

unsafe fn shutdown() {
    if APP.is_null() {
        unsafe { PostQuitMessage(0) };
        return;
    }
    let app = app();
    app.active = usize::MAX;
    unsafe {
        while let Some(mut tab) = app.tabs.pop() {
            if let Some(pending) = tab.pending_window.take() {
                finish_pending_window(pending);
            }
            if !tab.controller.is_null() {
                webview2::controller_close(tab.controller);
            }
            if !tab.core.is_null() {
                webview2::com_release(tab.core);
            }
            if !tab.controller.is_null() {
                webview2::com_release(tab.controller);
            }
        }
        hid_chooser::shutdown(app);
        start_pending_update(app);
        if app.download_timer_on {
            KillTimer(app.hwnd, TIMER_DOWNLOAD);
            app.download_timer_on = false;
        }
        let mut operations: Vec<usize> = app
            .downloads
            .iter_mut()
            .filter_map(|entry| {
                let operation = entry.operation;
                entry.operation = 0;
                if operation != 0 {
                    Some(operation)
                } else {
                    None
                }
            })
            .collect();
        operations.extend(app.retired_ops.drain(..));
        for operation in operations {
            webview2::com_release(operation as *mut c_void);
        }
        if !app.env.is_null() {
            webview2::com_release(app.env);
            app.env = ptr::null_mut();
        }
        purge_caches();
        PostQuitMessage(0);
    }
}
