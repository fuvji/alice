//! Alice's native window.
//!
//! This is a real browser window: Win32 owns the frame, tab strip and toolbar.
//! Every tab owns its own WebView2 controller, and only the active tab is
//! visible. No Helium, Edge or Chrome window is launched.

use std::ffi::c_void;
use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::ptr;
use std::time::{SystemTime, UNIX_EPOCH};

use alice_core::{
    engine, next_engine, resolve, resolve_with, BlockReason,
    HeaderPlan, Resolution, ResourceType, SearchEngine, Session, Settings, Url, Verdict,
};

use crate::webview2;
use crate::win32::*;

const LOADER: &[u8] = include_bytes!("../../../runtime/WebView2Loader.dll");
const ICON: &[u8] = include_bytes!("../../../runtime/alice.ico");

const TABS: i32 = 32;
const TOOLBAR: i32 = 42;
const BOOKS: i32 = 30;
const BUTTON: i32 = 30;
const GAP: i32 = 6;
const PAD: i32 = 8;
const FIELD: i32 = 26;

/// Idle governor: a hidden tab lowers its memory target at once and is
/// suspended after a short grace period. In a foreground window it sleeps
/// after 90 s; when Alice is minimized, in the background or the user has
/// been idle for a minute, the grace period drops to 15 s.
const TIMER_IDLE: usize = 1;
const IDLE_TICK_MS: u32 = 5_000;
const USER_IDLE_MS: u32 = 60_000;
const SLEEP_FOREGROUND_MS: u64 = 90_000;
const SLEEP_BACKGROUND_MS: u64 = 15_000;
const SIZE_MINIMIZED: usize = 1;

/// Runtime check timings (`--idle-check`): hidden warm-up, suspended quiet
/// window, post-resume observation, and the suspend-confirmation timeout.
const TIMER_CHECK: usize = 2;
const CHECK_TICK_MS: u32 = 100;
const IDLE_WARMUP_MS: u64 = 1_800;
const IDLE_QUIET_MS: u64 = 2_000;
const IDLE_RESUME_MS: u64 = 1_500;
const IDLE_TIMEOUT_MS: u64 = 8_000;
/// The cosmetic runtime check maps this host to loopback so the bundled site
/// rule for it applies to a local fixture page.
const COSMETIC_CHECK_HOST: &str = "24ur.com";
const ADDRESS_HINT: &str = "Search or enter address";
const NEW_TAB: i32 = 30;
const TAB_MIN: i32 = 64;
const TAB_MAX: i32 = 210;

const BG: u32 = rgb(0x12, 0x13, 0x17);
const BAR: u32 = rgb(0x17, 0x18, 0x1d);
const BOOKS_BG: u32 = rgb(0x14, 0x15, 0x1a);
const BUTTON_BG: u32 = rgb(0x23, 0x25, 0x2b);
const BUTTON_HOT: u32 = rgb(0x30, 0x33, 0x3c);
const FIELD_BG: u32 = rgb(0x20, 0x22, 0x28);
const TEXT: u32 = rgb(0xf4, 0xf5, 0xf8);
const TEXT_DIM: u32 = rgb(0x9b, 0x9e, 0xab);
const ACCENT: u32 = rgb(0x7c, 0x8c, 0xff);
const LINE: u32 = rgb(0x25, 0x27, 0x2e);

const WM_APP_NEW_TAB: u32 = 0x8001;
const WM_APP_CLOSE_TAB: u32 = 0x8002;
const WM_APP_CYCLE_TAB: u32 = 0x8003;
const WM_APP_BOOKMARKS: u32 = 0x8004;
const WM_APP_HISTORY: u32 = 0x8005;
const WM_APP_REOPEN_TAB: u32 = 0x8006;

const MENU_NEW_TAB: usize = 101;
const MENU_BOOKMARK: usize = 102;
const MENU_BOOKMARKS: usize = 103;
const MENU_HISTORY: usize = 104;
const MENU_ZOOM_IN: usize = 105;
const MENU_ZOOM_OUT: usize = 106;
const MENU_ZOOM_RESET: usize = 107;
const MENU_TOGGLE_ADS: usize = 108;
const MENU_TOGGLE_HTTPS: usize = 109;
const MENU_TOGGLE_TRACKERS: usize = 110;
const MENU_SETTINGS: usize = 111;
const MENU_CLEAR_HISTORY: usize = 112;
const MENU_ABOUT: usize = 113;
const MENU_FIND: usize = 114;
const MENU_TOGGLE_BOOKS: usize = 115;
const MENU_UPDATE: usize = 116;
const EM_SETMARGINS: u32 = 0xD3;

#[derive(Clone, Copy)]
enum Icon {
    Back,
    Forward,
    Reload,
    Star,
    StarFilled,
    More,
    Close,
    Plus,
}

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    ((b as u32) << 16) | ((g as u32) << 8) | (r as u32)
}

struct Tab {
    id: usize,
    controller: *mut c_void,
    core: *mut c_void,
    title: String,
    url: String,
    pending_document: String,
    /// Tick count when the tab was last active.
    last_active: u64,
    /// Hidden controller suspended through `ICoreWebView2_3::TrySuspend`.
    suspended: bool,
    /// A `TrySuspend` request is waiting for its completion handler.
    suspend_pending: bool,
    /// Renderer currently asked to use its low memory target level.
    memory_low: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    None,
    Find,
    Cosmetic,
    Idle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IdleStage {
    WaitFirst,
    WaitSecond,
    Warmup,
    WaitSuspend,
    Quiet,
    Resume,
}

struct IdleCheck {
    second: String,
    first_id: usize,
    second_id: usize,
    first_url: String,
    stage: IdleStage,
    since: u64,
    suspended: bool,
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
    font_ui: HFONT,
    brush_bg: HBRUSH,
    brush_bar: HBRUSH,
    brush_button: HBRUSH,
    brush_hot: HBRUSH,
    brush_field: HBRUSH,
    brush_accent: HBRUSH,
    brush_line: HBRUSH,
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
    show_books: bool,
    engine_key: String,
    closed: Vec<String>,
    check: Check,
    check_ready: bool,
    idle_check: Option<IdleCheck>,
}

struct TabHit {
    id: usize,
    rect: RECT,
    close: RECT,
}

struct BookHit {
    rect: RECT,
    url: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Back,
    Forward,
    Reload,
    Star,
    Menu,
}

struct Toolbar {
    back: RECT,
    forward: RECT,
    reload: RECT,
    edit: RECT,
    star: RECT,
    menu: RECT,
}

impl Toolbar {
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

fn scaled(app: &App, value: i32) -> i32 {
    (value * app.dpi as i32 / 96).max(1)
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

pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut check = Check::None;
    let mut targets: Vec<String> = Vec::new();
    for arg in &args {
        match arg.as_str() {
            "--find-check" => check = Check::Find,
            "--cosmetic-check" => check = Check::Cosmetic,
            "--idle-check" => check = Check::Idle,
            _ if arg.starts_with('-') => {}
            _ => targets.push(arg.clone()),
        }
    }
    let mut target = targets.first().cloned().unwrap_or_default();
    if check == Check::Find && !target.contains("://") && !target.is_empty() {
        target = file_url(&target);
    }
    let mut prefs = load_preferences();
    if check == Check::Cosmetic {
        // The cosmetic proof serves a plain HTTP fixture on a mapped host.
        prefs.settings.https_upgrade = false;
    }
    let initial = initial_url(&target, engine(&prefs.engine_key));
    let idle_check = (check == Check::Idle).then(|| IdleCheck {
        second: targets.get(1).cloned().unwrap_or_default(),
        first_id: 0,
        second_id: 0,
        first_url: initial.clone(),
        stage: IdleStage::WaitFirst,
        since: 0,
        suspended: false,
    });

    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(ptr::null_mut(), COINIT_APARTMENTTHREADED);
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
                    ShowWindow(existing, SW_RESTORE);
                    SetForegroundWindow(existing);
                }
                return;
            }
        }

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
            fatal("Alice could not register its window class.");
            return;
        }

        let title = wide("Alice");
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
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

        let face_ui = wide("Segoe UI");
        let settings = prefs.settings;
        let session = Session::new(settings);
        let bookmarks = load_bookmarks();
        let history = load_history();
        let show_books = prefs.show_books;
        let mut app = Box::new(App {
            hwnd,
            edit: ptr::null_mut(),
            hover: None,
            pressed: None,
            // Thin chrome type, like macOS / Helium title bars.
            font_ui: CreateFontW(
                -(14 * dpi as i32 / 96),
                0,
                0,
                0,
                FW_LIGHT,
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
            show_books,
            engine_key: prefs.engine_key,
            closed: Vec::new(),
            check,
            check_ready: false,
            idle_check,
        });

        APP = &mut *app;
        build_chrome(&mut app);
        layout(&mut app);
        SetTimer(hwnd, TIMER_IDLE, IDLE_TICK_MS, ptr::null_mut());
        if check == Check::Idle {
            SetTimer(hwnd, TIMER_CHECK, CHECK_TICK_MS, ptr::null_mut());
        }

        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        if app.settings.ephemeral && check == Check::None {
            // The previous launch's cookies, cache and storage are erased before
            // a new engine starts, so the next session begins from zero. Check
            // runs never erase a profile, even without ALICE_DATA_DIR.
            purge_profile();
        }
        start_engine(&mut app);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        CoUninitialize();
        drop(app);
    }
}

fn initial_url(target: &str, engine: &SearchEngine) -> String {
    let target = target.trim();
    if target.is_empty() {
        return String::new();
    }
    if target.starts_with("file:///") {
        return target.to_string();
    }
    match resolve_with(target, engine) {
        Some(Resolution::Navigate(url)) => url.to_string(),
        Some(Resolution::Search { url, .. }) => url.to_string(),
        None => String::new(),
    }
}

/// A Windows path as a file URL, used by the isolated runtime checks.
fn file_url(path: &str) -> String {
    let path = path.trim().trim_matches('"');
    if path.starts_with("file:///") {
        return path.to_string();
    }
    format!("file:///{}", path.replace('\\', "/"))
}

