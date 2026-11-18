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

use alice_core::{resolve, ResourceType, Resolution, Session, Settings, Url};

use crate::webview2;
use crate::win32::*;

const LOADER: &[u8] = include_bytes!("../../../runtime/WebView2Loader.dll");

const TABS: i32 = 36;
const TOOLBAR: i32 = 48;
const BUTTON: i32 = 34;
const GAP: i32 = 8;
const PAD: i32 = 10;
const FIELD: i32 = 30;
const ADDRESS_HINT: &str = "Search or enter address";
const NEW_TAB: i32 = 32;
const TAB_MIN: i32 = 64;
const TAB_MAX: i32 = 220;

const BG: u32 = rgb(0x17, 0x17, 0x1a);
const BAR: u32 = rgb(0x1f, 0x20, 0x24);
const BUTTON_BG: u32 = rgb(0x2a, 0x2c, 0x31);
const BUTTON_HOT: u32 = rgb(0x3a, 0x3d, 0x45);
const FIELD_BG: u32 = rgb(0x2a, 0x2c, 0x31);
const TEXT: u32 = rgb(0xf2, 0xf2, 0xf4);
const TEXT_DIM: u32 = rgb(0xa9, 0xab, 0xb4);
const ACCENT: u32 = rgb(0x6f, 0x7c, 0xff);

const WM_APP_NEW_TAB: u32 = 0x8001;
const WM_APP_CLOSE_TAB: u32 = 0x8002;
const WM_APP_CYCLE_TAB: u32 = 0x8003;

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    ((b as u32) << 16) | ((g as u32) << 8) | (r as u32)
}

struct Tab {
    id: usize,
    controller: *mut c_void,
    core: *mut c_void,
    title: String,
    url: String,
}

struct App {
    hwnd: HWND,
    edit: HWND,
    back: HWND,
    forward: HWND,
    reload: HWND,
    font_ui: HFONT,
    font_glyph: HFONT,
    brush_bg: HBRUSH,
    brush_bar: HBRUSH,
    brush_button: HBRUSH,
    brush_hot: HBRUSH,
    brush_field: HBRUSH,
    brush_accent: HBRUSH,
    tabs: Vec<Tab>,
    active: usize,
    next_tab: usize,
    env: *mut c_void,
    dpi: u32,
    initial: String,
}

struct TabHit {
    id: usize,
    rect: RECT,
    close: RECT,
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
    let target = std::env::args().nth(1).unwrap_or_default();
    let initial = initial_url(&target);

    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(ptr::null_mut(), COINIT_APARTMENTTHREADED);

        let instance = GetModuleHandleW(ptr::null());
        let class_name = wide("AliceNativeWindow");
        let brush_bg = CreateSolidBrush(BG);

        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: instance,
            h_icon: ptr::null_mut(),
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

        let mut dpi = GetDpiForWindow(hwnd);
        if dpi == 0 {
            dpi = 96;
        }

