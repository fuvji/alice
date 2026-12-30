//! Downloads panel: a compact Chromium-style bubble under the toolbar
//! download button. It is a small owned popup painted by the app, like the main
//! menu: newest downloads first with real progress, speed, ETA, size and
//! per-row actions (Pause/Resume, Cancel, Open, Show in folder, Dismiss), a link
//! to the full Downloads page, and footer actions for the folder and list.
//! Hover and keyboard selection work; a click outside, Escape, Alt+F4 or a
//! focus change closes it. Actions post back to the main window so they never
//! run inside the popup procedure.

use std::mem;
use std::ptr;

use super::*;

const PANEL_W: i32 = 384;
const PAD: i32 = 10;
const HEADER_H: i32 = 36;
const ROW_H: i32 = 60;
const FOOTER_H: i32 = 40;
const RADIUS: i32 = 18;
const ROW_RADIUS: i32 = 16;
const MAX_ROWS: usize = 4;
const ICON_BOX: i32 = 28;
const BTN_H: i32 = 28;
const BTN_FOLDER_W: i32 = 96;
const BTN_CLEAR_W: i32 = 82;
const BTN_GAP: i32 = 8;
const PILL_H: i32 = 22;
const PILL_GAP: i32 = 6;

const ACCENT_LINK: &str = "Show all";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Action {
    Open(usize),
    Pause(usize),
    Resume(usize),
    Cancel(usize),
    Reveal(usize),
    Dismiss(usize),
    ShowAll,
    Folder,
    Clear,
}

impl Action {
    fn id(self) -> usize {
        match self {
            Action::Open(id)
            | Action::Pause(id)
            | Action::Resume(id)
            | Action::Cancel(id)
            | Action::Reveal(id)
            | Action::Dismiss(id) => id,
            Action::ShowAll | Action::Folder | Action::Clear => 0,
        }
    }

    /// Pause, Resume and Cancel keep the panel open; every other action closes
    /// the popup first and runs in the main window.
    fn keeps_panel_open(self) -> bool {
        matches!(
            self,
            Action::Pause(_) | Action::Resume(_) | Action::Cancel(_)
        )
    }
}

#[derive(Clone)]
pub(super) struct RowInfo {
    pub(super) entry: DownloadEntry,
    now: u64,
}

#[derive(Clone, Copy)]
struct RowPill {
    action: Action,
    label: &'static str,
    primary: bool,
}

