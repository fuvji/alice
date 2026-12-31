//! Rounded right-click menu popup shared by the page, bookmark chips and the
//! address bar. It is a small owned window painted in the same visual family
//! as the main menu and the downloads panel: thin type (weight 100), an
//! anti-aliased rounded surface with 1 px outline, rounded hover and pressed
//! rows, line icons, right-aligned shortcuts, and a position that flips and
//! clamps to stay inside the monitor work area. Escape, a right click, a press
//! that drags out, a focus change or Alt+F4 close it; a chosen row posts its
//! command to the main window so command handling never runs inside the popup
//! procedure.

use std::mem;
use std::ptr;

use super::*;

const ROW_H: i32 = 30;
const SEP_H: i32 = 9;
const PAD: i32 = 7;
const RADIUS: i32 = 14;
const ROW_RADIUS: i32 = 9;
const MIN_W: i32 = 184;
const MAX_W: i32 = 360;
const EDGE: i32 = 9;
const ICON_SIZE: i32 = 15;
const ICON_GAP: i32 = 10;
const TRAIL_GAP: i32 = 46;

/// Page menu commands.
pub(super) const CMD_BACK: usize = 1;
pub(super) const CMD_FORWARD: usize = 2;
pub(super) const CMD_RELOAD: usize = 3;
pub(super) const CMD_OPEN_LINK: usize = 4;
pub(super) const CMD_COPY_LINK: usize = 5;
pub(super) const CMD_OPEN_IMAGE: usize = 6;
pub(super) const CMD_COPY_IMAGE: usize = 7;
pub(super) const CMD_CUT: usize = 8;
pub(super) const CMD_COPY: usize = 9;
pub(super) const CMD_PASTE: usize = 10;
pub(super) const CMD_SELECT_ALL: usize = 11;
pub(super) const CMD_SAVE_IMAGE: usize = 12;
pub(super) const CMD_SET_WALLPAPER: usize = 13;
/// Address bar commands.
pub(super) const CMD_EDIT_UNDO: usize = 201;
pub(super) const CMD_EDIT_CUT: usize = 202;
pub(super) const CMD_EDIT_COPY: usize = 203;
pub(super) const CMD_EDIT_PASTE: usize = 204;
pub(super) const CMD_EDIT_DELETE: usize = 205;
pub(super) const CMD_EDIT_SELECT_ALL: usize = 206;
/// Bookmark chip commands.
pub(super) const CMD_BOOKMARK_OPEN: usize = 301;
pub(super) const CMD_BOOKMARK_COPY: usize = 302;
pub(super) const CMD_BOOKMARK_EDIT: usize = 303;
pub(super) const CMD_BOOKMARK_DELETE: usize = 304;
/// Download row commands.
pub(super) const CMD_DL_OPEN_WHEN_DONE: usize = 401;
pub(super) const CMD_DL_ALWAYS_OPEN: usize = 402;
pub(super) const CMD_DL_PAUSE: usize = 403;
pub(super) const CMD_DL_RESUME: usize = 404;
pub(super) const CMD_DL_CANCEL: usize = 405;
pub(super) const CMD_DL_REVEAL: usize = 406;
pub(super) const CMD_DL_COPY_LINK: usize = 407;
pub(super) const CMD_DL_DISMISS: usize = 408;
pub(super) const CMD_DL_OPEN: usize = 409;

/// What the open menu acts on; kept on the app so a chosen row knows its target.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Page,
    Bookmark(usize),
    Edit,
    Download(usize),
}

/// One selectable row. `None` in the row list is a separator.
pub(super) struct Item {
    pub id: usize,
    pub label: String,
    pub shortcut: &'static str,
    pub icon: Option<Icon>,
    pub enabled: bool,
    pub danger: bool,
}

/// Compact constructor for one selectable row.
pub(super) fn item(id: usize, label: &str) -> Item {
    Item {
        id,
        label: label.to_string(),
        shortcut: "",
        icon: None,
        enabled: true,
        danger: false,
    }
}

pub(super) struct ContextMenu {
    hwnd: HWND,
    rows: Vec<Option<Item>>,
    hover: Option<usize>,
    pressed: Option<usize>,
    width: i32,
    height: i32,
    row_h: i32,
    sep_h: i32,
    pad: i32,
    radius: i32,
    has_icons: bool,
}