        let face_ui = wide("Segoe UI");
        let face_glyph = wide("Segoe UI Symbol");
        let mut app = Box::new(App {
            hwnd,
            edit: ptr::null_mut(),
            back: ptr::null_mut(),
            forward: ptr::null_mut(),
            reload: ptr::null_mut(),
            font_ui: CreateFontW(
                -(15 * dpi as i32 / 96),
                0,
                0,
                0,
                FW_NORMAL,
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
            font_glyph: CreateFontW(
                -(18 * dpi as i32 / 96),
                0,
                0,
                0,
                FW_NORMAL,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                0,
                0,
                CLEARTYPE_QUALITY,
                DEFAULT_PITCH | FF_DONTCARE,
                face_glyph.as_ptr(),
            ),
            brush_bg,
            brush_bar: CreateSolidBrush(BAR),
            brush_button: CreateSolidBrush(BUTTON_BG),
            brush_hot: CreateSolidBrush(BUTTON_HOT),
            brush_field: CreateSolidBrush(FIELD_BG),
            brush_accent: CreateSolidBrush(ACCENT),
            tabs: Vec::new(),
            active: usize::MAX,
            next_tab: 1,
            env: ptr::null_mut(),
            dpi,
            initial,
        });

        APP = &mut *app;
        build_chrome(&mut app);
        layout(&mut app);

        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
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

fn initial_url(target: &str) -> String {
    if target.trim().is_empty() {
        return String::new();
    }
    match resolve(target) {
        Some(Resolution::Navigate(url)) => url.to_string(),
        Some(Resolution::Search { url, .. }) => url.to_string(),
        None => String::new(),
    }
}

fn new_tab_html() -> String {
    let origin = alice_core::site_origin();
    format!(
        "<!doctype html><meta charset=\"utf-8\"><title>New Tab</title>\
         <style>html,body{{height:100%;margin:0}}body{{background:radial-gradient(1100px 620px at 50% -10%,#26304a 0,#17171a 58%);color:#f2f2f4;font-family:'Segoe UI',system-ui;display:grid;place-items:center}}\
         main{{width:min(620px,86vw);text-align:center}}.mark{{font-size:30px;font-weight:300;letter-spacing:.22em;color:#a9abb4;margin-bottom:26px}}\
         form{{display:flex;background:#2a2c31;border:1px solid #3a3d45;border-radius:14px;padding:7px 14px}}input{{flex:1;background:transparent;border:0;outline:0;color:#f2f2f4;font:16px 'Segoe UI',system-ui;padding:10px}}\
         button{{background:#6f7cff;color:#101116;border:0;border-radius:10px;padding:0 18px;font:600 13px 'Segoe UI',system-ui;cursor:pointer}}\
         .links{{margin-top:24px;display:flex;gap:18px;justify-content:center;font-size:13px}}a{{color:#a9abb4;text-decoration:none}}a:hover{{color:#f2f2f4}}\
         </style><main><div class=\"mark\">alice</div>\
         <form action=\"https://duckduckgo.com/\" method=\"get\"><input name=\"q\" autofocus placeholder=\"Search quietly\" aria-label=\"Search\"><button>Search</button></form>\
         <div class=\"links\"><a href=\"{origin}\">Alice</a><a href=\"https://github.com/fuvji/alice\">GitHub</a></div></main>"
    )
}

fn log(line: &str) {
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
    let local = std::env::var_os("LOCALAPPDATA").unwrap_or_default();
    PathBuf::from(local).join("Alice")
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
    let button_class = wide("BUTTON");
    let edit_class = wide("EDIT");
    let empty = wide("");

    let make_button = |id: usize, glyph: &str| -> HWND {
        let text = wide(glyph);
        unsafe {
            CreateWindowExW(
                0,
                button_class.as_ptr(),
                text.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
                0,
                0,
                10,
                10,
                app.hwnd,
                id as HMENU,
                instance,
                ptr::null_mut(),
            )
        }
    };

    app.back = make_button(1, "←");
    app.forward = make_button(2, "→");
    app.reload = make_button(3, "⟳");
    app.edit = CreateWindowExW(
        0,
        edit_class.as_ptr(),
        empty.as_ptr(),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL | WS_BORDER,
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

unsafe fn layout(app: &mut App) {
    let mut client: RECT = std::mem::zeroed();
    if GetClientRect(app.hwnd, &mut client) == 0 {
        return;
    }
    let tabs = scaled(app, TABS);
    let toolbar = scaled(app, TOOLBAR);
    let button = scaled(app, BUTTON);
    let gap = scaled(app, GAP);
    let pad = scaled(app, PAD);
    let field = scaled(app, FIELD);
    let top = tabs + (toolbar - field) / 2;

    let mut x = pad;
    for id in [app.back, app.forward, app.reload] {
        if !id.is_null() {
            MoveWindow(id, x, top, button, field, 1);
            x += button + gap;
        }
    }
    x += scaled(app, 4);
    if !app.edit.is_null() {
        let width = (client.right - x - pad).max(scaled(app, 120));
        MoveWindow(app.edit, x, top, width, field, 1);
    }

    if let Some(index) = active_index(app) {
        let controller = app.tabs[index].controller;
        if !controller.is_null() {
            let bounds = RECT {
                left: 0,
                top: tabs + toolbar,
                right: client.right,
                bottom: client.bottom,
            };
            webview2::controller_put_bounds(controller, bounds);
        }
    }
    InvalidateRect(app.hwnd, ptr::null(), 1);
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
    let accent = RECT {
        left: 0,
        top: tabs + toolbar - 1,
        right: client.right,
        bottom: tabs + toolbar,
    };
    FillRect(dc, &accent, app.brush_accent);

    let (hits, new_tab) = tab_hits(app, client.right);
    let active = active_id(app);
    let old_font = SelectObject(dc, app.font_ui as *mut c_void);
    SetBkMode(dc, 1);

    for hit in &hits {
        let is_active = active == Some(hit.id);
        FillRect(
            dc,
            &hit.rect,
            if is_active {
                app.brush_button
            } else {
                app.brush_bar
            },
        );
        if is_active {
            let underline = RECT {
                left: hit.rect.left,
                top: hit.rect.bottom - 2,
                right: hit.rect.right,
                bottom: hit.rect.bottom,
            };
            FillRect(dc, &underline, app.brush_accent);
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

        let glyph = wide("×");
        let mut close_rect = hit.close;
        SetTextColor(dc, if is_active { TEXT } else { TEXT_DIM });
        let old_glyph = SelectObject(dc, app.font_glyph as *mut c_void);
        DrawTextW(
            dc,
            glyph.as_ptr(),
            -1,
            &mut close_rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        SelectObject(dc, old_glyph);
    }

    let plus = wide("+");
    let mut plus_rect = new_tab;
    SetTextColor(dc, TEXT_DIM);
    let old_glyph = SelectObject(dc, app.font_glyph as *mut c_void);
    DrawTextW(
        dc,
        plus.as_ptr(),
        -1,
        &mut plus_rect,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    SelectObject(dc, old_glyph);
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
                    layout(app());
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
            WM_DRAWITEM => {
                draw_item(l as *const DRAWITEMSTRUCT);
                1
            }
            WM_COMMAND => {
                if APP.is_null() {
                    return 0;
                }
                let id = (w & 0xffff) as usize;
                let notification = ((l >> 16) & 0xffff) as u16;
                if notification == BN_CLICKED {
                    let app = app();
                    match id {
                        1 => {
                            let core = active_core(app);
                            if !core.is_null() {
                                webview2::core_go_back(core);
                            }
                        }
                        2 => {
                            let core = active_core(app);
                            if !core.is_null() {
                                webview2::core_go_forward(core);
                            }
                        }
                        3 => {
                            let core = active_core(app);
                            if !core.is_null() {
                                webview2::core_reload(core);
                            }
                        }
                        _ => {}
                    }
                }
                0
            }
            WM_LBUTTONDOWN => {
                if !APP.is_null() {
                    let x = (l as u32 & 0xffff) as i16 as i32;
                    let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                    tab_click(x, y);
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
    if y >= tabs {
        return;
    }
    let mut client: RECT = std::mem::zeroed();
    GetClientRect(app.hwnd, &mut client);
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
    });
    log(&format!("tab {id} opened"));
    let index = app.tabs.len() - 1;
    if activate || active_index(app).is_none() {
        app.active = index;
    }
    let handler = webview2::controller_handler(
        app as *mut App as *mut c_void,
        id,
        controller_created,
    );
    let hr = webview2::env_create_controller(app.env, app.hwnd, handler);
    if hr < 0 {
        log(&format!("tab {id} could not be created (0x{:08X})", hr as u32));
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

unsafe fn activate_tab(app: &mut App, id: usize) {
    let Some(index) = tab_index(app, id) else {
        return;
    };
    app.active = index;
    for (position, tab) in app.tabs.iter().enumerate() {
        if !tab.controller.is_null() {
            webview2::controller_put_visible(tab.controller, position == index);
        }
    }
    let controller = app.tabs[index].controller;
    if !controller.is_null() {
        webview2::controller_put_visible(controller, true);
    }
    let url = app.tabs[index].url.clone();
    show_address(app, &url);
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

unsafe fn reload_active(app: &App) {
    let core = active_core(app);
    if !core.is_null() {
        if let Some(index) = active_index(app) {
            log(&format!("reload tab {}", app.tabs[index].id));
        }
        unsafe { webview2::core_reload(core) };
    }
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

    if ctrl && (key == VK_L || key == 0x44) {
        focus_address(app);
        return true;
    }
    if key == VK_F5 || (ctrl && key == VK_R) {
        reload_active(app);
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

unsafe fn draw_item(item: *const DRAWITEMSTRUCT) {
    if item.is_null() || APP.is_null() {
        return;
    }
    let item = unsafe { &*item };
    let app = app();
    let glyph = match item.ctl_id {
        1 => "←",
        2 => "→",
        3 => "⟳",
        _ => return,
    };
    let pressed = item.item_state & ODS_SELECTED != 0;
    let brush = if pressed { app.brush_hot } else { app.brush_button };
    unsafe {
        FillRect(item.hdc, &item.rc_item, brush);
        SetBkMode(item.hdc, 1);
        SetTextColor(item.hdc, TEXT);
        let old = SelectObject(item.hdc, app.font_glyph as *mut c_void);
        let text = wide(glyph);
        let mut rect = item.rc_item;
        DrawTextW(
            item.hdc,
            text.as_ptr(),
            -1,
            &mut rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        SelectObject(item.hdc, old);
    }
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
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
    let Some(resolution) = resolve(&input) else {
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
    let mut session = Session::new(Settings::strict());
    let decision = session.intercept(url, ResourceType::Document, None);
    if decision.is_blocked() {
        let original = url.to_string();
        app.tabs[index].url = original.clone();
        show_address(app, &original);
        show_blocked(app, index, &url.host);
        return;
    }
    let destination = decision.url.to_string();
    session.set_top_level(&decision.url.host);
    app.tabs[index].url = destination.clone();
    show_address(app, &destination);
    let core = app.tabs[index].core;
    if core.is_null() {
        return;
    }
    webview2::core_navigate(core, &destination);
}

unsafe fn show_blocked(app: &mut App, index: usize, host: &str) {
    let host = escape_html(host);
    let html = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Blocked</title>\
         <body style=\"background:#17171a;color:#f2f2f4;font:16px 'Segoe UI',system-ui;display:grid;place-items:center;height:100vh;margin:0\">\
         <div style=\"max-width:520px;padding:32px\"><div style=\"color:#6f7cff;font-weight:600;letter-spacing:.08em;text-transform:uppercase;font-size:12px\">Alice policy</div>\
         <h1 style=\"font-weight:600;font-size:28px;margin:10px 0 8px\">This site is blocked.</h1>\
         <p style=\"color:#a9abb4;line-height:1.5\"><b style=\"color:#f2f2f4\">{host}</b> matches Alice's tracker, ad or telemetry filter set. Nothing was requested from it.</p>\
         <p style=\"color:#6d7079;font-size:13px\">Type another address above, or press Reload to try again.</p></div></body>"
    );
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
    let symbol = GetProcAddress(module, b"CreateCoreWebView2EnvironmentWithOptions\0".as_ptr());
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
    let runtime_wide = runtime
        .as_ref()
        .map(|path| wide(&path.to_string_lossy()));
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
    let hr = create(runtime_ptr, data.as_ptr(), ptr::null_mut(), handler);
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
        log(&format!(
            "controller {tag} failed (0x{:08X})",
            hr as u32
        ));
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

        let is_active = active_id(app) == Some(tag);
        webview2::controller_put_visible(controller, is_active);
        if is_active {
            layout(app);
        }

        let url = app.tabs[index].url.clone();
        if url.is_empty() {
            let html = new_tab_html();
            webview2::core_navigate_to_string(core, &html);
            if is_active {
                show_address(app, "");
                update_window_title(app);
            }
        } else {
            webview2::core_navigate(core, &url);
            if is_active {
                show_address(app, &url);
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
                if should_block(&uri) {
                    let host = host_of(&uri);
                    webview2::nav_starting_cancel(args, true);
                    show_blocked(app, index, &host);
                }
            }
            webview2::EVENT_SOURCE_CHANGED => {
                let source = webview2::core_source(sender);
                if !source.is_empty() && source != "about:blank" {
                    app.tabs[index].url = source.clone();
                    if is_active {
                        show_address(app, &source);
                    }
                    InvalidateRect(app.hwnd, ptr::null(), 1);
                }
            }
            webview2::EVENT_TITLE_CHANGED => {
                let title = webview2::core_title(sender);
                app.tabs[index].title = if title.is_empty() {
                    "New Tab".to_string()
                } else {
                    title
                };
                if is_active {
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

fn should_block(uri: &str) -> bool {
    let Some(url) = Url::parse(uri) else {
        return false;
    };
    let mut session = Session::new(Settings::strict());
    session
        .intercept(&url, ResourceType::Document, None)
        .is_blocked()
}

fn host_of(uri: &str) -> String {
    Url::parse(uri)
        .map(|url| url.host.to_string())
        .unwrap_or_else(|| uri.to_string())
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