fn set_app_id() {
    unsafe {
        let id = wide("Alice.Browser");
        let _ = SetCurrentProcessExplicitAppUserModelID(id.as_ptr());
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

const ALICE_MARK: &str = r#"<svg viewBox="4 6 22 22" aria-hidden="true"><path d="M6 25c1.4-9.4 6.4-15 11.4-15 3.4 0 5.4 2.3 5.4 5.6 0 4.8-3.9 9-8.8 9" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"/><circle cx="22.6" cy="9.2" r="1.8" fill="currentColor"/></svg>"#;

const FIND_SCRIPT: &str = r#"
(() => {
  const existing = window.__aliceFind;
  if (existing) { existing.open(); return; }
  const host = document.createElement('div');
  host.id = 'alice-find-root';
  host.style.cssText = 'position:fixed;top:14px;right:18px;z-index:2147483647;display:block';
  const shadow = host.attachShadow({ mode: 'closed' });
  const css = `
    :host{all:initial}
    .bar{display:flex;align-items:center;gap:6px;padding:7px 9px 7px 12px;border-radius:999px;
      background:rgba(20,21,27,.94);border:1px solid rgba(255,255,255,.14);color:#f4f4f7;
      box-shadow:0 18px 46px -20px rgba(0,0,0,.82),inset 0 1px 0 rgba(255,255,255,.09);
      font:13px 'Segoe UI',system-ui,sans-serif;backdrop-filter:blur(18px) saturate(150%);
      -webkit-backdrop-filter:blur(18px) saturate(150%);max-width:calc(100vw - 36px)}
    .mk{width:18px;height:18px;flex:none;color:#9aa4ff}
    input{width:220px;min-width:90px;background:rgba(255,255,255,.07);border:1px solid transparent;
      border-radius:999px;color:inherit;font:inherit;padding:7px 12px;outline:none}
    input::placeholder{color:#858894}
    input:focus{border-color:rgba(154,164,255,.65);background:rgba(255,255,255,.1)}
    .count{min-width:42px;text-align:center;color:#a9abb4;font-variant-numeric:tabular-nums;font-size:11px}
    button{border:0;width:27px;height:27px;border-radius:50%;background:transparent;color:#a9abb4;
      cursor:pointer;font:16px 'Segoe UI Symbol',system-ui;display:grid;place-items:center;padding:0}
    button:hover{background:rgba(255,255,255,.12);color:#fff}
    button:focus-visible{outline:2px solid #9aa4ff;outline-offset:1px}
    button[data-close]{font-size:18px}
    ::selection{background:rgba(111,124,255,.45)}
    @media (max-width:560px){input{width:120px}.bar{gap:4px;padding-left:9px}}
    @media (prefers-reduced-motion:reduce){*{transition:none!important;animation:none!important}}
  `;
  try {
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(css);
    shadow.adoptedStyleSheets = [sheet];
  } catch (_) {
    const style = document.createElement('style');
    style.textContent = css;
    shadow.appendChild(style);
  }
  const bar = document.createElement('div');
  bar.className = 'bar';
  bar.setAttribute('role', 'search');
  bar.setAttribute('aria-label', 'Find in page');
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('class', 'mk');
  svg.setAttribute('viewBox', '4 6 22 22');
  svg.setAttribute('aria-hidden', 'true');
  const arc = document.createElementNS('http://www.w3.org/2000/svg', 'path');
  arc.setAttribute('d', 'M6 25c1.4-9.4 6.4-15 11.4-15 3.4 0 5.4 2.3 5.4 5.6 0 4.8-3.9 9-8.8 9');
  arc.setAttribute('fill', 'none');
  arc.setAttribute('stroke', 'currentColor');
  arc.setAttribute('stroke-width', '1.8');
  arc.setAttribute('stroke-linecap', 'round');
  const dot = document.createElementNS('http://www.w3.org/2000/svg', 'circle');
  dot.setAttribute('cx', '22.6');
  dot.setAttribute('cy', '9.2');
  dot.setAttribute('r', '1.9');
  dot.setAttribute('fill', 'currentColor');
  svg.append(arc, dot);
  const input = document.createElement('input');
  input.id = 'alice-find-input';
  input.type = 'text';
  input.placeholder = 'Find in page';
  input.spellcheck = false;
  input.setAttribute('autocomplete', 'off');
  input.setAttribute('aria-label', 'Find in page');
  const count = document.createElement('span');
  count.id = 'alice-find-count';
  count.className = 'count';
  count.setAttribute('aria-live', 'polite');
  count.textContent = '0/0';
  function makeButton(id, text, label) {
    const button = document.createElement('button');
    button.id = id;
    button.type = 'button';
    button.title = label;
    button.setAttribute('aria-label', label);
    button.textContent = text;
    return button;
  }
  const previous = makeButton('alice-find-prev', '↑', 'Previous match');
  const next = makeButton('alice-find-next', '↓', 'Next match');
  const closeButton = makeButton('alice-find-close', '×', 'Close find');
  closeButton.setAttribute('data-close', '');
  bar.append(svg, input, count, previous, next, closeButton);
  shadow.appendChild(bar);
  const skip = 'script,style,noscript,textarea,select,option,[contenteditable="true"],[data-alice-find]';
  let marks = [];
  let active = -1;
  let query = '';

  function clearHighlights() {
    for (const mark of marks) {
      const parent = mark.parentNode;
      if (!parent) continue;
      parent.replaceChild(document.createTextNode(mark.textContent || ''), mark);
      if (parent.normalize) parent.normalize();
    }
    marks = [];
    active = -1;
  }

  function setActive(index) {
    if (!marks.length) {
      count.textContent = '0/0';
      return;
    }
    active = (index + marks.length) % marks.length;
    marks.forEach((mark, at) => {
      const current = at === active;
      mark.classList.toggle('current', current);
      mark.style.background = current ? '#6f7cff' : 'rgba(111,124,255,.34)';
      mark.style.color = current ? '#101116' : 'inherit';
      mark.style.boxShadow = current ? '0 0 0 1px rgba(255,255,255,.18)' : 'none';
    });
    const mark = marks[active];
    try { mark.scrollIntoView({ block: 'center', inline: 'nearest' }); } catch (_) {}
    count.textContent = (active + 1) + '/' + marks.length;
  }

  function step(delta) {
    if (marks.length) setActive(active + delta);
  }

  function search() {
    clearHighlights();
    query = input.value.trim();
    if (!query) {
      count.textContent = '0/0';
      return;
    }
    const needle = query.toLocaleLowerCase();
    const walker = document.createTreeWalker(document.body || document.documentElement, NodeFilter.SHOW_TEXT, {
      acceptNode(node) {
        if (!node.nodeValue || !node.nodeValue.trim()) return NodeFilter.FILTER_REJECT;
        const parent = node.parentElement;
        if (!parent || parent.closest(skip)) return NodeFilter.FILTER_REJECT;
        return NodeFilter.FILTER_ACCEPT;
      }
    });
    const nodes = [];
    while (walker.nextNode()) nodes.push(walker.currentNode);
    for (const node of nodes) {
      const value = node.nodeValue;
      const hay = value.toLocaleLowerCase();
      const positions = [];
      let at = 0;
      while (at <= hay.length) {
        const found = hay.indexOf(needle, at);
        if (found < 0) break;
        positions.push(found);
        at = found + Math.max(needle.length, 1);
      }
      if (!positions.length) continue;
      const fragment = document.createDocumentFragment();
      let last = 0;
      for (const position of positions) {
        if (position > last) fragment.appendChild(document.createTextNode(value.slice(last, position)));
        const mark = document.createElement('mark');
        mark.className = 'alice-hit';
        mark.style.cssText = 'background:rgba(111,124,255,.34);color:inherit;border-radius:4px;padding:0 2px;box-decoration-break:clone';
        mark.textContent = value.slice(position, position + query.length);
        fragment.appendChild(mark);
        marks.push(mark);
        last = position + query.length;
      }
      if (last < value.length) fragment.appendChild(document.createTextNode(value.slice(last)));
      node.parentNode.replaceChild(fragment, node);
    }
    if (marks.length) setActive(0); else count.textContent = '0/0';
  }

  function open() {
    if (!host.isConnected) document.documentElement.appendChild(host);
    input.focus();
    input.select();
  }

  function close() {
    clearHighlights();
    host.remove();
    input.value = '';
    count.textContent = '0/0';
  }

  input.addEventListener('input', search);
  input.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') { event.preventDefault(); close(); }
    else if (event.key === 'Enter') { event.preventDefault(); step(event.shiftKey ? -1 : 1); }
  });
  previous.addEventListener('click', () => step(-1));
  next.addEventListener('click', () => step(1));
  closeButton.addEventListener('click', close);
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape' && host.isConnected) {
      event.preventDefault();
      close();
      return;
    }
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'f') {
      event.preventDefault();
      open();
    }
  }, true);
  // The find bar is one closed shadow root, so the runtime check drives the
  // same functions the buttons and key handlers use rather than poking at DOM.
  window.__aliceFind = {
    open,
    close,
    type(value) {
      input.value = value;
      input.dispatchEvent(new Event('input', { bubbles: true }));
    },
    next() { step(1); },
    previous() { step(-1); },
    state() {
      return {
        open: host.isConnected,
        count: marks.length,
        active,
        query: input.value,
        highlights: document.querySelectorAll('mark.alice-hit').length
      };
    }
  };
  open();
})();
"#;

/// Drives the find bar through its real listeners and reports the observed
/// state through the document title, which the native title handler reads.
/// `--find-check` writes that JSON to the profile directory and exits.
const FIND_CHECK_SCRIPT: &str = r#"
(() => {
  const result = { error: null };
  let tries = 0;
  function report() {
    document.title = 'ALICE_FIND_RESULT ' + JSON.stringify(result);
  }
  function run() {
    const find = window.__aliceFind;
    if (!find) {
      if (tries++ < 120) return setTimeout(run, 25);
      result.error = 'find bar did not initialise';
      return report();
    }
    try {
      result.injectedOpen = find.state().open;
      find.close();
      document.dispatchEvent(new KeyboardEvent('keydown', { key: 'f', ctrlKey: true, bubbles: true, cancelable: true }));
      result.shortcutOpen = find.state().open;
      find.type('quiet');
      const typed = find.state();
      result.count = typed.count;
      result.activeStart = typed.active;
      find.next();
      find.next();
      result.activeNext = find.state().active;
      find.previous();
      result.activePrev = find.state().active;
      const beforeClose = find.state();
      result.query = beforeClose.query;
      result.highlightsBefore = beforeClose.highlights;
      document.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
      const after = find.state();
      result.escClosed = !after.open;
      result.highlightsAfter = after.highlights;
      result.countAfter = after.count;
    } catch (error) {
      result.error = String(error);
    }
    report();
  }
  run();
})();
"#;