pub(super) struct PanelRow {
    info: RowInfo,
    rect: RECT,
    pills: Vec<(Action, RECT)>,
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

/// The action a click anywhere on the row (outside its pills) runs.
fn primary_action(entry: &DownloadEntry) -> Option<Action> {
    if entry.active {
        None
    } else if entry.interrupted {
        if entry.can_resume {
            Some(Action::Resume(entry.id))
        } else {
            None
        }
    } else {
        Some(Action::Open(entry.id))
    }
}

fn row_pills(entry: &DownloadEntry) -> Vec<RowPill> {
    let id = entry.id;
    if entry.active {
        if entry.paused {
            vec![
                RowPill {
                    action: Action::Resume(id),
                    label: "Resume",
                    primary: true,
                },
                RowPill {
                    action: Action::Cancel(id),
                    label: "Cancel",
                    primary: false,
                },
            ]
        } else {
            vec![
                RowPill {
                    action: Action::Pause(id),
                    label: "Pause",
                    primary: true,
                },
                RowPill {
                    action: Action::Cancel(id),
                    label: "Cancel",
                    primary: false,
                },
            ]
        }
    } else if entry.interrupted {
        let mut pills = Vec::new();
        if entry.can_resume {
            pills.push(RowPill {
                action: Action::Resume(id),
                label: "Resume",
                primary: true,
            });
        } else if std::path::Path::new(&entry.path).is_file() {
            pills.push(RowPill {
                action: Action::Reveal(id),
                label: "Show in folder",
                primary: false,
            });
        }
        pills.push(RowPill {
            action: Action::Dismiss(id),
            label: "Dismiss",
            primary: false,
        });
        pills
    } else {
        vec![
            RowPill {
                action: Action::Open(id),
                label: "Open",
                primary: !entry.checked,
            },
            RowPill {
                action: Action::Reveal(id),
                label: "Show in folder",
                primary: false,
            },
        ]
    }
}

fn pill_width(dpi: u32, label: &str) -> i32 {
    sc(dpi, label.chars().count() as i32 * 6 + 20)
}

fn row_infos(downloads: &[DownloadEntry], now: u64) -> Vec<RowInfo> {
    downloads
        .iter()
        .rev()
        .take(MAX_ROWS)
        .map(|entry| RowInfo {
            entry: entry.clone(),
            now,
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
    let pill_h = sc(dpi, PILL_H);
    let pill_gap = sc(dpi, PILL_GAP);
    let edge = sc(dpi, 8);
    let show_w = sc(dpi, 64);
    let show_h = sc(dpi, 22);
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
        let pills = row_pills(&row.entry);
        // Pills sit on the title line, right aligned; status and progress run
        // underneath across the full text width.
        let pill_top = top + sc(dpi, 8);
        let mut pill_rects = Vec::with_capacity(pills.len());
        let mut x = rect.right - edge;
        for pill in pills.iter().rev() {
            let pill_w = pill_width(dpi, pill.label);
            let pill_rect = RECT {
                left: x - pill_w,
                top: pill_top,
                right: x,
                bottom: pill_top + pill_h,
            };
            pill_rects.push((pill.action, pill_rect));
            content.hits.push((pill.action, pill_rect));
            x -= pill_w + pill_gap;
        }
        pill_rects.reverse();
        if let Some(action) = primary_action(&row.entry) {
            content.hits.push((action, rect));
        }
        content.rows.push(PanelRow {
            info: row.clone(),
            rect,
            pills: pill_rects,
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
    let now = unsafe { GetTickCount64() };
    let infos = row_infos(&app.downloads, now);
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

/// Screen position of the downloads bubble: right-aligned to the toolbar
/// download button, just below the bar, kept inside the monitor work area.
/// Used on first open and again whenever live rows change the panel height.
unsafe fn panel_position(app: &App, width: i32, height: i32) -> (i32, i32) {
    unsafe {
        let dpi = app.dpi;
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
        (x, y)
    }
}

/// Open the downloads panel when a download starts. If the panel is already
/// open its rows and height update in place, so a burst of downloads leaves
/// one live bubble instead of closing and reopening it.
pub(super) unsafe fn open_for_download(app: &mut App) {
    unsafe {
        if app.downloads_panel.is_some() {
            refresh(app);
        } else {
            show(app);
        }
    }
}

/// Open the downloads panel under the toolbar download button.
pub(super) unsafe fn show(app: &mut App) {
    unsafe {
        close(app, false);
        super::context_menu::close(app, false);
        super::menu::close(app, false);
        if app.downloads.is_empty() || !register_class() {
            return;
        }
        let dpi = app.dpi;
        let width = sc(dpi, PANEL_W);
        let content = content_for(app, width);
        let height = content.height;
        let (x, y) = panel_position(app, width, height);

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
        sync_download_timer(app);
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
        sync_download_timer(app);
    }
}

/// Update an open panel after a download starts, progresses or changes state.
/// Rows swap in place; when the height changes, the window is resized and
/// re-anchored under the toolbar button without dropping focus or hover.
pub(super) unsafe fn refresh(app: &mut App) {
    let Some(existing) = app.downloads_panel.as_ref() else {
        return;
    };
    if app.downloads.is_empty() {
        unsafe { close(app, false) };
        return;
    }
    let width = existing.width;
    let hwnd = existing.hwnd;
    let dpi = existing.dpi;
    let old_height = existing.height;
    let content = content_for(app, width);
    let new_height = content.height;
    if let Some(panel) = app.downloads_panel.as_mut() {
        panel.rows = content.rows;
        panel.hits = content.hits;
        panel.show_all = content.show_all;
        panel.folder_btn = content.folder_btn;
        panel.clear_btn = content.clear_btn;
        panel.height = new_height;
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
    if new_height != old_height {
        let (x, y) = unsafe { panel_position(app, width, new_height) };
        unsafe {
            round_popup(hwnd, width, new_height, sc(dpi, RADIUS));
            // Keep the foreground and z-order the panel already has, so focus
            // stays on a Pause/Resume pill and mouse capture is not disturbed.
            SetWindowPos(
                hwnd,
                ptr::null_mut(),
                x,
                y,
                width,
                new_height,
                0x0004 | 0x0010,
            );
        }
    }
    unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
}

unsafe fn activate(app: &mut App, action: Action) {
    unsafe {
        let keep_open = action.keeps_panel_open();
        if keep_open {
            // Keep the panel open. Refresh after the command drops the hovered
            // pill if the row switched from Pause to Resume (or back).
            if let Some(panel) = app.downloads_panel.as_mut() {
                panel.pressed = None;
            }
        } else {
            close(app, true);
        }
        let id = action.id();
        let code = match action {
            Action::Open(_) => DL_PANEL_OPEN,
            Action::ShowAll => DL_PANEL_SHOW_ALL,
            Action::Folder => DL_PANEL_FOLDER,
            Action::Clear => DL_PANEL_CLEAR,
            Action::Pause(_) => DL_PANEL_PAUSE,
            Action::Resume(_) => DL_PANEL_RESUME,
            Action::Cancel(_) => DL_PANEL_CANCEL,
            Action::Reveal(_) => DL_PANEL_REVEAL,
            Action::Dismiss(_) => DL_PANEL_DISMISS,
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
        let edge = sc(panel.dpi, 10);

        // Header: small accent icon, title, and the Show all pill.
        let old_font = SelectObject(dc, app.font_ui as *mut c_void);
        let mark = sc(panel.dpi, 15);
        let mark_rect = RECT {
            left: pad + sc(panel.dpi, 3),
            top: pad + (header_h - mark) / 2,
            right: pad + sc(panel.dpi, 3) + mark,
            bottom: pad + (header_h - mark) / 2 + mark,
        };
        icons::draw(dc, Icon::Download, &mark_rect, ACCENT);
        let title_left = mark_rect.right + sc(panel.dpi, 7);
        let mut title_rect = RECT {
            left: title_left,
            top: pad,
            right: panel.show_all.left - sc(panel.dpi, 6),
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
                (panel.show_all.bottom - panel.show_all.top) / 2,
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
            let entry = &row.info.entry;
            let primary = primary_action(entry);
            let row_hot = primary.is_some() && panel.hover == primary;
            if row_hot {
                fill_rounded_or(
                    dc,
                    &row.rect,
                    if panel.pressed == primary {
                        BUTTON_PRESS
                    } else {
                        ACTIVE_TAB
                    },
                    app.brush_tab,
                    row_radius,
                );
            }
            let icon_top = row.rect.top + sc(panel.dpi, 8);
            let icon_left = row.rect.left + sc(panel.dpi, 8);
            let icon_rect = RECT {
                left: icon_left,
                top: icon_top,
                right: icon_left + icon_box,
                bottom: icon_top + icon_box,
            };
            fill_rounded_or(
                dc,
                &icon_rect,
                if entry.active { ACCENT_SOFT } else { BUTTON_BG },
                if entry.active {
                    app.brush_tab
                } else {
                    app.brush_button
                },
                icon_box / 2,
            );
            let glyph = sc(panel.dpi, 15);
            let glyph_rect = RECT {
                left: icon_rect.left + (icon_box - glyph) / 2,
                top: icon_rect.top + (icon_box - glyph) / 2,
                right: icon_rect.left + (icon_box - glyph) / 2 + glyph,
                bottom: icon_rect.top + (icon_box - glyph) / 2 + glyph,
            };
            let glyph_color = if entry.active {
                if entry.paused {
                    TEXT_DIM
                } else {
                    ACCENT
                }
            } else if entry.interrupted {
                WARN
            } else {
                ICON_TEXT
            };
            let now = row.info.now;
            icons::draw(
                dc,
                if entry.interrupted { Icon::Close } else { Icon::Download },
                &glyph_rect,
                glyph_color,
            );
            let text_left = icon_rect.right + sc(panel.dpi, 10);
            let text_right = row.rect.right - edge;
            let name_right = row
                .pills
                .first()
                .map(|(_, rect)| rect.left - sc(panel.dpi, 8))
                .unwrap_or(text_right)
                .max(text_left + sc(panel.dpi, 40));
            let mut name_rect = RECT {
                left: text_left,
                top: row.rect.top + sc(panel.dpi, 5),
                right: name_right,
                bottom: row.rect.top + sc(panel.dpi, 27),
            };
            SetTextColor(dc, if row_hot { TEXT } else { ICON_TEXT });
            let name = wide(&entry.name);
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
                top: row.rect.top + sc(panel.dpi, 25),
                right: text_right,
                bottom: row.rect.top + sc(panel.dpi, 46),
            };
            SetTextColor(
                dc,
                if entry.active && !entry.paused {
                    ACCENT
                } else if entry.interrupted {
                    WARN
                } else {
                    TEXT_DIM
                },
            );
            let status = wide(&download_status_short(entry, now));
            DrawTextW(
                dc,
                status.as_ptr(),
                -1,
                &mut status_rect,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
            SelectObject(dc, app.font_ui as *mut c_void);

            // Is this row's Pill hot / pressed?
            for ((action, pill_rect), pill) in row.pills.iter().zip(row_pills(entry).iter()) {
                let pill_hot = panel.hover == Some(*action);
                let fill = if panel.pressed == Some(*action) {
                    BUTTON_PRESS
                } else if pill_hot {
                    BUTTON_HOT
                } else if pill.primary {
                    ACCENT_SOFT
                } else {
                    BUTTON_BG
                };
                fill_rounded_or(
                    dc,
                    pill_rect,
                    fill,
                    app.brush_button,
                    (pill_rect.bottom - pill_rect.top) / 2,
                );
                SelectObject(dc, app.font_small as *mut c_void);
                let mut label_rect = *pill_rect;
                SetTextColor(
                    dc,
                    if pill_hot {
                        TEXT
                    } else if pill.primary {
                        ACCENT
                    } else {
                        ICON_TEXT
                    },
                );
                let label = wide(pill.label);
                DrawTextW(
                    dc,
                    label.as_ptr(),
                    -1,
                    &mut label_rect,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                SelectObject(dc, app.font_ui as *mut c_void);
            }

            // Real progress track; completed rows state their size in text and
            // need no bar, and canceled rows have no bytes to show.
            if entry.active || (entry.interrupted && entry.received > 0) {
                let bar_h = sc(panel.dpi, 3).max(2);
                let track = RECT {
                    left: text_left,
                    top: row.rect.top + sc(panel.dpi, 50),
                    right: text_right,
                    bottom: row.rect.top + sc(panel.dpi, 50) + bar_h,
                };
                let percent = entry.percent().map(|pct| pct as f32 / 100.0);
                paint_download_bar(
                    dc,
                    &track,
                    percent,
                    entry.active,
                    entry.paused,
                    entry.interrupted,
                    now,
                    app.brush_button,
                );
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
                BUTTON_PRESS
            } else if hot {
                BUTTON_HOT
            } else {
                BUTTON_BG
            };
            fill_rounded_or(dc, &rect, fill, app.brush_button, btn_h / 2);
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
                    VK_TAB => {
                        if let Some(panel) = app.downloads_panel.as_mut() {
                            let count = panel.hits.len();
                            if count > 0 {
                                let forward = (GetKeyState(VK_SHIFT) as u16 & 0x8000) == 0;
                                let position = panel.hover.and_then(|hover| {
                                    panel.hits.iter().position(|(action, _)| *action == hover)
                                });
                                let hover = match position {
                                    Some(position) if forward => {
                                        Some(panel.hits[(position + 1) % count].0)
                                    }
                                    Some(position) => {
                                        Some(panel.hits[(position + count - 1) % count].0)
                                    }
                                    None if forward => Some(panel.hits[0].0),
                                    None => Some(panel.hits[count - 1].0),
                                };
                                if panel.hover != hover {
                                    panel.hover = hover;
                                    InvalidateRect(hwnd, ptr::null(), 0);
                                }
                            }
                        }
                    }
                    VK_DOWN | VK_UP | VK_LEFT | VK_RIGHT => {
                        if let Some(panel) = app.downloads_panel.as_mut() {
                            let forward = matches!(w as i32, VK_DOWN | VK_RIGHT);
                            let count = panel.hits.len();
                            let hover = if count == 0 {
                                None
                            } else {
                                match panel.hover.and_then(|hover| {
                                    panel.hits.iter().position(|(action, _)| *action == hover)
                                }) {
                                    Some(position) if forward => {
                                        Some(panel.hits[(position + 1) % count].0)
                                    }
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
                    VK_RETURN => {
                        match app.downloads_panel.as_ref().and_then(|panel| panel.hover) {
                            Some(action) => activate(app, action),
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

    fn row(id: usize, active: bool, paused: bool, interrupted: bool, can_resume: bool, checked: bool) -> RowInfo {
        let mut entry = DownloadEntry::new(
            id,
            format!("file-{id}.bin"),
            format!("C:\\downloads\\file-{id}.bin"),
            0,
            active,
            pending_time(),
        );
        entry.paused = paused;
        entry.interrupted = interrupted;
        entry.can_resume = can_resume;
        entry.checked = checked;
        if !active {
            entry.received = 4 * 1024 * 1024;
            entry.total = 4 * 1024 * 1024;
        }
        RowInfo {
            entry,
            now: pending_time() + 1_000,
        }
    }

    fn pending_time() -> u64 {
        10_000
    }

    #[test]
    fn downloads_panel_rows_and_actions_hit_test() {
        let width = PANEL_W;
        let rows = vec![
            row(4, false, false, false, false, false),
            row(3, false, false, true, false, false),
            row(2, true, false, false, false, false),
            row(1, true, true, false, false, false),
        ];
        let content = layout(width, 96, &rows);
        assert_eq!(content.rows.len(), 4);
        assert!(content.height > HEADER_H + ROW_H * 4);
        // Finished row: row click opens, pills are Open and Show in folder.
        let done = &content.rows[0].rect;
        let done_center = ((done.left + done.right) / 2, (done.top + done.bottom) / 2);
        assert!(content
            .hits
            .iter()
            .any(|(action, rect)| *action == Action::Open(4) && inside(rect, done_center.0, done_center.1)));
        assert!(content.hits.iter().any(|(action, _)| *action == Action::Reveal(4)));
        // Active row: pause and cancel pills, no row-wide Open hit.
        let active = &content.rows[2].rect;
        let active_center = ((active.left + active.right) / 2, (active.top + active.bottom) / 2);
        assert!(content
            .hits
            .iter()
            .any(|(action, _)| *action == Action::Pause(2)));
        assert!(content
            .hits
            .iter()
            .any(|(action, _)| *action == Action::Cancel(2)));
        assert!(content
            .hits
            .iter()
            .all(|(action, rect)| *action != Action::Open(2) || !inside(rect, active_center.0, active_center.1)));
        // Paused row shows Resume, not Pause.
        assert!(content.hits.iter().any(|(action, _)| *action == Action::Resume(1)));
        assert!(content.hits.iter().all(|(action, _)| *action != Action::Pause(1)));
        // Interrupted non-resumable row shows Dismiss.
        assert!(content
            .hits
            .iter()
            .any(|(action, _)| *action == Action::Dismiss(3)));
        // Every hit area stays inside the panel and pills do not overlap.
        for (action, rect) in &content.hits {
            assert!(
                rect.left >= 0 && rect.top >= 0 && rect.right <= width && rect.bottom <= content.height,
                "{action:?} outside panel"
            );
        }
        for row in &content.rows {
            for (index, (_, a)) in row.pills.iter().enumerate() {
                for (_, b) in row.pills.iter().skip(index + 1) {
                    assert!(a.right <= b.left || a.top >= b.bottom || a.bottom <= b.top);
                }
            }
        }
        assert!(content.hits.iter().any(|(action, _)| *action == Action::Folder));
        assert!(content.hits.iter().any(|(action, _)| *action == Action::Clear));
        assert!(content.hits.iter().any(|(action, _)| *action == Action::ShowAll));
        assert!(content.clear_btn.right <= width - PAD);
        assert_eq!(
            content.hits.iter().filter(|(action, _)| matches!(action, Action::Open(4) | Action::Pause(2) | Action::Resume(1))).count() >= 1,
            true
        );
    }

    #[test]
    fn downloads_panel_primary_actions_and_labels() {
        let finished = row(1, false, false, false, false, false).entry;
        assert_eq!(primary_action(&finished), Some(Action::Open(1)));
        let active = row(2, true, false, false, false, false).entry;
        assert_eq!(primary_action(&active), None);
        let mut resumable = row(3, false, false, true, true, false);
        resumable.entry.can_resume = true;
        assert_eq!(primary_action(&resumable.entry), Some(Action::Resume(3)));
        let canceled = row(4, false, false, true, false, false).entry;
        assert_eq!(primary_action(&canceled), None);
        assert!(row_pills(&finished).iter().any(|pill| pill.action == Action::Open(1)));
        assert!(row_pills(&active).iter().any(|pill| pill.action == Action::Pause(2)));
        assert!(row_pills(&canceled).iter().any(|pill| pill.action == Action::Dismiss(4)));
    }

    #[test]
    fn downloads_panel_status_labels_and_dpi_scale() {
        let mut active = row(1, true, false, false, false, false);
        active.entry.total = 10_000_000;
        active.entry.received = 2_500_000;
        active.entry.speed_bps = 2_000_000.0;
        active.entry.progress_at = active.now;
        active.entry.sample_at = active.now;
        let text = download_status_short(&active.entry, active.now);
        assert!(text.contains("25%"), "{text}");
        assert!(text.contains("MB/s"), "{text}");
        assert!(text.contains("s left"), "{text}");
        let mut paused = row(2, true, true, false, false, false);
        paused.entry.total = 4_000_000;
        paused.entry.received = 2_000_000;
        let text = download_status_short(&paused.entry, paused.now);
        assert!(text.starts_with("Paused"), "{text}");
        assert!(text.contains("50%"), "{text}");
        let done = row(3, false, false, false, false, false).entry;
        assert!(download_status_short(&done, 0).starts_with("Done"));
        let mut interrupted = row(4, false, false, true, false, false);
        interrupted.entry.interrupt_reason = 13;
        assert_eq!(download_status_short(&interrupted.entry, interrupted.now), "Network timeout · 4.0 MB");
        interrupted.entry.interrupt_reason = 26;
        assert_eq!(download_status_short(&interrupted.entry, interrupted.now), "Canceled");
        let normal = layout(PANEL_W, 96, &[row(1, false, false, false, false, false)]);
        let big = layout(sc(144, PANEL_W), 144, &[row(1, false, false, false, false, false)]);
        assert!(big.height > normal.height);
        assert!(big.folder_btn.right > normal.folder_btn.right);
        assert_eq!(normal.folder_btn.left, PAD);
        assert_eq!((normal.folder_btn.left + normal.folder_btn.right) / 2, 58);
        assert_eq!((normal.clear_btn.left + normal.clear_btn.right) / 2, 155);
        assert_eq!(normal.folder_btn.top + (normal.folder_btn.bottom - normal.folder_btn.top) / 2, 126);
        assert_eq!((normal.show_all.left + normal.show_all.right) / 2, 342);
        assert_eq!((normal.show_all.top + normal.show_all.bottom) / 2, 28);
        assert_eq!(normal.height, 156);
    }
}
