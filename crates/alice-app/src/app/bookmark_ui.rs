//! Native bookmark actions: right-click menu, clipboard copy and edit dialog.
//!
//! The bookmarks bar is painted by the main window, so the hit test uses the
//! same `book_hits` geometry as paint. Editing opens one small dark modal
//! window with two native EDIT controls; no web page or extra controller is
//! created for it.

use std::ffi::c_void;
use std::ptr;

use alice_core::{engine, resolve, resolve_with, Resolution};

use super::*;

const BMENU_OPEN: usize = 301;
const BMENU_COPY: usize = 302;
const BMENU_EDIT: usize = 303;
const BMENU_DELETE: usize = 304;
const ID_BOOKMARK_SAVE: usize = 1;
const ID_BOOKMARK_CANCEL: usize = 2;

struct BookmarkDialog {
    index: usize,
    title_edit: HWND,
    url_edit: HWND,
    saved: bool,
    result: Option<(String, String)>,
}

static mut DIALOG: *mut BookmarkDialog = ptr::null_mut();

/// Host name for a bookmark URL (lowercase, no port), or empty when the URL
/// has no usable HTTP(S) host.
pub(super) fn url_host(url: &str) -> String {
    Url::parse(url)
        .map(|parsed| parsed.host.to_ascii_lowercase())
        .filter(|host| {
            !host.is_empty()
                && host.len() <= 253
                && host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        })
        .unwrap_or_default()
}

fn favicon_file_name(host: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in host.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}.ico")
}

fn favicon_dir() -> PathBuf {
    app_dir().join("icons")
}

fn favicon_cache_path(host: &str) -> PathBuf {
    favicon_dir().join(favicon_file_name(host))
}

/// Candidate favicon URLs for a bookmark host: the root icon first, then the
/// `www.` host for a bare two-label domain (many sites serve the icon only
/// there). Subdomains and multi-label suffixes keep one request.
pub(super) fn favicon_urls(host: &str) -> Vec<String> {
    let mut urls = vec![format!("https://{host}/favicon.ico")];
    let bare_domain = !host.starts_with("www.") && host.split('.').count() == 2;
    if bare_domain {
        urls.push(format!("https://www.{host}/favicon.ico"));
    }
    urls
}

/// Load a cached icon file at `size` pixels; null when Windows rejects it.
fn load_icon_file(path: &std::path::Path, size: i32) -> HICON {
    let wide_path = wide(&path.to_string_lossy());
    unsafe {
        LoadImageW(
            ptr::null_mut(),
            wide_path.as_ptr(),
            IMAGE_ICON,
            size,
            size,
            LR_LOADFROMFILE,
        ) as HICON
    }
}

/// A complete ICO container: one reserved-zero header, 1–64 directory entries
/// and every image inside the file. Rejects HTML error pages and truncated
/// downloads before they reach the cache.
pub(super) fn valid_ico(data: &[u8]) -> bool {
    if data.len() < 6 || data[0] != 0 || data[1] != 0 || data[2] != 1 || data[3] != 0 {
        return false;
    }
    let count = u16::from_le_bytes([data[4], data[5]]) as usize;
    if count == 0 || count > 64 {
        return false;
    }
    let directory_end = 6 + count * 16;
    if data.len() < directory_end {
        return false;
    }
    for index in 0..count {
        let entry = 6 + index * 16;
        let size = u32::from_le_bytes([
            data[entry + 8],
            data[entry + 9],
            data[entry + 10],
            data[entry + 11],
        ]) as usize;
        let offset = u32::from_le_bytes([
            data[entry + 12],
            data[entry + 13],
            data[entry + 14],
            data[entry + 15],
        ]) as usize;
        if size == 0 || offset < directory_end || offset.saturating_add(size) > data.len() {
            return false;
        }
    }
    true
}

