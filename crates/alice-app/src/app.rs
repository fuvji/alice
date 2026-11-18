//! Alice's native window.
//!
//! This is a real application window, not a shortcut: Win32 owns the frame and
//! toolbar, and an embedded WebView2 controller draws the page. No Helium,
//! Edge or Chrome window is launched, and no browser chrome from another
//! vendor is reused.

use std::ffi::c_void;
use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::ptr;

use alice_core::{resolve, ResourceType, Resolution, Session, Settings, Url};

use crate::webview2;
use crate::win32::*;

const LOADER: &[u8] = include_bytes!("../../../runtime/WebView2Loader.dll");

const TOOLBAR: i32 = 48;
const BUTTON: i32 = 34;
const GAP: i32 = 8;
const PAD: i32 = 10;
const FIELD: i32 = 30;

const BG: u32 = rgb(0x17, 0x17, 0x1a);
const BAR: u32 = rgb(0x1f, 0x20, 0x24);
const BUTTON_BG: u32 = rgb(0x2a, 0x2c, 0x31);
const BUTTON_HOT: u32 = rgb(0x3a, 0x3d, 0x45);
const FIELD_BG: u32 = rgb(0x2a, 0x2c, 0x31);
const TEXT: u32 = rgb(0xf2, 0xf2, 0xf4);
const ACCENT: u32 = rgb(0x6f, 0x7c, 0xff);

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    ((b as u32) << 16) | ((g as u32) << 8) | (r as u32)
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
    controller: *mut c_void,
    core: *mut c_void,
    env: *mut c_void,
    dpi: u32,
    initial: String,
}

static mut APP: *mut App = ptr::null_mut();
static mut OLD_EDIT_PROC: WNDPROC = None;

unsafe fn app() -> &'static mut App {
    unsafe { &mut *APP }
}

fn scaled(app: &App, value: i32) -> i32 {
    (value * app.dpi as i32 / 96).max(1)
}

pub fn run() {
    let target = std::env::args()
        .nth(1)
        .unwrap_or_else(|| format!("{}/", alice_core::site_origin()));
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
            1280,
            860,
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
            controller: ptr::null_mut(),
            core: ptr::null_mut(),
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
    match resolve(target) {
        Some(Resolution::Navigate(url)) => url.to_string(),
        Some(Resolution::Search { url, .. }) => url.to_string(),
        None => format!("{}/", alice_core::site_origin()),
    }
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
        MessageBoxW(ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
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
        set_text(app.edit, &app.initial);
    }
}

