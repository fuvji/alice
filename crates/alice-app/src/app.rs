//! Alice's native window.
//!
//! This is a real browser window: Win32 owns the frame, tab strip and toolbar.
//! Every tab owns its own WebView2 controller, and only the active tab is
//! visible. No Helium, Edge or Chrome window is launched.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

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
mod menu;
mod pages;
use pages::{
    blocked_html, cosmetic_script, internal_page_html, new_tab_html, FIND_SCRIPT,
    MEDIA_GUARD_SCRIPT, YOUTUBE_AD_SCRIPT,
};

const GW_OWNER: u32 = 4;
const LOADER: &[u8] = include_bytes!("../../../runtime/WebView2Loader.dll");
const ICON: &[u8] = include_bytes!("../../../runtime/alice.ico");

// Helium Compact layout: one 36 px bar holds navigation, a capped address
// field, tabs right after the field and right-aligned actions. Controls
// follow Helium's compact constants: 28 px fields and buttons, 3 px base
// padding, thin type and pill radii.
const BAR_H: i32 = 36;
const BOOKS: i32 = 28;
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
/// Combined `− 100% +` zoom control in the toolbar.
const ZOOM_MINUS: i32 = 26;
const ZOOM_VALUE: i32 = 46;
const ZOOM_PLUS: i32 = 26;
const ZOOM_PAD: i32 = 3;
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
/// tab. Awake ticks run at 4 Hz; full rest slows to 1 Hz and trims working
/// sets once every tab confirms suspension.
const TIMER_IDLE: usize = 1;
const IDLE_TICK_MS: u32 = 250;
/// While resting, the governor runs at 1 Hz; activation and window restore
/// wake the session immediately through their messages.
const REST_TICK_MS: u32 = 1_000;
const SLEEP_FOREGROUND_MS: u64 = 8_000;
const SLEEP_BACKGROUND_MS: u64 = 0;
/// A hidden tab that stays asleep this long releases its WebView2 view and
/// renderer process. The tab keeps its title and address; selecting it builds
/// a fresh view and loads the page again.
const RELEASE_AFTER_MS: u64 = 30_000;
/// While a tab is audible or holds a microphone/camera/screen track, the
/// governor polls one page counter at this interval to learn when the call
/// or stream ends. No timer, audio or renderer state is touched.
const MEDIA_PROBE_MS: u64 = 1_500;
/// A probe with no callback after this long is ignored so a stalled renderer
/// can never block rest forever.
const MEDIA_PROBE_STALE_MS: u64 = 1_000;
const MEDIA_PROBE_SCRIPT: &str = "(() => { try { return (typeof window.__aliceCaptureActive === 'function') ? window.__aliceCaptureActive() : 0; } catch (_) { return 0; } })()";
const SIZE_MINIMIZED: usize = 1;

const ADDRESS_HINT: &str = "Search or enter address";
const NEW_TAB: i32 = 28;
const TAB_MAX: i32 = 176;
/// Minimum comfortable tab width; narrower space switches to a tab window
/// with an overflow chip.
const TAB_MIN: i32 = 36;
/// An active tab only keeps its close cross when it is this wide; narrower
/// active tabs show their title and reveal the cross on hover.
const TAB_CLOSE_MIN: i32 = 64;
const OVERFLOW: i32 = 30;
const SETTINGS_VERSION: u32 = 2;
/// Smallest client width that keeps the compact bar readable.
const MIN_CLIENT_W: i32 = 560;
const MIN_CLIENT_H: i32 = 360;

const BG: u32 = rgb(0x0f, 0x10, 0x14);
const BAR: u32 = rgb(0x15, 0x16, 0x1b);
const BOOKS_BG: u32 = rgb(0x12, 0x13, 0x18);
const BUTTON_BG: u32 = rgb(0x21, 0x23, 0x2a);
const BUTTON_HOT: u32 = rgb(0x2d, 0x30, 0x39);
const BUTTON_PRESS: u32 = rgb(0x39, 0x3d, 0x49);
const FIELD_BG: u32 = rgb(0x1c, 0x1e, 0x24);
const TEXT: u32 = rgb(0xf4, 0xf5, 0xf8);
const TEXT_DIM: u32 = rgb(0xa4, 0xa8, 0xb6);
const TEXT_OFF: u32 = rgb(0x55, 0x59, 0x64);
const ICON_TEXT: u32 = rgb(0xc8, 0xcd, 0xda);
const ACCENT: u32 = rgb(0x7c, 0x8c, 0xff);
const LINE: u32 = rgb(0x23, 0x25, 0x2c);
const FIELD_LINE: u32 = rgb(0x31, 0x34, 0x3f);
const ACTIVE_TAB: u32 = rgb(0x25, 0x28, 0x31);

const WM_APP_NEW_TAB: u32 = 0x8001;
const WM_APP_CLOSE_TAB: u32 = 0x8002;
const WM_APP_CYCLE_TAB: u32 = 0x8003;
const WM_APP_BOOKMARKS: u32 = 0x8004;
const WM_APP_HISTORY: u32 = 0x8005;
const WM_APP_REOPEN_TAB: u32 = 0x8006;
const WM_APP_EDIT_BOOKMARK: u32 = 0x8007;
const WM_APP_UPDATE: u32 = 0x8008;
const WM_APP_MENU: u32 = 0x8009;
const WM_APP_ICONS: u32 = 0x800A;
const WM_APP_SELECT_TAB: u32 = 0x800B;
const WM_APP_ZOOM: u32 = 0x800C;
const UPDATE_RECHECK_MS: u64 = 6 * 60 * 60 * 1_000;
const UPDATE_INSTALL_REST_MS: u64 = 4_000;
const MB_ICONINFORMATION: u32 = 0x0000_0040;

const MENU_NEW_TAB: usize = 101;
const MENU_BOOKMARK: usize = 102;
const MENU_BOOKMARKS: usize = 103;
const MENU_HISTORY: usize = 104;
const MENU_ZOOM: usize = 105;
const MENU_TOGGLE_ADS: usize = 108;
const MENU_TOGGLE_HTTPS: usize = 109;
const MENU_TOGGLE_TRACKERS: usize = 110;
const MENU_SETTINGS: usize = 111;
const MENU_FIND: usize = 114;
const MENU_UPDATE: usize = 116;
const MENU_DEFAULT: usize = 117;
const EM_SETMARGINS: u32 = 0xD3;

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    ((b as u32) << 16) | ((g as u32) << 8) | (r as u32)
}