/// Download one site's favicon.ico in the background, validate the ICO layout
/// and make sure Windows can load the icon before caching it under the app
/// data folder. The window thread loads the cached file later.
fn fetch_favicon_async(hwnd: HWND, host: String) {
    static PENDING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    {
        let Ok(mut set) = PENDING.get_or_init(|| Mutex::new(HashSet::new())).lock() else {
            return;
        };
        if !set.insert(host.clone()) {
            return;
        }
    }
    let hwnd = hwnd as usize;
    let _ = std::thread::Builder::new()
        .name("alice-favicon".to_string())
        .spawn(move || {
            let dir = favicon_dir();
            let mut saved = false;
            if fs::create_dir_all(&dir).is_ok() {
                for url in favicon_urls(&host) {
                    let Some(data) = update::http_get(&url, 512 * 1024)
                        .ok()
                        .filter(|data| valid_ico(data))
                    else {
                        continue;
                    };
                    let tmp = dir.join(format!("{}.part", favicon_file_name(&host)));
                    if fs::write(&tmp, &data).is_err() {
                        let _ = fs::remove_file(&tmp);
                        continue;
                    }
                    // A valid ICO container can still hold an image LoadImage
                    // rejects. Check the sizes the window may ask for here,
                    // so the window thread never deletes and refetches the
                    // same unusable icon in a loop. A rejected candidate falls
                    // through to the next URL.
                    let usable = [16, 32].iter().all(|&size| {
                        let icon = load_icon_file(&tmp, size);
                        if icon.is_null() {
                            false
                        } else {
                            unsafe { DestroyIcon(icon) };
                            true
                        }
                    });
                    if usable && fs::rename(&tmp, favicon_cache_path(&host)).is_ok() {
                        saved = true;
                        break;
                    }
                    let _ = fs::remove_file(&tmp);
                }
            }
            if saved {
                unsafe {
                    PostMessageW(hwnd as HWND, WM_APP_ICONS, 0, 0);
                }
            }
            if let Ok(mut set) = PENDING.get_or_init(|| Mutex::new(HashSet::new())).lock() {
                set.remove(&host);
            }
        });
}

/// Load cached favicons for the bookmarks bar and fetch any missing hosts.
/// Called at startup, after a bookmark changes and when a download finishes.
pub(super) fn refresh_favicons(app: &mut App) {
    let size = scaled(app, FAVICON);
    let mut missing: Vec<String> = Vec::new();
    for bookmark in app.bookmarks.iter().take(24) {
        let host = url_host(&bookmark.url);
        if host.is_empty() || app.favicons.contains_key(&host) {
            continue;
        }
        let path = favicon_cache_path(&host);
        if path.is_file() {
            // The worker accepted the file at 16 and 32 px; fall back to 32
            // if this DPI's exact size is rejected, so a usable cache entry
            // is never deleted and refetched in a loop.
            let mut icon = load_icon_file(&path, size);
            if icon.is_null() {
                icon = load_icon_file(&path, 32);
            }
            if !icon.is_null() {
                app.favicons.insert(host, icon);
                continue;
            }
            // A corrupt cached file is dropped and fetched again.
            let _ = fs::remove_file(&path);
            if !missing.contains(&host) {
                missing.push(host);
            }
        } else if !missing.contains(&host) {
            missing.push(host);
        }
    }
    for host in missing {
        fetch_favicon_async(app.hwnd, host);
    }
    unsafe {
        InvalidateRect(app.hwnd, ptr::null(), 0);
    }
}

/// Return the bookmark index under a client point on the bookmarks bar, or
/// `None` when the point is outside a chip.
pub(super) fn bookmark_index_at(app: &App, x: i32, y: i32, width: i32) -> Option<usize> {
    let top = scaled(app, BAR_H);
    if y < top || y >= top + books_height(app) {
        return None;
    }
    book_hits(app, width)
        .iter()
        .find(|hit| x >= hit.rect.left && x < hit.rect.right && y >= hit.rect.top && y < hit.rect.bottom)
        .map(|hit| hit.index)
}

/// Normalize a user-typed bookmark address. Bare hosts become HTTPS URLs;
/// search phrases and non-web schemes are rejected.
pub(super) fn normalize_bookmark_url(input: &str) -> Option<String> {
    let text = input.trim();
    if text.is_empty() {
        return None;
    }
    match resolve_with(text, engine("ddg"))? {
        Resolution::Navigate(url) if url.scheme == "http" || url.scheme == "https" => {
            Some(url.to_string())
        }
        _ => None,
    }
}

