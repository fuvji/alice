//! Alice-styled WebHID device chooser.
//!
//! WebView2 draws its WebHID chooser as a native Chromium dialog owned by the
//! Alice window, so page CSS cannot style it. This module watches for that
//! native dialog when a site calls `navigator.hid.requestDevice`, tucks the
//! native window off screen, and shows an Alice popup in its place. The popup
//! reads the real device list from the native dialog with Windows UI
//! Automation, then selects a row and invokes the native Connect or Cancel
//! button, so the page still receives the genuine HID device. If UI Automation
//! is unavailable or the flow stalls, the native dialog is moved back into
//! view and keeps working on its own.

use std::mem;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use super::*;

/// Timer used for two jobs: a short retry on Alice's main window while an
/// owned Chromium dialog is still setting its title, and the live poll while
/// the Alice chooser is open.
pub(super) const TIMER_HID: usize = 6;
const POLL_MS: u32 = 70;
const WM_APP_HID_RESULT: u32 = 0x80F3;
const RESULT_CONNECTED: usize = 1;
const RESULT_FAILED: usize = 2;
const COINIT_MULTITHREADED: u32 = 0x0;
static NEXT_TOKEN: AtomicU32 = AtomicU32::new(1);
pub(super) const TITLE_WAIT_MS: u32 = 60;
const FALLBACK_MS: u64 = 1_600;
const CONNECT_WAIT_MS: u64 = 900;

const PANEL_W: i32 = 380;
const PAD: i32 = 12;
const HEADER_H: i32 = 42;
const ROW_H: i32 = 38;
const MAX_ROWS: usize = 4;
const RADIUS: i32 = 18;
const ROW_RADIUS: i32 = 17;
const HERO_BOX: i32 = 30;
const BTN_H: i32 = 28;
const BTN_CANCEL_W: i32 = 72;
const BTN_CONNECT_W: i32 = 94;
const BTN_GAP: i32 = 8;
const CLOSE_BOX: i32 = 24;
const GUTTER: i32 = 10;
const FOOTER_GAP: i32 = 6;
const VK_SPACE: i32 = 0x20;
const WHEEL_DELTA: i32 = 120;
const WM_APP_HID_KEY: u32 = 0x80F2;
const WM_MOUSEACTIVATE: u32 = 0x0021;
const MA_NOACTIVATE: LRESULT = 3;
const WH_KEYBOARD_LL: i32 = 13;
const WM_KEYUP: u32 = 0x0101;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_SYSKEYUP: u32 = 0x0105;

#[repr(C)]
struct KbdLlHookStruct {
    vk_code: u32,
    scan_code: u32,
    flags: u32,
    time: u32,
    extra_info: usize,
}

/// Slightly lifted accent for the primary Connect pill's hover and press.
const ACCENT_HOVER: u32 = rgb(0x95, 0xa1, 0xff);
const ACCENT_PRESS: u32 = rgb(0x6a, 0x79, 0xf2);
const SCROLL_THUMB: u32 = rgb(0x3a, 0x3e, 0x4b);

const NATIVE_CLASS: &str = "Chrome_WidgetWin_2";
const OVERLAY_CLASS: &str = "AliceHidChooser";

const GW_OWNER: u32 = 4;
const SWP_NOSIZE: u32 = 0x0001;

const UIA_DESCENDANTS: i32 = 4;
const UIA_INVOKE_PATTERN: i32 = 10_000;
const UIA_SELECTION_ITEM_PATTERN: i32 = 10_010;
const UIA_BUTTON: i32 = 50_000;
const UIA_TEXT: i32 = 50_020;
const UIA_DATA_ITEM: i32 = 50_029;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    Row(usize),
    ScrollUp,
    ScrollDown,
    Scrollbar,
    Cancel,
    Connect,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Focus {
    List,
    Cancel,
    Connect,
}

pub(super) struct HidChooser {
    hwnd: HWND,
    native: HWND,
    native_rect: RECT,
    automation: *mut c_void,
    origin: String,
    devices: Vec<String>,
    empty_note: Option<String>,
    selected: usize,
    scroll: usize,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    focus: Focus,
    loading: bool,
    hook: *mut c_void,
    connecting: Option<u64>,
    cancel: Arc<AtomicBool>,
    token: u32,
    opened_at: u64,
    anchor_rect: RECT,
    work_rect: Option<RECT>,
    width: i32,
    height: i32,
    dpi: u32,
}

impl HidChooser {
    fn visible(&self) -> usize {
        visible_rows(self.devices.len())
    }

    fn hit_at(&self, x: i32, y: i32) -> Option<Hit> {
        let l = layout(
            self.dpi,
            self.width,
            self.height,
            self.visible(),
            self.devices.len(),
            self.scroll,
        );
        if inside(&l.close_btn, x, y) {
            return Some(Hit::Close);
        }
        if inside(&l.cancel_btn, x, y) {
            return Some(Hit::Cancel);
        }
        if inside(&l.connect_btn, x, y) {
            return Some(Hit::Connect);
        }
        if let (Some(track), Some(thumb)) = (l.track, l.thumb) {
            if inside(&track, x, y) {
                return Some(if y < thumb.top {
                    Hit::ScrollUp
                } else if y >= thumb.bottom {
                    Hit::ScrollDown
                } else {
                    Hit::Scrollbar
                });
            }
        }
        for (slot, rect) in l.rows.iter().enumerate() {
            let index = self.scroll + slot;
            if index < self.devices.len() && inside(rect, x, y) {
                return Some(Hit::Row(index));
            }
        }
        None
    }

    fn radius(&self) -> i32 {
        sc(self.dpi, RADIUS)
    }
}

struct Layout {
    close_btn: RECT,
    rows: Vec<RECT>,
    cancel_btn: RECT,
    connect_btn: RECT,
    track: Option<RECT>,
    thumb: Option<RECT>,
}

fn visible_rows(devices: usize) -> usize {
    devices.clamp(1, MAX_ROWS)
}

/// Window height for `rows` list slots (one slot is the loading/empty row).
fn panel_height(dpi: u32, rows: usize) -> i32 {
    sc(dpi, PAD) * 2
        + sc(dpi, HEADER_H)
        + sc(dpi, ROW_H) * rows as i32
        + sc(dpi, FOOTER_GAP)
        + sc(dpi, BTN_H)
}

/// Pure geometry for the chooser at one size and scroll offset.
fn layout(
    dpi: u32,
    width: i32,
    height: i32,
    visible: usize,
    total: usize,
    scroll: usize,
) -> Layout {
    let pad = sc(dpi, PAD);
    let header_h = sc(dpi, HEADER_H);
    let row_h = sc(dpi, ROW_H);
    let close = sc(dpi, CLOSE_BOX);
    let close_btn = RECT {
        left: width - pad - close,
        top: pad + (header_h - close) / 2,
        right: width - pad,
        bottom: pad + (header_h - close) / 2 + close,
    };

    let overflow = total > MAX_ROWS;
    let gutter = if overflow { sc(dpi, GUTTER) } else { 0 };
    let rows_left = pad;
    let rows_right = width - pad - gutter;
    let rows_top = pad + header_h;
    let btn_h = sc(dpi, BTN_H);
    let btn_top = height - pad - btn_h;
    let rows_bottom = btn_top - sc(dpi, FOOTER_GAP);
    let inset = sc(dpi, 2);
    let mut rows = Vec::with_capacity(visible);
    for slot in 0..visible {
        let top = rows_top + slot as i32 * row_h + inset;
        rows.push(RECT {
            left: rows_left,
            top,
            right: rows_right,
            bottom: top + row_h - inset * 2,
        });
    }

    let gap = sc(dpi, BTN_GAP);
    let connect_btn = RECT {
        left: width - pad - sc(dpi, BTN_CONNECT_W),
        top: btn_top,
        right: width - pad,
        bottom: btn_top + btn_h,
    };
    let cancel_btn = RECT {
        left: connect_btn.left - gap - sc(dpi, BTN_CANCEL_W),
        top: btn_top,
        right: connect_btn.left - gap,
        bottom: btn_top + btn_h,
    };

    let (track, thumb) = if overflow {
        let track_w = sc(dpi, 4);
        let track = RECT {
            left: width - pad - track_w,
            top: rows_top + sc(dpi, 4),
            right: width - pad,
            bottom: rows_bottom - sc(dpi, 2),
        };
        let track_h = (track.bottom - track.top).max(1);
        let thumb_h = (((track_h as f32) * (visible as f32) / (total as f32)).round() as i32)
            .clamp(sc(dpi, 18), track_h);
        let max_scroll = total.saturating_sub(visible);
        let offset = if max_scroll == 0 {
            0
        } else {
            let ratio = scroll.min(max_scroll) as f32 / max_scroll as f32;
            ((track_h - thumb_h) as f32 * ratio).round() as i32
        };
        let thumb = RECT {
            left: track.left,
            top: track.top + offset,
            right: track.right,
            bottom: track.top + offset + thumb_h,
        };
        (Some(track), Some(thumb))
    } else {
        (None, None)
    };

    Layout {
        close_btn,
        rows,
        cancel_btn,
        connect_btn,
        track,
        thumb,
    }
}