struct Tab {
    id: usize,
    controller: *mut c_void,
    core: *mut c_void,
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
    /// The page is producing audio (ICoreWebView2_8 IsDocumentPlayingAudio).
    audible: bool,
    /// The whole view is muted (ICoreWebView2_8 IsMuted).
    muted: bool,
    /// The page holds a live microphone, camera or screen-capture track.
    media_capture: bool,
    /// A capture probe is waiting for its script result.
    media_probe_pending: bool,
    /// Tick when the last capture probe was sent.
    media_probe_at: u64,
    /// Increments for every probe so stale results are dropped.
    media_probe_gen: u64,
    /// Zoom factor remembered across tab switches and view rebuilds.
    zoom: f64,
    /// WebView2 id of the registered YouTube ad script, empty when none.
    ad_script_id: String,
    /// Increments for every new controller so late callbacks cannot attach an
    /// old script id to a rebuilt tab.
    ad_script_gen: u64,
    /// Reload the tab once a pending script registration completes.
    ad_reload_pending: bool,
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

#[derive(Clone, Debug, PartialEq, Eq)]
struct HistoryEntry {
    title: String,
    url: String,
    visited: u64,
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
    hover_new_tab: bool,
    font_ui: HFONT,
    brush_bg: HBRUSH,
    brush_bar: HBRUSH,
    brush_button: HBRUSH,
    brush_hot: HBRUSH,
    brush_field: HBRUSH,
    brush_accent: HBRUSH,
    brush_line: HBRUSH,
    brush_field_line: HBRUSH,
    brush_tab: HBRUSH,
    brush_books: HBRUSH,
    tabs: Vec<Tab>,
    active: usize,
    next_tab: usize,
    env: *mut c_void,
    session: Session,
    settings: Settings,
    bookmarks: Vec<Bookmark>,
    history: Vec<HistoryEntry>,
    dpi: u32,
    initial: String,
    edit_focused: bool,
    closed: Vec<String>,
    /// All controllers are hidden and suspended while Alice is in the
    /// background or the user is idle. The active tab wakes on input.
    resting: bool,
    /// Tick when Alice last became background or idle.
    background_since: Option<u64>,
    /// Tick when full rest began, used by the background updater.
    resting_since: Option<u64>,
    /// Working sets were trimmed after every tab suspended in this rest.
    rest_trimmed: bool,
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
    /// Loaded bookmark favicons keyed by host.
    favicons: HashMap<String, HICON>,
    check: check::Runtime,
}

struct UpdateMessage {
    result: update::CheckResult,
    prepared: Option<Result<PathBuf, String>>,
    manual: bool,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Back,
    Forward,
    Reload,
    Star,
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
            Tool::Menu => self.menu,
        }
    }

    fn tool_at(&self, x: i32, y: i32) -> Option<Tool> {
        for tool in [
            Tool::Back,
            Tool::Forward,
            Tool::Reload,
            Tool::Star,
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
    (value * dpi as i32 / 96).max(1)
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
    // The bundled list takes about 0.1 s to parse. Build it on a worker while
    // the window and WebView2 start; the session below waits only if a request
    // needs the rules before this worker has finished. If the thread cannot
    // start, the lazy session parses the list on its first request instead.
    let _ = std::thread::Builder::new()
        .name("alice-filter-prefetch".to_string())
        .spawn(FilterEngine::bundled);
    let (check, targets) = check::parse_flags(&args);
    let target = check::target(check, &targets);
    let mut prefs = load_preferences();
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
        }

        boot_mark("init");
        let instance = GetModuleHandleW(ptr::null());
        let class_name = wide("AliceNativeWindow");
        let brush_bg = CreateSolidBrush(BG);
        let icon_path = ensure_icon();
        let icon_big = load_icon(icon_path.as_deref(), 32);
        let icon_small = load_icon(icon_path.as_deref(), 16);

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
            fatal("Alice Browser could not register its window class.");
            return;
        }

        let title = wide("Alice Browser");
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
            fatal("Alice Browser could not create its window.");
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
        let session = Session::new_lazy(settings);
        boot_mark("session_ready");
        let bookmarks = load_bookmarks();
        let history = load_history();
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
            hover_new_tab: false,
            // Compact browser type: 13 px Segoe UI at thin weight (100).
            font_ui: CreateFontW(
                -(13 * dpi as i32 / 96),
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
                face_ui.as_ptr(),
            ),
            brush_bg,
            brush_bar: CreateSolidBrush(BAR),
            brush_button: CreateSolidBrush(BUTTON_BG),
            brush_hot: CreateSolidBrush(BUTTON_HOT),
            brush_field: CreateSolidBrush(FIELD_BG),
            brush_accent: CreateSolidBrush(ACCENT),
            brush_line: CreateSolidBrush(LINE),
            brush_field_line: CreateSolidBrush(FIELD_LINE),
            brush_tab: CreateSolidBrush(ACTIVE_TAB),
            brush_books: CreateSolidBrush(BOOKS_BG),
            tabs: Vec::new(),
            active: usize::MAX,
            next_tab: 1,
            env: ptr::null_mut(),
            session,
            settings,
            bookmarks,
            history,
            dpi,
            initial,
            edit_focused: false,
            closed: Vec::new(),
            resting: false,
            background_since: None,
            resting_since: None,
            rest_trimmed: false,
            media_probe_last: 0,
            auto_update: false,
            update_checking: false,
            last_update_check: 0,
            update_retry_after: 0,
            update_ready: None,
            update_status: "Update check has not run yet.".to_string(),
            menu: None,
            favicons: HashMap::new(),
            check: runtime,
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
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        boot_mark("window_shown");
        if app.settings.ephemeral && check == Check::None {
            // The previous launch's cookies, cache and storage are erased before
            // a new engine starts, so the next session begins from zero. Check
            // runs never erase a profile, even without ALICE_DATA_DIR.
            purge_profile();
        }
        start_engine(&mut app);
        app.auto_update = check == Check::None
            && std::env::var_os("ALICE_DATA_DIR").is_none()
            && std::env::var_os("ALICE_NO_UPDATE").is_none()
            && update::is_installed_build();
        if app.auto_update {
            spawn_update_check(&mut app, false);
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
    ok &= reg_string(caps, Some("ApplicationName"), "Alice Browser");
    ok &= reg_string(
        caps,
        Some("ApplicationDescription"),
        "Alice Browser - fast, quiet, private",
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
        "Alice Browser HTML Document",
    );
    ok &= reg_string(r"Software\Classes\AliceHTML\DefaultIcon", None, &icon);
    ok &= reg_string(
        r"Software\Classes\AliceHTML\Application",
        Some("ApplicationName"),
        "Alice Browser",
    );
    ok &= reg_string(
        r"Software\Classes\AliceHTML\Application",
        Some("ApplicationIcon"),
        &icon,
    );
    ok &= reg_string(r"Software\Classes\AliceHTML\shell\open\command", None, &open);
    ok
}

/// Start the Inno Setup uninstaller next to the installed executable. The
/// window closes right away so the uninstaller can remove the program files.
fn uninstall_app() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(dir) = exe.parent() else {
        return false;
    };
    let uninstaller = dir.join("unins000.exe");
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
/// restart; settings, bookmarks and history live outside this folder.
fn purge_profile() {
    let dir = app_dir().join("WebView2");
    if dir.exists() {
        let _ = fs::remove_dir_all(dir);
    }
}


fn reset_log() {
    if std::env::var_os("ALICE_TRACE").is_none() {
        let _ = fs::remove_file(app_dir().join("app.log"));
    }
}