pub(super) fn delete_bookmark(app: &mut App, index: usize) {
    if index >= app.bookmarks.len() {
        return;
    }
    let removed = app.bookmarks.remove(index);
    save_bookmarks(&app.bookmarks);
    log(&format!("bookmark deleted · {}", removed.url));
    unsafe {
        update_star(app);
        layout(app);
    }
}

fn copy_to_clipboard(text: &str) -> bool {
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = units.len() * std::mem::size_of::<u16>();
    unsafe {
        if OpenClipboard(ptr::null_mut()) == 0 {
            return false;
        }
        let ok = if EmptyClipboard() != 0 {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if memory.is_null() {
                false
            } else {
                let target = GlobalLock(memory) as *mut u16;
                if target.is_null() {
                    GlobalFree(memory);
                    false
                } else {
                    ptr::copy_nonoverlapping(units.as_ptr(), target, units.len());
                    GlobalUnlock(memory);
                    if SetClipboardData(CF_UNICODETEXT, memory).is_null() {
                        GlobalFree(memory);
                        false
                    } else {
                        true
                    }
                }
            }
        } else {
            false
        };
        CloseClipboard();
        ok
    }
}

/// Right-click menu for one bookmark chip on the always-on bookmarks bar.
pub(super) unsafe fn show_bookmark_menu(app: &mut App, index: usize, x: i32, y: i32) {
    let Some(bookmark) = app.bookmarks.get(index).cloned() else {
        return;
    };
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let add = |id: usize, label: &str| {
            let text = wide(label);
            AppendMenuW(menu, MF_STRING, id, text.as_ptr());
        };
        add(BMENU_OPEN, "Open bookmark");
        add(BMENU_COPY, "Copy link");
        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
        add(BMENU_EDIT, "Edit bookmark…");
        add(BMENU_DELETE, "Delete bookmark");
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
        match command as usize {
            BMENU_OPEN => {
                if let Some(resolution) = resolve(&bookmark.url) {
                    let url = match resolution {
                        Resolution::Navigate(url) => url,
                        Resolution::Search { url, .. } => url,
                    };
                    navigate_url(app, &url);
                }
            }
            BMENU_COPY => {
                if copy_to_clipboard(&bookmark.url) {
                    log(&format!("bookmark copied · {}", bookmark.url));
                } else {
                    log("bookmark copy failed · clipboard busy");
                }
            }
            BMENU_EDIT => edit_bookmark_dialog(app, index, x, y),
            BMENU_DELETE => delete_bookmark(app, index),
            _ => {}
        }
    }
}

unsafe fn register_dialog_class() -> bool {
    static mut REGISTERED: bool = false;
    unsafe {
        if REGISTERED {
            return true;
        }
        let instance = GetModuleHandleW(ptr::null());
        let class_name = wide("AliceBookmarkDialog");
        let brush = CreateSolidBrush(BG);
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(dialog_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: instance,
            h_icon: ptr::null_mut(),
            h_cursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbr_background: brush,
            lpsz_menu_name: ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
        };
        if RegisterClassW(&class) == 0 {
            return false;
        }
        REGISTERED = true;
        true
    }
}

struct DialogLayout {
    title: RECT,
    url: RECT,
    cancel: RECT,
    save: RECT,
}

fn dialog_layout(dpi: u32, width: i32, height: i32) -> DialogLayout {
    let scale = |value: i32| (value * dpi as i32 / 96).max(1);
    let pad = scale(24);
    let field_height = scale(30);
    let inner_width = (width - 2 * pad).max(scale(160));
    let title_top = scale(42);
    let url_top = title_top + field_height + scale(36);
    let button_height = scale(32);
    let button_width = scale(92);
    let gap = scale(10);
    let save = RECT {
        left: width - pad - button_width,
        top: height - scale(24) - button_height,
        right: width - pad,
        bottom: height - scale(24),
    };
    let cancel = RECT {
        left: save.left - gap - button_width,
        top: save.top,
        right: save.left - gap,
        bottom: save.bottom,
    };
    DialogLayout {
        title: RECT {
            left: pad,
            top: title_top,
            right: pad + inner_width,
            bottom: title_top + field_height,
        },
        url: RECT {
            left: pad,
            top: url_top,
            right: pad + inner_width,
            bottom: url_top + field_height,
        },
        cancel,
        save,
    }
}