/// Polls the live page until the injected stylesheet hides the two fixture
/// elements, then reports through the document title.
/// `--cosmetic-check` writes that JSON to the profile directory and exits.
const COSMETIC_CHECK_SCRIPT: &str = r#"
(() => {
  const result = { error: null, genericHidden: null, siteHidden: null, otherSiteVisible: null, contentVisible: null };
  let tries = 0;
  function display(id) {
    const el = document.getElementById(id);
    return el ? getComputedStyle(el).display : null;
  }
  function report() {
    document.title = 'ALICE_COSMETIC_RESULT ' + JSON.stringify(result);
  }
  function run() {
    try {
      const generic = display('generic-ad');
      const site = display('site-cookie');
      const other = display('cookie-consent-wrapper');
      const keep = display('keep-me');
      if ((generic !== 'none' || site !== 'none') && tries++ < 40) {
        return setTimeout(run, 50);
      }
      result.genericHidden = generic === 'none';
      result.siteHidden = site === 'none';
      result.otherSiteVisible = other !== null && other !== 'none';
      result.contentVisible = keep !== null && keep !== 'none';
    } catch (error) {
      result.error = String(error);
    }
    report();
  }
  run();
})();
"#;

fn new_tab_html(engine: &SearchEngine) -> String {
    let origin = alice_core::site_origin();
    let mark = ALICE_MARK;
    let action = escape_html(&engine.action());
    let query_key = escape_html(engine.query_key);
    let engine_name = escape_html(engine.name);
    format!(
        "<!doctype html><meta charset=\"utf-8\"><title>New Tab</title>\
         <style>html,body{{height:100%;margin:0}}body{{background:radial-gradient(900px 620px at 50% -12%,#232a3c 0,#121216 60%);color:#f2f2f4;font-family:'Segoe UI Variable Display','Segoe UI',system-ui;font-weight:300;display:grid;place-items:center;min-height:100vh}}\
         main{{width:min(620px,86vw);text-align:center;padding:28px 0}}.brand{{display:flex;align-items:center;justify-content:center;gap:10px;margin-bottom:8px}}.logo{{display:grid;place-items:center;width:34px;height:34px;color:#9aa4ff;filter:drop-shadow(0 0 16px rgba(111,124,255,.4))}}.logo svg{{display:block;width:100%;height:100%}}\
         .wordmark{{font-size:23px;font-weight:300;letter-spacing:.18em;color:#f2f2f4}}.tagline{{color:#9b9eab;font-size:13px;letter-spacing:.02em;margin:0 0 26px}}\
         form{{display:flex;background:rgba(36,38,45,.82);border:1px solid rgba(255,255,255,.1);border-radius:999px;padding:5px 5px 5px 18px;box-shadow:0 18px 48px -24px rgba(0,0,0,.85),inset 0 1px 0 rgba(255,255,255,.05)}}input{{flex:1;min-width:0;background:transparent;border:0;outline:0;color:#f2f2f4;font:300 15px 'Segoe UI',system-ui;padding:9px 4px}}input::placeholder{{color:#7d808a}}\
         button{{background:linear-gradient(150deg,#8792ff,#5d6cff);color:#0f1015;border:0;border-radius:999px;padding:0 19px;font:400 13px 'Segoe UI',system-ui;cursor:pointer;box-shadow:0 8px 20px -12px rgba(111,124,255,.85)}}button:hover{{filter:brightness(1.08)}}\
         .links{{margin-top:22px;display:flex;gap:8px;justify-content:center;flex-wrap:wrap;font-size:12.5px}}a{{color:#9b9eab;text-decoration:none;padding:7px 14px;border-radius:999px;border:1px solid rgba(255,255,255,.08);background:rgba(255,255,255,.02);transition:background .2s,color .2s}}a:hover{{color:#f2f2f4;background:rgba(255,255,255,.07)}}\
         .engine{{margin-top:16px;color:#6f7280;font-size:11px;letter-spacing:.08em;text-transform:uppercase}}\
         :focus-visible{{outline:2px solid #9aa4ff;outline-offset:3px}}@media (prefers-reduced-motion:reduce){{*{{transition:none!important;animation:none!important}}}}\
         </style><main><div class=\"brand\"><span class=\"logo\">{mark}</span><span class=\"wordmark\">alice</span></div><p class=\"tagline\">Nothing between you and the page.</p>\
         <form action=\"{action}\" method=\"get\"><input name=\"{query_key}\" autofocus placeholder=\"Search or enter an address\" aria-label=\"Search\"><button>Search</button></form>\
         <div class=\"links\"><a href=\"{origin}\">Alice</a><a href=\"https://github.com/fuvji/alice\">GitHub</a></div>\
         <div class=\"engine\">Searching with {engine_name}</div></main>"
    )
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
    show_books: bool,
    engine_key: String,
}

fn load_preferences() -> Preferences {
    let mut prefs = Preferences {
        settings: Settings::strict(),
        show_books: true,
        engine_key: "ddg".to_string(),
    };
    let Ok(text) = fs::read_to_string(settings_path()) else {
        return prefs;
    };
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        let on = matches!(value, "1" | "true" | "yes" | "on");
        match key.trim() {
            "block_ads" => prefs.settings.block_ads = on,
            "strip_trackers" => prefs.settings.strip_trackers = on,
            "https_upgrade" => prefs.settings.https_upgrade = on,
            "strict_referrer" => prefs.settings.strict_referrer = on,
            "ephemeral" => prefs.settings.ephemeral = on,
            "bookmarks_bar" => prefs.show_books = on,
            "search_engine" => prefs.engine_key = value.to_ascii_lowercase(),
            _ => {}
        }
    }
    prefs
}