impl ContextMenu {
    /// Row rect in client space, separators included.
    #[cfg(test)]
    fn row_rect(&self, index: usize) -> Option<RECT> {
        let mut top = self.pad;
        for (at, row) in self.rows.iter().enumerate() {
            if at == index {
                let height = if row.is_some() { self.row_h } else { self.sep_h };
                return Some(RECT {
                    left: self.pad,
                    top,
                    right: self.width - self.pad,
                    bottom: top + height,
                });
            }
            top += if row.is_some() { self.row_h } else { self.sep_h };
        }
        None
    }

    /// Enabled row under a client point. Padding, separators, disabled rows
    /// and x values outside the rounded row surface return `None`.
    fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        if x < self.pad || x >= self.width - self.pad {
            return None;
        }
        let mut top = self.pad;
        for (index, row) in self.rows.iter().enumerate() {
            let height = if row.is_some() { self.row_h } else { self.sep_h };
            if y >= top && y < top + height {
                return row.as_ref().filter(|item| item.enabled).map(|_| index);
            }
            top += height;
        }
        None
    }
}

/// Next enabled row in keyboard order, wrapping at the ends.
fn step(menu: &ContextMenu, forward: bool) -> Option<usize> {
    let enabled: Vec<usize> = menu
        .rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| row.as_ref().filter(|item| item.enabled).map(|_| index))
        .collect();
    if enabled.is_empty() {
        return None;
    }
    let next = match menu.hover {
        None => {
            if forward {
                0
            } else {
                enabled.len() - 1
            }
        }
        Some(current) => match enabled.iter().position(|&index| index == current) {
            Some(position) if forward => (position + 1) % enabled.len(),
            Some(position) => (position + enabled.len() - 1) % enabled.len(),
            None => 0,
        },
    };
    Some(enabled[next])
}

/// Popup size from the rows and measured text widths. Pure so unit tests can
/// check the layout without a window.
fn measure_rows(rows: &[Option<Item>], dpi: u32, measure: &dyn Fn(&str) -> i32) -> (i32, i32) {
    let pad = sc(dpi, PAD);
    let mut content = sc(dpi, MIN_W) - pad * 2;
    let mut height = pad * 2;
    for row in rows {
        match row {
            None => height += sc(dpi, SEP_H),
            Some(item) => {
                height += sc(dpi, ROW_H);
                let mut width = sc(dpi, EDGE) * 2 + measure(&item.label);
                if item.icon.is_some() {
                    width += sc(dpi, ICON_SIZE) + sc(dpi, ICON_GAP);
                }
                if !item.shortcut.is_empty() {
                    width += sc(dpi, TRAIL_GAP) + measure(item.shortcut);
                }
                content = content.max(width);
            }
        }
    }
    ((content + pad * 2).min(sc(dpi, MAX_W)), height)
}

