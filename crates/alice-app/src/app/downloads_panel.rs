//! Downloads panel: a compact Chromium-style bubble under the toolbar
//! download button. It is a small owned popup painted by the app, like the main
//! menu: newest downloads first with state and icon, a link to the full
//! Downloads page, and footer actions to open the folder or clear the list.
//! Hover and keyboard selection work; a click outside, Escape, Alt+F4 or a
//! focus change closes it. Actions post back to the main window so they never
//! run inside the popup procedure.

use std::mem;
use std::ptr;

use super::*;

const PANEL_W: i32 = 368;
const PAD: i32 = 10;
const HEADER_H: i32 = 36;
const ROW_H: i32 = 52;
const FOOTER_H: i32 = 46;
const RADIUS: i32 = 14;
const ROW_RADIUS: i32 = 10;
const MAX_ROWS: usize = 5;
const ICON_BOX: i32 = 28;
const BTN_H: i32 = 28;
const BTN_FOLDER_W: i32 = 104;
const BTN_CLEAR_W: i32 = 88;
const BTN_GAP: i32 = 8;

const ACCENT_LINK: &str = "Show all";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Action {
    Open(usize),
    ShowAll,
    Folder,
    Clear,
}

#[derive(Clone)]
struct RowInfo {
    id: usize,
    name: String,
    active: bool,
    interrupted: bool,
    checked: bool,
}

pub(super) struct PanelRow {
    info: RowInfo,
    rect: RECT,
}

/// One popup layout at a given width and DPI. Pure data, so unit tests can
/// build it without a window.
struct PanelContent {
    rows: Vec<PanelRow>,
    hits: Vec<(Action, RECT)>,
    show_all: RECT,
    folder_btn: RECT,
    clear_btn: RECT,
    height: i32,
}

pub(super) struct DownloadsPanel {
    hwnd: HWND,
    rows: Vec<PanelRow>,
    hits: Vec<(Action, RECT)>,
    show_all: RECT,
    folder_btn: RECT,
    clear_btn: RECT,
    hover: Option<Action>,
    pressed: Option<Action>,
    width: i32,
    height: i32,
    dpi: u32,
}

impl DownloadsPanel {
    fn hit_at(&self, x: i32, y: i32) -> Option<Action> {
        self.hits
            .iter()
            .find(|(_, rect)| inside(rect, x, y))
            .map(|(action, _)| *action)
    }
}

fn status_text(row: &RowInfo) -> &'static str {
    if row.active {
        "Downloading\u{2026}"
    } else if row.interrupted {
        "Interrupted"
    } else if row.checked {
        "Opened"
    } else {
        "Done \u{b7} Click to open"
    }
}

fn row_infos(downloads: &[DownloadEntry]) -> Vec<RowInfo> {
    downloads
        .iter()
        .rev()
        .take(MAX_ROWS)
        .map(|entry| RowInfo {
            id: entry.id,
            name: entry.name.clone(),
            active: entry.active,
            interrupted: entry.interrupted,
            checked: entry.checked,
        })
        .collect()
}

/// Lay the panel out at `width` for the given entries (newest first). The
/// panel only opens when the session list has at least one entry.
fn layout(width: i32, dpi: u32, rows: &[RowInfo]) -> PanelContent {
    let pad = sc(dpi, PAD);
    let header = sc(dpi, HEADER_H);
    let row_h = sc(dpi, ROW_H);
    let footer = sc(dpi, FOOTER_H);
    let btn_h = sc(dpi, BTN_H);
    let show_w = sc(dpi, 76);
    let show_h = sc(dpi, 24);
    let show_all = RECT {
        left: width - pad - show_w,
        top: pad + (header - show_h) / 2,
        right: width - pad,
        bottom: pad + (header - show_h) / 2 + show_h,
    };
    let mut content = PanelContent {
        rows: Vec::new(),
        hits: Vec::new(),
        show_all,
        folder_btn: RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        clear_btn: RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        height: 0,
    };
    let mut top = pad + header;
    for row in rows {
        let rect = RECT {
            left: pad,
            top,
            right: width - pad,
            bottom: top + row_h,
        };
        if !row.active {
            content.hits.push((Action::Open(row.id), rect));
        }
        content.rows.push(PanelRow {
            info: row.clone(),
            rect,
        });
        top += row_h;
    }
    let btn_top = top + (footer - btn_h) / 2;
    content.folder_btn = RECT {
        left: pad,
        top: btn_top,
        right: pad + sc(dpi, BTN_FOLDER_W),
        bottom: btn_top + btn_h,
    };
    content.hits.push((Action::Folder, content.folder_btn));
    content.clear_btn = RECT {
        left: content.folder_btn.right + sc(dpi, BTN_GAP),
        top: btn_top,
        right: content.folder_btn.right + sc(dpi, BTN_GAP) + sc(dpi, BTN_CLEAR_W),
        bottom: btn_top + btn_h,
    };
    content.hits.push((Action::Clear, content.clear_btn));
    content.hits.push((Action::ShowAll, show_all));
    content.height = top + footer + pad;
    content
}