fn log(line: &str) {
    if std::env::var_os("ALICE_TRACE").is_none() {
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
    if BOOT_FLUSHED.load(Ordering::Relaxed) || std::env::var_os("ALICE_TRACE").is_none() {
        return;
    }
    let start = BOOT_START.get_or_init(Instant::now);
    if let Ok(mut marks) = BOOT_MARKS.get_or_init(|| Mutex::new(Vec::new())).lock() {
        marks.push((label, start.elapsed().as_secs_f64() * 1000.0));
    }
}

fn boot_flush() {
    if std::env::var_os("ALICE_TRACE").is_none() {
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

static DARK_SCHEME_SETTLED: AtomicBool = AtomicBool::new(false);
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

fn history_path() -> PathBuf {
    app_dir().join("history.tsv")
}

struct Preferences {
    settings: Settings,
}

fn parse_preferences(text: &str) -> Preferences {
    let mut prefs = Preferences {
        settings: Settings::strict(),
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
        },
    }
}

fn save_preferences(settings: Settings) {
    let _ = fs::create_dir_all(app_dir());
    let _ = fs::write(
        settings_path(),
        format!(
            "settings_version={}\nblock_ads={}\nstrip_trackers={}\nhttps_upgrade={}\nstrict_referrer={}\nephemeral={}\ncosmetic_css={}\n",
            SETTINGS_VERSION,
            settings.block_ads as u8,
            settings.strip_trackers as u8,
            settings.https_upgrade as u8,
            settings.strict_referrer as u8,
            settings.ephemeral as u8,
            settings.cosmetic_css as u8,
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

fn load_bookmarks() -> Vec<Bookmark> {
    let Ok(text) = fs::read_to_string(bookmarks_path()) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let (url, title) = line.split_once('\t')?;
            if url.is_empty() {
                return None;
            }
            Some(Bookmark {
                url: url.to_string(),
                title: if title.is_empty() {
                    url.to_string()
                } else {
                    title.to_string()
                },
            })
        })
        .take(500)
        .collect()
}

fn save_bookmarks(bookmarks: &[Bookmark]) {
    let _ = fs::create_dir_all(app_dir());
    let mut output = String::new();
    for bookmark in bookmarks {
        output.push_str(&clean_field(&bookmark.url));
        output.push('\t');
        output.push_str(&clean_field(&bookmark.title));
        output.push('\n');
    }
    let _ = fs::write(bookmarks_path(), output);
}

fn load_history() -> Vec<HistoryEntry> {
    let Ok(text) = fs::read_to_string(history_path()) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\t');
            let url = fields.next()?;
            let title = fields.next().unwrap_or(url);
            let visited = fields
                .next()
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
            if url.is_empty() {
                return None;
            }
            Some(HistoryEntry {
                url: url.to_string(),
                title: if title.is_empty() {
                    url.to_string()
                } else {
                    title.to_string()
                },
                visited,
            })
        })
        .take(500)
        .collect()
}

fn save_history(history: &[HistoryEntry]) {
    let _ = fs::create_dir_all(app_dir());
    let mut output = String::new();
    for entry in history.iter().take(500) {
        output.push_str(&clean_field(&entry.url));
        output.push('\t');
        output.push_str(&clean_field(&entry.title));
        output.push('\t');
        output.push_str(&entry.visited.to_string());
        output.push('\n');
    }
    let _ = fs::write(history_path(), output);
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
    let Some((url, _)) = active_page(app) else {
        return false;
    };
    app.bookmarks.iter().any(|bookmark| bookmark.url == url)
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
        app.bookmarks.insert(
            0,
            Bookmark {
                title: if title.is_empty() { url.clone() } else { title },
                url: url.clone(),
            },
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

fn record_history(app: &mut App, index: usize) {
    let tab = &app.tabs[index];
    let Some(url) = Url::parse(&tab.url) else {
        return;
    };
    if url.scheme != "http" && url.scheme != "https" {
        return;
    }
    let title = if tab.title.is_empty() || tab.title == "New Tab" {
        tab.url.clone()
    } else {
        tab.title.clone()
    };
    if let Some(first) = app.history.first_mut() {
        if first.url == tab.url {
            first.title = title;
            save_history(&app.history);
            return;
        }
    }
    let visited = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    app.history.insert(
        0,
        HistoryEntry {
            title,
            url: tab.url.clone(),
            visited,
        },
    );
    app.history.truncate(500);
    save_history(&app.history);
}

fn internal_title(page: &str) -> &'static str {
    match page {
        "alice:bookmarks" => "Bookmarks",
        "alice:history" => "History",
        "alice:settings" => "Settings",
        _ => "Alice Browser",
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
        return;
    }
    let id = unsafe { copy_wide(id) };
    if id.is_empty() {
        return;
    }
    let app = unsafe { &mut *(app_ptr as *mut App) };
    let Some(index) = tab_index(app, tag) else {
        return;
    };
    let core = app.tabs[index].core;
    if core.is_null() || app.tabs[index].ad_script_gen != generation {
        return;
    }
    if !app.settings.block_ads {
        // The toggle changed while registration was in flight.
        app.tabs[index].ad_script_id.clear();
        app.tabs[index].ad_reload_pending = false;
        let removed = unsafe { webview2::core_remove_document_script(core, &id) };
        if removed < 0 {
            log(&format!(
                "ad script removal failed for tab {tag} (0x{:08X})",
                removed as u32
            ));
        }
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
    let ads_toggled = action == "toggle" && value == "block_ads";
    if action == "action" {
        match value {
            "default" => {
                register_default_browser();
                open_default_apps();
            }
            "update" => {
                spawn_update_check(app, true);
                refresh_internal_page(app, index, "alice:settings");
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
        ("clear", "history") => {
            app.history.clear();
            save_history(&app.history);
        }
        ("clear", "cache") => app.session.wipe(),
        _ => return,
    }
    save_preferences(app.settings);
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

unsafe fn open_internal(app: &mut App, page: &str) {
    let id = new_tab(app, page.to_string(), true);
    if id == 0 {
        log(&format!("could not open internal page {page}"));
    }
}

fn save_settings_action(app: &mut App) {
    save_preferences(app.settings);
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
        MENU_HISTORY => open_internal(app, "alice:history"),
        MENU_UPDATE => {
            if let Some(path) = app.update_ready.clone() {
                if update::install_and_restart(&path) {
                    app.update_ready = None;
                    PostMessageW(app.hwnd, WM_CLOSE, 0, 0);
                    return;
                }
            }
            spawn_update_check(app, true);
        }
        MENU_ZOOM => zoom_active(app, 0),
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
    if app.bookmarks.is_empty() {
        0
    } else {
        scaled(app, BOOKS)
    }
}

fn book_hits(app: &App, width: i32) -> Vec<BookHit> {
    let pad = scaled(app, PAD);
    let gap = scaled(app, 4);
    let top = scaled(app, BAR_H + 3);
    let bottom = top + scaled(app, BOOKS - 6);
    let mut hits = Vec::with_capacity(app.bookmarks.len());
    let mut x = pad;
    for (index, bookmark) in app.bookmarks.iter().take(24).enumerate() {
        let label = if bookmark.title.is_empty() {
            &bookmark.url
        } else {
            &bookmark.title
        };
        let text_width = label.chars().count() as i32 * scaled(app, 7);
        let item_width = (text_width + scaled(app, 46)).clamp(scaled(app, 80), scaled(app, 208));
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
    hits
}

unsafe fn bookmark_click(app: &mut App, x: i32, y: i32, width: i32) {
    let Some(hit) = book_hits(app, width).into_iter().find(|hit| inside(&hit.rect, x, y)) else {
        return;
    };
    let Some(bookmark) = app.bookmarks.get(hit.index) else {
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

/// Change the active tab zoom: +1 zooms in, -1 zooms out, 0 resets to 100%.
/// The new factor is stored on the tab only when the controller accepts it,
/// so a rebuilt view keeps it, and the toolbar is laid out again because the
/// zoom pill can appear or disappear.
unsafe fn zoom_active(app: &mut App, direction: i32) {
    let Some(index) = active_index(app) else {
        return;
    };
    let current = unsafe { active_zoom(app) };
    let target = zoom_step(current, direction);
    if (target - current).abs() < 0.0001 {
        return;
    }
    let controller = app.tabs[index].controller;
    if !controller.is_null() && unsafe { webview2::controller_put_zoom(controller, target) } < 0 {
        log(&format!("tab {} zoom change failed", app.tabs[index].id));
        return;
    }
    app.tabs[index].zoom = target;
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
    let old = app.tabs[index].zoom;
    if (live - old).abs() <= 0.0001 {
        return;
    }
    app.tabs[index].zoom = live;
    if active_index(app) == Some(index) {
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
    let title = wide("Alice Browser");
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
    zoom_pct: i32,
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
    // A non-default zoom shows one compact `− 100% +` pill before the menu.
    // It is hidden at 100% and when the bar is too narrow to keep the field
    // usable, so it never overlaps tabs or eats the whole toolbar.
    let mut zoom = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let mut zoom_minus = zoom;
    let mut zoom_value = zoom;
    let mut zoom_plus = zoom;
    if zoom_pct != 100 {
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
        ((available - gap) * 2 / 5)
            .max(sc(dpi, 120))
            .min((available - gap - new_width).max(1))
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
/// 100%. Off-step values (for example from Ctrl+wheel) snap to the next
/// standard level above or below, so repeated steps always feel the same. At
/// the ends of the range (25% or 500% from the web view) a step that would
/// reverse direction leaves the zoom unchanged.
fn zoom_step(current: f64, direction: i32) -> f64 {
    if direction == 0 {
        return 1.0;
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
        return 1.0;
    };
    let tab = &app.tabs[index];
    if tab.controller.is_null() {
        tab.zoom
    } else {
        webview2::controller_zoom(tab.controller)
    }
}

/// One geometry source for the compact bar, shared by layout, paint and hit
/// tests.
unsafe fn chrome_layout(app: &App, width: i32) -> ChromeLayout {
    let zoom = zoom_percent(active_zoom(app));
    chrome_geometry(
        width,
        app.dpi,
        app.tabs.iter().map(|tab| tab.id),
        active_index(app),
        zoom,
    )
}

fn close_visible(app: &App, hit: &TabHit, active: Option<usize>, hovered: bool) -> bool {
    if hit.close.right <= hit.close.left || hit.close.bottom <= hit.close.top {
        return false;
    }
    if hovered {
        return true;
    }
    active == Some(hit.id) && (hit.rect.right - hit.rect.left) >= scaled(app, TAB_CLOSE_MIN)
}

unsafe fn layout(app: &mut App) {
    let mut client: RECT = std::mem::zeroed();
    if GetClientRect(app.hwnd, &mut client) == 0 {
        return;
    }
    let bar = chrome_layout(app, client.right).bar;
    let bar_h = scaled(app, BAR_H);

    if !app.edit.is_null() {
        let field = bar.edit.bottom - bar.edit.top;
        let band = scaled(app, EDIT_BAND).min(field);
        let top = bar.edit.top + (field - band) / 2;
        // The child EDIT stops before the inline star button; the parent owns
        // the star area and paints the full pill behind both. The left edge is
        // inset past the pill's curved border and focus ring so the square
        // EDIT background never covers the rounded end or spills outside it.
        let edit_right = if bar.star.right > bar.star.left {
            bar.star.left - scaled(app, 1)
        } else {
            bar.edit.right
        };
        let inset = scaled(app, 8).min((edit_right - bar.edit.left).max(2) / 4);
        let edit_left = bar.edit.left + inset;
        let width = (edit_right - edit_left).max(1);
        MoveWindow(app.edit, edit_left, top, width, band, 1);
        // Margin is relative to the inset EDIT: 8 + 2 keeps text 10 px from
        // the pill edge, exactly where it sat before the inset.
        let left_margin = scaled(app, 2);
        let right_margin = scaled(app, 2);
        let margins = left_margin as isize | ((right_margin as isize) << 16);
        // Set both margins so a long address stops before the star.
        SendMessageW(app.edit, EM_SETMARGINS, 3, margins);
    }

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

unsafe fn paint(hwnd: HWND) {
    let mut paint: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(hwnd, &mut paint);
    if dc.is_null() {
        return;
    }
    let app = app();
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut client);
    if client.right <= 0 || client.bottom <= 0 {
        EndPaint(hwnd, &paint);
        return;
    }
    FillRect(dc, &client, app.brush_bg);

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
    for (tool, icon) in [
        (Tool::Back, Icon::Back),
        (Tool::Forward, Icon::Forward),
        (Tool::Reload, Icon::Reload),
        (
            Tool::Star,
            if page_is_bookmarked(app) {
                Icon::StarFilled
            } else {
                Icon::Star
            },
        ),
        (Tool::Menu, Icon::More),
    ] {
        let rect = bar.rect(tool);
        let enabled = tool_enabled(app, tool);
        let pressed = app.pressed == Some(tool);
        let hot = enabled && (app.hover == Some(tool) || pressed);
        if hot {
            let fill = if pressed { BUTTON_PRESS } else { BUTTON_HOT };
            if !icons::fill_round_aa(dc, &rect, fill, scaled(app, BUTTON) as f32 / 2.0) {
                fill_round(
                    dc,
                    &rect,
                    app.brush_hot,
                    scaled(app, BUTTON) / 2,
                );
            }
        }
        let bookmarked = tool == Tool::Star && page_is_bookmarked(app);
        let color = if !enabled {
            TEXT_OFF
        } else if bookmarked {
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

    // Combined zoom control: one pill with `−`, the live percentage and `+`.
    // Clicking the percentage resets to 100%.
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
            icons::draw(
                dc,
                Icon::Close,
                &hit.close,
                if close_hot || is_active {
                    TEXT
                } else {
                    TEXT_DIM
                },
            );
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
        let books_bar = RECT {
            left: 0,
            top: bar_h,
            right: client.right,
            bottom: bar_h + books_h,
        };
        FillRect(dc, &books_bar, app.brush_books);
        let footer = RECT {
            left: 0,
            top: books_bar.bottom - 1,
            right: client.right,
            bottom: books_bar.bottom,
        };
        FillRect(dc, &footer, app.brush_line);

        let books = book_hits(app, client.right);
        let old_font = SelectObject(dc, app.font_ui as *mut c_void);
        for hit in &books {
            let Some(bookmark) = app.bookmarks.get(hit.index) else {
                continue;
            };
            let label = if bookmark.title.is_empty() {
                &bookmark.url
            } else {
                &bookmark.title
            };
            let host = bookmark_ui::url_host(&bookmark.url);
            let book_hot = app.hover_bookmark == Some(hit.index);
            let fill = if book_hot { BUTTON_HOT } else { BUTTON_BG };
            if !icons::fill_round_aa(dc, &hit.rect, fill, scaled(app, BOOKS) as f32 / 2.0) {
                fill_round(
                    dc,
                    &hit.rect,
                    if book_hot {
                        app.brush_hot
                    } else {
                        app.brush_button
                    },
                    scaled(app, BOOKS) / 2,
                );
            }
            let middle = (hit.rect.top + hit.rect.bottom) / 2;
            let icon = app
                .favicons
                .get(&host)
                .copied()
                .filter(|icon| !icon.is_null());
            let text_left = if let Some(icon) = icon {
                let size = scaled(app, FAVICON);
                unsafe {
                    DrawIconEx(
                        dc,
                        hit.rect.left + scaled(app, 8),
                        middle - size / 2,
                        icon,
                        size,
                        size,
                        0,
                        ptr::null_mut(),
                        DI_NORMAL,
                    );
                }
                hit.rect.left + scaled(app, 30)
            } else {
                let dot = scaled(app, 4);
                let dot_rect = RECT {
                    left: hit.rect.left + scaled(app, 10),
                    top: middle - dot / 2,
                    right: hit.rect.left + scaled(app, 10) + dot,
                    bottom: middle - dot / 2 + dot,
                };
                if !icons::fill_round_aa(dc, &dot_rect, ACCENT, dot as f32 / 2.0) {
                    fill_round(dc, &dot_rect, app.brush_accent, dot / 2);
                }
                hit.rect.left + scaled(app, 21)
            };
            let text = wide(label);
            let mut text_rect = RECT {
                left: text_left,
                top: hit.rect.top,
                right: hit.rect.right - scaled(app, 9),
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
        SelectObject(dc, old_font);
    }
    EndPaint(hwnd, &paint);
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
            WM_SIZE => {
                if !APP.is_null() {
                    let app = app();
                    if w != SIZE_MINIMIZED && app.resting {
                        wake_rest(app);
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
                    } else if w == check::TIMER_CHECK {
                        check::on_tick(app);
                    }
                }
                0
            }
            WM_ACTIVATE => {
                let result = DefWindowProcW(hwnd, msg, w, l);
                if !APP.is_null() && w != WA_INACTIVE {
                    // Only the idle governor wakes the session: it checks the
                    // real foreground window, so WebView2 focus changes cannot
                    // bounce a background window in and out of rest.
                    idle_tick(app());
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
                        tab_click(x, y);
                    }
                }
                0
            }
            WM_LBUTTONUP => {
                if !APP.is_null() {
                    let x = (l as u32 & 0xffff) as i16 as i32;
                    let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                    let app = app();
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
                                ZoomPart::Minus => zoom_active(app, -1),
                                ZoomPart::Value => zoom_active(app, 0),
                                ZoomPart::Plus => zoom_active(app, 1),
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
                    let mut track = TRACKMOUSEEVENT {
                        cb_size: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        flags: TME_LEAVE,
                        hwnd: hwnd,
                        hover_time: 0,
                    };
                    TrackMouseEvent(&mut track);
                }
                0
            }
            WM_MOUSELEAVE => {
                if !APP.is_null() {
                    let app = app();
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
                    if app.resting {
                        wake_rest(app);
                    }
                    handle_shortcut(app, w as i32, false);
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
            WM_APP_HISTORY => {
                if !APP.is_null() {
                    open_internal(app(), "alice:history");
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
    let books_h = books_height(app);
    if y >= bar_h {
        if books_h > 0 && y < bar_h + books_h {
            bookmark_click(app, x, y, client.right);
        }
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
    if app.env.is_null() {
        return 0;
    }
    let id = app.next_tab;
    app.next_tab += 1;
    let host = host_of(&url);
    app.tabs.push(Tab {
        id,
        controller: ptr::null_mut(),
        core: ptr::null_mut(),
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
        audible: false,
        muted: false,
        media_capture: false,
        media_probe_pending: false,
        media_probe_at: 0,
        media_probe_gen: 0,
        zoom: 1.0,
        ad_script_id: String::new(),
        ad_script_gen: 0,
        ad_reload_pending: false,
    });
    if id == 1 {
        boot_mark("tab_opened");
    }
    log(&format!("tab {id} opened"));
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
            app.tabs.remove(index);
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
    _app_ptr: *mut c_void,
    tag: usize,
    _generation: u64,
    hr: i32,
    _id: *const u16,
) {
    if hr < 0 {
        log(&format!(
            "media guard registration failed for tab {tag} (0x{:08X})",
            hr as u32
        ));
    }
}

/// Result of the capture probe: 0 means no live microphone, camera or screen
/// track; any positive number keeps the idle governor from resting the
/// session and from lowering this tab's memory target.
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
        let Some(index) = tab_index(app, tag) else {
            return;
        };
        let tab = &mut app.tabs[index];
        if tab.media_probe_gen != generation {
            return;
        }
        tab.media_probe_pending = false;
        let active = hr >= 0 && {
            let text = webview2::read_wide(result);
            text.trim().trim_matches('"').parse::<u32>().unwrap_or(0) > 0
        };
        if tab.media_capture != active {
            tab.media_capture = active;
            let id = tab.id;
            log(&format!(
                "tab {id} capture {}",
                if active { "active" } else { "stopped" }
            ));
        }
    }
}

/// Ask every live tab how many capture tracks it holds. Cheap: one tiny
/// expression per tab, at most once per grace interval or media poll. Tabs
/// without a document, internal pages and suspended views are skipped.
unsafe fn probe_all_tabs(app: &mut App, now: u64) {
    app.media_probe_last = now;
    let app_ptr = app as *mut App as *mut c_void;
    for index in 0..app.tabs.len() {
        let tab = &mut app.tabs[index];
        if tab.controller.is_null() || tab.core.is_null() || tab.suspended || tab.suspend_pending {
            continue;
        }
        if tab.url.is_empty() || tab.url.starts_with("alice:") {
            continue;
        }
        tab.media_probe_gen = tab.media_probe_gen.wrapping_add(1);
        let generation = tab.media_probe_gen;
        tab.media_probe_pending = true;
        tab.media_probe_at = now;
        let tag = tab.id;
        let hr = webview2::core_execute_script_result(
            tab.core,
            MEDIA_PROBE_SCRIPT,
            app_ptr,
            tag,
            generation,
            on_media_result,
        );
        if hr < 0 {
            tab.media_probe_pending = false;
        }
    }
}

unsafe fn activate_tab(app: &mut App, id: usize) {
    let Some(index) = tab_index(app, id) else {
        return;
    };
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
    if app.tabs[index].url.is_empty() {
        // New tabs focus the compact top search bar, not the centre of the
        // page, so typing starts a search at once.
        focus_address(app);
    }
    // A newly hidden tab may already hold a call; refresh camera/microphone
    // state now so it is protected before its grace period ends.
    probe_all_tabs(app, now);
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

/// Close the WebView2 view of a long-hidden tab and keep only its address and
/// title. Its renderer process exits, which is the largest per-tab memory cost.
unsafe fn release_tab_view(tab: &mut Tab) {
    if tab.controller.is_null() && tab.core.is_null() {
        return;
    }
    if !tab.controller.is_null() {
        // Keep the live zoom (including Ctrl+wheel changes) for the rebuild.
        tab.zoom = webview2::controller_zoom(tab.controller);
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
    tab.suspended = false;
    tab.suspend_pending = false;
    tab.memory_low = false;
    tab.sleep_since = None;
    tab.rebuilding = false;
    tab.discarded = true;
    tab.ad_script_id.clear();
    tab.ad_script_gen = tab.ad_script_gen.wrapping_add(1);
    tab.ad_reload_pending = false;
    tab.audible = false;
    tab.media_capture = false;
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
    let tab = app.tabs.remove(index);
    log(&format!("tab {id} closed"));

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
        InvalidateRect(app.hwnd, ptr::null(), 1);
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

/// Enter full rest: mark the session asleep and slow the governor to 1 Hz.
/// The idle tick then hides every controller, lowers its memory target,
/// suspends each tab through TrySuspend and trims working sets once all tabs
/// confirm suspension.
unsafe fn enter_rest(app: &mut App) {
    if app.resting {
        return;
    }
    app.resting = true;
    app.rest_trimmed = false;
    app.resting_since = Some(GetTickCount64());
    SetTimer(app.hwnd, TIMER_IDLE, REST_TICK_MS, ptr::null_mut());
    log("session resting");
}

/// Leave rest and restore only the active tab. Hidden tabs stay suspended
/// until the user activates them; page state and history are kept.
unsafe fn wake_rest(app: &mut App) {
    if !app.resting {
        return;
    }
    app.resting = false;
    app.rest_trimmed = false;
    app.resting_since = None;
    app.background_since = None;
    SetTimer(app.hwnd, TIMER_IDLE, IDLE_TICK_MS, ptr::null_mut());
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
    log("session awake");
    InvalidateRect(app.hwnd, ptr::null(), 1);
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
    let foreground = fg == app.hwnd || owned_dialog || app.menu.is_some();
    // Isolated check runs and unattended proof scripts hold a foreground-like
    // state so an unfocused test window does not enter full rest before the
    // check can observe its fixtures.
    let hold_awake = app.check.is_idle()
        || std::env::var_os("ALICE_NO_REST").is_some();
    let background = !hold_awake && is_background(minimized, foreground);
    let threshold = if hold_awake {
        SLEEP_FOREGROUND_MS
    } else {
        sleep_threshold_ms(background)
    };
    let active = active_index(app);
    let app_ptr = app as *mut App as *mut c_void;

    let media_hold = app
        .tabs
        .iter()
        .any(|tab| !tab.controller.is_null() && (tab.audible || tab.media_capture));
    if !background {
        if app.resting {
            wake_rest(app);
        }
        app.background_since = None;
    } else {
        if app.background_since.is_none() {
            app.background_since = Some(now);
            // Probe once on the way to rest so a call or stream that began
            // while Alice was visible is known before any tab is suspended.
            probe_all_tabs(app, now);
        }
        let probes_pending = app.tabs.iter().any(|tab| {
            tab.media_probe_pending
                && now.saturating_sub(tab.media_probe_at) < MEDIA_PROBE_STALE_MS
        });
        let elapsed = now.saturating_sub(app.background_since.unwrap_or(now));
        // A live call, stream or audio tab holds rest off without touching
        // the page. Other hidden tabs still lower their memory target and
        // sleep, so the session stays light. The next tick after media ends
        // enters rest as usual.
        if !app.resting
            && elapsed >= threshold
            && active.is_some()
            && !media_hold
            && !probes_pending
        {
            enter_rest(app);
        }
    }
    // While something is audible or capturing, poll once per interval to see
    // when it ends; otherwise no probe runs, so rest stays at 1 Hz.
    if media_hold && now.saturating_sub(app.media_probe_last) >= MEDIA_PROBE_MS {
        probe_all_tabs(app, now);
    }

    idle_update(app, now);
    let resting = app.resting;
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
            let quiet = !tab.audible && !tab.media_capture;
            // Hidden media tabs keep the normal memory target and never sleep
            // or release, so calls, streams and music never stutter. Other
            // hidden tabs lower their target at once as before.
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
            }
        }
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
        spawn_update_check(app, false);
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
unsafe fn spawn_update_check(app: &mut App, manual: bool) {
    if app.update_checking {
        return;
    }
    app.update_checking = true;
    let hwnd = app.hwnd as usize;
    let dir = app_dir().join("update");
    let prepare = app.auto_update;
    std::thread::spawn(move || {
        if !manual {
            std::thread::sleep(std::time::Duration::from_secs(3));
        }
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
        let message = Box::new(UpdateMessage {
            result,
            prepared,
            manual,
        });
        let raw = Box::into_raw(message);
        PostMessageW(hwnd as HWND, WM_APP_UPDATE, raw as usize, 0);
    });
}

unsafe fn show_update_notice(app: &App, text: &str) {
    let text = wide(text);
    let title = wide("Alice update");
    unsafe {
        MessageBoxW(app.hwnd, text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION);
    }
}

unsafe fn handle_update_message(app: &mut App, raw: usize) {
    if raw == 0 {
        return;
    }
    let UpdateMessage {
        result,
        prepared,
        manual,
    } = *Box::from_raw(raw as *mut UpdateMessage);
    app.update_checking = false;
    app.last_update_check = GetTickCount64();
    log(&format!("update check · {}", result.summary()));
    match result {
        update::CheckResult::UpToDate(version) => {
            app.update_status = format!("Alice Browser {version} is up to date.");
            if manual {
                show_update_notice(app, &app.update_status);
            }
        }
        update::CheckResult::Available(info) => {
            let version = info.tag.trim_start_matches(['v', 'V']).to_string();
            match prepared {
                Some(Ok(path)) => {
                    app.update_ready = Some(path);
                    app.update_status = format!(
                        "Alice Browser {version} is ready. It installs while Alice Browser rests."
                    );
                }
                Some(Err(error)) => {
                    app.update_status = format!("Update {version} download failed: {error}");
                }
                None => {
                    app.update_status = format!(
                        "Alice Browser {version} is available at github.com/fuvji/alice/releases/latest."
                    );
                }
            }
            if manual {
                show_update_notice(app, &app.update_status);
            }
        }
        update::CheckResult::Error(error) => {
            app.update_status = format!("Update check failed: {error}");
            if manual {
                show_update_notice(app, &app.update_status);
            }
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

unsafe fn show_address(app: &App, url: &str) {
    unsafe {
        if url.is_empty() {
            // Keep a focused, cleared bar empty: writing the hint into it would
            // turn the placeholder into real text that the next keystroke edits.
            if !app.edit_focused {
                set_text(app.edit, ADDRESS_HINT);
            }
        } else {
            set_text(app.edit, url);
        }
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
        if url.is_empty() {
            // Esc on a New Tab clears a typed query instead of leaving it there.
            set_text(app.edit, if app.edit_focused { "" } else { ADDRESS_HINT });
        } else {
            show_address(app, &url);
        }
    }
}

unsafe fn handle_shortcut(app: &mut App, key: i32, page_focus: bool) -> bool {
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
    if ctrl && key == 0x48 {
        if page_focus {
            unsafe { PostMessageW(app.hwnd, WM_APP_HISTORY, 0, 0) };
        } else {
            open_internal(app, "alice:history");
        }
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
        Tool::Menu => menu::show(app),
    }
}

/// Right-click menu for the address bar: undo, cut, copy, paste, delete and
/// select all. Clipboard actions go through the native EDIT control, so they
/// behave exactly like its keyboard shortcuts.
unsafe fn show_edit_context_menu(app: &App, edit: HWND, x: i32, y: i32) {
    const EDIT_UNDO: usize = 201;
    const EDIT_CUT: usize = 202;
    const EDIT_COPY: usize = 203;
    const EDIT_PASTE: usize = 204;
    const EDIT_DELETE: usize = 205;
    const EDIT_SELECT_ALL: usize = 206;
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let add = |id: usize, label: &str| {
            let text = wide(label);
            AppendMenuW(menu, MF_STRING, id, text.as_ptr());
        };
        add(EDIT_UNDO, "Undo\tCtrl+Z");
        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
        add(EDIT_CUT, "Cut\tCtrl+X");
        add(EDIT_COPY, "Copy\tCtrl+C");
        add(EDIT_PASTE, "Paste\tCtrl+V");
        add(EDIT_DELETE, "Delete\tDel");
        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
        add(EDIT_SELECT_ALL, "Select all\tCtrl+A");
        SetForegroundWindow(app.hwnd);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            x,
            y,
            0,
            app.hwnd,
            ptr::null(),
        );
        DestroyMenu(menu);
        PostMessageW(app.hwnd, WM_NULL, 0, 0);
        let command = command as usize;
        if !(EDIT_UNDO..=EDIT_SELECT_ALL).contains(&command) {
            return;
        }
        // Right-click does not focus the EDIT control. Focus and select its
        // text first so the hint is cleared and Paste replaces the address
        // instead of inserting in front of the placeholder.
        focus_address(app);
        match command {
            EDIT_UNDO => {
                SendMessageW(edit, WM_UNDO, 0, 0);
            }
            EDIT_CUT => {
                SendMessageW(edit, WM_CUT, 0, 0);
            }
            EDIT_COPY => {
                SendMessageW(edit, WM_COPY, 0, 0);
            }
            EDIT_PASTE => {
                SendMessageW(edit, WM_PASTE, 0, 0);
            }
            EDIT_DELETE => {
                SendMessageW(edit, WM_CLEAR, 0, 0);
            }
            EDIT_SELECT_ALL => {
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
            if !APP.is_null() && handle_shortcut(app(), key, false) {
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
                show_edit_context_menu(app(), hwnd, point.x, point.y);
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
            if get_text(hwnd).is_empty()
                && active_index(app).map_or(true, |index| app.tabs[index].url.is_empty())
            {
                set_text(hwnd, ADDRESS_HINT);
            }
            InvalidateRect(app.hwnd, ptr::null(), 0);
        }
        result
    }
}

unsafe fn navigate_from_edit(app: &mut App) {
    let input = get_text(app.edit);
    if input == ADDRESS_HINT {
        return;
    }
    let typed = input.trim();
    if matches!(
        typed,
        "alice:bookmarks" | "alice:history" | "alice:settings"
    ) {
        open_internal(app, typed);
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
    webview2::core_navigate(core, &destination);
}

unsafe fn show_blocked(app: &mut App, index: usize, host: &str) {
    let html = blocked_html(host);
    app.tabs[index].title = "Blocked".to_string();
    if active_index(app) == Some(index) {
        update_window_title(app);
    }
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
        .unwrap_or("Alice Browser");
    let full = if title.is_empty() || title == "Alice Browser" {
        "Alice Browser".to_string()
    } else {
        format!("{title} — Alice Browser")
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

fn ensure_icon() -> Option<PathBuf> {
    let dir = app_dir();
    fs::create_dir_all(&dir).ok()?;
    let path = dir.join("alice.ico");
    if !path.exists() || fs::metadata(&path).map(|m| m.len()).ok() != Some(ICON.len() as u64) {
        fs::write(&path, ICON).ok()?;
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

fn ensure_loader() -> Option<PathBuf> {
    let dir = app_dir();
    fs::create_dir_all(&dir).ok()?;
    let path = dir.join("WebView2Loader-1.0.4314.35.dll");
    if !path.exists() || fs::metadata(&path).map(|m| m.len()).ok() != Some(LOADER.len() as u64) {
        fs::write(&path, LOADER).ok()?;
    }
    Some(path)
}

unsafe fn start_engine(app: &mut App) {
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
    let runtime = find_runtime();
    if runtime.is_none() {
        fatal(
            "Alice needs the Microsoft Edge WebView2 Runtime.\n\nInstall it from https://developer.microsoft.com/microsoft-edge/webview2/ and start Alice again.",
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
        fatal(&format!(
            "Alice could not start its engine (WebView2 0x{:08X}).",
            hr as u32
        ));
    }
}

unsafe extern "system" fn env_created(app_ptr: *mut c_void, hr: i32, env: *mut c_void) {
    if hr < 0 || env.is_null() {
        fatal(&format!(
            "Alice could not create its browser environment (0x{:08X}).",
            hr as u32
        ));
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

        webview2::com_add_ref(controller);
        let core = webview2::controller_get_core(controller);
        if core.is_null() {
            log(&format!("tab {tag} returned no page view"));
            webview2::controller_close(controller);
            webview2::com_release(controller);
            app.tabs[index].rebuilding = false;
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
        if !webview2::core_set_dark_scheme(core) {
            log(&format!("tab {tag} dark color scheme unavailable"));
        } else if !DARK_SCHEME_SETTLED.swap(true, Ordering::Relaxed) {
            // The profile scheme is pushed to the browser process async. Give
            // the first navigation a few milliseconds so the very first
            // document already sees prefers-color-scheme: dark.
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        app.tabs[index].media_capture = false;
        app.tabs[index].media_probe_pending = false;
        app.tabs[index].media_probe_gen = app.tabs[index].media_probe_gen.wrapping_add(1);

        // Restore the tab's zoom on a new or rebuilt controller.
        let zoom = app.tabs[index].zoom;
        if (zoom - 1.0).abs() > 0.0001 {
            webview2::controller_put_zoom(controller, zoom);
        }

        // Register the YouTube response filter before the first navigation so
        // it runs before any page script on the initial document too.
        app.tabs[index].ad_script_gen = app.tabs[index].ad_script_gen.wrapping_add(1);
        let script_gen = app.tabs[index].ad_script_gen;
        app.tabs[index].ad_script_id.clear();
        app.tabs[index].ad_reload_pending = false;
        if app.settings.block_ads {
            webview2::core_add_document_script(
                core,
                YOUTUBE_AD_SCRIPT,
                app_ptr,
                tag,
                script_gen,
                on_ad_script,
            );
        }
        // Always-on guard that reports live microphone, camera and capture
        // tracks to the idle governor without changing page behaviour.
        webview2::core_add_document_script(
            core,
            MEDIA_GUARD_SCRIPT,
            app_ptr,
            tag,
            script_gen,
            on_media_script,
        );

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
        let url = app.tabs[index].url.clone();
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
        let Some(index) = tab_index(app, tag) else {
            return;
        };
        let is_active = active_id(app) == Some(tag);

        match kind {
            webview2::EVENT_NAVIGATION_STARTING => {
                let uri = webview2::nav_starting_uri(args);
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
                tab.media_capture = false;
                tab.media_probe_pending = false;
                tab.media_probe_gen = tab.media_probe_gen.wrapping_add(1);
                match top_level_policy(&mut app.session, &uri) {
                    NavPolicy::Allow => {
                        app.tabs[index].pending_document = uri;
                    }
                    NavPolicy::Rewrite(destination) => {
                        app.tabs[index].set_url(destination.clone());
                        app.tabs[index].pending_document = destination.clone();
                        if is_active {
                            show_address(app, &destination);
                        }
                        webview2::nav_starting_cancel(args, true);
                        let core = app.tabs[index].core;
                        if !core.is_null() {
                            webview2::core_navigate(core, &destination);
                        }
                        log(&format!("rewrote navigation · {uri} → {destination}"));
                    }
                    NavPolicy::Block { host, reason } => {
                        app.tabs[index].pending_document.clear();
                        webview2::nav_starting_cancel(args, true);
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
                    }
                }
            }
            webview2::EVENT_NAVIGATION_COMPLETED => {
                app.tabs[index].pending_document.clear();
                record_history(app, index);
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
            }
            webview2::EVENT_SOURCE_CHANGED => {
                let source = webview2::core_source(sender);
                if !source.is_empty() && source != "about:blank" {
                    app.tabs[index].set_url(source.clone());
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
                webview2::new_window_handled(args, true);
                if !uri.is_empty() {
                    new_tab(app, uri, true);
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
                    if let Some(value) = audible {
                        tab.audible = value;
                    }
                    if let Some(value) = muted {
                        tab.muted = value;
                    }
                    log(&format!(
                        "tab {} audio audible={} muted={}",
                        app.tabs[index].id, app.tabs[index].audible, app.tabs[index].muted
                    ));
                    InvalidateRect(app.hwnd, ptr::null(), 0);
                }
            }
            webview2::EVENT_ACCELERATOR_KEY => {
                let kind = webview2::accelerator_key_kind(args);
                if kind == 0 || kind == 2 {
                    let key = webview2::accelerator_key(args) as i32;
                    if handle_shortcut(app, key, true) {
                        webview2::accelerator_handled(args, true);
                    }
                }
            }
            _ => {}
        }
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
    // decisions without copying it on every subresource request.
    let decision = session.intercept(url, ResourceType::Other, Some(top_level));
    match decision.verdict {
        Verdict::Block(reason) => SubresourcePolicy::Block(reason),
        Verdict::Allow => SubresourcePolicy::Allow(decision.headers),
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
    use alice_core::header_plan;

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
        assert_eq!(IDLE_TICK_MS, 250);
        assert_eq!(REST_TICK_MS, 1_000);
        assert!(REST_TICK_MS > IDLE_TICK_MS);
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
            audible: false,
            muted: false,
            media_capture: false,
            media_probe_pending: false,
            media_probe_at: 0,
            media_probe_gen: 0,
            zoom: 1.0,
            ad_script_id: String::new(),
            ad_script_gen: 0,
            ad_reload_pending: false,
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
        assert!(MEDIA_PROBE_SCRIPT.contains("__aliceCaptureActive"));
        for needle in [
            "getUserMedia",
            "getDisplayMedia",
            "readyState",
            "__aliceCaptureActive",
        ] {
            assert!(MEDIA_GUARD_SCRIPT.contains(needle), "missing {needle}");
        }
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
        assert_eq!(BOOKS, FIELD);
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

    fn rects_overlap(a: &RECT, b: &RECT) -> bool {
        a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
    }

    #[test]
    fn compact_bar_embeds_star_and_places_new_tab_after_the_last_tab() {
        let layout = chrome_geometry(1184, 96, [1, 2].into_iter(), Some(0), 100);
        assert_eq!(layout.bar.edit.right - layout.bar.edit.left, FIELD_MAX);
        assert_eq!(FIELD_MAX, 300);
        assert!(layout.bar.star.left >= layout.bar.edit.left);
        assert!(layout.bar.star.right <= layout.bar.edit.right);
        assert_eq!(layout.tabs.len(), 2);
        assert_eq!(layout.tabs[0].rect.left, layout.bar.edit.right + GAP);
        assert_eq!(layout.tabs[1].rect.left, layout.tabs[0].rect.right + GAP);
        assert_eq!(layout.new_tab.left, layout.tabs[1].rect.right + GAP);
        assert!(layout.new_tab.right < layout.bar.menu.left);
        let empty = chrome_geometry(1184, 96, std::iter::empty::<usize>(), None, 100);
        assert_eq!(empty.bar.edit.right - empty.bar.edit.left, FIELD_MAX);
        assert_eq!(empty.new_tab.left, empty.bar.edit.right + GAP);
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
        assert_eq!(zoom_step(0.67, 0), 1.0);
        assert_eq!(zoom_percent(0.67), 67);
        assert_eq!(zoom_percent(2.5), 250);
        assert_eq!(ZOOM_STEPS.len(), 13);
        for pair in ZOOM_STEPS.windows(2) {
            assert!(pair[0] < pair[1]);
        }
    }

    #[test]
    fn zoom_pill_is_combined_and_hidden_at_default_zoom() {
        assert_eq!(ZOOM_MINUS + ZOOM_VALUE + ZOOM_PLUS + ZOOM_PAD * 2, 104);
        let base = chrome_geometry(1184, 96, [1, 2].into_iter(), Some(0), 100);
        assert_eq!(base.bar.zoom.right, base.bar.zoom.left);
        assert_eq!(
            base.bar.zoom_at(base.bar.zoom.left, base.bar.zoom.top),
            None
        );
        let zoomed = chrome_geometry(1184, 96, [1, 2].into_iter(), Some(0), 125);
        assert!(zoomed.bar.zoom.right > zoomed.bar.zoom.left);
        assert_eq!(zoomed.bar.zoom.right, zoomed.bar.menu.left - GAP);
        assert!(zoomed.bar.zoom_minus.left >= zoomed.bar.zoom.left);
        assert_eq!(zoomed.bar.zoom_minus.right, zoomed.bar.zoom_value.left);
        assert_eq!(zoomed.bar.zoom_value.right, zoomed.bar.zoom_plus.left);
        assert!(zoomed.bar.zoom_plus.right <= zoomed.bar.zoom.right);
        let minus = zoomed.bar.zoom_minus;
        let value = zoomed.bar.zoom_value;
        let plus = zoomed.bar.zoom_plus;
        assert_eq!(
            zoomed
                .bar
                .zoom_at((minus.left + minus.right) / 2, (minus.top + minus.bottom) / 2),
            Some(ZoomPart::Minus)
        );
        assert_eq!(
            zoomed
                .bar
                .zoom_at((value.left + value.right) / 2, (value.top + value.bottom) / 2),
            Some(ZoomPart::Value)
        );
        assert_eq!(
            zoomed
                .bar
                .zoom_at((plus.left + plus.right) / 2, (plus.top + plus.bottom) / 2),
            Some(ZoomPart::Plus)
        );
        assert!(zoomed.bar.zoom.left >= zoomed.bar.edit.right);
        assert!(zoomed.new_tab.right <= zoomed.bar.zoom.left);
        let mut rects: Vec<RECT> = vec![
            zoomed.bar.zoom,
            zoomed.bar.edit,
            zoomed.bar.menu,
            zoomed.new_tab,
        ];
        for hit in &zoomed.tabs {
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
        let narrow = chrome_geometry(300, 96, [1, 2].into_iter(), Some(0), 125);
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
        assert_eq!(
            bookmark_ui::favicon_urls("example.com"),
            vec![
                "https://example.com/favicon.ico".to_string(),
                "https://www.example.com/favicon.ico".to_string()
            ]
        );
        assert_eq!(
            bookmark_ui::favicon_urls("www.example.com"),
            vec!["https://www.example.com/favicon.ico".to_string()]
        );
        assert_eq!(
            bookmark_ui::favicon_urls("127.0.0.1"),
            vec!["https://127.0.0.1/favicon.ico".to_string()]
        );
        assert_eq!(
            bookmark_ui::favicon_urls("blog.example.com"),
            vec!["https://blog.example.com/favicon.ico".to_string()]
        );
        assert_eq!(
            bookmark_ui::favicon_urls("example.co.uk"),
            vec!["https://example.co.uk/favicon.ico".to_string()]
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
                        let layout = chrome_geometry(width, dpi, ids.iter().copied(), active, 100);
                        let mut rects: Vec<(&str, RECT)> = vec![
                            ("back", layout.bar.back),
                            ("forward", layout.bar.forward),
                            ("reload", layout.bar.reload),
                            ("edit", layout.bar.edit),
                            ("menu", layout.bar.menu),
                            ("new_tab", layout.new_tab),
                        ];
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

/// End the process at once when the user closes Alice. Open files are already
/// flushed on every change. A verified update helper starts first when an
/// update is waiting; otherwise nothing waits for WebView2 teardown.
unsafe fn fast_exit() -> ! {
    if !APP.is_null() {
        let app = app();
        log("fast exit");
        start_pending_update(app);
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
        while let Some(tab) = app.tabs.pop() {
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
        start_pending_update(app);
        if !app.env.is_null() {
            webview2::com_release(app.env);
            app.env = ptr::null_mut();
        }
        PostQuitMessage(0);
    }
}