fn save_preferences(settings: Settings, show_books: bool, engine_key: &str) {
    let _ = fs::create_dir_all(app_dir());
    let _ = fs::write(
        settings_path(),
        format!(
            "block_ads={}\nstrip_trackers={}\nhttps_upgrade={}\nstrict_referrer={}\nephemeral={}\nbookmarks_bar={}\nsearch_engine={}\n",
            settings.block_ads as u8,
            settings.strip_trackers as u8,
            settings.https_upgrade as u8,
            settings.strict_referrer as u8,
            settings.ephemeral as u8,
            show_books as u8,
            engine_key,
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
    update_star(app);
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
        _ => "Alice",
    }
}

/// Quote a string for a JavaScript literal. `<` is escaped so an injected
/// stylesheet can never close a script context.
fn js_string(value: &str) -> String {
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

fn cosmetic_script(css: &str) -> String {
    format!(
        "(()=>{{const s=document.createElement('style');s.textContent={};document.documentElement.appendChild(s);}})()",
        js_string(css)
    )
}

/// Apply a toggle or action from the settings page. The click cancels the
/// navigation and re-renders the internal page in place, so the settings tab
/// never turns into a failed `alice:` load.
unsafe fn apply_settings_command(app: &mut App, index: usize, uri: &str) {
    let Some(query) = uri.strip_prefix("alice:settings?") else {
        return;
    };
    let (action, value) = query.split_once('=').unwrap_or((query, ""));
    match (action, value) {
        ("toggle", "block_ads") => app.settings.block_ads = !app.settings.block_ads,
        ("toggle", "https_upgrade") => app.settings.https_upgrade = !app.settings.https_upgrade,
        ("toggle", "strip_trackers") => app.settings.strip_trackers = !app.settings.strip_trackers,
        ("toggle", "strict_referrer") => {
            app.settings.strict_referrer = !app.settings.strict_referrer
        }
        ("toggle", "ephemeral") => app.settings.ephemeral = !app.settings.ephemeral,
        ("toggle", "bookmarks_bar") => app.show_books = !app.show_books,
        ("engine", "next") => {
            app.engine_key = next_engine(&app.engine_key).key.to_string();
        }
        ("clear", "history") => {
            app.history.clear();
            save_history(&app.history);
        }
        ("clear", "cache") => app.session.wipe(),
        _ => return,
    }
    save_preferences(app.settings, app.show_books, &app.engine_key);
    app.session = Session::new(app.settings);
    if let Some(active) = active_index(app) {
        if let Some(url) = Url::parse(&app.tabs[active].url) {
            app.session.set_top_level(&url.host.to_string());
        }
    }
    app.tabs[index].url = "alice:settings".to_string();
    app.tabs[index].title = "Settings".to_string();
    app.tabs[index].pending_document.clear();
    let html = internal_page_html(app, "alice:settings");
    let core = app.tabs[index].core;
    if !core.is_null() {
        webview2::core_navigate_to_string(core, &html);
    }
    if active_index(app) == Some(index) {
        show_address(app, "alice:settings");
        update_window_title(app);
        layout(app);
    }
    InvalidateRect(app.hwnd, ptr::null(), 1);
}

fn toggle_row(label: &str, detail: &str, key: &str, on: bool) -> String {
    format!(
        "<a class=\"row\" href=\"alice:settings?toggle={}\"><span class=\"copy\"><span class=\"label\">{}</span><small>{}</small></span><span class=\"switch{}\"><i></i></span></a>",
        key,
        escape_html(label),
        escape_html(detail),
        if on { " on" } else { "" },
    )
}

fn page_shell(title: &str, body: &str) -> String {
    let mark = ALICE_MARK;
    format!(
        "<!doctype html><meta charset=\"utf-8\"><title>{title}</title>\
         <style>html,body{{margin:0;background:radial-gradient(900px 620px at 18% -18%,#252f48 0,#17171a 55%);color:#f2f2f4;font-family:'Segoe UI Variable Display','Segoe UI',system-ui;min-height:100%}}\
         main{{max-width:820px;margin:0 auto;padding:48px 28px 84px}}.brand{{display:flex;align-items:center;gap:11px;margin-bottom:46px;color:#9aa4ff}}.brand>span{{display:inline-flex}}.brand svg{{width:28px;height:28px;filter:drop-shadow(0 0 14px rgba(111,124,255,.4))}}.brand .name{{font-size:18px;font-weight:300;letter-spacing:.16em;color:#f2f2f4}}.brand .crumb{{margin-left:auto;color:#686b75;font-size:12px;letter-spacing:.04em}}\
         h1{{font-size:34px;font-weight:300;letter-spacing:-.015em;margin:0 0 8px}}h2{{font-size:11px;text-transform:uppercase;letter-spacing:.14em;color:#9aa4ff;margin:32px 0 10px}}\
         .sub{{color:#a9abb4;font-size:13.5px;line-height:1.65;margin:0 0 28px}}.sub code{{color:#c8ccff;background:rgba(255,255,255,.06);padding:2px 7px;border-radius:8px}}\
         a{{color:#aeb6ff;text-decoration:none}}a:hover{{color:#fff;text-decoration:underline;text-underline-offset:3px}}\
         ul{{list-style:none;padding:0;margin:0;display:flex;flex-direction:column;gap:9px}}li{{background:rgba(255,255,255,.035);border:1px solid rgba(255,255,255,.075);border-radius:18px;padding:15px 18px;transition:background .2s,border-color .2s}}li:hover{{background:rgba(255,255,255,.065);border-color:rgba(154,164,255,.25)}}\
         li a{{font-size:15px}}li .u{{display:block;color:#747781;font-size:12px;margin-top:5px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}\
         .empty{{color:#a9abb4;padding:22px;border-radius:18px;background:rgba(255,255,255,.03);border:1px solid rgba(255,255,255,.06)}}\
         .on{{color:#8ee6a8}} .off{{color:#ff9d9d}} :focus-visible{{outline:2px solid #9aa4ff;outline-offset:3px}}\
         .rows{{display:flex;flex-direction:column;gap:2px;border:1px solid rgba(255,255,255,.07);border-radius:22px;overflow:hidden;background:rgba(255,255,255,.025)}}\
         a.row,.row{{display:flex;align-items:center;gap:18px;padding:14px 18px;color:inherit;text-decoration:none;border-bottom:1px solid rgba(255,255,255,.055);transition:background .18s ease}}\
         a.row:last-child,.row:last-child{{border-bottom:0}}a.row:hover{{background:rgba(255,255,255,.055);text-decoration:none}}\
         .row .copy{{display:flex;flex-direction:column;gap:2px;min-width:0}}.row .label{{font-weight:400;font-size:14px}}.row small{{color:#8c8f9b;font-size:12px;line-height:1.45}}.row .value{{margin-left:auto;color:#b4b7c3;font-size:13px;white-space:nowrap}}\
         .switch{{margin-left:auto;flex:none;width:38px;height:22px;border-radius:999px;background:rgba(255,255,255,.12);position:relative;transition:background .2s ease}}\
         .switch i{{position:absolute;left:3px;top:3px;width:16px;height:16px;border-radius:50%;background:#b9bcc8;transition:transform .2s ease,background .2s ease}}\
         .switch.on{{background:rgba(124,140,255,.85)}}.switch.on i{{transform:translateX(16px);background:#fff}}\
         .stats{{display:grid;grid-template-columns:repeat(4,1fr);gap:10px}}.stat{{padding:15px 18px;border-radius:18px;background:rgba(255,255,255,.035);border:1px solid rgba(255,255,255,.07)}}\
         .stat span{{display:block;font-size:10.5px;letter-spacing:.1em;text-transform:uppercase;color:#7f828e}}.stat .v{{display:block;font-weight:200;font-size:23px;letter-spacing:-.03em;margin-top:3px;font-variant-numeric:tabular-nums}}.host{{color:#f2f2f4;font-weight:400}}\
         .actions{{display:flex;gap:8px;flex-wrap:wrap;margin-top:14px}}.mini{{font-size:12.5px;color:#c9cdd8;padding:9px 15px;border-radius:999px;border:1px solid rgba(255,255,255,.1);background:rgba(255,255,255,.04);text-decoration:none}}\
         .mini:hover{{background:rgba(255,255,255,.09);color:#fff;text-decoration:none}}\
         @media (max-width:560px){{.stats{{grid-template-columns:1fr 1fr}}}}\
         @media (prefers-reduced-motion:reduce){{*{{transition:none!important;animation:none!important}}}}\
         </style>\
         <main><div class=\"brand\"><span>{mark}</span><span class=\"name\">alice</span><span class=\"crumb\">{title}</span></div><h1>{title}</h1><div class=\"sub\">{}</div>{body}</main>",
        escape_html(&format!("{} / {}", alice_core::CODENAME, alice_core::VERSION)),
    )
}

fn internal_page_html(app: &App, page: &str) -> String {
    match page {
        "alice:bookmarks" => {
            let mut list = String::new();
            for bookmark in &app.bookmarks {
                list.push_str(&format!(
                    "<li><a href=\"{}\">{}</a><span class=\"u\">{}</span></li>",
                    escape_html(&bookmark.url),
                    escape_html(&bookmark.title),
                    escape_html(&bookmark.url),
                ));
            }
            let body = if list.is_empty() {
                "<div class=\"empty\">No bookmarks yet. Open a page and press the ☆ in the toolbar.</div>".to_string()
            } else {
                format!("<ul>{list}</ul>")
            };
            page_shell("Bookmarks", &body)
        }
        "alice:history" => {
            let mut list = String::new();
            for entry in &app.history {
                list.push_str(&format!(
                    "<li><a href=\"{}\">{}</a><span class=\"u\">{}</span></li>",
                    escape_html(&entry.url),
                    escape_html(&entry.title),
                    escape_html(&entry.url),
                ));
            }
            let body = if list.is_empty() {
                "<div class=\"empty\">No history yet. Pages you visit are listed here, newest first.</div>".to_string()
            } else {
                format!("<ul>{list}</ul>")
            };
            page_shell("History", &body)
        }
        "alice:settings" => {
            let stats = app.session.filter_stats();
            let counters = app.session.stats();
            let current = engine(&app.engine_key);
            let body = format!(
                "<h2>Search</h2><div class=\"rows\"><a class=\"row\" href=\"alice:settings?engine=next\"><span class=\"copy\"><span class=\"label\">Default search engine</span><small>Used by the address bar and New Tab. Type !g, !gh, !w or !yt for one-off bangs.</small></span><span class=\"value\">{}</span></a></div>\
                 <h2>Protection</h2><div class=\"rows\">{}{}{}{}{}</div>\
                 <h2>Interface</h2><div class=\"rows\">{}</div>\
                 <h2>Session</h2><div class=\"stats\"><div class=\"stat\"><span>Host rules</span><span class=\"v\">{}</span></div><div class=\"stat\"><span>Site rules</span><span class=\"v\">{}</span></div><div class=\"stat\"><span>Blocked</span><span class=\"v\">{}</span></div><div class=\"stat\"><span>Requests</span><span class=\"v\">{}</span></div></div>\
                 <div class=\"actions\"><a class=\"mini\" href=\"alice:settings?clear=history\">Clear history</a><a class=\"mini\" href=\"alice:settings?clear=cache\">Wipe session cache</a></div>\
                 <h2>Where</h2><p class=\"sub\">Everything local to this Windows account under <code>%LOCALAPPDATA%\\Alice</code> — {} bookmarks, {} history entries. The profile is erased on every launch while <span class=\"label\">Erase session data</span> is on. WebView2 cannot load Chromium extensions, so uBlock Origin's host, privacy, badware, annoyances and cosmetic rules are compiled into the engine. Requests lose client hints and cross-site referrers, and hidden tabs sleep after a short idle time.</p>",
                escape_html(current.name),
                toggle_row("Block ads, trackers & telemetry", "uBlock Origin host rules answer before a socket opens; site rules hide cookie notices and overlays.", "block_ads", app.settings.block_ads),
                toggle_row("Upgrade links to HTTPS", "Plain HTTP is rewritten before the request leaves the app.", "https_upgrade", app.settings.https_upgrade),
                toggle_row("Strip tracking parameters", "utm_*, fbclid, gclid and 53 other identifiers are removed in place.", "strip_trackers", app.settings.strip_trackers),
                toggle_row("Withhold cross-site referrers", "Other sites never learn which page sent you.", "strict_referrer", app.settings.strict_referrer),
                toggle_row("Erase session data", "Cookies, cache and storage are deleted before each launch.", "ephemeral", app.settings.ephemeral),
                toggle_row("Bookmarks bar", "A compact Helium-style strip under the toolbar.", "bookmarks_bar", app.show_books),
                stats.rules,
                stats.site_cosmetic,
                counters.blocked,
                counters.requests,
                app.bookmarks.len(),
                app.history.len(),
            );
            page_shell("Settings", &body)
        }
        _ => page_shell("Alice", "<div class=\"empty\">Unknown internal page.</div>"),
    }
}

unsafe fn open_internal(app: &mut App, page: &str) {
    let id = new_tab(app, page.to_string(), true);
    if id == 0 {
        log(&format!("could not open internal page {page}"));
    }
}

fn save_settings_action(app: &mut App) {
    save_preferences(app.settings, app.show_books, &app.engine_key);
    app.session = Session::new(app.settings);
    if let Some(index) = active_index(app) {
        if let Some(url) = Url::parse(&app.tabs[index].url) {
            app.session.set_top_level(&url.host.to_string());
        }
    }
}

unsafe fn show_app_menu(app: &mut App) {
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return;
    }
    let add = |id: usize, label: &str| {
        let text = wide(label);
        unsafe {
            AppendMenuW(menu, MF_STRING, id, text.as_ptr());
        }
    };
    add(MENU_NEW_TAB, "New tab");
    add(MENU_FIND, "Find in page");
    unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null()) };
    add(
        MENU_BOOKMARK,
        if page_is_bookmarked(app) {
            "Remove bookmark"
        } else {
            "Bookmark this page"
        },
    );
    add(MENU_BOOKMARKS, "Bookmarks");
    add(MENU_HISTORY, "History");
    add(MENU_TOGGLE_BOOKS, "Bookmarks bar");
    unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null()) };
    add(MENU_ZOOM_IN, "Zoom in");
    add(MENU_ZOOM_OUT, "Zoom out");
    add(MENU_ZOOM_RESET, "Reset zoom");
    unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null()) };
    add(MENU_TOGGLE_ADS, "Block ads & trackers");
    add(MENU_TOGGLE_HTTPS, "Upgrade links to HTTPS");
    add(MENU_TOGGLE_TRACKERS, "Remove tracking parameters");
    unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null()) };
    add(MENU_SETTINGS, "Settings");
    add(MENU_UPDATE, "Check for updates");
    add(MENU_CLEAR_HISTORY, "Clear history");
    add(MENU_ABOUT, "About Alice");
    unsafe {
        if app.show_books {
            CheckMenuItem(menu, MENU_TOGGLE_BOOKS as u32, MF_CHECKED);
        }
        if app.settings.block_ads {
            CheckMenuItem(menu, MENU_TOGGLE_ADS as u32, MF_CHECKED);
        }
        if app.settings.https_upgrade {
            CheckMenuItem(menu, MENU_TOGGLE_HTTPS as u32, MF_CHECKED);
        }
        if app.settings.strip_trackers {
            CheckMenuItem(menu, MENU_TOGGLE_TRACKERS as u32, MF_CHECKED);
        }
        let mut client: RECT = std::mem::zeroed();
        GetClientRect(app.hwnd, &mut client);
        let bar = toolbar_layout(app, client.right);
        let mut point = POINT {
            x: bar.menu.right,
            y: bar.menu.bottom,
        };
        ClientToScreen(app.hwnd, &mut point);
        let anchor = RECT {
            left: point.x,
            top: point.y,
            right: point.x,
            bottom: point.y,
        };
        SetForegroundWindow(app.hwnd);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_RIGHTALIGN,
            anchor.right,
            anchor.bottom,
            0,
            app.hwnd,
            ptr::null(),
        );
        DestroyMenu(menu);
        PostMessageW(app.hwnd, WM_NULL, 0, 0);
        if command > 0 {
            handle_menu_command(app, command as usize);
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
        MENU_TOGGLE_BOOKS => toggle_books_bar(app),
        MENU_UPDATE => {
            new_tab(
                app,
                "https://github.com/fuvji/alice/releases/latest".to_string(),
                true,
            );
        }
        MENU_ZOOM_IN => zoom_active(app, 0.1),
        MENU_ZOOM_OUT => zoom_active(app, -0.1),
        MENU_ZOOM_RESET => zoom_active(app, 0.0),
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
        MENU_CLEAR_HISTORY => {
            app.history.clear();
            save_history(&app.history);
            log("history cleared");
        }
        MENU_ABOUT => show_about(app),
        MENU_FIND => find_in_page(app),
        _ => {}
    }
}