unsafe fn layout(app: &mut App) {
    let mut client: RECT = std::mem::zeroed();
    if GetClientRect(app.hwnd, &mut client) == 0 {
        return;
    }
    let toolbar = scaled(app, TOOLBAR);
    let button = scaled(app, BUTTON);
    let gap = scaled(app, GAP);
    let pad = scaled(app, PAD);
    let field = scaled(app, FIELD);
    let top = (toolbar - field) / 2;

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

    if !app.controller.is_null() {
        let bounds = RECT {
            left: 0,
            top: toolbar,
            right: client.right,
            bottom: client.bottom,
        };
        webview2::controller_put_bounds(app.controller, bounds);
    }
    InvalidateRect(app.hwnd, ptr::null(), 1);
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
                SetTextColor(dc, TEXT);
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
                            if !app.core.is_null() {
                                webview2::core_go_back(app.core);
                            }
                        }
                        2 => {
                            if !app.core.is_null() {
                                webview2::core_go_forward(app.core);
                            }
                        }
                        3 => {
                            if !app.core.is_null() {
                                webview2::core_reload(app.core);
                            }
                        }
                        _ => {}
                    }
                }
                0
            }
            WM_KEYDOWN => {
                if !APP.is_null() {
                    handle_key(w as i32);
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

    let toolbar = scaled(app, TOOLBAR);
    let bar = RECT {
        left: 0,
        top: 0,
        right: client.right,
        bottom: toolbar,
    };
    FillRect(dc, &bar, app.brush_bar);
    let accent = RECT {
        left: 0,
        top: toolbar - 1,
        right: client.right,
        bottom: toolbar,
    };
    FillRect(dc, &accent, app.brush_accent);
    EndPaint(hwnd, &paint);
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

unsafe fn handle_key(key: i32) {
    let app = app();
    let ctrl = unsafe { GetKeyState(VK_CONTROL) } < 0;
    let alt = unsafe { GetKeyState(VK_MENU) } < 0;

    if key == VK_F5 || (ctrl && key == VK_R) {
        if !app.core.is_null() {
            unsafe { webview2::core_reload(app.core) };
        }
    } else if ctrl && (key == VK_L || key == 0x44) {
        unsafe {
            SetFocus(app.edit);
            SendMessageW(app.edit, EM_SETSEL, 0, -1);
        }
    } else if ctrl && key == VK_W {
        unsafe { DestroyWindow(app.hwnd) };
    } else if alt && key == VK_LEFT {
        if !app.core.is_null() {
            unsafe { webview2::core_go_back(app.core) };
        }
    } else if alt && key == VK_RIGHT {
        if !app.core.is_null() {
            unsafe { webview2::core_go_forward(app.core) };
        }
    } else if key == VK_ESCAPE {
        let source = if app.core.is_null() {
            String::new()
        } else {
            unsafe { webview2::core_source(app.core) }
        };
        if !source.is_empty() {
            unsafe { set_text(app.edit, &source) };
        }
    }
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    unsafe {
        if msg == WM_KEYDOWN && w as i32 == VK_RETURN {
            if !APP.is_null() {
                navigate_from_edit(app());
            }
            return 0;
        }
        if msg == WM_KEYDOWN && w as i32 == VK_ESCAPE {
            if !APP.is_null() {
                let app = app();
                let source = if app.core.is_null() {
                    String::new()
                } else {
                    webview2::core_source(app.core)
                };
                if !source.is_empty() {
                    set_text(app.edit, &source);
                }
            }
            return 0;
        }
        let result = CallWindowProcW(OLD_EDIT_PROC, hwnd, msg, w, l);
        if msg == WM_SETFOCUS {
            SendMessageW(hwnd, EM_SETSEL, 0, -1);
        }
        result
    }
}

unsafe fn navigate_from_edit(app: &mut App) {
    let input = get_text(app.edit);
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
    let mut session = Session::new(Settings::strict());
    let decision = session.intercept(url, ResourceType::Document, None);
    if decision.is_blocked() {
        set_text(app.edit, &url.to_string());
        show_blocked(app, &url.host);
        return;
    }
    let destination = decision.url.to_string();
    session.set_top_level(&decision.url.host);
    set_text(app.edit, &destination);
    if !app.core.is_null() {
        webview2::core_navigate(app.core, &destination);
    } else {
        app.initial = destination;
    }
}

unsafe fn navigate_uri(app: &mut App, uri: &str) {
    let Some(url) = Url::parse(uri) else {
        return;
    };
    navigate_url(app, &url);
}

unsafe fn show_blocked(app: &mut App, host: &str) {
    let host = escape_html(host);
    let html = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Blocked — Alice</title>\
         <body style=\"background:#17171a;color:#f2f2f4;font:16px 'Segoe UI',system-ui;display:grid;place-items:center;height:100vh;margin:0\">\
         <div style=\"max-width:520px;padding:32px\"><div style=\"color:#6f7cff;font-weight:600;letter-spacing:.08em;text-transform:uppercase;font-size:12px\">Alice policy</div>\
         <h1 style=\"font-weight:600;font-size:28px;margin:10px 0 8px\">This site is blocked.</h1>\
         <p style=\"color:#a9abb4;line-height:1.5\"><b style=\"color:#f2f2f4\">{host}</b> matches Alice's tracker, ad or telemetry filter set. Nothing was requested from it.</p>\
         <p style=\"color:#6d7079;font-size:13px\">Type another address above, or press Reload to try again.</p></div></body>"
    );
    if !app.core.is_null() {
        webview2::core_navigate_to_string(app.core, &html);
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
        let handler = webview2::controller_handler(app_ptr, controller_created);
        let hr = webview2::env_create_controller(env, app.hwnd, handler);
        if hr < 0 {
            fatal(&format!(
                "Alice could not create its page controller (0x{:08X}).",
                hr as u32
            ));
        }
    }
}

unsafe extern "system" fn controller_created(
    app_ptr: *mut c_void,
    hr: i32,
    controller: *mut c_void,
) {
    if hr < 0 || controller.is_null() {
        fatal(&format!(
            "Alice could not attach its page controller (0x{:08X}).",
            hr as u32
        ));
        return;
    }
    unsafe {
        let app = &mut *(app_ptr as *mut App);
        webview2::com_add_ref(controller);
        app.controller = controller;
        app.core = webview2::controller_get_core(controller);
        if app.core.is_null() {
            fatal("Alice's controller returned no page view.");
            return;
        }
        webview2::com_add_ref(app.core);
        webview2::controller_put_visible(controller, true);
        layout(app);

        let settings = webview2::core_get_settings(app.core);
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
            webview2::add_event(app.core, kind, app_ptr, on_event);
        }

        log(&format!(
            "engine ready · {}/{}",
            env!("CARGO_PKG_VERSION"),
            alice_core::CODENAME
        ));
        let initial = app.initial.clone();
        webview2::core_navigate(app.core, &initial);
        set_text(app.edit, &initial);
    }
}

unsafe extern "system" fn on_event(
    app_ptr: *mut c_void,
    kind: u32,
    sender: *mut c_void,
    args: *mut c_void,
) {
    if app_ptr.is_null() {
        return;
    }
    unsafe {
        let app = &mut *(app_ptr as *mut App);
        match kind {
            webview2::EVENT_NAVIGATION_STARTING => {
                let uri = webview2::nav_starting_uri(args);
                if should_block(&uri) {
                    let host = host_of(&uri);
                    webview2::nav_starting_cancel(args, true);
                    show_blocked(app, &host);
                }
            }
            webview2::EVENT_SOURCE_CHANGED => {
                let source = webview2::core_source(sender);
                if !source.is_empty() && source != "about:blank" {
                    set_text(app.edit, &source);
                }
            }
            webview2::EVENT_TITLE_CHANGED => {
                let title = webview2::core_title(sender);
                let title = if title.is_empty() {
                    "Alice".to_string()
                } else {
                    format!("{title} — Alice")
                };
                let wide_title = wide(&title);
                SetWindowTextW(app.hwnd, wide_title.as_ptr());
            }
            webview2::EVENT_NEW_WINDOW => {
                let uri = webview2::new_window_uri(args);
                webview2::new_window_handled(args, true);
                if !uri.is_empty() {
                    navigate_uri(app, &uri);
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
    unsafe {
        if !app.controller.is_null() {
            webview2::controller_close(app.controller);
        }
        if !app.core.is_null() {
            webview2::com_release(app.core);
            app.core = ptr::null_mut();
        }
        if !app.controller.is_null() {
            webview2::com_release(app.controller);
            app.controller = ptr::null_mut();
        }
        if !app.env.is_null() {
            webview2::com_release(app.env);
            app.env = ptr::null_mut();
        }
        PostQuitMessage(0);
    }
}