/// Rounded field rect in the native edit dialog: the child EDIT sits in a
/// centered band inset past the pill's curved ends, like the address bar.
fn edit_field_rect(field: &RECT, dpi: u32) -> RECT {
    let scale = |value: i32| (value * dpi as i32 / 96).max(1);
    let height = (field.bottom - field.top).max(2);
    let inset = scale(8).min((field.right - field.left).max(2) / 4);
    let band = scale(18).min(height);
    let top = field.top + (height - band) / 2;
    RECT {
        left: field.left + inset,
        top,
        right: field.right - inset,
        bottom: top + band,
    }
}

fn create_child(
    class: &str,
    text: &str,
    style: u32,
    rect: &RECT,
    parent: HWND,
    id: usize,
    font: HFONT,
) -> HWND {
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let class = wide(class);
        let text = wide(text);
        let child = CreateWindowExW(
            0,
            class.as_ptr(),
            text.as_ptr(),
            style,
            rect.left,
            rect.top,
            (rect.right - rect.left).max(1),
            (rect.bottom - rect.top).max(1),
            parent,
            id as HMENU,
            instance,
            ptr::null_mut(),
        );
        if !child.is_null() {
            SendMessageW(child, WM_SETFONT, font as WPARAM, 1);
        }
        child
    }
}

/// Place the dialog near the clicked chip (or centred when no point is
/// given), then clamp it inside the monitor work area so it is fully visible
/// at every screen edge and when Alice is maximized.
pub(super) fn dialog_position(work: &RECT, width: i32, height: i32, x: i32, y: i32) -> (i32, i32) {
    let (mut left, mut top) = if x != 0 || y != 0 {
        (x - width / 2, y - height - 12)
    } else {
        (
            work.left + (work.right - work.left - width) / 2,
            work.top + (work.bottom - work.top - height) / 2,
        )
    };
    let max_left = (work.right - width).max(work.left);
    let max_top = (work.bottom - height).max(work.top);
    left = left.clamp(work.left, max_left);
    top = top.clamp(work.top, max_top);
    (left, top)
}