unsafe fn register_class() -> bool {
    static mut REGISTERED: bool = false;
    unsafe {
        if REGISTERED {
            return true;
        }
        let instance = GetModuleHandleW(ptr::null());
        let class_name = wide("AliceContextWindow");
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

/// Open the rounded popup at a screen point beside the pointer. The point is
/// shifted left or up when the menu would cross the monitor work area edge.
pub(super) unsafe fn show(
    app: &mut App,
    target: Target,
    rows: Vec<Option<Item>>,
    at_x: i32,
    at_y: i32,
) {
    unsafe {
        close(app, false);
        if !rows.iter().any(|row| row.is_some()) || !register_class() {
            return;
        }
        let dpi = app.dpi;
        let dc = GetDC(ptr::null_mut());
        let (width, height) = if dc.is_null() {
            measure_rows(&rows, dpi, &|text| text.chars().count() as i32 * sc(dpi, 7))
        } else {
            let old = SelectObject(dc, app.font_ui as *mut c_void);
            let measure = |text: &str| -> i32 {
                let mut rect = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                let units = wide(text);
                DrawTextW(
                    dc,
                    units.as_ptr(),
                    -1,
                    &mut rect,
                    DT_LEFT | DT_SINGLELINE | DT_NOPREFIX | DT_CALCRECT,
                );
                (rect.right - rect.left).max(0)
            };
            let size = measure_rows(&rows, dpi, &measure);
            SelectObject(dc, old);
            ReleaseDC(ptr::null_mut(), dc);
            size
        };

        let mut x = at_x;
        let mut y = at_y;
        let monitor = MonitorFromWindow(app.hwnd, MONITOR_DEFAULTTONEAREST);
        if !monitor.is_null() {
            let mut info: MONITORINFO = mem::zeroed();
            info.cb_size = mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(monitor, &mut info) != 0 {
                let margin = sc(dpi, 4);
                if x + width > info.rc_work.right - margin {
                    x = at_x - width;
                }
                if y + height > info.rc_work.bottom - margin {
                    y = at_y - height;
                }
                let min_x = info.rc_work.left + margin;
                let max_x = (info.rc_work.right - width - margin).max(min_x);
                let min_y = info.rc_work.top + margin;
                let max_y = (info.rc_work.bottom - height - margin).max(min_y);
                x = x.clamp(min_x, max_x);
                y = y.clamp(min_y, max_y);
            }
        }

        let class_name = wide("AliceContextWindow");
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
        let has_icons = rows.iter().flatten().any(|row| row.icon.is_some());
        app.menu_target = target;
        app.context_menu = Some(ContextMenu {
            hwnd,
            rows,
            hover: None,
            pressed: None,
            width,
            height,
            row_h: sc(dpi, ROW_H),
            sep_h: sc(dpi, SEP_H),
            pad: sc(dpi, PAD),
            radius,
            has_icons,
        });
        log(&format!("context menu · shown · {width}x{height}"));
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
    }
}

pub(super) unsafe fn close(app: &mut App, restore_focus: bool) {
    let Some(menu) = app.context_menu.take() else {
        return;
    };
    let target = app.menu_target;
    unsafe {
        DestroyWindow(menu.hwnd);
        if restore_focus {
            match target {
                Target::Edit if !app.edit.is_null() && IsWindow(app.edit) != 0 => {
                    SetFocus(app.edit);
                }
                Target::Download(_) => {
                    // Hand focus back to the downloads panel the menu came from.
                    match app.downloads_panel.as_ref() {
                        Some(panel) => {
                            SetForegroundWindow(panel.window());
                            SetFocus(panel.window());
                        }
                        None => restore_page_focus(app),
                    }
                }
                _ => restore_page_focus(app),
            }
        } else if matches!(target, Target::Download(_)) {
            // A click elsewhere dismisses the download menu and its panel.
            super::downloads_panel::close(app, false);
        }
    }
}

/// True while the open context menu belongs to a downloads panel row. The
/// panel stays open through the focus change the menu causes.
pub(super) fn download_open(app: &App) -> bool {
    matches!(app.menu_target, Target::Download(_)) && app.context_menu.is_some()
}

unsafe fn activate(app: &mut App, id: usize) {
    unsafe {
        close(app, true);
        PostMessageW(app.hwnd, WM_APP_CONTEXT_MENU, id, 0);
    }
}

unsafe fn paint_menu(app: &App, hwnd: HWND) {
    unsafe {
        let mut paint: PAINTSTRUCT = mem::zeroed();
        let dc = BeginPaint(hwnd, &mut paint);
        if dc.is_null() {
            return;
        }
        if let Some(menu) = app.context_menu.as_ref() {
            if !buffered_paint(hwnd, &paint, |memory| {
                paint_menu_dc(app, menu, memory);
            }) {
                paint_menu_dc(app, menu, dc);
            }
        }
        EndPaint(hwnd, &paint);
    }
}

unsafe fn paint_menu_dc(app: &App, menu: &ContextMenu, dc: HDC) {
    unsafe {
        let client = RECT {
            left: 0,
            top: 0,
            right: menu.width,
            bottom: menu.height,
        };
        FillRect(dc, &client, app.brush_bar);
        // One rounded surface with a 1 px outline, anti-aliased with GDI+ so
        // the corners stay smooth at every DPI.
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
        let edge = sc(app.dpi, EDGE);
        let icon_size = sc(app.dpi, ICON_SIZE);
        let icon_gap = sc(app.dpi, ICON_GAP);
        let trail = sc(app.dpi, TRAIL_GAP);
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
                Some(item) => {
                    let rect = RECT {
                        left: menu.pad,
                        top,
                        right: menu.width - menu.pad,
                        bottom: top + menu.row_h,
                    };
                    let hot = item.enabled && menu.hover == Some(index);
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
                    let ink = if !item.enabled {
                        TEXT_OFF
                    } else if item.danger {
                        ACCENT
                    } else {
                        TEXT
                    };
                    if let Some(icon) = item.icon {
                        let icon_left = rect.left + edge;
                        let icon_top = rect.top + (menu.row_h - icon_size) / 2;
                        let icon_rect = RECT {
                            left: icon_left,
                            top: icon_top,
                            right: icon_left + icon_size,
                            bottom: icon_top + icon_size,
                        };
                        icons::draw(
                            dc,
                            icon,
                            &icon_rect,
                            if hot {
                                TEXT
                            } else if item.enabled {
                                ICON_TEXT
                            } else {
                                TEXT_OFF
                            },
                        );
                    }
                    let text_left = rect.left
                        + edge
                        + if menu.has_icons {
                            icon_size + icon_gap
                        } else {
                            0
                        };
                    let text_right = rect.right - edge;
                    let label_right = if item.shortcut.is_empty() {
                        text_right
                    } else {
                        text_right - trail
                    };
                    let mut label_rect = RECT {
                        left: text_left,
                        top: rect.top,
                        right: label_right,
                        bottom: rect.bottom,
                    };
                    SetTextColor(dc, ink);
                    let label = wide(&item.label);
                    DrawTextW(
                        dc,
                        label.as_ptr(),
                        -1,
                        &mut label_rect,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
                    );
                    if !item.shortcut.is_empty() {
                        let mut shortcut_rect = RECT {
                            left: text_right - trail,
                            top: rect.top,
                            right: text_right,
                            bottom: rect.bottom,
                        };
                        SetTextColor(dc, if item.enabled { TEXT_DIM } else { TEXT_OFF });
                        let shortcut = wide(item.shortcut);
                        DrawTextW(
                            dc,
                            shortcut.as_ptr(),
                            -1,
                            &mut shortcut_rect,
                            DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                        );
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
        let current = matches!(&app.context_menu, Some(menu) if menu.hwnd == hwnd);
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
                if let Some(menu) = app.context_menu.as_mut() {
                    let hover = menu.row_at(x, y);
                    if menu.hover != hover {
                        menu.hover = hover;
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                }
                0
            }
            WM_LBUTTONDOWN => {
                let x = (l as u32 & 0xffff) as i16 as i32;
                let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                let outside = app
                    .context_menu
                    .as_ref()
                    .map(|menu| x < 0 || y < 0 || x >= menu.width || y >= menu.height)
                    .unwrap_or(true);
                if outside {
                    // Do not take focus back from the window the user clicked.
                    close(app, false);
                } else if let Some(menu) = app.context_menu.as_mut() {
                    let row = menu.row_at(x, y);
                    menu.hover = row;
                    menu.pressed = row;
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                0
            }
            WM_LBUTTONUP => {
                let x = (l as u32 & 0xffff) as i16 as i32;
                let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                let (hit, outside) = match app.context_menu.as_ref() {
                    Some(menu) => {
                        let row = menu.row_at(x, y);
                        let outside = x < 0 || y < 0 || x >= menu.width || y >= menu.height;
                        let hit = match (menu.pressed, row) {
                            (Some(pressed), Some(index)) if pressed == index => {
                                menu.rows[index].as_ref().map(|item| item.id)
                            }
                            _ => None,
                        };
                        (hit, outside)
                    }
                    None => (None, false),
                };
                if let Some(id) = hit {
                    activate(app, id);
                } else if outside {
                    // Press inside, drag out and release cancels the menu and
                    // returns focus to Alice.
                    close(app, true);
                } else if let Some(menu) = app.context_menu.as_mut() {
                    menu.pressed = None;
                    menu.hover = menu.row_at(x, y);
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                0
            }
            WM_RBUTTONDOWN => {
                close(app, false);
                0
            }
            WM_KEYDOWN => {
                match w as i32 {
                    VK_ESCAPE => close(app, true),
                    VK_DOWN | VK_UP => {
                        if let Some(menu) = app.context_menu.as_mut() {
                            let hover = step(menu, w as i32 == VK_DOWN);
                            if hover.is_some() && menu.hover != hover {
                                menu.hover = hover;
                                InvalidateRect(hwnd, ptr::null(), 0);
                            }
                        }
                    }
                    VK_RETURN => {
                        let hit = app.context_menu.as_ref().and_then(|menu| {
                            menu.hover.and_then(|index| {
                                menu.rows
                                    .get(index)
                                    .and_then(|row| row.as_ref())
                                    .filter(|item| item.enabled)
                                    .map(|item| item.id)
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
                // Clicking anywhere else deactivates the popup. Close it after
                // the activation finishes, so the click that dismissed it is
                // still delivered to the page or control that was clicked.
                if (w & 0xffff) == 0 {
                    PostMessageW(hwnd, WM_APP_POPUP_DISMISS, 0, 0);
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_KILLFOCUS => {
                // Focus moved to another window: close without taking focus
                // back from the window the user chose.
                PostMessageW(hwnd, WM_APP_POPUP_DISMISS, 0, 0);
                0
            }
            WM_APP_POPUP_DISMISS => {
                // Destroying a window inside WM_ACTIVATE or WM_KILLFOCUS eats
                // the click that caused it; the posted message runs after the
                // activation completed and the click was routed. If the popup
                // was activated again in between, keep it open.
                if GetForegroundWindow() != hwnd {
                    close(app, false);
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

    fn test_menu() -> ContextMenu {
        let mut back = item(CMD_BACK, "Back");
        back.icon = Some(Icon::Back);
        let mut forward = item(CMD_FORWARD, "Forward");
        forward.enabled = false;
        let mut copy = item(CMD_COPY, "Copy");
        copy.shortcut = "Ctrl+C";
        ContextMenu {
            hwnd: ptr::null_mut(),
            rows: vec![Some(back), Some(forward), None, Some(copy)],
            hover: None,
            pressed: None,
            width: 200,
            height: 120,
            row_h: 30,
            sep_h: 9,
            pad: 7,
            radius: 14,
            has_icons: true,
        }
    }

    #[test]
    fn context_hit_testing_skips_padding_separators_and_disabled_rows() {
        let menu = test_menu();
        assert_eq!(menu.row_at(50, 10), Some(0));
        assert_eq!(menu.row_at(50, 45), None); // disabled row
        assert_eq!(menu.row_at(50, 70), None); // separator
        assert_eq!(menu.row_at(50, 90), Some(3));
        assert_eq!(menu.row_at(2, 10), None); // left padding
        assert_eq!(menu.row_at(198, 10), None); // right padding
        assert_eq!(menu.row_at(50, 200), None); // below the last row
        let rect = menu.row_rect(3).expect("last row");
        assert_eq!(rect.top, 7 + 30 + 30 + 9);
        assert_eq!(rect.bottom, rect.top + 30);
    }

    #[test]
    fn context_keyboard_step_skips_disabled_rows_and_wraps() {
        let mut menu = test_menu();
        assert_eq!(step(&menu, true), Some(0));
        menu.hover = Some(0);
        assert_eq!(step(&menu, true), Some(3));
        menu.hover = Some(3);
        assert_eq!(step(&menu, true), Some(0));
        assert_eq!(step(&menu, false), Some(0));
        menu.hover = Some(0);
        assert_eq!(step(&menu, false), Some(3));
    }

    #[test]
    fn context_width_grows_with_content_and_stays_bounded() {
        let dpi = 96;
        let text = |value: &str| value.chars().count() as i32 * 7;
        let short = vec![Some(item(1, "Back"))];
        let mut long_row = item(2, "Open link in a very long tab title that keeps going on");
        long_row.icon = Some(Icon::Plus);
        long_row.shortcut = "Ctrl+Shift+Enter";
        let long = vec![Some(item(1, "Back")), None, Some(long_row)];
        let (w1, h1) = measure_rows(&short, dpi, &text);
        let (w2, h2) = measure_rows(&long, dpi, &text);
        assert_eq!(w1, sc(dpi, MIN_W));
        assert!(w2 > w1);
        assert!(w2 <= sc(dpi, MAX_W));
        assert_eq!(h1, sc(dpi, PAD) * 2 + sc(dpi, ROW_H));
        assert_eq!(
            h2,
            sc(dpi, PAD) * 2 + sc(dpi, ROW_H) * 2 + sc(dpi, SEP_H)
        );
    }
}
