//! Download toast: a small rounded card in the bottom-right corner of the
//! window that appears when a download starts and reports it when it ends.
//! It never takes focus (WS_EX_NOACTIVATE, no SetForegroundWindow), so it is
//! safe over a playing video. Clicking it opens a finished file or shows the
//! downloads panel while the transfer is still active; the close button,
//! right click, Escape or the 5 s auto-hide timer closes it.

use std::mem;
use std::ptr;

use super::*;

const TOAST_W: i32 = 340;
const TOAST_H: i32 = 64;
const PAD: i32 = 12;
const RADIUS: i32 = 18;
const ICON_BOX: i32 = 34;
const CLOSE: i32 = 22;
const TIMER_HIDE: usize = 1;
const HIDE_MS: u32 = 5_000;
const SW_SHOWNOACTIVATE: i32 = 4;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const WM_MOUSEACTIVATE: u32 = 0x0021;
const MA_NOACTIVATE: isize = 3;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Zone {
    None,
    Body,
    Close,
}

pub(super) struct DownloadToast {
    hwnd: HWND,
    id: usize,
    name: String,
    active: bool,
    interrupted: bool,
    hover: Zone,
    width: i32,
    height: i32,
    dpi: u32,
}

impl DownloadToast {
    fn close_rect(&self) -> RECT {
        let size = sc(self.dpi, CLOSE);
        let edge = sc(self.dpi, 10);
        RECT {
            left: self.width - edge - size,
            top: sc(self.dpi, 12),
            right: self.width - edge,
            bottom: sc(self.dpi, 12) + size,
        }
    }

    fn zone_at(&self, x: i32, y: i32) -> Zone {
        if inside(&self.close_rect(), x, y) {
            Zone::Close
        } else if x >= 0 && y >= 0 && x < self.width && y < self.height {
            Zone::Body
        } else {
            Zone::None
        }
    }
}

fn title_for(active: bool, interrupted: bool) -> &'static str {
    if active {
        "Downloading\u{2026}"
    } else if interrupted {
        "Interrupted"
    } else {
        "Downloaded"
    }
}