fn content_for(app: &App, width: i32) -> PanelContent {
    let infos = row_infos(&app.downloads);
    layout(width, app.dpi, &infos)
}

unsafe fn register_class() -> bool {
    static mut REGISTERED: bool = false;
    unsafe {
        if REGISTERED {
            return true;
        }
        let instance = GetModuleHandleW(ptr::null());
        let class_name = wide("AliceDownloadsWindow");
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

/// Open the downloads panel under the toolbar download button.
pub(super) unsafe fn show(app: &mut App) {
    unsafe {
        close(app, false);
        super::context_menu::close(app, false);
        if app.downloads.is_empty() || !register_class() {
            return;
        }
        let dpi = app.dpi;
        let width = sc(dpi, PANEL_W);
        let content = content_for(app, width);
        let height = content.height;

        // Right-align the bubble to the download button, just below the bar.
        let mut client: RECT = mem::zeroed();
        GetClientRect(app.hwnd, &mut client);
        let bar = chrome_layout(app, client.right).bar;
        let anchor_rect = if bar.download.right > bar.download.left {
            bar.download
        } else {
            bar.menu
        };
        let mut anchor = POINT {
            x: anchor_rect.right,
            y: scaled(app, BAR_H),
        };
        ClientToScreen(app.hwnd, &mut anchor);
        let mut x = anchor.x - width;
        let mut y = anchor.y + sc(dpi, 4);
        let monitor = MonitorFromWindow(app.hwnd, MONITOR_DEFAULTTONEAREST);
        if !monitor.is_null() {
            let mut info: MONITORINFO = mem::zeroed();
            info.cb_size = mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(monitor, &mut info) != 0 {
                let margin = sc(dpi, 6);
                let min_x = info.rc_work.left + margin;
                let max_x = (info.rc_work.right - width - margin).max(min_x);
                x = x.clamp(min_x, max_x);
                if y + height > info.rc_work.bottom - margin {
                    y = (info.rc_work.bottom - height - margin)
                        .max(info.rc_work.top + margin);
                }
            }
        }

        let class_name = wide("AliceDownloadsWindow");
        let empty = wide("");
        let instance = GetModuleHandleW(ptr::null());
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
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
        let radius = sc(dpi, RADIUS);
        round_popup(hwnd, width, height, radius);
        let total = app.downloads.len();
        app.downloads_panel = Some(DownloadsPanel {
            hwnd,
            rows: content.rows,
            hits: content.hits,
            show_all: content.show_all,
            folder_btn: content.folder_btn,
            clear_btn: content.clear_btn,
            hover: None,
            pressed: None,
            width,
            height,
            dpi,
        });
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        log(&format!("downloads panel · shown · {total} entries"));
    }
}

pub(super) unsafe fn close(app: &mut App, restore_focus: bool) {
    let Some(panel) = app.downloads_panel.take() else {
        return;
    };
    unsafe {
        DestroyWindow(panel.hwnd);
        if restore_focus {
            restore_page_focus(app);
        }
        log("downloads panel · closed");
    }
}

/// Update an open panel after a download starts or changes state. The entry
/// count rarely changes while the panel is open; if the height would change,
/// close the panel so the next open lays it out cleanly.
pub(super) unsafe fn refresh(app: &mut App) {
    let Some(existing) = app.downloads_panel.as_ref() else {
        return;
    };
    if app.downloads.is_empty() {
        unsafe { close(app, false) };
        return;
    }
    let width = existing.width;
    let content = content_for(app, width);
    if content.height != existing.height {
        unsafe { close(app, false) };
        return;
    }
    let hwnd = existing.hwnd;
    if let Some(panel) = app.downloads_panel.as_mut() {
        panel.rows = content.rows;
        panel.hits = content.hits;
        panel.show_all = content.show_all;
        panel.folder_btn = content.folder_btn;
        panel.clear_btn = content.clear_btn;
        if let Some(hover) = panel.hover {
            if !panel.hits.iter().any(|(action, _)| *action == hover) {
                panel.hover = None;
            }
        }
        if let Some(pressed) = panel.pressed {
            if !panel.hits.iter().any(|(action, _)| *action == pressed) {
                panel.pressed = None;
            }
        }
    }
    unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
}

unsafe fn activate(app: &mut App, action: Action) {
    unsafe {
        close(app, true);
        let (code, id) = match action {
            Action::Open(id) => (DL_PANEL_OPEN, id),
            Action::ShowAll => (DL_PANEL_SHOW_ALL, 0),
            Action::Folder => (DL_PANEL_FOLDER, 0),
            Action::Clear => (DL_PANEL_CLEAR, 0),
        };
        PostMessageW(app.hwnd, WM_APP_DOWNLOADS_PANEL, code, id as isize);
    }
}

unsafe fn paint_panel(app: &App, hwnd: HWND) {
    unsafe {
        let mut paint: PAINTSTRUCT = mem::zeroed();
        let dc = BeginPaint(hwnd, &mut paint);
        if dc.is_null() {
            return;
        }
        if let Some(panel) = app.downloads_panel.as_ref() {
            if !buffered_paint(hwnd, &paint, |memory| {
                paint_panel_dc(app, panel, memory);
            }) {
                paint_panel_dc(app, panel, dc);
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

unsafe fn paint_panel_dc(app: &App, panel: &DownloadsPanel, dc: HDC) {
    unsafe {
        let client = RECT {
            left: 0,
            top: 0,
            right: panel.width,
            bottom: panel.height,
        };
        FillRect(dc, &client, app.brush_bar);
        if !icons::fill_round_aa(dc, &client, LINE, panel.radius() as f32) {
            fill_round(dc, &client, app.brush_line, panel.radius());
        }
        let inner = RECT {
            left: 1,
            top: 1,
            right: panel.width - 1,
            bottom: panel.height - 1,
        };
        if !icons::fill_round_aa(dc, &inner, BAR, (panel.radius() - 1).max(1) as f32) {
            fill_round(dc, &inner, app.brush_bar, (panel.radius() - 1).max(1));
        }
        SetBkMode(dc, 1);
        let pad = sc(panel.dpi, PAD);
        let header_h = sc(panel.dpi, HEADER_H);
        let footer_h = sc(panel.dpi, FOOTER_H);
        let row_radius = sc(panel.dpi, ROW_RADIUS);
        let icon_box = sc(panel.dpi, ICON_BOX);
        let btn_h = sc(panel.dpi, BTN_H);
        let edge = scaled(app, 12);

        // Header: small accent icon, title, and the Show all link.
        let old_font = SelectObject(dc, app.font_ui as *mut c_void);
        let mark = sc(panel.dpi, 16);
        let mark_rect = RECT {
            left: pad + scaled(app, 4),
            top: pad + (header_h - mark) / 2,
            right: pad + scaled(app, 4) + mark,
            bottom: pad + (header_h - mark) / 2 + mark,
        };
        icons::draw(dc, Icon::Download, &mark_rect, ACCENT);
        let title_left = mark_rect.right + scaled(app, 8);
        let mut title_rect = RECT {
            left: title_left,
            top: pad,
            right: panel.show_all.left - scaled(app, 6),
            bottom: pad + header_h,
        };
        SetTextColor(dc, TEXT);
        let title = wide("Downloads");
        DrawTextW(
            dc,
            title.as_ptr(),
            -1,
            &mut title_rect,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );

        // Show all link.
        let hot = panel.hover == Some(Action::ShowAll);
        if hot {
            fill_rounded_or(
                dc,
                &panel.show_all,
                if panel.pressed == Some(Action::ShowAll) {
                    BUTTON_PRESS
                } else {
                    BUTTON_HOT
                },
                app.brush_hot,
                sc(panel.dpi, 8),
            );
        }
        SelectObject(dc, app.font_small as *mut c_void);
        let mut link_rect = panel.show_all;
        SetTextColor(dc, if hot { TEXT } else { ACCENT });
        let link = wide(ACCENT_LINK);
        DrawTextW(
            dc,
            link.as_ptr(),
            -1,
            &mut link_rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(dc, app.font_ui as *mut c_void);

        // Rows.
        for row in &panel.rows {
            let action = Action::Open(row.info.id);
            let hot = !row.info.active && panel.hover == Some(action);
            if hot {
                fill_rounded_or(
                    dc,
                    &row.rect,
                    if panel.pressed == Some(action) {
                        BUTTON_PRESS
                    } else {
                        ACTIVE_TAB
                    },
                    app.brush_tab,
                    row_radius,
                );
            }
            let icon_top = row.rect.top + (row.rect.bottom - row.rect.top - icon_box) / 2;
            let icon_rect = RECT {
                left: row.rect.left + scaled(app, 8),
                top: icon_top,
                right: row.rect.left + scaled(app, 8) + icon_box,
                bottom: icon_top + icon_box,
            };
            fill_rounded_or(
                dc,
                &icon_rect,
                if row.info.active { ACCENT_SOFT } else { BUTTON_BG },
                app.brush_button,
                sc(panel.dpi, 8),
            );
            let glyph = sc(panel.dpi, 15);
            let glyph_rect = RECT {
                left: icon_rect.left + (icon_box - glyph) / 2,
                top: icon_rect.top + (icon_box - glyph) / 2,
                right: icon_rect.left + (icon_box - glyph) / 2 + glyph,
                bottom: icon_rect.top + (icon_box - glyph) / 2 + glyph,
            };
            icons::draw(
                dc,
                Icon::Download,
                &glyph_rect,
                if row.info.active { ACCENT } else { ICON_TEXT },
            );
            let text_left = icon_rect.right + scaled(app, 11);
            let text_right = row.rect.right - edge;
            let mut name_rect = RECT {
                left: text_left,
                top: row.rect.top + scaled(app, 9),
                right: text_right,
                bottom: row.rect.top + scaled(app, 27),
            };
            SetTextColor(dc, if hot { TEXT } else { ICON_TEXT });
            let name = wide(&row.info.name);
            DrawTextW(
                dc,
                name.as_ptr(),
                -1,
                &mut name_rect,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
            SelectObject(dc, app.font_small as *mut c_void);
            let mut status_rect = RECT {
                left: text_left,
                top: row.rect.top + scaled(app, 27),
                right: text_right,
                bottom: row.rect.top + scaled(app, 43),
            };
            SetTextColor(dc, if row.info.active { ACCENT } else { TEXT_DIM });
            let status = wide(status_text(&row.info));
            DrawTextW(
                dc,
                status.as_ptr(),
                -1,
                &mut status_rect,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
            SelectObject(dc, app.font_ui as *mut c_void);
            if row.info.active {
                // Thin accent progress track at the bottom of the row.
                let track_left = text_left;
                let track_right = row.rect.right - scaled(app, 14);
                let track_top = row.rect.bottom - scaled(app, 9);
                let track = RECT {
                    left: track_left,
                    top: track_top,
                    right: track_right,
                    bottom: track_top + 3,
                };
                fill_rounded_or(dc, &track, BUTTON_BG, app.brush_button, 1);
                let fill = RECT {
                    left: track_left,
                    top: track_top,
                    right: track_left + ((track_right - track_left) * 2 / 5).max(1),
                    bottom: track_top + 3,
                };
                fill_rounded_or(dc, &fill, ACCENT, app.brush_accent, 1);
            }
        }

        // Footer: separator and two pill buttons.
        let footer_top = panel.height - pad - footer_h;
        let line = RECT {
            left: pad,
            top: footer_top,
            right: panel.width - pad,
            bottom: footer_top + 1,
        };
        FillRect(dc, &line, app.brush_line);
        SelectObject(dc, app.font_small as *mut c_void);
        let draw_button = |action: Action, rect: RECT, label: &str| {
            let hot = panel.hover == Some(action);
            let fill = if panel.pressed == Some(action) {
                Some(BUTTON_PRESS)
            } else if hot {
                Some(BUTTON_HOT)
            } else {
                Some(BUTTON_BG)
            };
            if let Some(color) = fill {
                fill_rounded_or(dc, &rect, color, app.brush_button, btn_h / 2);
            }
            let mut text_rect = rect;
            SetTextColor(dc, if hot { TEXT } else { ICON_TEXT });
            let text = wide(label);
            DrawTextW(
                dc,
                text.as_ptr(),
                -1,
                &mut text_rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
        };
        draw_button(Action::Folder, panel.folder_btn, "Open folder");
        draw_button(Action::Clear, panel.clear_btn, "Clear list");
        SelectObject(dc, old_font);
    }
}

impl DownloadsPanel {
    fn radius(&self) -> i32 {
        sc(self.dpi, RADIUS)
    }
}

unsafe extern "system" fn popup_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if APP.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let app = app();
        let current = matches!(&app.downloads_panel, Some(panel) if panel.hwnd == hwnd);
        if !current {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        match msg {
            WM_PAINT => {
                paint_panel(app, hwnd);
                0
            }
            WM_ERASEBKGND => 1,
            WM_MOUSEMOVE => {
                let x = (l as u32 & 0xffff) as i16 as i32;
                let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                if let Some(panel) = app.downloads_panel.as_mut() {
                    let hover = panel.hit_at(x, y);
                    if panel.hover != hover {
                        panel.hover = hover;
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                }
                0
            }
            WM_LBUTTONDOWN => {
                let x = (l as u32 & 0xffff) as i16 as i32;
                let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                let outside = app
                    .downloads_panel
                    .as_ref()
                    .map(|panel| x < 0 || y < 0 || x >= panel.width || y >= panel.height)
                    .unwrap_or(true);
                if outside {
                    // Do not take focus back from the window the user clicked.
                    close(app, false);
                } else if let Some(panel) = app.downloads_panel.as_mut() {
                    let hit = panel.hit_at(x, y);
                    panel.hover = hit;
                    panel.pressed = hit;
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                0
            }
            WM_LBUTTONUP => {
                let x = (l as u32 & 0xffff) as i16 as i32;
                let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                let (hit, outside) = match app.downloads_panel.as_ref() {
                    Some(panel) => {
                        let now = panel.hit_at(x, y);
                        let hit = match (panel.pressed, now) {
                            (Some(pressed), Some(action)) if pressed == action => Some(action),
                            _ => None,
                        };
                        let outside = x < 0 || y < 0 || x >= panel.width || y >= panel.height;
                        (hit, outside)
                    }
                    None => (None, false),
                };
                if let Some(action) = hit {
                    activate(app, action);
                } else if outside {
                    // Press inside, drag out and release cancels and returns
                    // focus to Alice.
                    close(app, true);
                } else if let Some(panel) = app.downloads_panel.as_mut() {
                    panel.pressed = None;
                    panel.hover = panel.hit_at(x, y);
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                0
            }
            WM_RBUTTONDOWN => {
                close(app, true);
                0
            }
            WM_KEYDOWN => {
                match w as i32 {
                    VK_ESCAPE => close(app, true),
                    VK_DOWN | VK_UP => {
                        if let Some(panel) = app.downloads_panel.as_mut() {
                            let forward = w as i32 == VK_DOWN;
                            let count = panel.hits.len();
                            let hover = if count == 0 {
                                None
                            } else {
                                match panel.hover.and_then(|hover| {
                                    panel.hits.iter().position(|(action, _)| *action == hover)
                                }) {
                                    Some(position) if forward => Some(panel.hits[(position + 1) % count].0),
                                    Some(position) => {
                                        Some(panel.hits[(position + count - 1) % count].0)
                                    }
                                    None if forward => Some(panel.hits[0].0),
                                    None => Some(panel.hits[count - 1].0),
                                }
                            };
                            if panel.hover != hover {
                                panel.hover = hover;
                                InvalidateRect(hwnd, ptr::null(), 0);
                            }
                        }
                    }
                    VK_RETURN => match app.downloads_panel.as_ref().and_then(|panel| panel.hover) {
                        Some(action) => activate(app, action),
                        None => close(app, true),
                    },
                    _ => {}
                }
                0
            }
            WM_ACTIVATE => {
                // Clicking anywhere else deactivates the popup; close without
                // capturing that click, so it reaches what was clicked. Mark
                // the dismissal so a click on the Download button only closes.
                if (w & 0xffff) == 0 && app.downloads_panel.is_some() {
                    PostMessageW(hwnd, WM_APP_POPUP_DISMISS, 0, 0);
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_KILLFOCUS => {
                // Focus moved to another window: close without taking focus
                // back from the window the user chose.
                if app.downloads_panel.is_some() {
                    PostMessageW(hwnd, WM_APP_POPUP_DISMISS, 0, 0);
                }
                0
            }
            WM_APP_POPUP_DISMISS => {
                // Close after the activation finished, so the dismissing click
                // still reaches the page or control that was clicked. If the
                // panel was activated again in between, keep it open.
                if app.downloads_panel.is_some() && GetForegroundWindow() != hwnd {
                    close(app, false);
                    app.popup_dismissed = Some((GetTickCount64(), POPUP_DOWNLOADS));
                }
                0
            }
            WM_CLOSE => {
                close(app, true);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(id: usize, active: bool, checked: bool) -> RowInfo {
        RowInfo {
            id,
            name: format!("file-{id}.bin"),
            active,
            interrupted: false,
            checked,
        }
    }

    #[test]
    fn downloads_panel_rows_and_actions_hit_test() {
        let width = PANEL_W;
        let rows = vec![info(3, false, false), info(2, true, false)];
        let content = layout(width, 96, &rows);
        assert_eq!(content.rows.len(), 2);
        assert!(content.height > HEADER_H + ROW_H * 2);
        // The finished row is clickable; the active row is not.
        let done = &content.rows[0].rect;
        let open_hit = content
            .hits
            .iter()
            .find(|(action, rect)| *action == Action::Open(3) && inside(rect, (done.left + done.right) / 2, (done.top + done.bottom) / 2));
        assert!(open_hit.is_some());
        let active = &content.rows[1].rect;
        assert!(content
            .hits
            .iter()
            .all(|(action, _)| *action != Action::Open(2)));
        assert!(content
            .hits
            .iter()
            .all(|(_, rect)| !inside(rect, (active.left + active.right) / 2, (active.top + active.bottom) / 2)));
        // Footer buttons and the Show all link have hit areas inside the panel.
        for (action, rect) in &content.hits {
            assert!(rect.left >= 0 && rect.top >= 0 && rect.right <= width && rect.bottom <= content.height, "{action:?} outside panel");
        }
        assert!(content.hits.iter().any(|(action, _)| *action == Action::Folder));
        assert!(content.hits.iter().any(|(action, _)| *action == Action::Clear));
        assert!(content.hits.iter().any(|(action, _)| *action == Action::ShowAll));
        assert!(inside(&content.folder_btn, (content.folder_btn.left + content.folder_btn.right) / 2, (content.folder_btn.top + content.folder_btn.bottom) / 2));
        assert!(content.clear_btn.right <= width - PAD);
    }

    #[test]
    fn downloads_panel_status_labels_and_dpi_scale() {
        let row = |active, interrupted, checked| RowInfo {
            id: 1,
            name: "a".to_string(),
            active,
            interrupted,
            checked,
        };
        assert!(status_text(&row(true, false, false)).starts_with("Downloading"));
        assert_eq!(status_text(&row(false, true, false)), "Interrupted");
        assert_eq!(status_text(&row(false, false, true)), "Opened");
        assert!(status_text(&row(false, false, false)).contains("Click to open"));
        let normal = layout(PANEL_W, 96, &[info(1, false, false)]);
        let big = layout(sc(144, PANEL_W), 144, &[info(1, false, false)]);
        assert!(big.height > normal.height);
        assert!(big.folder_btn.right > normal.folder_btn.right);
    }
}