/// Center the chooser on the browser window and clamp it to the work area.
fn overlay_position(
    anchor: RECT,
    work: Option<RECT>,
    width: i32,
    height: i32,
    margin: i32,
) -> (i32, i32) {
    let mut x = anchor.left + (anchor.right - anchor.left - width) / 2;
    let mut y = anchor.top + (anchor.bottom - anchor.top - height) / 2;
    if let Some(work) = work {
        let min_x = work.left + margin;
        let max_x = (work.right - width - margin).max(min_x);
        x = x.clamp(min_x, max_x);
        let min_y = work.top + margin;
        let max_y = (work.bottom - height - margin).max(min_y);
        y = y.clamp(min_y, max_y);
    }
    (x, y)
}

/// Move the list selection by `delta` and keep it inside the visible window.
fn move_selection(
    selected: usize,
    scroll: usize,
    len: usize,
    delta: i32,
    visible: usize,
) -> (usize, usize) {
    if len == 0 {
        return (0, 0);
    }
    let next = (selected as i32 + delta).clamp(0, len as i32 - 1) as usize;
    let visible = visible.max(1);
    let max_scroll = len.saturating_sub(visible);
    let mut next_scroll = scroll.min(max_scroll);
    if next < next_scroll {
        next_scroll = next;
    } else if next >= next_scroll + visible {
        next_scroll = next + 1 - visible;
    }
    (next, next_scroll.min(max_scroll))
}

/// Cut the page origin out of the native chooser's title.
fn parse_origin(title: &str) -> String {
    let trimmed = title.trim();
    let origin = match trimmed.find(" wants to connect") {
        Some(at) => trimmed[..at].trim(),
        None if trimmed.starts_with("wants to connect") => "",
        None => trimmed,
    };
    if origin.is_empty() {
        "A site".to_string()
    } else {
        origin.to_string()
    }
}

