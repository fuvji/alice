//! Helium-style main menu: a compact rounded popup painted by the app.
//!
//! The native Win32 menu cannot show small rounded row surfaces, thin line
//! icons, right-aligned shortcuts and toggle checks in the same visual family
//! as the toolbar. This popup is a small owned window: it tracks hover and
//! keyboard selection, closes on Escape, Alt+F4 or a click outside, and posts
//! the chosen command back to the main window so command handling never runs
//! inside the popup procedure.

use std::mem;
use std::ptr;

use super::*;

const ROW_H: i32 = 28;
const SEP_H: i32 = 9;
const PAD: i32 = 6;
const RADIUS: i32 = 12;
const ROW_RADIUS: i32 = 8;
const MENU_W: i32 = 280;
const ICON_SIZE: i32 = 16;
const TRAIL_W: i32 = 92;
const STEPPER_SEG: i32 = 24;
const STEPPER_VALUE: i32 = 48;
const STEPPER_H: i32 = 22;
const STEPPER_EDGE: i32 = 10;
const STEPPER_W: i32 = STEPPER_SEG * 2 + STEPPER_VALUE;

pub(super) struct Row {
    id: usize,
    label: String,
    shortcut: &'static str,
    icon: Icon,
    check: Option<bool>,
    /// Row draws the inline `− 100% +` zoom stepper instead of a shortcut.
    stepper: bool,
}

pub(super) struct Menu {
    hwnd: HWND,
    rows: Vec<Option<Row>>,
    hover: Option<usize>,
    /// Zoom segment under the pointer, for the inline zoom stepper.
    zoom_hot: Option<ZoomPart>,
    /// Row pressed by the left button; release must land on the same row.
    pressed: Option<usize>,
    /// Zoom segment pressed by the left button.
    pressed_zoom: Option<ZoomPart>,
    width: i32,
    height: i32,
    row_h: i32,
    sep_h: i32,
    pad: i32,
    radius: i32,
    dpi: u32,
}

impl Menu {
    /// Selectable row under a client y coordinate; separators return `None`.
    fn selectable(&self, y: i32) -> Option<usize> {
        let mut top = self.pad;
        for (index, row) in self.rows.iter().enumerate() {
            let height = if row.is_some() { self.row_h } else { self.sep_h };
            if y >= top && y < top + height {
                return row.as_ref().map(|_| index);
            }
            top += height;
        }
        None
    }

    /// Selectable row under a client point. Padding, separators and x values
    /// outside the rounded row surface return `None`.
    fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        if x < self.pad || x >= self.width - self.pad {
            return None;
        }
        self.selectable(y)
    }

    fn stepper(&self, index: usize) -> bool {
        self.rows
            .get(index)
            .and_then(|row| row.as_ref())
            .is_some_and(|row| row.stepper)
    }

    /// Three side-by-side hit rects for the inline zoom stepper on `index`.
    fn zoom_rects(&self, index: usize) -> Option<[RECT; 3]> {
        if !self.stepper(index) {
            return None;
        }
        let mut top = self.pad;
        for (at, row) in self.rows.iter().enumerate() {
            let height = if row.is_some() { self.row_h } else { self.sep_h };
            if at == index {
                let seg = sc(self.dpi, STEPPER_SEG);
                let value = sc(self.dpi, STEPPER_VALUE);
                let control_h = sc(self.dpi, STEPPER_H).min(self.row_h);
                let left = self.width - self.pad - sc(self.dpi, STEPPER_EDGE) - (seg * 2 + value);
                let control_top = top + (self.row_h - control_h) / 2;
                return Some(zoom_segments(left, control_top, control_h, [seg, value, seg]));
            }
            top += height;
        }
        None
    }

    /// Zoom stepper segment under a client point, with its row index.
    fn zoom_at(&self, x: i32, y: i32) -> Option<(usize, ZoomPart)> {
        let index = self.row_at(x, y)?;
        let rects = self.zoom_rects(index)?;
        for (part, rect) in [
            (ZoomPart::Minus, rects[0]),
            (ZoomPart::Value, rects[1]),
            (ZoomPart::Plus, rects[2]),
        ] {
            if inside(&rect, x, y) {
                return Some((index, part));
            }
        }
        None
    }
}