unsafe fn register_class() -> bool {
    static mut REGISTERED: bool = false;
    unsafe {
        if REGISTERED {
            return true;
        }
        let instance = GetModuleHandleW(ptr::null());
        let class_name = wide("AliceDownloadToast");
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
            lpfnWndProc: Some(popup_proc),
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

/// Show or refresh the toast for a download entry. The toast sits inside the
/// bottom-right corner of the main window and never takes focus.
pub(super) unsafe fn show(app: &mut App, id: usize) {
    unsafe {
        let Some(entry) = app.downloads.iter().find(|entry| entry.id == id) else {
            return;
        };
        let (name, active, interrupted) = (entry.name.clone(), entry.active, entry.interrupted);
        if let Some(toast) = app.download_toast.as_mut() {
            toast.id = id;
            toast.name = name;
            toast.active = active;
            toast.interrupted = interrupted;
            let hwnd = toast.hwnd;
            InvalidateRect(hwnd, ptr::null(), 0);
            update_timer(toast);
            return;
        }
        if !register_class() {
            return;
        }
        let dpi = app.dpi;
        let width = sc(dpi, TOAST_W);
        let height = sc(dpi, TOAST_H);
        let mut client: RECT = mem::zeroed();
        GetClientRect(app.hwnd, &mut client);
        let margin = sc(dpi, 16);
        let mut anchor = POINT {
            x: client.right - margin,
            y: client.bottom - margin,
        };
        ClientToScreen(app.hwnd, &mut anchor);
        let mut x = anchor.x - width;
        let mut y = anchor.y - height;
        let monitor = MonitorFromWindow(app.hwnd, MONITOR_DEFAULTTONEAREST);
        if !monitor.is_null() {
            let mut info: MONITORINFO = mem::zeroed();
            info.cb_size = mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(monitor, &mut info) != 0 {
                let edge = sc(dpi, 6);
                let min_x = info.rc_work.left + edge;
                let max_x = (info.rc_work.right - width - edge).max(min_x);
                x = x.clamp(min_x, max_x);
                let min_y = info.rc_work.top + edge;
                let max_y = (info.rc_work.bottom - height - edge).max(min_y);
                y = y.clamp(min_y, max_y);
            }
        }
        let class_name = wide("AliceDownloadToast");
        let empty = wide("");
        let instance = GetModuleHandleW(ptr::null());
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            empty.as_ptr(),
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
            return;
        }
        round_popup(hwnd, width, height, sc(dpi, RADIUS));
        app.download_toast = Some(DownloadToast {
            hwnd,
            id,
            name: name.clone(),
            active,
            interrupted,
            hover: Zone::None,
            width,
            height,
            dpi,
        });
        if let Some(toast) = app.download_toast.as_ref() {
            update_timer(toast);
        }
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        log(&format!("download toast \u{b7} shown \u{b7} {name}"));
    }
}

/// Restart or stop the auto-hide timer for the toast's current state.
fn update_timer(toast: &DownloadToast) {
    unsafe {
        if toast.active {
            KillTimer(toast.hwnd, TIMER_HIDE);
        } else {
            SetTimer(toast.hwnd, TIMER_HIDE, HIDE_MS, ptr::null_mut());
        }
    }
}

/// Update an open toast when its download changes state. The completion
/// callback restarts the auto-hide timer.
pub(super) unsafe fn update(app: &mut App, id: usize, state: i32) {
    unsafe {
        let Some(toast) = app.download_toast.as_mut() else {
            return;
        };
        if toast.id != id {
            return;
        }
        let active = state == 0;
        let interrupted = state == 1;
        if toast.active == active && toast.interrupted == interrupted {
            return;
        }
        toast.active = active;
        toast.interrupted = interrupted;
        let hwnd = toast.hwnd;
        update_timer(toast);
        InvalidateRect(hwnd, ptr::null(), 0);
    }
}

pub(super) unsafe fn close(app: &mut App) {
    let Some(toast) = app.download_toast.take() else {
        return;
    };
    unsafe {
        KillTimer(toast.hwnd, TIMER_HIDE);
        DestroyWindow(toast.hwnd);
        log("download toast \u{b7} closed");
    }
}

unsafe fn paint_toast(app: &App, hwnd: HWND) {
    unsafe {
        let mut paint: PAINTSTRUCT = mem::zeroed();
        let dc = BeginPaint(hwnd, &mut paint);
        if dc.is_null() {
            return;
        }
        if let Some(toast) = app.download_toast.as_ref() {
            if !buffered_paint(hwnd, &paint, |memory| {
                paint_toast_dc(app, toast, memory);
            }) {
                paint_toast_dc(app, toast, dc);
            }
        }
        EndPaint(hwnd, &paint);
    }
}

fn fill_rounded_or(dc: HDC, rect: &RECT, color: u32, brush: HBRUSH, radius: i32) {
    if !unsafe { icons::fill_round_aa(dc, rect, color, radius as f32) } {
        unsafe { fill_round(dc, rect, brush, radius) };
    }
}

unsafe fn paint_toast_dc(app: &App, toast: &DownloadToast, dc: HDC) {
    unsafe {
        let client = RECT {
            left: 0,
            top: 0,
            right: toast.width,
            bottom: toast.height,
        };
        let radius = sc(toast.dpi, RADIUS);
        FillRect(dc, &client, app.brush_bar);
        if !icons::fill_round_aa(dc, &client, LINE, radius as f32) {
            fill_round(dc, &client, app.brush_line, radius);
        }
        let inner = RECT {
            left: 1,
            top: 1,
            right: toast.width - 1,
            bottom: toast.height - 1,
        };
        if !icons::fill_round_aa(dc, &inner, BAR, (radius - 1).max(1) as f32) {
            fill_round(dc, &inner, app.brush_bar, (radius - 1).max(1));
        }
        SetBkMode(dc, 1);
        let pad = sc(toast.dpi, PAD);
        let icon_box = sc(toast.dpi, ICON_BOX);
        let icon_top = (toast.height - icon_box) / 2;
        let icon_rect = RECT {
            left: pad,
            top: icon_top,
            right: pad + icon_box,
            bottom: icon_top + icon_box,
        };
        fill_rounded_or(
            dc,
            &icon_rect,
            if toast.active { ACCENT_SOFT } else { BUTTON_BG },
            app.brush_button,
            sc(toast.dpi, 10),
        );
        let glyph = sc(toast.dpi, 17);
        let glyph_rect = RECT {
            left: icon_rect.left + (icon_box - glyph) / 2,
            top: icon_rect.top + (icon_box - glyph) / 2,
            right: icon_rect.left + (icon_box - glyph) / 2 + glyph,
            bottom: icon_rect.top + (icon_box - glyph) / 2 + glyph,
        };
        icons::draw(
            dc,
            if toast.interrupted { Icon::Close } else { Icon::Download },
            &glyph_rect,
            if toast.active { ACCENT } else { ICON_TEXT },
        );

        let close = toast.close_rect();
        if toast.hover == Zone::Close {
            fill_rounded_or(dc, &close, BUTTON_HOT, app.brush_hot, sc(toast.dpi, 11));
        }
        let cross = sc(toast.dpi, 10);
        let cross_rect = RECT {
            left: close.left + (close.right - close.left - cross) / 2,
            top: close.top + (close.bottom - close.top - cross) / 2,
            right: close.left + (close.right - close.left - cross) / 2 + cross,
            bottom: close.top + (close.bottom - close.top - cross) / 2 + cross,
        };
        icons::draw(
            dc,
            Icon::Close,
            &cross_rect,
            if toast.hover == Zone::Close { TEXT } else { TEXT_DIM },
        );

        let left = icon_rect.right + sc(toast.dpi, 11);
        let right = close.left - sc(toast.dpi, 8);
        let old_font = SelectObject(dc, app.font_small as *mut c_void);
        let mut title_rect = RECT {
            left,
            top: icon_top + sc(toast.dpi, 3),
            right,
            bottom: icon_top + sc(toast.dpi, 19),
        };
        SetTextColor(
            dc,
            if toast.active {
                ACCENT
            } else if toast.interrupted {
                TEXT_DIM
            } else {
                TEXT
            },
        );
        let title = wide(title_for(toast.active, toast.interrupted));
        DrawTextW(
            dc,
            title.as_ptr(),
            -1,
            &mut title_rect,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(dc, app.font_ui as *mut c_void);
        let mut name_rect = RECT {
            left,
            top: icon_top + sc(toast.dpi, 20),
            right,
            bottom: icon_top + sc(toast.dpi, 41),
        };
        SetTextColor(dc, ICON_TEXT);
        let name = wide(&toast.name);
        DrawTextW(
            dc,
            name.as_ptr(),
            -1,
            &mut name_rect,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        SelectObject(dc, old_font);

        // Thin progress track along the bottom of the card.
        let track = RECT {
            left: pad,
            top: toast.height - sc(toast.dpi, 8),
            right: toast.width - pad,
            bottom: toast.height - sc(toast.dpi, 8) + 3,
        };
        fill_rounded_or(dc, &track, BUTTON_BG, app.brush_button, 1);
        if !toast.interrupted {
            let span = track.right - track.left;
            let filled = if toast.active { span * 2 / 5 } else { span };
            let fill = RECT {
                right: track.left + filled.max(1),
                ..track
            };
            fill_rounded_or(dc, &fill, ACCENT, app.brush_accent, 1);
        }
    }
}

unsafe extern "system" fn popup_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if APP.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let app = app();
        let current = matches!(&app.download_toast, Some(toast) if toast.hwnd == hwnd);
        if !current {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        match msg {
            WM_PAINT => {
                paint_toast(app, hwnd);
                0
            }
            WM_ERASEBKGND => 1,
            WM_MOUSEACTIVATE => MA_NOACTIVATE,
            WM_MOUSEMOVE => {
                let x = (l as u32 & 0xffff) as i16 as i32;
                let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                if let Some(toast) = app.download_toast.as_mut() {
                    let zone = toast.zone_at(x, y);
                    if toast.hover != zone {
                        toast.hover = zone;
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                }
                0
            }
            WM_LBUTTONDOWN => {
                let x = (l as u32 & 0xffff) as i16 as i32;
                let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                let (zone, id) = match app.download_toast.as_ref() {
                    Some(toast) => (toast.zone_at(x, y), toast.id),
                    None => (Zone::None, 0),
                };
                match zone {
                    Zone::Close => close(app),
                    Zone::Body => {
                        close(app);
                        PostMessageW(app.hwnd, WM_APP_DOWNLOAD_TOAST, id, 0);
                    }
                    Zone::None => {}
                }
                0
            }
            WM_RBUTTONDOWN => {
                close(app);
                0
            }
            WM_TIMER => {
                if w == TIMER_HIDE {
                    close(app);
                }
                0
            }
            WM_CLOSE => {
                close(app);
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
    fn toast_labels_progress_and_close_zone() {
        assert_eq!(title_for(true, false), "Downloading\u{2026}");
        assert_eq!(title_for(false, true), "Interrupted");
        assert_eq!(title_for(false, false), "Downloaded");
        let toast = DownloadToast {
            hwnd: ptr::null_mut(),
            id: 7,
            name: "film.mkv".to_string(),
            active: true,
            interrupted: false,
            hover: Zone::None,
            width: TOAST_W,
            height: TOAST_H,
            dpi: 96,
        };
        let close = toast.close_rect();
        assert_eq!(
            toast.zone_at((close.left + close.right) / 2, (close.top + close.bottom) / 2),
            Zone::Close
        );
        assert_eq!(toast.zone_at(40, 32), Zone::Body);
        assert_eq!(toast.zone_at(-5, 10), Zone::None);
        assert_eq!(toast.zone_at(TOAST_W + 4, 10), Zone::None);
        assert!(close.left > TOAST_W / 2 && close.right < TOAST_W);
    }
}