/// The bookmarks strip is drawn by the same paint pass that owns the tabs, so
/// it never adds a child window or a layout pass of its own.
fn book_hits(app: &App, width: i32) -> Vec<BookHit> {
    let pad = scaled(app, PAD);
    let gap = scaled(app, 6);
    let top = scaled(app, TABS + TOOLBAR + 5);
    let bottom = top + scaled(app, BOOKS - 11);
    let mut hits = Vec::with_capacity(app.bookmarks.len());
    let mut x = pad;
    for bookmark in app.bookmarks.iter().take(24) {
        let label = if bookmark.title.is_empty() {
            &bookmark.url
        } else {
            &bookmark.title
        };
        let text_width = label.chars().count() as i32 * scaled(app, 7);
        let item_width = (text_width + scaled(app, 22)).clamp(scaled(app, 58), scaled(app, 190));
        if x + item_width > width - pad {
            break;
        }
        hits.push(BookHit {
            rect: RECT {
                left: x,
                top,
                right: x + item_width,
                bottom,
            },
            url: bookmark.url.clone(),
        });
        x += item_width + gap;
    }
    hits
}

unsafe fn bookmark_click(app: &mut App, x: i32, y: i32, width: i32) {
    let hits = book_hits(app, width);
    for hit in &hits {
        if inside(&hit.rect, x, y) {
            let Some(resolution) = resolve(&hit.url) else {
                return;
            };
            let url = match resolution {
                Resolution::Navigate(url) => url,
                Resolution::Search { url, .. } => url,
            };
            navigate_url(app, &url);
            return;
        }
    }
}