fn step(menu: &Menu, forward: bool) -> Option<usize> {
    let selectable: Vec<usize> = menu
        .rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| row.as_ref().map(|_| index))
        .collect();
    if selectable.is_empty() {
        return None;
    }
    let next = match menu.hover {
        None => {
            if forward {
                0
            } else {
                selectable.len() - 1
            }
        }
        Some(current) => match selectable.iter().position(|&index| index == current) {
            Some(position) if forward => (position + 1) % selectable.len(),
            Some(position) => (position + selectable.len() - 1) % selectable.len(),
            None => 0,
        },
    };
    Some(selectable[next])
}

fn build_rows(app: &App) -> Vec<Option<Row>> {
    let row = |id: usize,
               label: &str,
               shortcut: &'static str,
               icon: Icon,
               check: Option<bool>| {
        Some(Row {
            id,
            label: label.to_string(),
            shortcut,
            icon,
            check,
            stepper: false,
        })
    };
    let bookmarked = page_is_bookmarked(app);
    let mut rows = vec![
        row(MENU_NEW_TAB, "New tab", "Ctrl+T", Icon::Plus, None),
        row(MENU_FIND, "Find in page", "Ctrl+F", Icon::Search, None),
        None,
        row(
            MENU_BOOKMARK,
            if bookmarked {
                "Remove bookmark"
            } else {
                "Bookmark this page"
            },
            "Ctrl+D",
            if bookmarked {
                Icon::StarFilled
            } else {
                Icon::Star
            },
            None,
        ),
        row(
            MENU_BOOKMARKS,
            "Bookmarks",
            "Ctrl+Shift+O",
            Icon::Bookmark,
            None,
        ),
        row(MENU_DOWNLOADS, "Downloads", "Ctrl+J", Icon::Download, None),
        None,
        Some(Row {
            id: MENU_ZOOM,
            label: "Zoom".to_string(),
            shortcut: "",
            icon: Icon::Zoom,
            check: None,
            stepper: true,
        }),
        None,
        row(
            MENU_TOGGLE_ADS,
            "Block ads & trackers",
            "",
            Icon::Shield,
            Some(app.settings.block_ads),
        ),
        row(
            MENU_TOGGLE_HTTPS,
            "Upgrade links to HTTPS",
            "",
            Icon::Lock,
            Some(app.settings.https_upgrade),
        ),
        row(
            MENU_TOGGLE_TRACKERS,
            "Remove tracking parameters",
            "",
            Icon::Tag,
            Some(app.settings.strip_trackers),
        ),
        None,
        row(MENU_SETTINGS, "Settings", "", Icon::Settings, None),
        row(MENU_DEVTOOLS, "Developer tools", "F12", Icon::Code, None),
        row(
            MENU_DEFAULT,
            "Set as default browser",
            "",
            Icon::Globe,
            None,
        ),
    ];
    // Updates install on their own at launch and during rest; the menu only
    // offers a restart once a verified update is downloaded.
    if app.update_ready.is_some() {
        rows.push(row(
            MENU_UPDATE,
            "Install update & restart",
            "",
            Icon::Reload,
            None,
        ));
    }
    rows
}