unsafe fn register_class() -> bool {
    static mut REGISTERED: bool = false;
    unsafe {
        if REGISTERED {
            return true;
        }
        let instance = GetModuleHandleW(ptr::null());
        let class_name = wide(OVERLAY_CLASS);
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW | CS_DBLCLKS,
            lpfnWndProc: Some(overlay_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: instance,
            h_icon: ptr::null_mut(),
            h_cursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbr_background: ptr::null_mut(),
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

// ---------------------------------------------------------------------------
// UI Automation bindings (raw COM, no extra crates)
// ---------------------------------------------------------------------------

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

impl Guid {
    const fn new(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Self {
        Guid {
            data1,
            data2,
            data3,
            data4,
        }
    }
}

const CLSID_CUIAUTOMATION: Guid = Guid::new(
    0xff48_dba4,
    0x60ef,
    0x4201,
    [0xaa, 0x87, 0x54, 0x10, 0x3e, 0xef, 0x59, 0x4e],
);
const IID_IUIAUTOMATION: Guid = Guid::new(
    0x30cb_e57d,
    0xd9d0,
    0x452a,
    [0xab, 0x13, 0x7a, 0xc5, 0xac, 0x48, 0x25, 0xee],
);

#[repr(C)]
struct AutomationVtbl {
    /// IUnknown (0..3) and the unused methods before ElementFromHandle.
    _head: [*const c_void; 6],
    element_from_handle:
        unsafe extern "system" fn(*mut c_void, HWND, *mut *mut c_void) -> HRESULT,
    _middle: [*const c_void; 14],
    create_true_condition:
        unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
}

#[repr(C)]
struct ElementVtbl {
    _head: [*const c_void; 6],
    find_all: unsafe extern "system" fn(
        *mut c_void,
        i32,
        *mut c_void,
        *mut *mut c_void,
    ) -> HRESULT,
    _to_pattern: [*const c_void; 9],
    get_current_pattern:
        unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> HRESULT,
    _to_type: [*const c_void; 4],
    get_control_type: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT,
    _to_name: [*const c_void; 1],
    get_name: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT,
    _to_enabled: [*const c_void; 4],
    get_is_enabled: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT,
}

#[repr(C)]
struct ArrayVtbl {
    _head: [*const c_void; 3],
    get_length: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT,
    get_element: unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> HRESULT,
}

/// Layout shared by IUIAutomationSelectionItemPattern and
/// IUIAutomationInvokePattern: both expose their action at vtable slot 3.
#[repr(C)]
struct ActionVtbl {
    _head: [*const c_void; 3],
    action: unsafe extern "system" fn(*mut c_void) -> HRESULT,
}

unsafe fn vtbl<T>(object: *mut c_void) -> *const T {
    unsafe { *(object as *const *const T) }
}

unsafe fn com_release(object: *mut c_void) {
    if object.is_null() {
        return;
    }
    unsafe {
        let table = *(object as *const *const *const c_void);
        let release: unsafe extern "system" fn(*mut c_void) -> u32 =
            mem::transmute(*table.add(2));
        release(object);
    }
}

unsafe fn uia_create() -> *mut c_void {
    let mut automation: *mut c_void = ptr::null_mut();
    let hr = unsafe {
        CoCreateInstance(
            &CLSID_CUIAUTOMATION as *const Guid as *const c_void,
            ptr::null_mut(),
            1, // CLSCTX_INPROC_SERVER
            &IID_IUIAUTOMATION as *const Guid as *const c_void,
            &mut automation,
        )
    };
    if hr < 0 {
        ptr::null_mut()
    } else {
        automation
    }
}

unsafe fn bstr_text(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    unsafe {
        while len < 2048 && *ptr.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
    }
}

/// A point-in-time reading of the native chooser's UI Automation tree.
/// Devices keep the native tree order, which is also the order used when a
/// row is selected or matched by name before Connect.
struct Tree {
    devices: Vec<String>,
    texts: Vec<String>,
}

/// Walk every descendant of the native chooser. Returns `None` while the
/// dialog is not ready (no Connect/Cancel buttons yet) or UIA fails.
unsafe fn read_tree(automation: *mut c_void, native: HWND) -> Option<Tree> {
    if automation.is_null() || unsafe { IsWindow(native) } == 0 {
        return None;
    }
    unsafe {
        let auto_vt = &*vtbl::<AutomationVtbl>(automation);
        let mut root: *mut c_void = ptr::null_mut();
        if (auto_vt.element_from_handle)(automation, native, &mut root) < 0 || root.is_null() {
            return None;
        }
        let mut condition: *mut c_void = ptr::null_mut();
        let mut array: *mut c_void = ptr::null_mut();
        let built = (auto_vt.create_true_condition)(automation, &mut condition) >= 0
            && !condition.is_null()
            && (vtbl::<ElementVtbl>(root).as_ref().unwrap().find_all)(
                root,
                UIA_DESCENDANTS,
                condition,
                &mut array,
            ) >= 0
            && !array.is_null();
        com_release(condition);
        if !built {
            com_release(root);
            return None;
        }
        let arr_vt = &*vtbl::<ArrayVtbl>(array);
        let mut len = 0i32;
        (arr_vt.get_length)(array, &mut len);
        let mut devices = Vec::new();
        let mut texts = Vec::new();
        let mut saw_connect = false;
        let mut saw_cancel = false;
        for index in 0..len.max(0) {
            let mut element: *mut c_void = ptr::null_mut();
            if (arr_vt.get_element)(array, index, &mut element) < 0 || element.is_null() {
                continue;
            }
            let vt = &*vtbl::<ElementVtbl>(element);
            let mut control_type = 0i32;
            let _ = (vt.get_control_type)(element, &mut control_type);
            let mut name_ptr: *mut u16 = ptr::null_mut();
            let name = if (vt.get_name)(element, &mut name_ptr) >= 0 && !name_ptr.is_null() {
                let text = bstr_text(name_ptr);
                SysFreeString(name_ptr);
                text
            } else {
                String::new()
            };
            if control_type == UIA_DATA_ITEM && !name.is_empty() {
                devices.push(name);
            } else if control_type == UIA_BUTTON {
                if name == "Connect" {
                    saw_connect = true;
                } else if name == "Cancel" {
                    saw_cancel = true;
                }
            } else if control_type == UIA_TEXT && !name.is_empty() {
                texts.push(name);
            }
            com_release(element);
        }
        com_release(array);
        com_release(root);
        if !saw_connect || !saw_cancel {
            return None;
        }
        Some(Tree { devices, texts })
    }
}

enum ButtonResult {
    Invoked,
    Disabled,
    Missing,
}

/// Select the device named `name` in the native chooser. Falls back to the
/// `index`-th named device row when the name is no longer present.
unsafe fn select_device(automation: *mut c_void, native: HWND, name: &str, index: usize) -> bool {
    unsafe {
        if automation.is_null() || IsWindow(native) == 0 {
            return false;
        }
        let auto_vt = &*vtbl::<AutomationVtbl>(automation);
        let mut root: *mut c_void = ptr::null_mut();
        if (auto_vt.element_from_handle)(automation, native, &mut root) < 0 || root.is_null() {
            return false;
        }
        let mut condition: *mut c_void = ptr::null_mut();
        let mut array: *mut c_void = ptr::null_mut();
        let built = (auto_vt.create_true_condition)(automation, &mut condition) >= 0
            && !condition.is_null()
            && (vtbl::<ElementVtbl>(root).as_ref().unwrap().find_all)(
                root,
                UIA_DESCENDANTS,
                condition,
                &mut array,
            ) >= 0
            && !array.is_null();
        com_release(condition);
        if !built {
            com_release(root);
            return false;
        }
        let arr_vt = &*vtbl::<ArrayVtbl>(array);
        let mut len = 0i32;
        (arr_vt.get_length)(array, &mut len);
        let mut rows: Vec<(String, *mut c_void)> = Vec::new();
        for i in 0..len.max(0) {
            let mut element: *mut c_void = ptr::null_mut();
            if (arr_vt.get_element)(array, i, &mut element) < 0 || element.is_null() {
                continue;
            }
            let vt = &*vtbl::<ElementVtbl>(element);
            let mut control_type = 0i32;
            let _ = (vt.get_control_type)(element, &mut control_type);
            let mut name_ptr: *mut u16 = ptr::null_mut();
            let label = if control_type == UIA_DATA_ITEM
                && (vt.get_name)(element, &mut name_ptr) >= 0
                && !name_ptr.is_null()
            {
                let text = bstr_text(name_ptr);
                SysFreeString(name_ptr);
                text
            } else {
                String::new()
            };
            if !label.is_empty() {
                rows.push((label, element));
            } else {
                com_release(element);
            }
        }
        com_release(array);
        com_release(root);
        let named = rows.iter().position(|(label, _)| label == name);
        let target = named.or_else(|| (index < rows.len()).then_some(index));
        let ok = if let Some(target) = target {
            let element = rows[target].1;
            let mut pattern: *mut c_void = ptr::null_mut();
            let mut ok = false;
            if (vtbl::<ElementVtbl>(element).as_ref().unwrap().get_current_pattern)(
                element,
                UIA_SELECTION_ITEM_PATTERN,
                &mut pattern,
            ) >= 0
                && !pattern.is_null()
            {
                let action = (*vtbl::<ActionVtbl>(pattern)).action;
                ok = action(pattern) >= 0;
                com_release(pattern);
            }
            ok
        } else {
            false
        };
        for (_, element) in rows {
            com_release(element);
        }
        ok
    }
}

/// Check the named native button (Connect or Cancel) and invoke it if enabled.
unsafe fn invoke_button(automation: *mut c_void, native: HWND, label: &str) -> ButtonResult {
    unsafe {
        if automation.is_null() || IsWindow(native) == 0 {
            return ButtonResult::Missing;
        }
        let auto_vt = &*vtbl::<AutomationVtbl>(automation);
        let mut root: *mut c_void = ptr::null_mut();
        if (auto_vt.element_from_handle)(automation, native, &mut root) < 0 || root.is_null() {
            return ButtonResult::Missing;
        }
        let mut condition: *mut c_void = ptr::null_mut();
        let mut array: *mut c_void = ptr::null_mut();
        let built = (auto_vt.create_true_condition)(automation, &mut condition) >= 0
            && !condition.is_null()
            && (vtbl::<ElementVtbl>(root).as_ref().unwrap().find_all)(
                root,
                UIA_DESCENDANTS,
                condition,
                &mut array,
            ) >= 0
            && !array.is_null();
        com_release(condition);
        if !built {
            com_release(root);
            return ButtonResult::Missing;
        }
        let arr_vt = &*vtbl::<ArrayVtbl>(array);
        let mut len = 0i32;
        (arr_vt.get_length)(array, &mut len);
        let mut target: *mut c_void = ptr::null_mut();
        for i in 0..len.max(0) {
            let mut element: *mut c_void = ptr::null_mut();
            if (arr_vt.get_element)(array, i, &mut element) < 0 || element.is_null() {
                continue;
            }
            let vt = &*vtbl::<ElementVtbl>(element);
            let mut control_type = 0i32;
            let _ = (vt.get_control_type)(element, &mut control_type);
            let mut matched = false;
            if control_type == UIA_BUTTON && target.is_null() {
                let mut name_ptr: *mut u16 = ptr::null_mut();
                if (vt.get_name)(element, &mut name_ptr) >= 0 && !name_ptr.is_null() {
                    matched = bstr_text(name_ptr) == label;
                    SysFreeString(name_ptr);
                }
            }
            if matched {
                target = element;
            } else {
                com_release(element);
            }
        }
        com_release(array);
        com_release(root);
        if target.is_null() {
            return ButtonResult::Missing;
        }
        let vt = &*vtbl::<ElementVtbl>(target);
        let mut enabled = 0i32;
        let _ = (vt.get_is_enabled)(target, &mut enabled);
        let result = if enabled == 0 {
            ButtonResult::Disabled
        } else {
            let mut pattern: *mut c_void = ptr::null_mut();
            let mut invoked = false;
            if (vt.get_current_pattern)(target, UIA_INVOKE_PATTERN, &mut pattern) >= 0
                && !pattern.is_null()
            {
                let action = (*vtbl::<ActionVtbl>(pattern)).action;
                invoked = action(pattern) >= 0;
                com_release(pattern);
            }
            if invoked {
                ButtonResult::Invoked
            } else {
                ButtonResult::Missing
            }
        };
        com_release(target);
        result
    }
}

// ---------------------------------------------------------------------------
// Native dialog detection and adoption
// ---------------------------------------------------------------------------

struct Scan {
    owner: HWND,
    titles: Vec<(HWND, String)>,
}

unsafe extern "system" fn scan_owned(hwnd: HWND, lparam: LPARAM) -> i32 {
    unsafe {
        let scan = &mut *(lparam as *mut Scan);
        if IsWindowVisible(hwnd) == 0 || GetWindow(hwnd, GW_OWNER) != scan.owner {
            return 1;
        }
        let mut class = [0u16; 32];
        let class_len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        if class_len <= 0
            || String::from_utf16_lossy(&class[..class_len as usize]) != NATIVE_CLASS
        {
            return 1;
        }
        let mut title = [0u16; 512];
        let title_len = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
        scan.titles.push((
            hwnd,
            String::from_utf16_lossy(&title[..title_len.max(0) as usize]),
        ));
        1
    }
}

/// Find a visible, owned Chromium dialog that is a WebHID chooser. Also reports
/// whether an owned Chromium window with an empty title is still appearing.
unsafe fn find_native(owner: HWND) -> (Option<(HWND, String)>, bool) {
    unsafe {
        let mut scan = Scan {
            owner,
            titles: Vec::new(),
        };
        EnumWindows(scan_owned, &mut scan as *mut Scan as LPARAM);
        let mut pending = false;
        let mut found = None;
        for (hwnd, title) in scan.titles {
            if title.contains("HID") && title.contains("wants to connect") {
                found = Some((hwnd, title));
                break;
            }
            if title.trim().is_empty() {
                pending = true;
            }
        }
        (found, pending)
    }
}

/// Start watching for a WebHID chooser. Runs from the idle governor; returns
/// true when Alice should retry soon on `TIMER_HID`.
pub(super) unsafe fn poll(app: &mut App) -> bool {
    unsafe {
        if app.hid_chooser.is_some() {
            return false;
        }
        if !app.hid_ignored.is_null() && IsWindow(app.hid_ignored) == 0 {
            app.hid_ignored = ptr::null_mut();
        }
        let (found, pending_title) = find_native(app.hwnd);
        if let Some((native, title)) = found {
            if native == app.hid_ignored {
                return false;
            }
            // Claim the dialog before doing anything that can pump messages:
            // moving it off screen can change activation and re-enter the
            // idle governor, which must not adopt the same dialog twice.
            app.hid_ignored = native;
            let _ = adopt(app, native, &title);
            return false;
        }
        pending_title
    }
}

fn work_area(app: &App) -> Option<RECT> {
    unsafe {
        let monitor = MonitorFromWindow(app.hwnd, MONITOR_DEFAULTTONEAREST);
        if monitor.is_null() {
            return None;
        }
        let mut info: MONITORINFO = mem::zeroed();
        info.cb_size = mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) != 0 {
            Some(info.rc_work)
        } else {
            None
        }
    }
}

unsafe fn adopt(app: &mut App, native: HWND, title: &str) -> bool {
    unsafe {
        if !register_class() {
            return false;
        }
        let automation = uia_create();
        if automation.is_null() {
            log("hid chooser · fallback · UI Automation unavailable");
            return false;
        }
        let mut native_rect: RECT = mem::zeroed();
        if GetWindowRect(native, &mut native_rect) == 0 {
            com_release(automation);
            return false;
        }
        let mut anchor_rect: RECT = mem::zeroed();
        GetWindowRect(app.hwnd, &mut anchor_rect);
        let work_rect = work_area(app);
        let dpi = app.dpi;
        let width = sc(dpi, PANEL_W);
        let height = panel_height(dpi, 1);
        let margin = sc(dpi, 6);
        let (x, y) = overlay_position(anchor_rect, work_rect, width, height, margin);
        let origin = parse_origin(title);

        // Keep the native chooser alive and visible to WebView2, but out of
        // sight behind our overlay.
        SetWindowPos(
            native,
            ptr::null_mut(),
            -32000,
            -32000,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );

        // The native dialog stays active (and in charge of the WebView2
        // request) while it sits off screen. The overlay must never activate,
        // or the native dialog would lose focus and Chromium would close it.
        let class_name = wide(OVERLAY_CLASS);
        let window_title = wide("Connect a HID device");
        let instance = GetModuleHandleW(ptr::null());
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            window_title.as_ptr(),
            WS_POPUP,
            x,
            y,
            width,
            height,
            app.hwnd,
            ptr::null_mut(),
            instance,
            ptr::null_mut(),
        );
        if hwnd.is_null() {
            SetWindowPos(
                native,
                ptr::null_mut(),
                native_rect.left,
                native_rect.top,
                native_rect.right - native_rect.left,
                native_rect.bottom - native_rect.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            com_release(automation);
            return false;
        }
        round_popup(hwnd, width, height, sc(dpi, RADIUS));
        app.hid_chooser = Some(HidChooser {
            hwnd,
            native,
            native_rect,
            automation,
            origin: origin.clone(),
            devices: Vec::new(),
            empty_note: None,
            selected: 0,
            scroll: 0,
            hover: None,
            pressed: None,
            focus: Focus::List,
            loading: true,
            hook: ptr::null_mut(),
            connecting: None,
            cancel: Arc::new(AtomicBool::new(false)),
            token: NEXT_TOKEN.fetch_add(1, Ordering::Relaxed),
            opened_at: GetTickCount64(),
            anchor_rect,
            work_rect,
            width,
            height,
            dpi,
        });
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let module = GetModuleHandleW(ptr::null());
        let hook_proc: unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT = keyboard_hook;
        let hook = SetWindowsHookExW(
            WH_KEYBOARD_LL,
            hook_proc as usize as *mut c_void,
            module,
            0,
        );
        if let Some(panel) = app.hid_chooser.as_mut() {
            panel.hook = hook;
        }
        SetTimer(hwnd, TIMER_HID, POLL_MS, ptr::null_mut());
        log(&format!("hid chooser · shown · {origin}"));
        true
    }
}

unsafe fn relayout(app: &mut App) {
    unsafe {
        let Some(panel) = app.hid_chooser.as_ref() else {
            return;
        };
        let visible = panel.visible();
        let height = panel_height(panel.dpi, visible);
        if height == panel.height {
            return;
        }
        let width = panel.width;
        let dpi = panel.dpi;
        let margin = sc(dpi, 6);
        let (x, y) =
            overlay_position(panel.anchor_rect, panel.work_rect, width, height, margin);
        let hwnd = panel.hwnd;
        if let Some(panel) = app.hid_chooser.as_mut() {
            panel.height = height;
        }
        round_popup(hwnd, width, height, sc(dpi, RADIUS));
        SetWindowPos(
            hwnd,
            ptr::null_mut(),
            x,
            y,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

// ---------------------------------------------------------------------------
// Actions and lifecycle
// ---------------------------------------------------------------------------

/// Release the overlay and its COM object. `cancel_native` presses the native
/// Cancel button first so WebView2 resolves the page promise with no device.
unsafe fn close_overlay(
    app: &mut App,
    restore_focus: bool,
    reason: &str,
    cancel_native: bool,
    device: Option<&str>,
) {
    unsafe {
        let Some(panel) = app.hid_chooser.take() else {
            return;
        };
        if cancel_native && IsWindow(panel.native) != 0 {
            // The native dialog treats WM_CLOSE like its Cancel button. Post
            // it so the close is asynchronous and never stalls this thread.
            PostMessageW(panel.native, WM_CLOSE, 0, 0);
        }
        panel.cancel.store(true, Ordering::SeqCst);
        if !panel.hook.is_null() {
            UnhookWindowsHookEx(panel.hook);
        }
        com_release(panel.automation);
        KillTimer(panel.hwnd, TIMER_HID);
        DestroyWindow(panel.hwnd);
        if reason == "connected" {
            log(&format!(
                "hid chooser · connected · {} · {}",
                panel.origin,
                device.unwrap_or("device")
            ));
        } else {
            log(&format!(
                "hid chooser · {} · {} · {}ms",
                reason,
                panel.origin,
                GetTickCount64().saturating_sub(panel.opened_at)
            ));
        }
        if restore_focus {
            restore_page_focus(app);
        }
    }
}

/// Put the native Chromium chooser back on screen if Alice's flow stalls, so
/// the user can still pick a device.
unsafe fn fallback(app: &mut App) {
    unsafe {
        let Some(panel) = app.hid_chooser.take() else {
            return;
        };
        panel.cancel.store(true, Ordering::SeqCst);
        if !panel.hook.is_null() {
            UnhookWindowsHookEx(panel.hook);
        }
        com_release(panel.automation);
        KillTimer(panel.hwnd, TIMER_HID);
        DestroyWindow(panel.hwnd);
        if IsWindow(panel.native) != 0 {
            SetWindowPos(
                panel.native,
                ptr::null_mut(),
                panel.native_rect.left,
                panel.native_rect.top,
                panel.native_rect.right - panel.native_rect.left,
                panel.native_rect.bottom - panel.native_rect.top,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            ShowWindow(panel.native, SW_SHOW);
            SetForegroundWindow(panel.native);
            app.hid_ignored = panel.native;
            log("hid chooser · fallback · native dialog restored");
        } else {
            log(&format!("hid chooser · closed · {}", panel.origin));
            restore_page_focus(app);
        }
    }
}

unsafe fn cancel_and_close(app: &mut App, restore_focus: bool) {
    unsafe {
        close_overlay(app, restore_focus, "canceled", true, None);
    }
}

unsafe fn begin_connect(app: &mut App) {
    unsafe {
        let Some(panel) = app.hid_chooser.as_mut() else {
            return;
        };
        if panel.connecting.is_some() || panel.devices.is_empty() {
            return;
        }
        if panel.devices.get(panel.selected).is_none() {
            return;
        }
        panel.connecting = Some(GetTickCount64());
        panel.pressed = None;
        panel.focus = Focus::Connect;
        let hwnd = panel.hwnd;
        InvalidateRect(hwnd, ptr::null(), 0);
        let native = panel.native as usize;
        let overlay = panel.hwnd as usize;
        let index = panel.selected;
        let device_name = panel
            .devices
            .get(panel.selected)
            .cloned()
            .unwrap_or_default();
        let cancel = panel.cancel.clone();
        let token = panel.token;
        // UI Automation pattern calls can block when the automation client
        // owns the dialog's owner window. Run the native Select and Connect
        // on a short worker thread, so Alice keeps pumping messages and can
        // still time out, cancel or fall back to the native dialog.
        let started = panel.connecting.unwrap_or_else(|| GetTickCount64());
        let _ = thread::Builder::new()
            .name("alice-hid-connect".into())
            .spawn(move || {
                let com = CoInitializeEx(ptr::null_mut(), COINIT_MULTITHREADED);
                let automation = if com >= 0 { uia_create() } else { ptr::null_mut() };
                let native = native as HWND;
                let overlay = overlay as HWND;
                let mut result = RESULT_FAILED;
                if !automation.is_null() && !cancel.load(Ordering::SeqCst) {
                    let selected = select_device(automation, native, &device_name, index);
                    if selected && !cancel.load(Ordering::SeqCst) {
                        loop {
                            if cancel.load(Ordering::SeqCst) {
                                result = 0;
                                break;
                            }
                            if IsWindow(native) == 0 {
                                break;
                            }
                            if matches!(
                                invoke_button(automation, native, "Connect"),
                                ButtonResult::Invoked
                            ) {
                                result = RESULT_CONNECTED;
                                break;
                            }
                            if GetTickCount64().saturating_sub(started) >= CONNECT_WAIT_MS {
                                break;
                            }
                            thread::sleep(Duration::from_millis(40));
                        }
                    }
                }
                com_release(automation);
                if result != 0 && !cancel.load(Ordering::SeqCst) {
                    PostMessageW(overlay, WM_APP_HID_RESULT, result, token as isize);
                }
                if com >= 0 {
                    CoUninitialize();
                }
            });
    }
}

unsafe fn select_index(app: &mut App, index: usize) {
    unsafe {
        let Some(panel) = app.hid_chooser.as_mut() else {
            return;
        };
        let len = panel.devices.len();
        if len == 0 {
            return;
        }
        let selected = index.min(len - 1);
        let visible = visible_rows(len);
        let (selected, scroll) = move_selection(selected, panel.scroll, len, 0, visible);
        panel.selected = selected;
        panel.scroll = scroll;
        panel.focus = Focus::List;
        panel.pressed = None;
        let hwnd = panel.hwnd;
        InvalidateRect(hwnd, ptr::null(), 0);
    }
}

unsafe fn scroll_by(app: &mut App, delta: i32) {
    unsafe {
        let Some(panel) = app.hid_chooser.as_mut() else {
            return;
        };
        let len = panel.devices.len();
        let visible = visible_rows(len);
        if len <= visible {
            return;
        }
        let max_scroll = len - visible;
        let next = (panel.scroll as i32 + delta).clamp(0, max_scroll as i32) as usize;
        if next != panel.scroll {
            panel.scroll = next;
            panel.hover = None;
            let hwnd = panel.hwnd;
            InvalidateRect(hwnd, ptr::null(), 0);
        }
    }
}

unsafe fn activate_hit(app: &mut App, hit: Hit) {
    unsafe {
        match hit {
            Hit::Close | Hit::Cancel => cancel_and_close(app, true),
            Hit::Connect => begin_connect(app),
            Hit::Row(index) => select_index(app, index),
            Hit::ScrollUp => scroll_by(app, -(MAX_ROWS as i32)),
            Hit::ScrollDown => scroll_by(app, MAX_ROWS as i32),
            Hit::Scrollbar => {}
        }
    }
}

/// One poll of the native chooser while the Alice overlay is open: refresh the
/// device list, track Connect readiness and drive a pending connect.
unsafe fn on_timer(app: &mut App) {
    unsafe {
        let Some((hwnd, native, automation, opened_at, connecting)) =
            app.hid_chooser.as_ref().map(|panel| {
                (
                    panel.hwnd,
                    panel.native,
                    panel.automation,
                    panel.opened_at,
                    panel.connecting,
                )
            })
        else {
            return;
        };
        let now = GetTickCount64();
        if IsWindow(native) == 0 {
            close_overlay(app, true, "closed", false, None);
            return;
        }
        // The native dialog is the active window (off screen). If the user
        // clicks another window or switches apps, cancel and step aside so
        // that click or app keeps the focus.
        let foreground = GetForegroundWindow();
        let elapsed = now.saturating_sub(opened_at);
        if foreground != native && foreground != hwnd && elapsed > 200 {
            cancel_and_close(app, false);
            return;
        }
        // While the worker thread drives the native dialog, the UI thread must
        // not make its own UI Automation calls: the two would deadlock inside
        // the provider. Only timer checks run until the worker posts back.
        if let Some(started) = connecting {
            if now.saturating_sub(started) >= CONNECT_WAIT_MS + 700 {
                fallback(app);
            }
            return;
        }
        let tree = read_tree(automation, native);
        let mut relayout_needed = false;
        let mut needs_paint = false;
        {
            let Some(panel) = app.hid_chooser.as_mut() else {
                return;
            };
            if let Some(tree) = tree {
                if panel.devices != tree.devices {
                    let previous = panel.devices.get(panel.selected).cloned();
                    panel.devices = tree.devices;
                    panel.selected = previous
                        .and_then(|name| panel.devices.iter().position(|item| *item == name))
                        .unwrap_or(0);
                    let len = panel.devices.len();
                    let visible = visible_rows(len);
                    let (selected, scroll) =
                        move_selection(panel.selected, panel.scroll, len, 0, visible);
                    panel.selected = selected;
                    panel.scroll = scroll;
                    if len > 0 {
                        panel.empty_note = None;
                    }
                    relayout_needed = true;
                    needs_paint = true;
                }
                if panel.devices.is_empty() {
                    let note = tree
                        .texts
                        .iter()
                        .find(|text| text.to_ascii_lowercase().starts_with("no "))
                        .cloned();
                    if note != panel.empty_note {
                        panel.empty_note = note;
                        needs_paint = true;
                    }
                }
                if panel.loading {
                    panel.loading = false;
                    needs_paint = true;
                }
            } else if now.saturating_sub(panel.opened_at) >= FALLBACK_MS && panel.connecting.is_none()
            {
                fallback(app);
                return;
            }
        }
        if relayout_needed {
            relayout(app);
        }
        if needs_paint {
            InvalidateRect(hwnd, ptr::null(), 0);
        }
    }
}

/// Close the overlay during app shutdown without driving the native dialog.
pub(super) unsafe fn shutdown(app: &mut App) {
    unsafe {
        let Some(panel) = app.hid_chooser.take() else {
            return;
        };
        panel.cancel.store(true, Ordering::SeqCst);
        if !panel.hook.is_null() {
            UnhookWindowsHookEx(panel.hook);
        }
        com_release(panel.automation);
        KillTimer(panel.hwnd, TIMER_HID);
        DestroyWindow(panel.hwnd);
    }
}

/// Low-level keyboard hook active only while the chooser is open. The native
/// dialog keeps keyboard focus off screen, so keys are swallowed here and
/// posted to the Alice overlay instead.
unsafe extern "system" fn keyboard_hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let msg = w as u32;
        if code == 0
            && matches!(msg, WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP)
            && l != 0
        {
            let key = (*(l as *const KbdLlHookStruct)).vk_code as i32;
            let handled = matches!(
                key,
                VK_ESCAPE | VK_RETURN | VK_TAB | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_SPACE
            );
            // Leave system shortcuts (Alt+Tab, Alt+F4, Ctrl+Esc) alone.
            let alt = (GetAsyncKeyState(VK_MENU) as u16 & 0x8000) != 0;
            let ctrl = (GetAsyncKeyState(VK_CONTROL) as u16 & 0x8000) != 0;
            if handled && !alt && !ctrl {
                if (msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN) && !APP.is_null() {
                    let app = app();
                    if let Some(panel) = app.hid_chooser.as_ref() {
                        PostMessageW(panel.hwnd, WM_APP_HID_KEY, key as usize, 0);
                    }
                }
                return 1;
            }
        }
        CallNextHookEx(ptr::null_mut(), code, w, l)
    }
}

// ---------------------------------------------------------------------------
// Painting
// ---------------------------------------------------------------------------

fn fill_rounded_or(dc: HDC, rect: &RECT, color: u32, brush: HBRUSH, radius: i32) {
    if !unsafe { icons::fill_round_aa(dc, rect, color, radius as f32) } {
        unsafe { fill_round(dc, rect, brush, radius) };
    }
}

fn fill_pill(dc: HDC, rect: &RECT, color: u32, fallback: HBRUSH) {
    let radius = (rect.bottom - rect.top) / 2;
    fill_rounded_or(dc, rect, color, fallback, radius);
}

unsafe fn paint_overlay(app: &App, hwnd: HWND) {
    unsafe {
        let mut paint: PAINTSTRUCT = mem::zeroed();
        let dc = BeginPaint(hwnd, &mut paint);
        if dc.is_null() {
            return;
        }
        if let Some(panel) = app.hid_chooser.as_ref() {
            if !buffered_paint(hwnd, &paint, |memory| {
                paint_overlay_dc(app, panel, memory);
            }) {
                paint_overlay_dc(app, panel, dc);
            }
        }
        EndPaint(hwnd, &paint);
    }
}

unsafe fn paint_overlay_dc(app: &App, panel: &HidChooser, dc: HDC) {
    unsafe {
        let dpi = panel.dpi;
        let width = panel.width;
        let height = panel.height;
        let client = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        // One-pixel rim in the border color, then the bubble surface.
        if !icons::fill_round_aa(dc, &client, LINE, panel.radius() as f32) {
            fill_round(dc, &client, app.brush_line, panel.radius());
        }
        let inner = RECT {
            left: 1,
            top: 1,
            right: width - 1,
            bottom: height - 1,
        };
        if !icons::fill_round_aa(dc, &inner, BAR, (panel.radius() - 1).max(1) as f32) {
            fill_round(dc, &inner, app.brush_bar, (panel.radius() - 1).max(1));
        }
        SetBkMode(dc, 1);
        let pad = sc(dpi, PAD);
        let header_h = sc(dpi, HEADER_H);
        let close_box = sc(dpi, CLOSE_BOX);
        let hero_box = sc(dpi, HERO_BOX);
        let row_radius = sc(dpi, ROW_RADIUS);
        let len = panel.devices.len();
        let visible = panel.visible();
        let l = layout(dpi, width, height, visible, len, panel.scroll);

        // Header: accent device tile, title, origin line and close button.
        let hero = RECT {
            left: pad,
            top: pad + (header_h - hero_box) / 2,
            right: pad + hero_box,
            bottom: pad + (header_h - hero_box) / 2 + hero_box,
        };
        fill_rounded_or(dc, &hero, ACCENT_SOFT, app.brush_button, hero_box / 2);
        let hero_glyph = sc(dpi, 19);
        let hero_rect = RECT {
            left: hero.left + (hero_box - hero_glyph) / 2,
            top: hero.top + (hero_box - hero_glyph) / 2,
            right: hero.left + (hero_box - hero_glyph) / 2 + hero_glyph,
            bottom: hero.top + (hero_box - hero_glyph) / 2 + hero_glyph,
        };
        icons::draw(dc, Icon::Usb, &hero_rect, ACCENT);

        let close_hot = panel.hover == Some(Hit::Close);
        if close_hot {
            fill_rounded_or(
                dc,
                &l.close_btn,
                if panel.pressed == Some(Hit::Close) {
                    BUTTON_PRESS
                } else {
                    BUTTON_HOT
                },
                app.brush_hot,
                sc(dpi, 12),
            );
        }
        let close_glyph = sc(dpi, 10);
        let close_rect = RECT {
            left: l.close_btn.left + (close_box - close_glyph) / 2,
            top: l.close_btn.top + (close_box - close_glyph) / 2,
            right: l.close_btn.left + (close_box - close_glyph) / 2 + close_glyph,
            bottom: l.close_btn.top + (close_box - close_glyph) / 2 + close_glyph,
        };
        icons::draw(
            dc,
            Icon::Close,
            &close_rect,
            if close_hot { TEXT } else { TEXT_DIM },
        );

        let old_font = SelectObject(dc, app.font_ui as *mut c_void);
        let text_left = hero.right + sc(dpi, 10);
        let text_right = l.close_btn.left - sc(dpi, 8);
        let mid = pad + header_h / 2;
        let mut title_rect = RECT {
            left: text_left,
            top: pad,
            right: text_right,
            bottom: mid + sc(dpi, 2),
        };
        SetTextColor(dc, TEXT);
        let title = wide("Connect a HID device");
        DrawTextW(
            dc,
            title.as_ptr(),
            -1,
            &mut title_rect,
            DT_LEFT | DT_BOTTOM | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        SelectObject(dc, app.font_small as *mut c_void);
        let mut sub_rect = RECT {
            left: text_left,
            top: mid - sc(dpi, 1),
            right: text_right,
            bottom: pad + header_h,
        };
        SetTextColor(dc, TEXT_DIM);
        let subtitle = wide(&format!("{} wants to connect", panel.origin));
        DrawTextW(
            dc,
            subtitle.as_ptr(),
            -1,
            &mut sub_rect,
            DT_LEFT | DT_TOP | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        SelectObject(dc, app.font_ui as *mut c_void);

        // Device rows as soft pills, or one placeholder row while loading /
        // when empty.
        if len == 0 {
            if let Some(row) = l.rows.first() {
                let message = if panel.loading {
                    "Finding compatible devices…".to_string()
                } else if let Some(note) = panel.empty_note.as_ref() {
                    note.clone()
                } else {
                    "No compatible devices found.".to_string()
                };
                let mut text_rect = RECT {
                    left: row.left + sc(dpi, 14),
                    top: row.top,
                    right: row.right - sc(dpi, 14),
                    bottom: row.bottom,
                };
                SetTextColor(dc, TEXT_DIM);
                let text = wide(&message);
                DrawTextW(
                    dc,
                    text.as_ptr(),
                    -1,
                    &mut text_rect,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                );
            }
        } else {
            for (slot, row) in l.rows.iter().enumerate() {
                let index = panel.scroll + slot;
                let Some(name) = panel.devices.get(index) else {
                    break;
                };
                let selected = index == panel.selected;
                let hovered = panel.hover == Some(Hit::Row(index));
                let pressed = panel.pressed == Some(Hit::Row(index));
                if selected || hovered || pressed {
                    let fill = if selected {
                        ACCENT_SOFT
                    } else if pressed {
                        BUTTON_PRESS
                    } else {
                        ACTIVE_TAB
                    };
                    fill_rounded_or(
                        dc,
                        row,
                        fill,
                        if selected {
                            app.brush_tab
                        } else {
                            app.brush_hot
                        },
                        row_radius,
                    );
                }
                let mut name_rect = RECT {
                    left: row.left + sc(dpi, 14),
                    top: row.top,
                    right: row.right - sc(dpi, 14),
                    bottom: row.bottom,
                };
                SetTextColor(dc, if selected || hovered { TEXT } else { ICON_TEXT });
                let text = wide(name);
                DrawTextW(
                    dc,
                    text.as_ptr(),
                    -1,
                    &mut name_rect,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                );
            }
        }

        // Slim scrollbar when more devices exist than fit.
        if let (Some(track), Some(thumb)) = (l.track, l.thumb) {
            let track_radius = sc(dpi, 2);
            fill_rounded_or(dc, &track, LINE, app.brush_line, track_radius);
            fill_rounded_or(dc, &thumb, SCROLL_THUMB, app.brush_button, track_radius);
        }

        // Footer: two pill buttons, right aligned.
        let ring = sc(dpi, 1) as f32 + 0.5;
        // Cancel pill: neutral, brightens on hover.
        let cancel_hot = panel.hover == Some(Hit::Cancel);
        let cancel_fill = if panel.pressed == Some(Hit::Cancel) {
            BUTTON_PRESS
        } else if cancel_hot {
            BUTTON_HOT
        } else {
            BUTTON_BG
        };
        fill_pill(dc, &l.cancel_btn, cancel_fill, app.brush_button);
        if panel.focus == Focus::Cancel {
            icons::pill(dc, &l.cancel_btn, 0, ACCENT, ring);
        }
        let mut cancel_text = l.cancel_btn;
        SetTextColor(dc, if cancel_hot { TEXT } else { ICON_TEXT });
        let cancel_label = wide("Cancel");
        DrawTextW(
            dc,
            cancel_label.as_ptr(),
            -1,
            &mut cancel_text,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );

        // Connect pill: accent fill with dark text like the primary browser
        // action; disabled while no device is listed.
        let connect_ready = len > 0;
        let connecting = panel.connecting.is_some();
        let connect_hot = panel.hover == Some(Hit::Connect) && connect_ready;
        let connect_fill = if !connect_ready {
            BUTTON_BG
        } else if connecting {
            ACCENT_SOFT
        } else if panel.pressed == Some(Hit::Connect) && connect_hot {
            ACCENT_PRESS
        } else if connect_hot {
            ACCENT_HOVER
        } else {
            ACCENT
        };
        fill_pill(
            dc,
            &l.connect_btn,
            connect_fill,
            if connect_ready {
                app.brush_accent
            } else {
                app.brush_button
            },
        );
        if panel.focus == Focus::Connect && connect_ready {
            icons::pill(
                dc,
                &l.connect_btn,
                0,
                if connecting { ACCENT } else { TEXT },
                ring,
            );
        }
        let mut connect_text = l.connect_btn;
        SetTextColor(
            dc,
            if !connect_ready {
                TEXT_OFF
            } else if connecting {
                ACCENT
            } else {
                BG
            },
        );
        let connect_label = wide(if connecting { "Connecting…" } else { "Connect" });
        DrawTextW(
            dc,
            connect_label.as_ptr(),
            -1,
            &mut connect_text,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(dc, old_font);
    }
}

// ---------------------------------------------------------------------------
// Window procedure
// ---------------------------------------------------------------------------

unsafe fn handle_key(app: &mut App, key: i32) {
    unsafe {
        let shift = (GetAsyncKeyState(VK_SHIFT) as u16 & 0x8000) != 0;
        let Some(panel) = app.hid_chooser.as_ref() else {
            return;
        };
        let visible = panel.visible();
        let len = panel.devices.len();
        match key {
            VK_ESCAPE => cancel_and_close(app, true),
            VK_UP | VK_DOWN => {
                if len == 0 {
                    return;
                }
                let delta = if key == VK_UP { -1 } else { 1 };
                let Some(panel) = app.hid_chooser.as_mut() else {
                    return;
                };
                let (selected, scroll) =
                    move_selection(panel.selected, panel.scroll, len, delta, visible);
                panel.selected = selected;
                panel.scroll = scroll;
                panel.focus = Focus::List;
                panel.hover = None;
                let hwnd = panel.hwnd;
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            VK_HOME | VK_END => {
                if len == 0 {
                    return;
                }
                let target = if key == VK_HOME { 0 } else { len - 1 };
                select_index(app, target);
                if let Some(panel) = app.hid_chooser.as_mut() {
                    panel.hover = None;
                }
            }
            VK_TAB => {
                let Some(panel) = app.hid_chooser.as_ref() else {
                    return;
                };
                let connect_ok = len > 0 && panel.connecting.is_none();
                let next = match (panel.focus, shift) {
                    (Focus::List, false) => Focus::Cancel,
                    (Focus::List, true) => {
                        if connect_ok {
                            Focus::Connect
                        } else {
                            Focus::Cancel
                        }
                    }
                    (Focus::Cancel, false) => {
                        if connect_ok {
                            Focus::Connect
                        } else {
                            Focus::List
                        }
                    }
                    (Focus::Cancel, true) => Focus::List,
                    (Focus::Connect, false) => Focus::List,
                    (Focus::Connect, true) => Focus::Cancel,
                };
                let hwnd = panel.hwnd;
                if let Some(panel) = app.hid_chooser.as_mut() {
                    panel.focus = next;
                    panel.hover = None;
                }
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            VK_RETURN | VK_SPACE => {
                let Some(panel) = app.hid_chooser.as_ref() else {
                    return;
                };
                match panel.focus {
                    Focus::List | Focus::Connect => begin_connect(app),
                    Focus::Cancel => cancel_and_close(app, true),
                }
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if APP.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let app = app();
        let current = matches!(&app.hid_chooser, Some(panel) if panel.hwnd == hwnd);
        if !current {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let x = (l as u32 & 0xffff) as i16 as i32;
        let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
        match msg {
            WM_PAINT => {
                paint_overlay(app, hwnd);
                0
            }
            WM_ERASEBKGND => 1,
            // A click on the no-activate overlay must not activate Alice's
            // main window: that would take the foreground from the native
            // chooser and make Chromium close the pending request.
            WM_MOUSEACTIVATE => MA_NOACTIVATE,
            WM_MOUSEMOVE => {
                let hit = app
                    .hid_chooser
                    .as_ref()
                    .and_then(|panel| panel.hit_at(x, y));
                if let Some(panel) = app.hid_chooser.as_mut() {
                    if panel.hover != hit {
                        panel.hover = hit;
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                }
                0
            }
            WM_LBUTTONDOWN => {
                let hit = app
                    .hid_chooser
                    .as_ref()
                    .and_then(|panel| panel.hit_at(x, y));
                if let Some(panel) = app.hid_chooser.as_mut() {
                    panel.hover = hit;
                    panel.pressed = hit;
                    if let Some(Hit::Row(index)) = hit {
                        panel.focus = Focus::List;
                        let len = panel.devices.len();
                        if index < len {
                            let visible = visible_rows(len);
                            let (selected, scroll) =
                                move_selection(index, panel.scroll, len, 0, visible);
                            panel.selected = selected;
                            panel.scroll = scroll;
                        }
                    }
                    let hwnd = panel.hwnd;
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                0
            }
            WM_LBUTTONUP => {
                let (hit, pressed) = match app.hid_chooser.as_ref() {
                    Some(panel) => (
                        panel.hit_at(x, y),
                        panel.pressed,
                    ),
                    None => (None, None),
                };
                if let Some(panel) = app.hid_chooser.as_mut() {
                    panel.pressed = None;
                    panel.hover = hit;
                }
                InvalidateRect(hwnd, ptr::null(), 0);
                if let (Some(pressed), Some(hit)) = (pressed, hit) {
                    let same = pressed == hit
                        || matches!(
                            (pressed, hit),
                            (Hit::ScrollUp | Hit::ScrollDown | Hit::Scrollbar, Hit::ScrollUp | Hit::ScrollDown | Hit::Scrollbar)
                        );
                    if same {
                        activate_hit(app, hit);
                    }
                }
                0
            }
            WM_LBUTTONDBLCLK => {
                let hit = app
                    .hid_chooser
                    .as_ref()
                    .and_then(|panel| panel.hit_at(x, y));
                if let Some(Hit::Row(index)) = hit {
                    select_index(app, index);
                    begin_connect(app);
                }
                0
            }
            WM_MOUSEWHEEL => {
                let delta = (((w >> 16) & 0xffff) as i16 as i32) / WHEEL_DELTA;
                if delta != 0 {
                    scroll_by(app, -delta);
                }
                0
            }
            WM_APP_HID_KEY => {
                handle_key(app, (w & 0xffff) as i32);
                0
            }
            WM_APP_HID_RESULT => {
                let valid = app
                    .hid_chooser
                    .as_ref()
                    .map(|panel| panel.token as isize == l && panel.connecting.is_some())
                    .unwrap_or(false);
                if valid {
                    if w == RESULT_CONNECTED {
                        let device = app
                            .hid_chooser
                            .as_ref()
                            .and_then(|panel| panel.devices.get(panel.selected).cloned());
                        if let Some(device) = device {
                            close_overlay(app, true, "connected", false, Some(&device));
                        } else {
                            fallback(app);
                        }
                    } else {
                        fallback(app);
                    }
                }
                0
            }
            WM_TIMER => {
                on_timer(app);
                0
            }
            WM_CLOSE => {
                cancel_and_close(app, true);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_is_cut_from_the_native_title() {
        assert_eq!(parse_origin(" wants to connect to a HID device"), "A site");
        assert_eq!(
            parse_origin("http://127.0.0.1:38412 wants to connect to a HID device"),
            "http://127.0.0.1:38412"
        );
        assert_eq!(
            parse_origin("https://hub.atk.pro wants to connect to a HID device"),
            "https://hub.atk.pro"
        );
        assert_eq!(
            parse_origin("  https://example.test wants to connect  "),
            "https://example.test"
        );
    }

    #[test]
    fn layout_fits_the_panel_and_grows_with_rows() {
        let one = panel_height(96, 1);
        let three = panel_height(96, 3);
        let four = panel_height(96, 4);
        assert_eq!(one, 138);
        assert_eq!(three, 214);
        assert_eq!(four, 252);
        assert!(one < three && three < four);
        assert_eq!(visible_rows(9), 4);

        let l = layout(96, 380, three, 3, 3, 0);
        assert_eq!(l.rows.len(), 3);
        for row in &l.rows {
            assert!(row.left >= 12 && row.right <= 368);
            assert!(row.top >= 54 && row.bottom <= three - 40);
            assert_eq!(row.bottom - row.top, 34);
        }
        assert!(l.cancel_btn.right <= l.connect_btn.left);
        assert_eq!(l.connect_btn.right, 380 - 12);
        assert_eq!(l.cancel_btn.bottom - l.cancel_btn.top, 28);
        assert!(l.track.is_none());
    }

    #[test]
    fn overflow_scrollbar_tracks_the_visible_window() {
        let l = layout(96, 380, panel_height(96, 4), 4, 12, 0);
        let track = l.track.expect("scrollbar track");
        let thumb = l.thumb.expect("scrollbar thumb");
        assert!(track.top <= thumb.top && thumb.bottom <= track.bottom);
        assert!(l.rows[0].right < 380 - 12);
        let bottom = layout(96, 380, panel_height(96, 4), 4, 12, 7);
        assert!(bottom.thumb.unwrap().top > thumb.top);
    }

    #[test]
    fn scaled_layout_stays_inside_the_window() {
        for dpi in [96, 120, 144, 192] {
            let width = sc(dpi, PANEL_W);
            let height = panel_height(dpi, 4);
            let l = layout(dpi, width, height, 4, 9, 3);
            assert_eq!(l.rows.len(), 4);
            for row in &l.rows {
                assert!(row.left >= sc(dpi, PAD));
                assert!(row.right <= width - sc(dpi, PAD));
                assert!(row.bottom < l.connect_btn.top);
            }
            assert_eq!(l.connect_btn.right, width - sc(dpi, PAD));
            let track = l.track.expect("track");
            let thumb = l.thumb.expect("thumb");
            assert!(track.left >= 0 && track.right <= width);
            assert!(thumb.top >= track.top && thumb.bottom <= track.bottom);
        }
    }

    #[test]
    fn chooser_is_centered_and_clamped_to_the_work_area() {
        let anchor = RECT {
            left: 100,
            top: 100,
            right: 900,
            bottom: 700,
        };
        let work = Some(RECT {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 800,
        });
        assert_eq!(overlay_position(anchor, work, 380, 218, 6), (310, 291));
        let corner = RECT {
            left: -800,
            top: -600,
            right: 100,
            bottom: 50,
        };
        let (x, y) = overlay_position(corner, work, 380, 252, 6);
        assert!(x >= 6 && y >= 6);
        let (x, y) = overlay_position(
            RECT {
                left: 1100,
                top: 700,
                right: 2500,
                bottom: 1500,
            },
            work,
            380,
            252,
            6,
        );
        assert_eq!((x, y), (1280 - 380 - 6, 800 - 252 - 6));
    }

    #[test]
    fn selection_moves_and_scrolls_into_view() {
        assert_eq!(move_selection(0, 0, 0, 1, 5), (0, 0));
        assert_eq!(move_selection(0, 0, 3, 1, 5), (1, 0));
        assert_eq!(move_selection(0, 0, 3, -1, 5), (0, 0));
        assert_eq!(move_selection(3, 0, 12, 1, 4), (4, 1));
        assert_eq!(move_selection(4, 1, 12, -1, 4), (3, 1));
        assert_eq!(move_selection(0, 4, 12, -1, 4), (0, 0));
        assert_eq!(move_selection(0, 0, 12, 99, 4), (11, 8));
    }

    #[test]
    fn hit_testing_matches_the_painted_geometry() {
        let panel = HidChooser {
            hwnd: ptr::null_mut(),
            native: ptr::null_mut(),
            native_rect: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            automation: ptr::null_mut(),
            origin: "https://hub.atk.pro".into(),
            devices: vec!["One".into(), "Two".into(), "Three".into()],
            empty_note: None,
            selected: 0,
            scroll: 0,
            hover: None,
            pressed: None,
            focus: Focus::List,
            loading: false,
            hook: ptr::null_mut(),
            connecting: None,
            cancel: Arc::new(AtomicBool::new(false)),
            token: 1,
            opened_at: 0,
            anchor_rect: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            work_rect: None,
            width: 380,
            height: panel_height(96, 3),
            dpi: 96,
        };
        let l = layout(96, 380, panel.height, 3, 3, 0);
        assert_eq!(panel.hit_at(0, 0), None);
        assert_eq!(
            panel.hit_at(
                (l.close_btn.left + l.close_btn.right) / 2,
                (l.close_btn.top + l.close_btn.bottom) / 2
            ),
            Some(Hit::Close)
        );
        let row = &l.rows[1];
        assert_eq!(
            panel.hit_at((row.left + row.right) / 2, (row.top + row.bottom) / 2),
            Some(Hit::Row(1))
        );
        assert_eq!(
            panel.hit_at(
                (l.cancel_btn.left + l.cancel_btn.right) / 2,
                (l.cancel_btn.top + l.cancel_btn.bottom) / 2
            ),
            Some(Hit::Cancel)
        );
        assert_eq!(
            panel.hit_at(
                (l.connect_btn.left + l.connect_btn.right) / 2,
                (l.connect_btn.top + l.connect_btn.bottom) / 2
            ),
            Some(Hit::Connect)
        );
    }
}