/// Open a dark modal window for one bookmark. Saving normalizes the address,
/// updates the vector and rewrites `bookmarks.tsv` immediately.
pub(super) unsafe fn edit_bookmark_dialog(app: &mut App, index: usize, x: i32, y: i32) {
    let Some(bookmark) = app.bookmarks.get(index).cloned() else {
        return;
    };
    if !unsafe { register_dialog_class() } {
        return;
    }
    unsafe {
        let dpi = app.dpi.max(96);
        let layout = dialog_layout(dpi, scaled(app, 470), scaled(app, 218));
        let pad = scaled(app, 24);

        let mut client = RECT {
            left: 0,
            top: 0,
            right: layout.title.right + pad,
            bottom: layout.save.bottom + scaled(app, 24),
        };
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
        AdjustWindowRectEx(&mut client, style, 0, 0);
        let width = client.right - client.left;
        let height = client.bottom - client.top;

        let mut owner: RECT = std::mem::zeroed();
        GetWindowRect(app.hwnd, &mut owner);
        let mut info = MONITORINFO {
            cb_size: std::mem::size_of::<MONITORINFO>() as u32,
            rc_monitor: owner,
            rc_work: owner,
            dw_flags: 0,
        };
        let monitor = MonitorFromWindow(app.hwnd, MONITOR_DEFAULTTONEAREST);
        let work = if !monitor.is_null() && GetMonitorInfoW(monitor, &mut info) != 0 {
            info.rc_work
        } else {
            owner
        };
        let (left, top) = dialog_position(&work, width, height, x, y);
        let instance = GetModuleHandleW(ptr::null());
        let class_name = wide("AliceBookmarkDialog");
        let title = wide("Edit bookmark");
        let dialog = CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            class_name.as_ptr(),
            title.as_ptr(),
            style | WS_VISIBLE,
            left,
            top,
            width,
            height,
            app.hwnd,
            ptr::null_mut(),
            instance,
            ptr::null_mut(),
        );
        if dialog.is_null() {
            return;
        }
        dark_frame(dialog);

        let state = Box::new(BookmarkDialog {
            index,
            title_edit: ptr::null_mut(),
            url_edit: ptr::null_mut(),
            saved: false,
            result: None,
        });
        let state_ptr = Box::into_raw(state);
        DIALOG = state_ptr;

        let title_rect = edit_field_rect(&layout.title, dpi);
        let url_rect = edit_field_rect(&layout.url, dpi);
        let title_edit = create_child(
            "EDIT",
            &bookmark.title,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL,
            &title_rect,
            dialog,
            11,
            app.font_ui,
        );
        let url_edit = create_child(
            "EDIT",
            &bookmark.url,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL,
            &url_rect,
            dialog,
            12,
            app.font_ui,
        );
        create_child(
            "BUTTON",
            "Cancel",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
            &layout.cancel,
            dialog,
            ID_BOOKMARK_CANCEL,
            app.font_ui,
        );
        create_child(
            "BUTTON",
            "Save",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
            &layout.save,
            dialog,
            ID_BOOKMARK_SAVE,
            app.font_ui,
        );
        let margin = (scaled(app, 2) as isize) | ((scaled(app, 2) as isize) << 16);
        for edit in [title_edit, url_edit] {
            if !edit.is_null() {
                SendMessageW(edit, EM_SETMARGINS, 3, margin);
            }
        }
        (*state_ptr).title_edit = title_edit;
        (*state_ptr).url_edit = url_edit;

        ShowWindow(dialog, SW_SHOW);
        EnableWindow(app.hwnd, 0);
        SetForegroundWindow(dialog);
        SetFocus(title_edit);
        SendMessageW(title_edit, EM_SETSEL, 0, -1);
        InvalidateRect(dialog, ptr::null(), 1);

        let mut msg: MSG = std::mem::zeroed();
        while IsWindow(dialog) != 0 && GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            if msg.message == WM_KEYDOWN {
                let key = msg.w_param as i32;
                if key == VK_RETURN {
                    save_dialog(dialog);
                    continue;
                }
                if key == VK_ESCAPE {
                    DestroyWindow(dialog);
                    continue;
                }
            }
            if IsDialogMessageW(dialog, &mut msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        let state = Box::from_raw(DIALOG);
        DIALOG = ptr::null_mut();
        if IsWindow(dialog) != 0 {
            DestroyWindow(dialog);
        }
        EnableWindow(app.hwnd, 1);
        SetForegroundWindow(app.hwnd);
        if state.saved {
            if let Some((title, url)) = state.result {
                if let Some(slot) = app.bookmarks.get_mut(state.index) {
                    *slot = Bookmark {
                        title,
                        url: url.clone(),
                    };
                    save_bookmarks(&app.bookmarks);
                    log(&format!("bookmark edited · {url}"));
                    update_star(app);
                    InvalidateRect(app.hwnd, ptr::null(), 0);
                }
            }
        }
    }
}