unsafe fn register_class() -> bool {
    static mut REGISTERED: bool = false;
    unsafe {
        if REGISTERED {
            return true;
        }
        let instance = GetModuleHandleW(ptr::null());
        let class_name = wide("AliceMenuWindow");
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

/// Open the main menu under the toolbar menu button.
pub(super) unsafe fn show(app: &mut App) {
    unsafe {
        close(app, false);
        super::context_menu::close(app, false);
        if !register_class() {
            return;
        }
        let rows = build_rows(app);
        let dpi = app.dpi;
        let pad = sc(dpi, PAD);
        let row_h = sc(dpi, ROW_H);
        let sep_h = sc(dpi, SEP_H);
        let width = sc(dpi, MENU_W);
        let mut height = pad * 2;
        for row in &rows {
            height += if row.is_some() { row_h } else { sep_h };
        }

        // Right-align the popup to the menu button, just below the bar.
        let mut client: RECT = mem::zeroed();
        GetClientRect(app.hwnd, &mut client);
        let bar = chrome_layout(app, client.right).bar;
        let mut anchor = POINT {
            x: bar.menu.right,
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

        let class_name = wide("AliceMenuWindow");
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
        app.menu = Some(Menu {
            hwnd,
            rows,
            hover: None,
            zoom_hot: None,
            pressed: None,
            pressed_zoom: None,
            width,
            height,
            row_h,
            sep_h,
            pad,
            radius,
            dpi,
        });
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
    }
}

pub(super) unsafe fn close(app: &mut App, restore_focus: bool) {
    let Some(menu) = app.menu.take() else {
        return;
    };
    unsafe {
        DestroyWindow(menu.hwnd);
        if restore_focus {
            restore_page_focus(app);
        }
    }
}

unsafe fn activate(app: &mut App, id: usize) {
    unsafe {
        close(app, true);
        PostMessageW(app.hwnd, WM_APP_MENU, id, 0);
    }
}

unsafe fn paint_menu(app: &App, hwnd: HWND) {
    unsafe {
        let mut paint: PAINTSTRUCT = mem::zeroed();
        let dc = BeginPaint(hwnd, &mut paint);
        if dc.is_null() {
            return;
        }
        if let Some(menu) = app.menu.as_ref() {
            if !buffered_paint(hwnd, &paint, |memory| {
                paint_menu_dc(app, menu, memory);
            }) {
                paint_menu_dc(app, menu, dc);
            }
        }
        EndPaint(hwnd, &paint);
    }
}

unsafe fn paint_menu_dc(app: &App, menu: &Menu, dc: HDC) {
    unsafe {
        let client = RECT {
            left: 0,
            top: 0,
            right: menu.width,
            bottom: menu.height,
        };
        FillRect(dc, &client, app.brush_bar);
        // One rounded surface with a 1 px outline, anti-aliased with GDI+ so
        // the corners are smooth at every DPI.
        if !icons::fill_round_aa(dc, &client, LINE, menu.radius as f32) {
            fill_round(dc, &client, app.brush_line, menu.radius);
        }
        let inner = RECT {
            left: 1,
            top: 1,
            right: menu.width - 1,
            bottom: menu.height - 1,
        };
        if !icons::fill_round_aa(dc, &inner, BAR, (menu.radius - 1).max(1) as f32) {
            fill_round(dc, &inner, app.brush_bar, (menu.radius - 1).max(1));
        }
        SetBkMode(dc, 1);
        let old = SelectObject(dc, app.font_ui as *mut c_void);
        let row_radius = sc(app.dpi, ROW_RADIUS);
        let icon_size = sc(app.dpi, ICON_SIZE);
        let trail = sc(app.dpi, TRAIL_W);
        let edge = sc(app.dpi, 10);
        let check_size = sc(app.dpi, 15);
        let zoom_pct = zoom_percent(active_zoom(app));
        let mut top = menu.pad;
        for (index, row) in menu.rows.iter().enumerate() {
            match row {
                None => {
                    let inset = menu.pad + edge;
                    let line = RECT {
                        left: inset,
                        top: top + menu.sep_h / 2,
                        right: menu.width - inset,
                        bottom: top + menu.sep_h / 2 + 1,
                    };
                    FillRect(dc, &line, app.brush_line);
                    top += menu.sep_h;
                }
                Some(row) => {
                    let rect = RECT {
                        left: menu.pad,
                        top,
                        right: menu.width - menu.pad,
                        bottom: top + menu.row_h,
                    };
                    let hot = menu.hover == Some(index);
                    if hot {
                        let fill = if menu.pressed == Some(index) {
                            BUTTON_HOT
                        } else {
                            ACTIVE_TAB
                        };
                        if !icons::fill_round_aa(dc, &rect, fill, row_radius as f32) {
                            fill_round(
                                dc,
                                &rect,
                                if menu.pressed == Some(index) {
                                    app.brush_hot
                                } else {
                                    app.brush_tab
                                },
                                row_radius,
                            );
                        }
                    }
                    let icon_left = rect.left + scaled(app, 8);
                    let icon_top = rect.top + (menu.row_h - icon_size) / 2;
                    let icon_rect = RECT {
                        left: icon_left,
                        top: icon_top,
                        right: icon_left + icon_size,
                        bottom: icon_top + icon_size,
                    };
                    icons::draw(
                        dc,
                        row.icon,
                        &icon_rect,
                        if hot { TEXT } else { ICON_TEXT },
                    );
                    let text_left = icon_left + icon_size + scaled(app, 10);
                    let text_right = rect.right - edge;
                    let label_right = if row.stepper {
                        text_right - scaled(app, STEPPER_W) - scaled(app, 8)
                    } else if !row.shortcut.is_empty() {
                        text_right - trail
                    } else if row.check.is_some() {
                        text_right - check_size - scaled(app, 8)
                    } else {
                        text_right
                    };
                    let mut label_rect = RECT {
                        left: text_left,
                        top: rect.top,
                        right: label_right,
                        bottom: rect.bottom,
                    };
                    SetTextColor(dc, TEXT);
                    let label = wide(&row.label);
                    DrawTextW(
                        dc,
                        label.as_ptr(),
                        -1,
                        &mut label_rect,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                    );
                    if row.stepper {
                        if let Some(rects) = menu.zoom_rects(index) {
                            let container = RECT {
                                left: rects[0].left,
                                top: rects[0].top,
                                right: rects[2].right,
                                bottom: rects[0].bottom,
                            };
                            paint_zoom_stepper(
                                app,
                                dc,
                                &container,
                                &rects,
                                zoom_pct,
                                menu.zoom_hot,
                                menu.pressed_zoom,
                                false,
                            );
                        }
                    } else if !row.shortcut.is_empty() {
                        let mut shortcut_rect = RECT {
                            left: text_right - trail,
                            top: rect.top,
                            right: text_right,
                            bottom: rect.bottom,
                        };
                        SetTextColor(dc, TEXT_DIM);
                        let shortcut = wide(row.shortcut);
                        DrawTextW(
                            dc,
                            shortcut.as_ptr(),
                            -1,
                            &mut shortcut_rect,
                            DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                        );
                    } else if let Some(true) = row.check {
                        let check_left = text_right - check_size;
                        let check_top = rect.top + (menu.row_h - check_size) / 2;
                        let check_rect = RECT {
                            left: check_left,
                            top: check_top,
                            right: check_left + check_size,
                            bottom: check_top + check_size,
                        };
                        icons::draw(dc, Icon::Check, &check_rect, ACCENT);
                    }
                    top += menu.row_h;
                }
            }
        }
        SelectObject(dc, old);
    }
}

unsafe extern "system" fn popup_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if APP.is_null() {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        let app = app();
        let current = matches!(&app.menu, Some(menu) if menu.hwnd == hwnd);
        if !current {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        match msg {
            WM_PAINT => {
                paint_menu(app, hwnd);
                0
            }
            WM_ERASEBKGND => 1,
            WM_MOUSEMOVE => {
                let x = (l as u32 & 0xffff) as i16 as i32;
                let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                if let Some(menu) = app.menu.as_mut() {
                    let hover = menu.row_at(x, y);
                    let zoom = menu.zoom_at(x, y).map(|(_, part)| part);
                    if menu.hover != hover || menu.zoom_hot != zoom {
                        menu.hover = hover;
                        menu.zoom_hot = zoom;
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                }
                0
            }
            WM_LBUTTONDOWN => {
                let x = (l as u32 & 0xffff) as i16 as i32;
                let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                let outside = app
                    .menu
                    .as_ref()
                    .map(|menu| x < 0 || y < 0 || x >= menu.width || y >= menu.height)
                    .unwrap_or(true);
                if outside {
                    // Do not take focus back from the window the user clicked.
                    close(app, false);
                } else if let Some(menu) = app.menu.as_mut() {
                    let row = menu.row_at(x, y);
                    let zoom = menu.zoom_at(x, y);
                    if let Some((index, part)) = zoom {
                        menu.hover = Some(index);
                        menu.zoom_hot = Some(part);
                        menu.pressed = None;
                        menu.pressed_zoom = Some(part);
                    } else {
                        menu.hover = row;
                        menu.zoom_hot = None;
                        menu.pressed = row.filter(|index| !menu.stepper(*index));
                        menu.pressed_zoom = None;
                    }
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                0
            }
            WM_LBUTTONUP => {
                let x = (l as u32 & 0xffff) as i16 as i32;
                let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                let (hit, zoom_hit, outside) = match app.menu.as_ref() {
                    Some(menu) => {
                        let row = menu.row_at(x, y);
                        let outside = x < 0 || y < 0 || x >= menu.width || y >= menu.height;
                        let zoom_now = menu.zoom_at(x, y).map(|(_, part)| part);
                        let zoom_hit = match (menu.pressed_zoom, zoom_now) {
                            (Some(pressed), Some(now)) if pressed == now => Some(pressed),
                            _ => None,
                        };
                        let hit = match (menu.pressed, row) {
                            (Some(pressed), Some(index)) if pressed == index => {
                                menu.rows[index].as_ref().map(|row| row.id)
                            }
                            _ => None,
                        };
                        (hit, zoom_hit, outside)
                    }
                    None => (None, None, false),
                };
                if let Some(part) = zoom_hit {
                    match part {
                        ZoomPart::Minus => zoom_control(app, -1),
                        ZoomPart::Value => zoom_control(app, 0),
                        ZoomPart::Plus => zoom_control(app, 1),
                    }
                    if let Some(menu) = app.menu.as_mut() {
                        menu.pressed = None;
                        menu.pressed_zoom = None;
                        menu.zoom_hot = Some(part);
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                } else if let Some(id) = hit {
                    activate(app, id);
                } else if outside {
                    // Press inside, drag out and release cancels the menu and
                    // returns focus to Alice.
                    close(app, true);
                } else if let Some(menu) = app.menu.as_mut() {
                    menu.pressed = None;
                    menu.pressed_zoom = None;
                    menu.hover = menu.row_at(x, y);
                    menu.zoom_hot = menu.zoom_at(x, y).map(|(_, part)| part);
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
                        if let Some(menu) = app.menu.as_mut() {
                            let hover = step(menu, w as i32 == VK_DOWN);
                            if hover.is_some() && menu.hover != hover {
                                menu.hover = hover;
                                InvalidateRect(hwnd, ptr::null(), 0);
                            }
                        }
                    }
                    VK_LEFT | VK_RIGHT => {
                        let on_stepper = app
                            .menu
                            .as_ref()
                            .and_then(|menu| menu.hover)
                            .is_some_and(|index| {
                                app.menu
                                    .as_ref()
                                    .is_some_and(|menu| menu.stepper(index))
                            });
                        if on_stepper {
                            let direction = if w as i32 == VK_RIGHT { 1 } else { -1 };
                            zoom_control(app, direction);
                            if let Some(menu) = app.menu.as_mut() {
                                menu.zoom_hot = None;
                                InvalidateRect(hwnd, ptr::null(), 0);
                            }
                        }
                    }
                    VK_RETURN => {
                        let hit = app.menu.as_ref().and_then(|menu| {
                            menu.hover.and_then(|index| {
                                menu.rows
                                    .get(index)
                                    .and_then(|row| row.as_ref())
                                    .map(|row| row.id)
                            })
                        });
                        match hit {
                            Some(id) => activate(app, id),
                            None => close(app, true),
                        }
                    }
                    _ => {}
                }
                0
            }
            WM_ACTIVATE => {
                // Clicking anywhere else deactivates the popup; close without
                // capturing that click, so it reaches what was clicked. Mark
                // the dismissal so a click on the Menu button only closes.
                if (w & 0xffff) == 0 && app.menu.is_some() {
                    PostMessageW(hwnd, WM_APP_POPUP_DISMISS, 0, 0);
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_KILLFOCUS => {
                // Focus moved to another window: close without taking focus
                // back from the window the user chose.
                if app.menu.is_some() {
                    PostMessageW(hwnd, WM_APP_POPUP_DISMISS, 0, 0);
                }
                0
            }
            WM_APP_POPUP_DISMISS => {
                // Close after the activation finished, so the dismissing click
                // still reaches the page or control that was clicked. If the
                // menu was activated again in between, keep it open.
                if app.menu.is_some() && GetForegroundWindow() != hwnd {
                    close(app, false);
                    app.popup_dismissed = Some((GetTickCount64(), POPUP_MENU));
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

    fn test_menu() -> Menu {
        let row = |id: usize| {
            Some(Row {
                id,
                label: "Row".to_string(),
                shortcut: "",
                icon: Icon::Plus,
                check: None,
                stepper: false,
            })
        };
        Menu {
            hwnd: ptr::null_mut(),
            rows: vec![row(10), None, row(20), row(30)],
            hover: None,
            zoom_hot: None,
            pressed: None,
            pressed_zoom: None,
            width: 200,
            height: 120,
            row_h: 28,
            sep_h: 9,
            pad: 6,
            radius: 12,
            dpi: 96,
        }
    }

    #[test]
    fn menu_hit_testing_ignores_padding_separators_and_wide_x() {
        let menu = test_menu();
        assert_eq!(menu.row_at(50, 6), Some(0));
        assert_eq!(menu.row_at(50, 38), None); // separator
        assert_eq!(menu.row_at(50, 50), Some(2));
        assert_eq!(menu.row_at(2, 10), None); // left padding
        assert_eq!(menu.row_at(198, 10), None); // right padding
        assert_eq!(menu.row_at(50, 80), Some(3));
        assert_eq!(menu.row_at(50, 200), None); // below the last row
    }

    #[test]
    fn menu_zoom_row_has_three_hit_parts() {
        assert_eq!(STEPPER_W, 96);
        let mut menu = test_menu();
        menu.rows[2] = Some(Row {
            id: MENU_ZOOM,
            label: "Zoom".to_string(),
            shortcut: "",
            icon: Icon::Zoom,
            check: None,
            stepper: true,
        });
        let rects = menu.zoom_rects(2).expect("zoom stepper");
        assert!(menu.zoom_rects(0).is_none());
        for (part, rect) in [
            (ZoomPart::Minus, rects[0]),
            (ZoomPart::Value, rects[1]),
            (ZoomPart::Plus, rects[2]),
        ] {
            let x = (rect.left + rect.right) / 2;
            let y = (rect.top + rect.bottom) / 2;
            assert_eq!(menu.zoom_at(x, y), Some((2, part)));
        }
        let row_y = (rects[0].top + rects[0].bottom) / 2;
        assert_eq!(menu.zoom_at(rects[0].left - 1, row_y), None);
        assert!(rects[0].left >= menu.pad);
        assert!(rects[2].right <= menu.width - menu.pad);
    }

    #[test]
    fn menu_keyboard_step_skips_separators_and_wraps() {
        let mut menu = test_menu();
        assert_eq!(step(&menu, true), Some(0));
        menu.hover = Some(0);
        assert_eq!(step(&menu, true), Some(2));
        menu.hover = Some(2);
        assert_eq!(step(&menu, true), Some(3));
        menu.hover = Some(3);
        assert_eq!(step(&menu, true), Some(0));
        assert_eq!(step(&menu, false), Some(2));
    }
}