unsafe fn toggle_books_bar(app: &mut App) {
    app.show_books = !app.show_books;
    save_preferences(app.settings, app.show_books, &app.engine_key);
    unsafe {
        layout(app);
        InvalidateRect(app.hwnd, ptr::null(), 1);
    }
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

unsafe fn zoom_active(app: &App, delta: f64) {
    let controller = active_index(app)
        .map(|index| app.tabs[index].controller)
        .unwrap_or(ptr::null_mut());
    if controller.is_null() {
        return;
    }
    let current = unsafe { webview2::controller_zoom(controller) };
    let target = if delta == 0.0 {
        1.0
    } else {
        (current + delta).clamp(0.5, 3.0)
    };
    unsafe { webview2::controller_put_zoom(controller, target) };
}

unsafe fn show_about(app: &App) {
    let stats = app.session.stats();
    let filter = app.session.filter_stats();
    let text = format!(
        "Alice {} ({})\n\nA native browser built on alice-core and WebView2.\n\n{} filter rules · {} requests · {} blocked · {} trackers removed · {} upgraded\n\nBookmarks: {} · History: {}",
        alice_core::VERSION,
        alice_core::CODENAME,
        filter.rules,
        stats.requests,
        stats.blocked,
        stats.trackers_removed,
        stats.upgraded,
        app.bookmarks.len(),
        app.history.len(),
    );
    let text = wide(&text);
    let title = wide("About Alice");
    unsafe {
        MessageBoxW(app.hwnd, text.as_ptr(), title.as_ptr(), MB_OK);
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
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL,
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

/// One geometry source for the toolbar, shared by layout, paint and hit tests.
fn toolbar_layout(app: &App, width: i32) -> Toolbar {
    let tabs = scaled(app, TABS);
    let toolbar = scaled(app, TOOLBAR);
    let button = scaled(app, BUTTON);
    let gap = scaled(app, GAP);
    let pad = scaled(app, PAD);
    let field = scaled(app, FIELD);
    let top = tabs + (toolbar - field) / 2;
    let bottom = top + field;
    let mut x = pad;
    let back = RECT {
        left: x,
        top,
        right: x + button,
        bottom,
    };
    x += button + gap;
    let forward = RECT {
        left: x,
        top,
        right: x + button,
        bottom,
    };
    x += button + gap;
    let reload = RECT {
        left: x,
        top,
        right: x + button,
        bottom,
    };
    x += button + gap + scaled(app, 4);
    let edit_width = (width - x - pad - 2 * button - 2 * gap).max(scaled(app, 120));
    let edit = RECT {
        left: x,
        top,
        right: x + edit_width,
        bottom,
    };
    x = edit.right + gap;
    let star = RECT {
        left: x,
        top,
        right: x + button,
        bottom,
    };
    x += button + gap;
    let menu = RECT {
        left: x,
        top,
        right: x + button,
        bottom,
    };
    Toolbar {
        back,
        forward,
        reload,
        edit,
        star,
        menu,
    }
}

unsafe fn layout(app: &mut App) {
    let mut client: RECT = std::mem::zeroed();
    if GetClientRect(app.hwnd, &mut client) == 0 {
        return;
    }
    let tabs = scaled(app, TABS);
    let toolbar = scaled(app, TOOLBAR);
    let bar = toolbar_layout(app, client.right);

    if !app.edit.is_null() {
        let field = scaled(app, FIELD);
        MoveWindow(
            app.edit,
            bar.edit.left,
            bar.edit.top,
            bar.edit.right - bar.edit.left,
            field,
            1,
        );
        let width = bar.edit.right - bar.edit.left;
        let radius = (field / 2).max(2);
        let region = CreateRoundRectRgn(0, 0, width + 1, field + 1, radius, radius);
        if !region.is_null() {
            SetWindowRgn(app.edit, region, 1);
        }
        let margins = 10isize | (10isize << 16);
        SendMessageW(app.edit, EM_SETMARGINS, 1, margins);
    }

    if let Some(index) = active_index(app) {
        let controller = app.tabs[index].controller;
        if !controller.is_null() {
            let bounds = RECT {
                left: 0,
                top: tabs
                    + toolbar
                    + if app.show_books {
                        scaled(app, BOOKS)
                    } else {
                        0
                    },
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
    let radius = radius.clamp(1, width.min(height) / 2);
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

/// Vector chrome icons. Drawing them with GDI removes any dependency on an
/// installed symbol font, so the toolbar cannot degrade into tofu boxes and
/// every stroke scales with the rect instead of a fixed point size.
unsafe fn draw_icon(dc: HDC, icon: Icon, rect: &RECT, color: u32) {
    let width = (rect.right - rect.left).max(1);
    let height = (rect.bottom - rect.top).max(1);
    let cx = (rect.left + rect.right) / 2;
    let cy = (rect.top + rect.bottom) / 2;
    let size = width.min(height) as f32;
    let unit = (size / 14.0).max(1.0);
    let thick = (size * 0.07).round().max(1.0) as i32;
    let pen = unsafe { CreatePen(PS_SOLID as i32, thick, color) };
    let old_pen = if pen.is_null() {
        ptr::null_mut()
    } else {
        unsafe { SelectObject(dc, pen as *mut c_void) }
    };

    let line = |x1: f32, y1: f32, x2: f32, y2: f32| unsafe {
        MoveToEx(dc, x1.round() as i32, y1.round() as i32, ptr::null_mut());
        LineTo(dc, x2.round() as i32, y2.round() as i32);
    };

    match icon {
        Icon::Back | Icon::Forward => {
            let dir = if matches!(icon, Icon::Back) {
                1.0
            } else {
                -1.0
            };
            let tip = cx as f32 - dir * 4.2 * unit;
            let tail = cx as f32 + dir * 4.2 * unit;
            line(tail, cy as f32 - 4.0 * unit, tip, cy as f32);
            line(tip, cy as f32, tail, cy as f32 + 4.0 * unit);
            line(tip, cy as f32, cx as f32 + dir * 1.2 * unit, cy as f32);
        }
        Icon::Reload => {
            let r = 4.6 * unit;
            let mut points = [POINT { x: 0, y: 0 }; 13];
            for (index, point) in points.iter_mut().enumerate() {
                let angle = (-60.0 + index as f32 * 22.5) * std::f32::consts::PI / 180.0;
                point.x = cx + (angle.cos() * r).round() as i32;
                point.y = cy + (angle.sin() * r).round() as i32;
            }
            unsafe {
                Polyline(dc, points.as_ptr(), points.len() as i32);
            }
            let angle = 210.0 * std::f32::consts::PI / 180.0;
            let end_x = cx as f32 + angle.cos() * r;
            let end_y = cy as f32 + angle.sin() * r;
            let tan_x = -angle.sin();
            let tan_y = angle.cos();
            let normal_x = -tan_y;
            let normal_y = tan_x;
            let arrow = [
                POINT {
                    x: (end_x + tan_x * 2.2 * unit).round() as i32,
                    y: (end_y + tan_y * 2.2 * unit).round() as i32,
                },
                POINT {
                    x: (end_x - tan_x * 0.6 * unit + normal_x * 2.0 * unit).round() as i32,
                    y: (end_y - tan_y * 0.6 * unit + normal_y * 2.0 * unit).round() as i32,
                },
                POINT {
                    x: (end_x - tan_x * 0.6 * unit - normal_x * 2.0 * unit).round() as i32,
                    y: (end_y - tan_y * 0.6 * unit - normal_y * 2.0 * unit).round() as i32,
                },
            ];
            let brush = unsafe { CreateSolidBrush(color) };
            let old_brush = unsafe { SelectObject(dc, brush) };
            unsafe {
                Polygon(dc, arrow.as_ptr(), 3);
                SelectObject(dc, old_brush);
                DeleteObject(brush);
            }
        }
        Icon::Close => {
            line(
                cx as f32 - 3.6 * unit,
                cy as f32 - 3.6 * unit,
                cx as f32 + 3.6 * unit,
                cy as f32 + 3.6 * unit,
            );
            line(
                cx as f32 + 3.6 * unit,
                cy as f32 - 3.6 * unit,
                cx as f32 - 3.6 * unit,
                cy as f32 + 3.6 * unit,
            );
        }
        Icon::Plus => {
            line(
                cx as f32 - 4.0 * unit,
                cy as f32,
                cx as f32 + 4.0 * unit,
                cy as f32,
            );
            line(
                cx as f32,
                cy as f32 - 4.0 * unit,
                cx as f32,
                cy as f32 + 4.0 * unit,
            );
        }
        Icon::More => {
            let brush = unsafe { CreateSolidBrush(color) };
            let old_brush = unsafe { SelectObject(dc, brush) };
            let dot = (1.35 * unit).round().max(1.0) as i32;
            for offset in [-4.4f32, 0.0, 4.4] {
                let x = cx + (offset * unit).round() as i32;
                unsafe { Ellipse(dc, x - dot, cy - dot, x + dot, cy + dot) };
            }
            unsafe {
                SelectObject(dc, old_brush);
                DeleteObject(brush);
            }
        }
        Icon::Star | Icon::StarFilled => {
            let mut points = [POINT { x: 0, y: 0 }; 10];
            for (index, point) in points.iter_mut().enumerate() {
                let radius = if index % 2 == 0 { 4.9 } else { 2.1 } * unit;
                let angle =
                    -std::f32::consts::FRAC_PI_2 + index as f32 * std::f32::consts::PI / 5.0;
                point.x = cx + (angle.cos() * radius).round() as i32;
                point.y = cy + (angle.sin() * radius).round() as i32;
            }
            if matches!(icon, Icon::StarFilled) {
                let brush = unsafe { CreateSolidBrush(color) };
                let old_brush = unsafe { SelectObject(dc, brush) };
                unsafe {
                    Polygon(dc, points.as_ptr(), 10);
                    SelectObject(dc, old_brush);
                    DeleteObject(brush);
                }
            } else {
                let hollow = unsafe { GetStockObject(NULL_BRUSH) };
                let old_brush = unsafe { SelectObject(dc, hollow) };
                unsafe {
                    Polygon(dc, points.as_ptr(), 10);
                    SelectObject(dc, old_brush);
                }
            }
        }
    }

    if !pen.is_null() {
        unsafe {
            SelectObject(dc, old_pen);
            DeleteObject(pen);
        }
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
    FillRect(dc, &client, app.brush_bg);

    let tabs = scaled(app, TABS);
    let toolbar = scaled(app, TOOLBAR);
    let tab_bar = RECT {
        left: 0,
        top: 0,
        right: client.right,
        bottom: tabs,
    };
    FillRect(dc, &tab_bar, app.brush_bar);
    let toolbar_bar = RECT {
        left: 0,
        top: tabs,
        right: client.right,
        bottom: tabs + toolbar,
    };
    FillRect(dc, &toolbar_bar, app.brush_bar);
    let line = RECT {
        left: 0,
        top: tabs + toolbar - 1,
        right: client.right,
        bottom: tabs + toolbar,
    };
    FillRect(dc, &line, app.brush_line);

    let bar = toolbar_layout(app, client.right);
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
        let hot = app.hover == Some(tool) || app.pressed == Some(tool);
        fill_round(
            dc,
            &rect,
            if hot { app.brush_hot } else { app.brush_button },
            scaled(app, 10),
        );
        let color = if tool == Tool::Star && page_is_bookmarked(app) {
            ACCENT
        } else {
            TEXT
        };
        draw_icon(dc, icon, &rect, color);
    }

    if app.show_books {
        let books_bar = RECT {
            left: 0,
            top: tabs + toolbar,
            right: client.right,
            bottom: tabs + toolbar + scaled(app, BOOKS),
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
        SetBkMode(dc, 1);
        if books.is_empty() {
            let hint = wide("Bookmark a page with Ctrl+D to pin it here");
            let mut hint_rect = RECT {
                left: scaled(app, PAD) + 6,
                top: books_bar.top,
                right: client.right - scaled(app, PAD),
                bottom: books_bar.bottom,
            };
            SetTextColor(dc, TEXT_DIM);
            DrawTextW(
                dc,
                hint.as_ptr(),
                -1,
                &mut hint_rect,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        } else {
            for hit in &books {
                fill_round(dc, &hit.rect, app.brush_button, scaled(app, 8));
                let label = app
                    .bookmarks
                    .iter()
                    .find(|bookmark| bookmark.url == hit.url)
                    .map(|bookmark| {
                        if bookmark.title.is_empty() {
                            bookmark.url.clone()
                        } else {
                            bookmark.title.clone()
                        }
                    })
                    .unwrap_or_else(|| hit.url.clone());
                let text = wide(&label);
                let mut text_rect = RECT {
                    left: hit.rect.left + scaled(app, 9),
                    top: hit.rect.top,
                    right: hit.rect.right - scaled(app, 7),
                    bottom: hit.rect.bottom,
                };
                SetTextColor(dc, TEXT);
                DrawTextW(
                    dc,
                    text.as_ptr(),
                    -1,
                    &mut text_rect,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
        }
        SelectObject(dc, old_font);
    }

    let (hits, new_tab) = tab_hits(app, client.right);
    let active = active_id(app);
    let old_font = SelectObject(dc, app.font_ui as *mut c_void);
    SetBkMode(dc, 1);

    for hit in &hits {
        let is_active = active == Some(hit.id);
        if is_active {
            let tab_fill = RECT {
                left: hit.rect.left + 2,
                top: hit.rect.top + 4,
                right: hit.rect.right - 2,
                bottom: hit.rect.bottom - 2,
            };
            fill_round(dc, &tab_fill, app.brush_button, 9);
            let underline = RECT {
                left: hit.rect.left + 12,
                top: hit.rect.bottom - 4,
                right: hit.rect.right - 12,
                bottom: hit.rect.bottom - 1,
            };
            fill_round(dc, &underline, app.brush_accent, 2);
        }

        let title = app
            .tabs
            .iter()
            .find(|tab| tab.id == hit.id)
            .map(|tab| {
                if tab.title.is_empty() {
                    "New Tab".to_string()
                } else {
                    tab.title.clone()
                }
            })
            .unwrap_or_else(|| "New Tab".to_string());
        let text = wide(&title);
        let mut text_rect = RECT {
            left: hit.rect.left + 10,
            top: hit.rect.top,
            right: hit.close.left - 4,
            bottom: hit.rect.bottom,
        };
        SetTextColor(dc, if is_active { TEXT } else { TEXT_DIM });
        DrawTextW(
            dc,
            text.as_ptr(),
            -1,
            &mut text_rect,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        draw_icon(
            dc,
            Icon::Close,
            &hit.close,
            if is_active { TEXT_DIM } else { TEXT_DIM },
        );
    }

    draw_icon(dc, Icon::Plus, &new_tab, TEXT_DIM);
    SelectObject(dc, old_font);
    EndPaint(hwnd, &paint);
}

fn tab_hits(app: &App, width: i32) -> (Vec<TabHit>, RECT) {
    let tabs = scaled(app, TABS);
    let pad = scaled(app, PAD);
    let gap = scaled(app, 4);
    let new_width = scaled(app, NEW_TAB);
    let min_width = scaled(app, TAB_MIN);
    let max_width = scaled(app, TAB_MAX);
    let count = app.tabs.len() as i32;
    let usable = (width - 2 * pad - new_width - gap * (count + 1)).max(0);
    let tab_width = if count > 0 {
        (usable / count).clamp(min_width, max_width)
    } else {
        0
    };
    let top = scaled(app, 4);
    let bottom = (tabs - scaled(app, 4)).max(top + 1);

    let mut hits = Vec::with_capacity(app.tabs.len());
    let mut x = pad;
    for tab in &app.tabs {
        let rect = RECT {
            left: x,
            top,
            right: x + tab_width,
            bottom,
        };
        let close = RECT {
            left: rect.right - scaled(app, 26),
            top: rect.top + (rect.bottom - rect.top) / 2 - scaled(app, 10),
            right: rect.right - scaled(app, 6),
            bottom: rect.top + (rect.bottom - rect.top) / 2 + scaled(app, 10),
        };
        hits.push(TabHit {
            id: tab.id,
            rect,
            close,
        });
        x += tab_width + gap;
    }

    let new_tab = RECT {
        left: x,
        top,
        right: x + new_width,
        bottom,
    };
    (hits, new_tab)
}

fn inside(rect: &RECT, x: i32, y: i32) -> bool {
    x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_SIZE => {
                if !APP.is_null() {
                    let app = app();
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
                    } else if w == TIMER_CHECK {
                        idle_check_tick(app);
                    }
                }
                0
            }
            WM_ACTIVATE => {
                let result = DefWindowProcW(hwnd, msg, w, l);
                if !APP.is_null() {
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
                    let mut client: RECT = std::mem::zeroed();
                    GetClientRect(app.hwnd, &mut client);
                    let bar = toolbar_layout(app, client.right);
                    if let Some(tool) = bar.tool_at(x, y) {
                        app.pressed = Some(tool);
                        InvalidateRect(app.hwnd, ptr::null(), 0);
                    } else {
                        app.pressed = None;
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
                        if toolbar_layout(app, client.right).tool_at(x, y) == Some(tool) {
                            activate_tool(app, tool);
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
                    let tool = if y >= scaled(app, TABS) && y < scaled(app, TABS + TOOLBAR) {
                        toolbar_layout(app, client.right).tool_at(x, y)
                    } else {
                        None
                    };
                    if app.hover != tool {
                        app.hover = tool;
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
                    if app.hover.is_some() {
                        app.hover = None;
                        InvalidateRect(app.hwnd, ptr::null(), 0);
                    }
                }
                0
            }
            WM_MBUTTONDOWN => {
                if !APP.is_null() {
                    let x = (l as u32 & 0xffff) as i16 as i32;
                    let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                    middle_click(x, y);
                }
                0
            }
            WM_KEYDOWN => {
                if !APP.is_null() {
                    handle_shortcut(app(), w as i32, false);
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
            WM_APP_HISTORY => {
                if !APP.is_null() {
                    open_internal(app(), "alice:history");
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
    let tabs = scaled(app, TABS);
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(app.hwnd, &mut client);
    if y >= tabs {
        if app.show_books {
            let books_top = tabs + scaled(app, TOOLBAR);
            if y >= books_top && y < books_top + scaled(app, BOOKS) {
                bookmark_click(app, x, y, client.right);
            }
        }
        return;
    }
    let (hits, new_rect) = tab_hits(app, client.right);

    for hit in &hits {
        if inside(&hit.close, x, y) {
            close_tab(app, hit.id);
            return;
        }
    }
    for hit in &hits {
        if inside(&hit.rect, x, y) {
            activate_tab(app, hit.id);
            return;
        }
    }
    if inside(&new_rect, x, y) {
        new_tab(app, String::new(), true);
    }
}

unsafe fn middle_click(x: i32, y: i32) {
    let app = app();
    let tabs = scaled(app, TABS);
    if y >= tabs {
        return;
    }
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(app.hwnd, &mut client);
    let (hits, _) = tab_hits(app, client.right);
    for hit in &hits {
        if inside(&hit.rect, x, y) {
            close_tab(app, hit.id);
            return;
        }
    }
}

unsafe fn new_tab(app: &mut App, url: String, activate: bool) -> usize {
    if app.env.is_null() {
        return 0;
    }
    let id = app.next_tab;
    app.next_tab += 1;
    app.tabs.push(Tab {
        id,
        controller: ptr::null_mut(),
        core: ptr::null_mut(),
        title: "New Tab".to_string(),
        url,
        pending_document: String::new(),
        last_active: GetTickCount64(),
        suspended: false,
        suspend_pending: false,
        memory_low: false,
    });
    log(&format!("tab {id} opened"));
    let index = app.tabs.len() - 1;
    if activate || active_index(app).is_none() {
        app.active = index;
    }
    let handler =
        webview2::controller_handler(app as *mut App as *mut c_void, id, controller_created);
    let hr = webview2::env_create_controller(app.env, app.hwnd, handler);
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
        InvalidateRect(app.hwnd, ptr::null(), 1);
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

unsafe fn activate_tab(app: &mut App, id: usize) {
    let Some(index) = tab_index(app, id) else {
        return;
    };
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
    let url = app.tabs[index].url.clone();
    show_address(app, &url);
    update_star(app);
    update_window_title(app);
    layout(app);
    InvalidateRect(app.hwnd, ptr::null(), 1);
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
        DestroyWindow(app.hwnd);
        return;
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

/// True when Alice is minimized, in the background, or the user has been idle
/// for a minute. Thresholds are pure so the policy is unit-testable.
fn is_background(minimized: bool, foreground: bool, idle_ms: u32) -> bool {
    minimized || !foreground || idle_ms >= USER_IDLE_MS
}

fn sleep_threshold_ms(background: bool) -> u64 {
    if background {
        SLEEP_BACKGROUND_MS
    } else {
        SLEEP_FOREGROUND_MS
    }
}

unsafe fn user_idle_ms() -> u32 {
    let mut info = LASTINPUTINFO {
        cb_size: std::mem::size_of::<LASTINPUTINFO>() as u32,
        tick_count: 0,
    };
    if GetLastInputInfo(&mut info) == 0 {
        return 0;
    }
    GetTickCount().wrapping_sub(info.tick_count)
}

/// The idle governor. Every tick it:
/// - asks the active renderer for its normal memory target only while Alice is
///   in the foreground and the user is present,
/// - keeps every hidden tab on the low memory target, and
/// - suspends hidden tabs that have been inactive past the grace period, so
///   their scripts stop and their renderer resources are released.
/// A suspended tab resumes in place the moment it is activated again; its
/// page state, history and URL are kept.
unsafe fn idle_tick(app: &mut App) {
    let now = GetTickCount64();
    let minimized = IsIconic(app.hwnd) != 0;
    let foreground = GetForegroundWindow() == app.hwnd;
    let background = is_background(minimized, foreground, user_idle_ms());
    let threshold = sleep_threshold_ms(background);
    let active = active_index(app);
    let app_ptr = app as *mut App as *mut c_void;

    for index in 0..app.tabs.len() {
        let core = app.tabs[index].core;
        if core.is_null() {
            continue;
        }
        let is_active = Some(index) == active;
        set_tab_memory_low(&mut app.tabs[index], !is_active || background);
        let tab = &mut app.tabs[index];
        if !is_active
            && !tab.suspended
            && !tab.suspend_pending
            && !tab.controller.is_null()
            && now.saturating_sub(tab.last_active) >= threshold
        {
            let tag = tab.id;
            if webview2::core_try_suspend(core, app_ptr, tag, on_suspend_result) {
                tab.suspend_pending = true;
            }
        }
    }
}

/// Completion handler for `TrySuspend`. A tab that became visible again while
/// the request was in flight is resumed at once.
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
        if active_id(app) == Some(tag) {
            if webview2::core_resume(app.tabs[index].core) {
                log(&format!("tab {tag} resumed"));
                app.tabs[index].suspended = false;
            } else {
                // The view is still suspended; keep the state so the next
                // activation retries Resume.
                app.tabs[index].suspended = true;
            }
            return;
        }
        app.tabs[index].suspended = true;
        log(&format!("tab {tag} sleeping"));
    }
}

/// `--idle-check`: open a second tab, let the real idle governor suspend the
/// hidden first tab, then activate it again and write what happened to
/// `idle-check.json`.
unsafe fn idle_check_navigation(app: &mut App, tag: usize) {
    let Some(stage) = app.idle_check.as_ref().map(|state| state.stage) else {
        return;
    };
    let now = GetTickCount64();
    match stage {
        IdleStage::WaitFirst => {
            let Some(state) = app.idle_check.as_mut() else {
                return;
            };
            state.first_id = tag;
            state.stage = IdleStage::WaitSecond;
            state.since = now;
            let second = state.second.clone();
            let id = new_tab(app, second, true);
            if let Some(state) = app.idle_check.as_mut() {
                state.second_id = id;
            }
        }
        IdleStage::WaitSecond if app.idle_check.as_ref().map(|s| s.second_id) == Some(tag) => {
            if let Some(state) = app.idle_check.as_mut() {
                state.stage = IdleStage::Warmup;
                state.since = now;
            }
        }
        _ => {}
    }
}

unsafe fn idle_check_tick(app: &mut App) {
    let Some(state) = app.idle_check.as_ref() else {
        return;
    };
    let (stage, since, first_id) = (state.stage, state.since, state.first_id);
    let now = GetTickCount64();
    let elapsed = now.saturating_sub(since);
    match stage {
        IdleStage::Warmup if elapsed >= IDLE_WARMUP_MS => {
            // Simulate an expired grace period instead of waiting 90 s.
            if let Some(index) = tab_index(app, first_id) {
                app.tabs[index].last_active = now.saturating_sub(SLEEP_FOREGROUND_MS + 1);
            }
            if let Some(state) = app.idle_check.as_mut() {
                state.stage = IdleStage::WaitSuspend;
                state.since = now;
            }
            idle_tick(app);
        }
        IdleStage::WaitSuspend => {
            let suspended = tab_index(app, first_id)
                .map(|index| app.tabs[index].suspended)
                .unwrap_or(false);
            if suspended {
                if let Some(state) = app.idle_check.as_mut() {
                    state.suspended = true;
                    state.stage = IdleStage::Quiet;
                    state.since = now;
                }
            } else if elapsed >= IDLE_TIMEOUT_MS {
                finish_idle_check(app, Some("tab did not suspend"));
            }
        }
        IdleStage::Quiet if elapsed >= IDLE_QUIET_MS => {
            if let Some(state) = app.idle_check.as_mut() {
                state.stage = IdleStage::Resume;
                state.since = now;
            }
            activate_tab(app, first_id);
        }
        IdleStage::Resume if elapsed >= IDLE_RESUME_MS => {
            finish_idle_check(app, None);
        }
        _ => {}
    }
}

unsafe fn finish_idle_check(app: &mut App, error: Option<&str>) {
    let Some(state) = app.idle_check.take() else {
        return;
    };
    let tab = tab_index(app, state.first_id).map(|index| &app.tabs[index]);
    let resumed = state.suspended && tab.map(|tab| !tab.suspended).unwrap_or(false);
    let url_kept = tab.map(|tab| tab.url == state.first_url).unwrap_or(false);
    let title = tab.map(|tab| tab.title.clone()).unwrap_or_default();
    let error = match error {
        Some(message) => js_string(message),
        None => "null".to_string(),
    };
    let body = format!(
        "{{\"suspended\":{},\"resumed\":{},\"urlKept\":{},\"title\":{},\"error\":{}}}\n",
        state.suspended,
        resumed,
        url_kept,
        js_string(&title),
        error,
    );
    let _ = fs::create_dir_all(app_dir());
    let _ = fs::write(app_dir().join("idle-check.json"), body);
    log(&format!(
        "idle check · suspended={} resumed={}",
        state.suspended, resumed
    ));
    PostMessageW(app.hwnd, WM_CLOSE, 0, 0);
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
            set_text(app.edit, ADDRESS_HINT);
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
        show_address(app, &url);
    }
}

unsafe fn handle_shortcut(app: &mut App, key: i32, page_focus: bool) -> bool {
    let ctrl = unsafe { GetKeyState(VK_CONTROL) } < 0;
    let alt = unsafe { GetKeyState(VK_MENU) } < 0;
    let shift = unsafe { GetKeyState(VK_SHIFT) } < 0;

    if ctrl && key == VK_L {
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
    if ctrl && shift && key == 0x42 {
        toggle_books_bar(app);
        return true;
    }
    if ctrl && (key == 0xBB || key == 0x6B) {
        zoom_active(app, 0.1);
        return true;
    }
    if ctrl && (key == 0xBD || key == 0x6D) {
        zoom_active(app, -0.1);
        return true;
    }
    if ctrl && (key == 0x30 || key == 0x60) {
        zoom_active(app, 0.0);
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
    if ctrl && key == VK_TAB {
        let delta = if shift { -1 } else { 1 };
        if page_focus {
            unsafe { PostMessageW(app.hwnd, WM_APP_CYCLE_TAB, delta as usize, 0) };
        } else {
            cycle_tab(app, delta);
        }
        return true;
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

unsafe fn activate_tool(app: &mut App, tool: Tool) {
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
        Tool::Menu => show_app_menu(app),
    }
}

unsafe extern "system" fn edit_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_KEYDOWN {
            let key = w as i32;
            if key == VK_RETURN {
                if !APP.is_null() {
                    navigate_from_edit(app());
                }
                return 0;
            }
            if !APP.is_null() && handle_shortcut(app(), key, false) {
                return 0;
            }
        }
        let result = CallWindowProcW(OLD_EDIT_PROC, hwnd, msg, w, l);
        if msg == WM_SETFOCUS {
            if get_text(hwnd) == ADDRESS_HINT {
                set_text(hwnd, "");
            }
            SendMessageW(hwnd, EM_SETSEL, 0, -1);
        }
        if msg == WM_KILLFOCUS && !APP.is_null() {
            let app = app();
            if get_text(hwnd).is_empty()
                && active_index(app).map_or(true, |index| app.tabs[index].url.is_empty())
            {
                set_text(hwnd, ADDRESS_HINT);
            }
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
        return;
    }
    let Some(resolution) = resolve_with(&input, engine(&app.engine_key)) else {
        return;
    };
    let url = match resolution {
        Resolution::Navigate(url) => url,
        Resolution::Search { url, .. } => url,
    };
    navigate_url(app, &url);
}

unsafe fn navigate_url(app: &mut App, url: &Url) {
    let Some(index) = active_index(app) else {
        return;
    };
    let decision = app.session.intercept(url, ResourceType::Document, None);
    if decision.is_blocked() {
        let original = url.to_string();
        app.tabs[index].url = original.clone();
        app.tabs[index].pending_document.clear();
        show_address(app, &original);
        show_blocked(app, index, &url.host);
        return;
    }
    let destination = decision.url.to_string();
    app.session.set_top_level(&decision.url.host);
    app.tabs[index].url = destination.clone();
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
    let host = escape_html(host);
    let body = format!(
        "<h2>Alice policy</h2><div class=\"empty\"><span class=\"host\">{host}</span> matches Alice's tracker, ad or telemetry filter set. Nothing was requested from it.<br><br>Type another address above, or press Reload to try again.</div>"
    );
    let html = page_shell("Blocked", &body);
    app.tabs[index].title = "Blocked".to_string();
    if active_index(app) == Some(index) {
        update_window_title(app);
    }
    let core = app.tabs[index].core;
    if !core.is_null() {
        webview2::core_navigate_to_string(core, &html);
    }
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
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
        set(hwnd, 20, &enabled as *const i32 as *const c_void, 4);
        set(hwnd, 19, &enabled as *const i32 as *const c_void, 4);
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
    let arguments = if app.check == Check::Cosmetic {
        format!(
            "{} --host-resolver-rules=\"MAP {} 127.0.0.1\"",
            webview2::ENGINE_ARGUMENTS,
            COSMETIC_CHECK_HOST
        )
    } else {
        webview2::ENGINE_ARGUMENTS.to_string()
    };
    let options = webview2::env_options(&arguments, target_version);
    let hr = create(runtime_ptr, data.as_ptr(), options as *mut c_void, handler);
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
        return;
    }
    unsafe {
        let app = &mut *(app_ptr as *mut App);
        let Some(index) = tab_index(app, tag) else {
            webview2::controller_close(controller);
            webview2::com_release(controller);
            return;
        };

        webview2::com_add_ref(controller);
        app.tabs[index].controller = controller;
        let core = webview2::controller_get_core(controller);
        if core.is_null() {
            log(&format!("tab {tag} returned no page view"));
            return;
        }
        webview2::com_add_ref(core);
        app.tabs[index].core = core;

        let settings = webview2::core_get_settings(core);
        if !settings.is_null() {
            webview2::settings_harden(settings);
            webview2::com_release(settings);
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

        let is_active = active_id(app) == Some(tag);
        webview2::controller_put_visible(controller, is_active);
        if is_active {
            layout(app);
        } else {
            set_tab_memory_low(&mut app.tabs[index], true);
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
            let html = new_tab_html(engine(&app.engine_key));
            webview2::core_navigate_to_string(core, &html);
            if is_active {
                show_address(app, "");
                update_star(app);
                update_window_title(app);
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
                match top_level_policy(&mut app.session, &uri) {
                    NavPolicy::Allow => {
                        app.tabs[index].pending_document = uri;
                    }
                    NavPolicy::Rewrite(destination) => {
                        app.tabs[index].url = destination.clone();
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
                let top = host_of(&app.tabs[index].url);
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
                idle_check_navigation(app, tag);
                let core = app.tabs[index].core;
                if !core.is_null() {
                    let host = host_of(&app.tabs[index].url);
                    let css = app.session.cosmetic_css_for(&host);
                    if !css.is_empty() {
                        webview2::core_execute_script(core, &cosmetic_script(&css));
                    }
                    if !app.check_ready {
                        let script = match app.check {
                            Check::Find => Some(FIND_CHECK_SCRIPT),
                            Check::Cosmetic => Some(COSMETIC_CHECK_SCRIPT),
                            _ => None,
                        };
                        if let Some(script) = script {
                            app.check_ready = true;
                            if app.check == Check::Find {
                                webview2::core_execute_script(core, FIND_SCRIPT);
                            }
                            webview2::core_execute_script(core, script);
                        }
                    }
                }
            }
            webview2::EVENT_SOURCE_CHANGED => {
                let source = webview2::core_source(sender);
                if !source.is_empty() && source != "about:blank" {
                    app.tabs[index].url = source.clone();
                    if is_active {
                        show_address(app, &source);
                        update_star(app);
                    }
                    InvalidateRect(app.hwnd, ptr::null(), 1);
                }
            }
            webview2::EVENT_TITLE_CHANGED => {
                let title = webview2::core_title(sender);
                let result = match app.check {
                    Check::Find => title
                        .strip_prefix("ALICE_FIND_RESULT ")
                        .map(|payload| ("find-check.json", payload)),
                    Check::Cosmetic => title
                        .strip_prefix("ALICE_COSMETIC_RESULT ")
                        .map(|payload| ("cosmetic-check.json", payload)),
                    _ => None,
                };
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
                webview2::permission_deny(args);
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
    session.set_top_level(top_level);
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
    fn new_tab_form_follows_the_selected_engine() {
        let brave = new_tab_html(engine("brave"));
        assert!(brave.contains("action=\"https://search.brave.com/search\""));
        assert!(brave.contains("name=\"q\""));
        assert!(brave.contains("Searching with Brave Search"));
        let startpage = new_tab_html(engine("startpage"));
        assert!(startpage.contains("action=\"https://www.startpage.com/sp/search\""));
        assert!(startpage.contains("name=\"query\""));
        assert!(!brave.contains("<b>"));
    }

    #[test]
    fn idle_policy_sleeps_hidden_tabs_sooner_in_the_background() {
        assert!(sleep_threshold_ms(true) < sleep_threshold_ms(false));
        assert!(is_background(true, true, 0));
        assert!(is_background(false, false, 0));
        assert!(is_background(false, true, USER_IDLE_MS));
        assert!(!is_background(false, true, USER_IDLE_MS - 1));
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
    fn native_policy_leaves_clean_links_alone() {
        let mut session = Session::new(Settings::strict());
        assert!(matches!(
            top_level_policy(&mut session, "https://news.example/story?id=7"),
            NavPolicy::Allow
        ));
    }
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
        if !app.env.is_null() {
            webview2::com_release(app.env);
            app.env = ptr::null_mut();
        }
        PostQuitMessage(0);
    }
}