unsafe fn save_dialog(dialog: HWND) {
    if DIALOG.is_null() {
        return;
    }
    unsafe {
        let state = &mut *DIALOG;
        let raw_url = get_text(state.url_edit);
        let Some(url) = normalize_bookmark_url(&raw_url) else {
            let text = wide("Enter a valid web address, for example example.com.");
            let title = wide("Edit bookmark");
            MessageBoxW(dialog, text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
            SetFocus(state.url_edit);
            SendMessageW(state.url_edit, EM_SETSEL, 0, -1);
            return;
        };
        let raw_title = get_text(state.title_edit);
        let title = if raw_title.trim().is_empty() {
            url.clone()
        } else {
            raw_title.trim().to_string()
        };
        state.result = Some((title, url));
        state.saved = true;
        DestroyWindow(dialog);
    }
}

unsafe extern "system" fn dialog_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut paint: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(hwnd, &mut paint);
                if !dc.is_null() && !APP.is_null() {
                    let app = app();
                    let mut client: RECT = std::mem::zeroed();
                    GetClientRect(hwnd, &mut client);
                    FillRect(dc, &client, app.brush_bg);
                    let layout = dialog_layout(app.dpi.max(96), client.right, client.bottom);
                    let pad = scaled(app, 24);
                    let ring = scaled(app, 1) as f32;
                    for field in [&layout.title, &layout.url] {
                        if !icons::pill(dc, field, FIELD_BG, FIELD_LINE, ring) {
                            fill_round(
                                dc,
                                field,
                                app.brush_field,
                                (field.bottom - field.top) / 2,
                            );
                        }
                    }
                    let old = SelectObject(dc, app.font_ui as *mut c_void);
                    SetBkMode(dc, 1);
                    SetTextColor(dc, TEXT_DIM);
                    let title_label = wide("Title");
                    let url_label = wide("Address");
                    let field_h = scaled(app, 18);
                    let mut title_rect = RECT {
                        left: pad,
                        top: scaled(app, 18),
                        right: client.right - pad,
                        bottom: scaled(app, 18) + field_h,
                    };
                    let mut url_rect = RECT {
                        left: pad,
                        top: layout.url.top - field_h - scaled(app, 8),
                        right: client.right - pad,
                        bottom: layout.url.top - scaled(app, 8),
                    };
                    DrawTextW(
                        dc,
                        title_label.as_ptr(),
                        -1,
                        &mut title_rect,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                    DrawTextW(
                        dc,
                        url_label.as_ptr(),
                        -1,
                        &mut url_rect,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                    SelectObject(dc, old);
                    EndPaint(hwnd, &paint);
                }
                0
            }
            WM_ERASEBKGND => 1,
            WM_CTLCOLOREDIT => {
                if APP.is_null() {
                    return DefWindowProcW(hwnd, msg, w, l);
                }
                let dc = w as HDC;
                SetTextColor(dc, TEXT);
                SetBkColor(dc, FIELD_BG);
                app().brush_field as LRESULT
            }
            WM_CTLCOLORBTN => {
                // Ownerdraw buttons leave their rounded corners unpainted;
                // return the dialog background so those corners blend in.
                if APP.is_null() {
                    return DefWindowProcW(hwnd, msg, w, l);
                }
                app().brush_bg as LRESULT
            }
            WM_DRAWITEM => {
                if l == 0 || APP.is_null() {
                    return 0;
                }
                let draw = &*(l as *const DRAWITEMSTRUCT);
                let app = app();
                let save = draw.ctl_id as usize == ID_BOOKMARK_SAVE;
                let pressed = draw.item_state & ODS_SELECTED != 0;
                let brush = if save {
                    app.brush_accent
                } else if pressed {
                    app.brush_hot
                } else {
                    app.brush_button
                };
                let radius = ((draw.rc_item.bottom - draw.rc_item.top) as f32 / 2.0).max(1.0);
                let fill = if save {
                    ACCENT
                } else if pressed {
                    BUTTON_HOT
                } else {
                    BUTTON_BG
                };
                if !icons::fill_round_aa(draw.hdc, &draw.rc_item, fill, radius) {
                    fill_round(draw.hdc, &draw.rc_item, brush, radius as i32);
                }
                let old = SelectObject(draw.hdc, app.font_ui as *mut c_void);
                SetBkMode(draw.hdc, 1);
                SetTextColor(
                    draw.hdc,
                    if save { rgb(0x0e, 0x0f, 0x14) } else { TEXT },
                );
                let label = if save { wide("Save") } else { wide("Cancel") };
                let mut rect = draw.rc_item;
                DrawTextW(
                    draw.hdc,
                    label.as_ptr(),
                    -1,
                    &mut rect,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                SelectObject(draw.hdc, old);
                1
            }
            WM_COMMAND => {
                let id = (w & 0xffff) as usize;
                let code = ((l >> 16) & 0xffff) as u16;
                if code == BN_CLICKED {
                    if id == ID_BOOKMARK_SAVE {
                        save_dialog(hwnd);
                    } else if id == ID_BOOKMARK_CANCEL {
                        DestroyWindow(hwnd);
                    }
                }
                0
            }
            WM_CLOSE => {
                DestroyWindow(hwnd);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}
