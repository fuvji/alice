//! Downloads panel: the one downloads surface in Alice. It is a compact
//! Chromium-style bubble under the toolbar button, owned by the app and
//! painted like the main menu: newest downloads first with live progress,
//! speed, ETA and size, round icon buttons per row (Pause/Resume, Cancel,
//! Open, Show in folder and the row menu) and footer actions for the folder
//! and list. Right-clicking a row or pressing its round menu button opens the
//! Helium-style download menu (Open when done, Always open files of this type,
//! Pause/Resume, Show in folder, Copy link, Cancel, Remove from list). The
//! header expands the list to all recent rows with wheel scrolling, and an
//! empty list shows "No downloads yet" with Open folder. Hover and keyboard
//! selection work; a click outside, Escape, Alt+F4 or a focus change closes
//! it. Actions post back to the main window so they never run inside the
//! popup procedure.

use std::mem;
use std::ptr;

use super::*;

const PANEL_W: i32 = 384;
const PAD: i32 = 10;
const HEADER_H: i32 = 36;
const ROW_H: i32 = 60;
const FOOTER_H: i32 = 40;
const EMPTY_H: i32 = 60;
const RADIUS: i32 = 18;
const ROW_RADIUS: i32 = 16;
const MAX_ROWS: usize = 4;
const MAX_EXPANDED: usize = 8;
const ICON_BOX: i32 = 28;
const BTN_H: i32 = 28;
const BTN_W: i32 = 26;
const BTN_TOP: i32 = 6;
const ROW_BTN_EDGE: i32 = 8;
const BTN_GAP: i32 = 4;
const BTN_GLYPH: i32 = 14;
const BTN_FOLDER_W: i32 = 96;
const BTN_CLEAR_W: i32 = 82;
const BTN_GAP_FOOTER: i32 = 8;
const SHOW_W: i32 = 68;
const SHOW_H: i32 = 22;

const LINK_ALL: &str = "Show all";
const LINK_LESS: &str = "Show less";

/// Draw a thin rounded progress track with real progress for one downloads
/// row. An active transfer with no total gets a moving segment (never a frozen
/// fixed fill); paused fills turn neutral and failed fills turn warm. This is
/// the only downloads progress drawing left: the toolbar has no strip.
unsafe fn paint_row_progress(
    dc: HDC,
    track: &RECT,
    percent: Option<f32>,
    active: bool,
    paused: bool,
    failed: bool,
    now: u64,
    track_brush: HBRUSH,
) {
    let height = (track.bottom - track.top).max(2);
    let radius = (height / 2).max(1);
    if !icons::fill_round_aa(dc, track, BUTTON_BG, radius as f32) {
        fill_round(dc, track, track_brush, radius);
    }
    let span = track.right - track.left;
    if span <= 2 {
        return;
    }
    let color = if failed {
        WARN
    } else if paused {
        TEXT_DIM
    } else {
        ACCENT
    };
    let fill_rect = if let Some(progress) = percent {
        let frac = progress.clamp(0.0, 1.0);
        let width = if failed {
            (span as f32 * frac) as i32
        } else {
            (span as f32 * frac).max(if frac > 0.0 { 1.0 } else { 0.0 }) as i32
        };
        if width <= 0 {
            None
        } else {
            Some(RECT {
                left: track.left,
                top: track.top,
                right: track.left + width.min(span),
                bottom: track.bottom,
            })
        }
    } else if active && !paused {
        let phase = (now % 1400) as f32 / 1400.0;
        let bounce = 1.0 - (2.0 * phase - 1.0).abs();
        let segment = ((span as f32) * 0.32).max(4.0).min(span as f32);
        let travel = (span as f32 - segment).max(0.0);
        let left = track.left + (travel * bounce) as i32;
        Some(RECT {
            left,
            top: track.top,
            right: left + segment as i32,
            bottom: track.bottom,
        })
    } else {
        None
    };
    if let Some(rect) = fill_rect {
        if !icons::fill_round_aa(dc, &rect, color, radius as f32) {
            let brush = unsafe { CreateSolidBrush(color) };
            fill_round(dc, &rect, brush, radius);
            unsafe {
                DeleteObject(brush as *mut c_void);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Action {
    Open(usize),
    Pause(usize),
    Resume(usize),
    Cancel(usize),
    Reveal(usize),
    More(usize),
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
            | Action::More(id) => id,
            Action::ShowAll | Action::Folder | Action::Clear => 0,
        }
    }

    /// Pause, Resume, Cancel and Clear list keep the panel open (Clear leaves
    /// it in its empty state); Open, Show in folder and Open folder close the
    /// popup first and run in the main window. Show all and the row menu are
    /// handled inside the panel window.
    fn keeps_panel_open(self) -> bool {
        matches!(
            self,
            Action::Pause(_) | Action::Resume(_) | Action::Cancel(_) | Action::Clear
        )
    }
}

#[derive(Clone)]
pub(super) struct RowInfo {
    pub(super) entry: DownloadEntry,
    now: u64,
}

#[derive(Clone, Copy)]
struct RowButton {
    action: Action,
    icon: Icon,
    primary: bool,
}

pub(super) struct PanelRow {
    info: RowInfo,
    rect: RECT,
    // (action, glyph, primary, rect), frozen at layout so paint never
    // re-derives buttons (or stats the file) per frame.
    buttons: Vec<(Action, Icon, bool, RECT)>,
}

/// One popup layout at a given width and DPI. Pure data, so unit tests can
/// build it without a window.
struct PanelContent {
    rows: Vec<PanelRow>,
    hits: Vec<(Action, RECT)>,
    show_all: RECT,
    folder_btn: RECT,
    clear_btn: RECT,
    scrollbar: Option<(RECT, RECT)>,
    height: i32,
    expanded: bool,
    scroll: usize,
    max_scroll: usize,
}

pub(super) struct DownloadsPanel {
    hwnd: HWND,
    rows: Vec<PanelRow>,
    hits: Vec<(Action, RECT)>,
    show_all: RECT,
    folder_btn: RECT,
    clear_btn: RECT,
    scrollbar: Option<(RECT, RECT)>,
    hover: Option<Action>,
    pressed: Option<Action>,
    width: i32,
    height: i32,
    dpi: u32,
    expanded: bool,
    scroll: usize,
    max_scroll: usize,
}

impl DownloadsPanel {
    fn hit_at(&self, x: i32, y: i32) -> Option<Action> {
        self.hits
            .iter()
            .find(|(_, rect)| inside(rect, x, y))
            .map(|(action, _)| *action)
    }

    fn radius(&self) -> i32 {
        sc(self.dpi, RADIUS)
    }

    /// The panel window, used by the row menu to hand focus back.
    pub(super) fn window(&self) -> HWND {
        self.hwnd
    }

    /// Row entry id under a panel client point, if any.
    fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        self.rows
            .iter()
            .find(|row| inside(&row.rect, x, y))
            .map(|row| row.info.entry.id)
    }

    fn apply(&mut self, content: PanelContent) {
        self.rows = content.rows;
        self.hits = content.hits;
        self.show_all = content.show_all;
        self.folder_btn = content.folder_btn;
        self.clear_btn = content.clear_btn;
        self.scrollbar = content.scrollbar;
        self.height = content.height;
        self.expanded = content.expanded;
        self.scroll = content.scroll;
        self.max_scroll = content.max_scroll;
        if let Some(hover) = self.hover {
            if !self.hits.iter().any(|(action, _)| *action == hover) {
                self.hover = None;
            }
        }
        if let Some(pressed) = self.pressed {
            if !self.hits.iter().any(|(action, _)| *action == pressed) {
                self.pressed = None;
            }
        }
    }
}

/// The action a click anywhere on the row (outside its buttons) runs.
fn primary_action(entry: &DownloadEntry) -> Option<Action> {
    if entry.active {
        None
    } else if entry.interrupted {
        if entry.can_resume && entry.operation != 0 {
            Some(Action::Resume(entry.id))
        } else {
            None
        }
    } else {
        Some(Action::Open(entry.id))
    }
}

/// Round icon buttons on the title line, left to right. Labels live in the
/// row menu and in the log; the panel itself stays glyph-only and compact.
fn row_buttons(entry: &DownloadEntry) -> Vec<RowButton> {
    let id = entry.id;
    let more = RowButton {
        action: Action::More(id),
        icon: Icon::More,
        primary: false,
    };
    if entry.active {
        let main = if entry.paused {
            RowButton {
                action: Action::Resume(id),
                icon: Icon::Play,
                primary: true,
            }
        } else {
            RowButton {
                action: Action::Pause(id),
                icon: Icon::Pause,
                primary: true,
            }
        };
        vec![
            main,
            RowButton {
                action: Action::Cancel(id),
                icon: Icon::Close,
                primary: false,
            },
            more,
        ]
    } else if entry.interrupted {
        let mut buttons = Vec::new();
        if entry.can_resume && entry.operation != 0 {
            buttons.push(RowButton {
                action: Action::Resume(id),
                icon: Icon::Play,
                primary: true,
            });
        } else if std::path::Path::new(&entry.path).is_file() {
            buttons.push(RowButton {
                action: Action::Reveal(id),
                icon: Icon::Folder,
                primary: false,
            });
        }
        buttons.push(more);
        buttons
    } else {
        vec![
            RowButton {
                action: Action::Open(id),
                icon: Icon::Open,
                primary: !entry.checked,
            },
            RowButton {
                action: Action::Reveal(id),
                icon: Icon::Folder,
                primary: false,
            },
            more,
        ]
    }
}

fn empty_rect() -> RECT {
    RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    }
}

/// Visible rows (newest first) for the collapsed or expanded panel and the
/// largest valid scroll offset. Collapsed shows the newest four rows and
/// never scrolls; expanded shows up to eight and scrolls through the rest.
fn visible_rows(
    downloads: &[DownloadEntry],
    expanded: bool,
    scroll: usize,
    now: u64,
) -> (Vec<RowInfo>, usize) {
    let capacity = if expanded { MAX_EXPANDED } else { MAX_ROWS };
    let total = downloads.len();
    let max_scroll = if expanded {
        total.saturating_sub(capacity)
    } else {
        0
    };
    let scroll = scroll.min(max_scroll);
    let rows = downloads
        .iter()
        .rev()
        .skip(scroll)
        .take(capacity)
        .map(|entry| RowInfo {
            entry: entry.clone(),
            now,
        })
        .collect();
    (rows, max_scroll)
}

/// Lay the panel out at `width` for the visible rows. The panel also opens
/// with no rows at all: the body then shows the empty state and the footer
/// keeps Open folder.
fn layout(
    width: i32,
    dpi: u32,
    rows: &[RowInfo],
    expanded: bool,
    scroll: usize,
    max_scroll: usize,
    total: usize,
) -> PanelContent {
    let pad = sc(dpi, PAD);
    let header = sc(dpi, HEADER_H);
    let row_h = sc(dpi, ROW_H);
    let footer = sc(dpi, FOOTER_H);
    let btn_h = sc(dpi, BTN_H);
    let btn_w = sc(dpi, BTN_W);
    let btn_gap = sc(dpi, BTN_GAP);
    let btn_top = sc(dpi, BTN_TOP);
    let edge = sc(dpi, ROW_BTN_EDGE);
    let show_w = sc(dpi, SHOW_W);
    let show_h = sc(dpi, SHOW_H);
    let link_shown = expanded || total > MAX_ROWS;
    let show_all = if link_shown {
        RECT {
            left: width - pad - show_w,
            top: pad + (header - show_h) / 2,
            right: width - pad,
            bottom: pad + (header - show_h) / 2 + show_h,
        }
    } else {
        empty_rect()
    };
    let mut content = PanelContent {
        rows: Vec::new(),
        hits: Vec::new(),
        show_all,
        folder_btn: empty_rect(),
        clear_btn: empty_rect(),
        scrollbar: None,
        height: 0,
        expanded,
        scroll,
        max_scroll,
    };
    let mut top = pad + header;
    if rows.is_empty() {
        top += sc(dpi, EMPTY_H);
    }
    for row in rows {
        let rect = RECT {
            left: pad,
            top,
            right: width - pad,
            bottom: top + row_h,
        };
        // Icon buttons sit on the title line, right aligned; status and
        // progress run underneath across the full text width.
        let buttons = row_buttons(&row.entry);
        let button_top = top + btn_top;
        let mut button_rects = Vec::with_capacity(buttons.len());
        let mut x = rect.right - edge;
        for button in buttons.iter().rev() {
            let button_rect = RECT {
                left: x - btn_w,
                top: button_top,
                right: x,
                bottom: button_top + btn_w,
            };
            button_rects.push((button.action, button.icon, button.primary, button_rect));
            content.hits.push((button.action, button_rect));
            x -= btn_w + btn_gap;
        }
        button_rects.reverse();
        if let Some(action) = primary_action(&row.entry) {
            content.hits.push((action, rect));
        }
        content.rows.push(PanelRow {
            info: row.clone(),
            rect,
            buttons: button_rects,
        });
        top += row_h;
    }
    if max_scroll > 0 && !rows.is_empty() {
        let track_w = sc(dpi, 4).max(3);
        let track = RECT {
            left: width - pad + sc(dpi, 2),
            top: pad + header + sc(dpi, 6),
            right: width - pad + sc(dpi, 2) + track_w,
            bottom: top - sc(dpi, 6),
        };
        let track_h = (track.bottom - track.top).max(1);
        let thumb_h = ((track_h as usize * rows.len()) / (rows.len() + max_scroll))
            .max(sc(dpi, 22) as usize)
            .min(track_h as usize) as i32;
        let travel = (track_h - thumb_h).max(0);
        let thumb_top = track.top
            + if max_scroll > 0 {
                (travel as usize * scroll.min(max_scroll)) / max_scroll
            } else {
                0
            } as i32;
        let thumb = RECT {
            left: track.left,
            top: thumb_top,
            right: track.right,
            bottom: thumb_top + thumb_h,
        };
        content.scrollbar = Some((track, thumb));
    }
    let btn_top_y = top + (footer - btn_h) / 2;
    content.folder_btn = RECT {
        left: pad,
        top: btn_top_y,
        right: pad + sc(dpi, BTN_FOLDER_W),
        bottom: btn_top_y + btn_h,
    };
    content.hits.push((Action::Folder, content.folder_btn));
    if total > 0 {
        content.clear_btn = RECT {
            left: content.folder_btn.right + sc(dpi, BTN_GAP_FOOTER),
            top: btn_top_y,
            right: content.folder_btn.right + sc(dpi, BTN_GAP_FOOTER) + sc(dpi, BTN_CLEAR_W),
            bottom: btn_top_y + btn_h,
        };
        content.hits.push((Action::Clear, content.clear_btn));
    }
    if link_shown {
        content.hits.push((Action::ShowAll, show_all));
    }
    content.height = top + footer + pad;
    content
}

fn content_for(app: &App, width: i32, expanded: bool, scroll: usize) -> PanelContent {
    let now = unsafe { GetTickCount64() };
    let (rows, max_scroll) = visible_rows(&app.downloads, expanded, scroll, now);
    let scroll = scroll.min(max_scroll);
    layout(
        width,
        app.dpi,
        &rows,
        expanded,
        scroll,
        max_scroll,
        app.downloads.len(),
    )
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
/// download button (or the menu button when the download button is hidden),
/// just below the bar, kept inside the monitor work area. Used on first open
/// and again whenever the panel height changes.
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

/// Resize an open panel in place and keep it anchored under the toolbar
/// button, without disturbing foreground, z-order or mouse capture.
unsafe fn resize_panel(app: &App, hwnd: HWND, width: i32, height: i32, dpi: u32) {
    let (x, y) = unsafe { panel_position(app, width, height) };
    unsafe {
        round_popup(hwnd, width, height, sc(dpi, RADIUS));
        SetWindowPos(hwnd, ptr::null_mut(), x, y, width, height, 0x0004 | 0x0010);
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

/// Open the downloads panel under the toolbar download button. The panel is
/// the only downloads UI, so it opens with zero entries too.
pub(super) unsafe fn show(app: &mut App) {
    unsafe {
        close(app, false);
        super::context_menu::close(app, false);
        super::menu::close(app, false);
        if !register_class() {
            return;
        }
        let dpi = app.dpi;
        let width = sc(dpi, PANEL_W);
        let content = content_for(app, width, false, 0);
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
        let mut panel = DownloadsPanel {
            hwnd,
            rows: Vec::new(),
            hits: Vec::new(),
            show_all: empty_rect(),
            folder_btn: empty_rect(),
            clear_btn: empty_rect(),
            scrollbar: None,
            hover: None,
            pressed: None,
            width,
            height,
            dpi,
            expanded: false,
            scroll: 0,
            max_scroll: 0,
        };
        panel.apply(content);
        app.downloads_panel = Some(panel);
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
/// re-anchored without dropping focus or hover. An empty list keeps the panel
/// open and shows its empty state.
pub(super) unsafe fn refresh(app: &mut App) {
    let Some(existing) = app.downloads_panel.as_ref() else {
        return;
    };
    let (width, hwnd, dpi, old_height, expanded, scroll) = (
        existing.width,
        existing.hwnd,
        existing.dpi,
        existing.height,
        existing.expanded,
        existing.scroll,
    );
    let content = content_for(app, width, expanded, scroll);
    let new_height = content.height;
    if let Some(panel) = app.downloads_panel.as_mut() {
        panel.apply(content);
    }
    if new_height != old_height {
        unsafe { resize_panel(app, hwnd, width, new_height, dpi) };
    }
    unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
}

/// Expand or collapse the list between the newest four rows and up to eight
/// recent rows with wheel scrolling for the rest.
unsafe fn toggle_expanded(app: &mut App) {
    let Some(panel) = app.downloads_panel.as_ref() else {
        return;
    };
    let (hwnd, width, dpi, old_height, expand) =
        (panel.hwnd, panel.width, panel.dpi, panel.height, !panel.expanded);
    let content = content_for(app, width, expand, 0);
    let new_height = content.height;
    if let Some(panel) = app.downloads_panel.as_mut() {
        panel.apply(content);
        panel.hover = None;
        panel.pressed = None;
    }
    if new_height != old_height {
        unsafe { resize_panel(app, hwnd, width, new_height, dpi) };
    }
    unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
    log(&format!(
        "downloads panel · {} · {} entries",
        if expand { "expanded" } else { "collapsed" },
        app.downloads.len()
    ));
}

/// Move the expanded list by `lines` rows (negative scrolls toward newer).
unsafe fn scroll_panel(app: &mut App, lines: i32) {
    let Some(panel) = app.downloads_panel.as_ref() else {
        return;
    };
    if panel.max_scroll == 0 {
        return;
    }
    let (hwnd, width, scroll, max_scroll) =
        (panel.hwnd, panel.width, panel.scroll, panel.max_scroll);
    let next = (scroll as i32 + lines).clamp(0, max_scroll as i32) as usize;
    if next == scroll {
        return;
    }
    let content = content_for(app, width, true, next);
    if let Some(panel) = app.downloads_panel.as_mut() {
        panel.apply(content);
        panel.hover = None;
        panel.pressed = None;
    }
    unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
}

/// Open the per-download menu for the row `id` at a screen point.
unsafe fn open_download_menu(app: &mut App, id: usize, x: i32, y: i32) {
    let rows = download_menu_rows(app, id);
    if !rows.iter().any(|row| row.is_some()) {
        return;
    }
    if let Some(panel) = app.downloads_panel.as_mut() {
        panel.hover = None;
        panel.pressed = None;
        unsafe { InvalidateRect(panel.hwnd, ptr::null(), 0) };
    }
    unsafe {
        super::context_menu::show(app, context_menu::Target::Download(id), rows, x, y);
    }
    if app.context_menu.is_some() {
        let name = app
            .downloads
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.name.clone())
            .unwrap_or_default();
        log(&format!("download menu · shown · {name}"));
    }
}

unsafe fn activate(app: &mut App, action: Action, anchor: Option<(i32, i32)>) {
    unsafe {
        match action {
            Action::ShowAll => {
                toggle_expanded(app);
                return;
            }
            Action::More(id) => {
                let point = match anchor {
                    Some(point) => point,
                    None => {
                        let mut cursor = POINT { x: 0, y: 0 };
                        GetCursorPos(&mut cursor);
                        (cursor.x, cursor.y)
                    }
                };
                open_download_menu(app, id, point.0, point.1);
                return;
            }
            _ => {}
        }
        let keep_open = action.keeps_panel_open();
        if keep_open {
            // Keep the panel open. Refresh after the command drops the hovered
            // button if the row switched from Pause to Resume (or back).
            if let Some(panel) = app.downloads_panel.as_mut() {
                panel.pressed = None;
            }
        } else {
            close(app, true);
        }
        let id = action.id();
        let code = match action {
            Action::Open(_) => DL_PANEL_OPEN,
            Action::Folder => DL_PANEL_FOLDER,
            Action::Clear => DL_PANEL_CLEAR,
            Action::Pause(_) => DL_PANEL_PAUSE,
            Action::Resume(_) => DL_PANEL_RESUME,
            Action::Cancel(_) => DL_PANEL_CANCEL,
            Action::Reveal(_) => DL_PANEL_REVEAL,
            Action::ShowAll | Action::More(_) => return,
        };
        PostMessageW(app.hwnd, WM_APP_DOWNLOADS_PANEL, code, id as isize);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum DownloadMenuAction {
    OpenWhenDone,
    AlwaysOpen,
    Pause,
    Resume,
    Cancel,
    Reveal,
    CopyLink,
    Dismiss,
    Open,
}

/// Rows of the per-download menu, in Helium's order for each state.
fn download_menu_entries(
    entry: &DownloadEntry,
    open_types: &[String],
) -> Vec<(DownloadMenuAction, &'static str, Option<Icon>, bool, bool)> {
    // (action, label, icon, enabled, checked)
    let always_ext = download_extension(&entry.name);
    let always_on = always_ext
        .as_ref()
        .map_or(false, |ext| open_types.iter().any(|known| known == ext));
    let always_enabled = always_open_allowed(&entry.name);
    let has_file = std::path::Path::new(&entry.path).is_file();
    let has_link = !entry.uri.is_empty();
    let mut rows: Vec<(DownloadMenuAction, &'static str, Option<Icon>, bool, bool)> = Vec::new();
    if entry.active {
        rows.push((
            DownloadMenuAction::OpenWhenDone,
            "Open when done",
            None,
            true,
            entry.open_when_done,
        ));
        rows.push((
            DownloadMenuAction::AlwaysOpen,
            "Always open files of this type",
            None,
            always_enabled,
            always_on,
        ));
        if entry.paused {
            rows.push((
                DownloadMenuAction::Resume,
                "Resume",
                Some(Icon::Play),
                entry.operation != 0 || entry.can_resume,
                false,
            ));
        } else {
            rows.push((
                DownloadMenuAction::Pause,
                "Pause",
                Some(Icon::Pause),
                entry.operation != 0,
                false,
            ));
        }
        // Show in folder always works for a running transfer: it selects the
        // file being written, or opens the Downloads folder if it is gone.
        rows.push((
            DownloadMenuAction::Reveal,
            "Show in folder",
            Some(Icon::Folder),
            true,
            false,
        ));
        rows.push((
            DownloadMenuAction::CopyLink,
            "Copy link",
            Some(Icon::Globe),
            has_link,
            false,
        ));
        rows.push((
            DownloadMenuAction::Cancel,
            "Cancel",
            Some(Icon::Close),
            entry.operation != 0,
            false,
        ));
    } else if entry.interrupted {
        rows.push((
            DownloadMenuAction::Resume,
            "Resume",
            Some(Icon::Play),
            entry.can_resume && entry.operation != 0,
            false,
        ));
        rows.push((
            DownloadMenuAction::Reveal,
            "Show in folder",
            Some(Icon::Folder),
            has_file,
            false,
        ));
        rows.push((
            DownloadMenuAction::CopyLink,
            "Copy link",
            Some(Icon::Globe),
            has_link,
            false,
        ));
        rows.push((
            DownloadMenuAction::Dismiss,
            "Remove from list",
            Some(Icon::Close),
            true,
            false,
        ));
    } else {
        rows.push((
            DownloadMenuAction::Open,
            "Open",
            Some(Icon::Open),
            true,
            false,
        ));
        rows.push((
            DownloadMenuAction::AlwaysOpen,
            "Always open files of this type",
            None,
            always_enabled,
            always_on,
        ));
        rows.push((
            DownloadMenuAction::Reveal,
            "Show in folder",
            Some(Icon::Folder),
            true,
            false,
        ));
        rows.push((
            DownloadMenuAction::CopyLink,
            "Copy link",
            Some(Icon::Globe),
            has_link,
            false,
        ));
        rows.push((
            DownloadMenuAction::Dismiss,
            "Remove from list",
            Some(Icon::Close),
            true,
            false,
        ));
    }
    rows
}

fn menu_item(
    id: usize,
    label: &str,
    icon: Option<Icon>,
    enabled: bool,
    checked: bool,
    has_icons: bool,
) -> Option<context_menu::Item> {
    let mut row = context_menu::item(id, label);
    row.icon = if checked {
        Some(Icon::Check)
    } else if has_icons {
        icon
    } else {
        None
    };
    row.enabled = enabled;
    Some(row)
}

/// Build the context-menu rows for one download entry. Check items show a
/// check mark in the icon column when on; the menu keeps the icon column for
/// every row as soon as any row has an icon.
fn menu_rows_for(entry: &DownloadEntry, open_types: &[String]) -> Vec<Option<context_menu::Item>> {
    let entries = download_menu_entries(entry, open_types);
    let has_icons = entries.iter().any(|(_, _, icon, _, _)| icon.is_some());
    let mut rows: Vec<Option<context_menu::Item>> = Vec::new();
    // Separators group the rows like Helium's download bubble menu: check
    // rows first, then the transfer and folder actions, then Cancel / Remove.
    let mut previous_check = false;
    for (action, label, icon, enabled, checked) in entries {
        let id = match action {
            DownloadMenuAction::OpenWhenDone => context_menu::CMD_DL_OPEN_WHEN_DONE,
            DownloadMenuAction::AlwaysOpen => context_menu::CMD_DL_ALWAYS_OPEN,
            DownloadMenuAction::Pause => context_menu::CMD_DL_PAUSE,
            DownloadMenuAction::Resume => context_menu::CMD_DL_RESUME,
            DownloadMenuAction::Cancel => context_menu::CMD_DL_CANCEL,
            DownloadMenuAction::Reveal => context_menu::CMD_DL_REVEAL,
            DownloadMenuAction::CopyLink => context_menu::CMD_DL_COPY_LINK,
            DownloadMenuAction::Dismiss => context_menu::CMD_DL_DISMISS,
            DownloadMenuAction::Open => context_menu::CMD_DL_OPEN,
        };
        let sep_before = match action {
            DownloadMenuAction::Cancel | DownloadMenuAction::Dismiss => true,
            DownloadMenuAction::Pause | DownloadMenuAction::Resume => entry.active,
            DownloadMenuAction::Reveal => previous_check,
            _ => false,
        };
        if sep_before && !rows.is_empty() {
            rows.push(None);
        }
        rows.push(menu_item(id, label, icon, enabled, checked, has_icons));
        previous_check = matches!(
            action,
            DownloadMenuAction::OpenWhenDone | DownloadMenuAction::AlwaysOpen
        );
    }
    rows
}

/// Context-menu rows for the download entry `id` (empty when it is gone).
pub(super) fn download_menu_rows(app: &App, id: usize) -> Vec<Option<context_menu::Item>> {
    app.downloads
        .iter()
        .find(|entry| entry.id == id)
        .map(|entry| menu_rows_for(entry, &app.open_types))
        .unwrap_or_default()
}

/// Run one row of the download menu. Open and Show in folder dismiss the
/// panel; toggles, Pause/Resume/Cancel, Copy link and Remove from list keep
/// it open and repaint it.
pub(super) unsafe fn download_menu_command(app: &mut App, id: usize, command: usize) {
    let Some(name) = app
        .downloads
        .iter()
        .find(|entry| entry.id == id)
        .map(|entry| entry.name.clone())
    else {
        return;
    };
    let mut close_panel = false;
    match command {
        context_menu::CMD_DL_OPEN_WHEN_DONE => {
            if let Some(entry) = app.downloads.iter_mut().find(|entry| entry.id == id && entry.active) {
                entry.open_when_done = !entry.open_when_done;
                log(&format!(
                    "download open-when-done · {name} · {}",
                    if entry.open_when_done { "on" } else { "off" }
                ));
            }
        }
        context_menu::CMD_DL_ALWAYS_OPEN => {
            let Some(ext) = download_extension(&name) else {
                return;
            };
            if !always_open_allowed(&name) {
                return;
            }
            if let Some(at) = app.open_types.iter().position(|known| *known == ext) {
                app.open_types.remove(at);
                log(&format!("download always-open · {ext} · removed"));
            } else {
                app.open_types.push(ext.clone());
                log(&format!("download always-open · {ext} · added"));
            }
            save_open_types(&app.open_types);
        }
        context_menu::CMD_DL_PAUSE => unsafe { change_download_state(app, id, DownloadAction::Pause) },
        context_menu::CMD_DL_RESUME => unsafe { change_download_state(app, id, DownloadAction::Resume) },
        context_menu::CMD_DL_CANCEL => unsafe { change_download_state(app, id, DownloadAction::Cancel) },
        context_menu::CMD_DL_REVEAL => {
            close_panel = true;
            reveal_download_entry(app, id);
        }
        context_menu::CMD_DL_COPY_LINK => copy_download_link(app, id),
        context_menu::CMD_DL_DISMISS => unsafe { dismiss_download(app, id) },
        context_menu::CMD_DL_OPEN => {
            close_panel = true;
            unsafe { open_download_entry(app, id) };
        }
        _ => return,
    }
    if close_panel {
        unsafe { close(app, true) };
    }
    unsafe { refresh_download_ui(app) };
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
        let btn_glyph = sc(panel.dpi, BTN_GLYPH);

        // Header: small accent icon, title, and the Show all / Show less pill.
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
        let link_shown = panel.show_all.right > panel.show_all.left;
        let mut title_rect = RECT {
            left: title_left,
            top: pad,
            right: if link_shown {
                panel.show_all.left - sc(panel.dpi, 6)
            } else {
                panel.width - pad
            },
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

        if link_shown {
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
            let link = wide(if panel.expanded { LINK_LESS } else { LINK_ALL });
            DrawTextW(
                dc,
                link.as_ptr(),
                -1,
                &mut link_rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, app.font_ui as *mut c_void);
        }

        // Empty state: the panel is the only downloads UI, so it explains
        // itself instead of closing when nothing was saved yet.
        if panel.rows.is_empty() {
            let top = pad + header_h;
            let block = sc(panel.dpi, EMPTY_H);
            let mut empty_title = RECT {
                left: pad,
                top: top + sc(panel.dpi, 9),
                right: panel.width - pad,
                bottom: top + sc(panel.dpi, 31),
            };
            SetTextColor(dc, ICON_TEXT);
            let text = wide("No downloads yet");
            DrawTextW(
                dc,
                text.as_ptr(),
                -1,
                &mut empty_title,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, app.font_small as *mut c_void);
            let mut empty_note = RECT {
                left: pad,
                top: top + sc(panel.dpi, 29),
                right: panel.width - pad,
                bottom: top + block - sc(panel.dpi, 4),
            };
            SetTextColor(dc, TEXT_DIM);
            let note = wide("Files you download show up here.");
            DrawTextW(
                dc,
                note.as_ptr(),
                -1,
                &mut empty_note,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, app.font_ui as *mut c_void);
        }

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
            // No tile behind the row glyph: the icon sits bare on the panel.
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
            let row_icon = if entry.interrupted {
                Icon::Close
            } else if !entry.active && entry.checked {
                Icon::Check
            } else {
                Icon::Download
            };
            icons::draw(dc, row_icon, &glyph_rect, glyph_color);
            let text_left = icon_rect.right + sc(panel.dpi, 10);
            let text_right = row.rect.right - edge;
            let name_right = row
                .buttons
                .first()
                .map(|(_, _, _, rect)| rect.left - sc(panel.dpi, 8))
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

            // Round icon buttons: no fill at rest (the glyph sits bare, the
            // primary in accent); hover and pressed get the only fills.
            for (action, icon, primary, button_rect) in &row.buttons {
                let button_hot = panel.hover == Some(*action);
                let fill = if panel.pressed == Some(*action) {
                    Some(BUTTON_PRESS)
                } else if button_hot {
                    Some(BUTTON_HOT)
                } else {
                    None
                };
                if let Some(fill) = fill {
                    fill_rounded_or(
                        dc,
                        button_rect,
                        fill,
                        app.brush_button,
                        (button_rect.bottom - button_rect.top) / 2,
                    );
                }
                let button_w = button_rect.right - button_rect.left;
                let glyph_rect = RECT {
                    left: button_rect.left + (button_w - btn_glyph) / 2,
                    top: button_rect.top + (button_w - btn_glyph) / 2,
                    right: button_rect.left + (button_w - btn_glyph) / 2 + btn_glyph,
                    bottom: button_rect.top + (button_w - btn_glyph) / 2 + btn_glyph,
                };
                icons::draw(
                    dc,
                    *icon,
                    &glyph_rect,
                    if button_hot {
                        TEXT
                    } else if *primary {
                        ACCENT
                    } else {
                        ICON_TEXT
                    },
                );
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
                paint_row_progress(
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

        // Thin scrollbar for the expanded list, drawn in the right padding.
        if let Some((track, thumb)) = panel.scrollbar {
            let track_w = track.right - track.left;
            fill_rounded_or(dc, &track, ACTIVE_TAB, app.brush_tab, track_w / 2);
            fill_rounded_or(dc, &thumb, FIELD_LINE, app.brush_field_line, track_w / 2);
        }

        // Footer: separator, Open folder and (when there is a list) Clear list.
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
        if panel.clear_btn.right > panel.clear_btn.left {
            draw_button(Action::Clear, panel.clear_btn, "Clear list");
        }
        SelectObject(dc, old_font);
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
            WM_MOUSEWHEEL => {
                let delta = (((w >> 16) & 0xffff) as i16) as i32;
                if delta != 0 {
                    scroll_panel(app, -(delta / 120) * 2);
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
                let (hit, outside, anchor) = match app.downloads_panel.as_ref() {
                    Some(panel) => {
                        let now = panel.hit_at(x, y);
                        let hit = match (panel.pressed, now) {
                            (Some(pressed), Some(action)) if pressed == action => Some(action),
                            _ => None,
                        };
                        let outside = x < 0 || y < 0 || x >= panel.width || y >= panel.height;
                        let anchor = hit.and_then(|action| {
                            panel
                                .hits
                                .iter()
                                .find(|(known, _)| *known == action)
                                .map(|(_, rect)| {
                                    let mut point = POINT {
                                        x: rect.left,
                                        y: rect.bottom + 2,
                                    };
                                    ClientToScreen(hwnd, &mut point);
                                    (point.x, point.y)
                                })
                        });
                        (hit, outside, anchor)
                    }
                    None => (None, false, None),
                };
                if let Some(action) = hit {
                    activate(app, action, anchor);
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
            WM_RBUTTONDOWN => 0,
            WM_RBUTTONUP => {
                let x = (l as u32 & 0xffff) as i16 as i32;
                let y = ((l as u32 >> 16) & 0xffff) as i16 as i32;
                let row = app
                    .downloads_panel
                    .as_ref()
                    .and_then(|panel| panel.row_at(x, y));
                match row {
                    Some(id) => {
                        let mut point = POINT { x, y };
                        ClientToScreen(hwnd, &mut point);
                        open_download_menu(app, id, point.x, point.y);
                    }
                    None => close(app, true),
                }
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
                            Some(action) => activate(app, action, None),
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
                // A row menu that took focus from the panel is not a dismissal.
                if (w & 0xffff) == 0
                    && app.downloads_panel.is_some()
                    && !super::context_menu::download_open(app)
                {
                    PostMessageW(hwnd, WM_APP_POPUP_DISMISS, 0, 0);
                }
                DefWindowProcW(hwnd, msg, w, l)
            }
            WM_KILLFOCUS => {
                // Focus moved to another window: close without taking focus
                // back from the window the user chose. The row menu is the
                // one window that borrows focus and hands it back.
                if app.downloads_panel.is_some() && !super::context_menu::download_open(app) {
                    PostMessageW(hwnd, WM_APP_POPUP_DISMISS, 0, 0);
                }
                0
            }
            WM_APP_POPUP_DISMISS => {
                // Close after the activation finished, so the dismissing click
                // still reaches the page or control that was clicked. If the
                // panel was activated again in between, keep it open.
                if app.downloads_panel.is_some()
                    && GetForegroundWindow() != hwnd
                    && !super::context_menu::download_open(app)
                {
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

    fn pending_time() -> u64 {
        10_000
    }

    fn row(id: usize, active: bool, paused: bool, interrupted: bool, can_resume: bool, checked: bool) -> RowInfo {
        let mut entry = DownloadEntry::new(
            id,
            format!("file-{id}.txt"),
            format!("C:\\downloads\\file-{id}.txt"),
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

    fn hit_center(content: &PanelContent, action: Action) -> Option<(i32, i32)> {
        content
            .hits
            .iter()
            .find(|(known, _)| *known == action)
            .map(|(_, rect)| ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2))
    }

    fn action_at(content: &PanelContent, x: i32, y: i32) -> Option<Action> {
        content
            .hits
            .iter()
            .find(|(_, rect)| inside(rect, x, y))
            .map(|(action, _)| *action)
    }

    fn labels(rows: &[Option<context_menu::Item>]) -> Vec<String> {
        rows.iter()
            .flatten()
            .map(|item| item.label.clone())
            .collect()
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
        let content = layout(width, 96, &rows, false, 0, 0, 4);
        assert_eq!(content.rows.len(), 4);
        assert_eq!(content.height, 336);
        // Finished row: Open, Show in folder and the row menu sit on the
        // title line as round icon buttons; the row itself still opens.
        let open = hit_center(&content, Action::Open(4)).expect("open button");
        assert_eq!(open, (293, 65));
        assert_eq!(action_at(&content, open.0, open.1), Some(Action::Open(4)));
        let reveal = hit_center(&content, Action::Reveal(4)).expect("folder button");
        assert_eq!(reveal, (323, 65));
        let more = hit_center(&content, Action::More(4)).expect("row menu button");
        assert_eq!(more, (353, 65));
        let done = &content.rows[0].rect;
        assert_eq!(action_at(&content, (done.left + done.right) / 2, 90), Some(Action::Open(4)));
        // Active row: Pause, Cancel and the row menu; no row-wide Open.
        assert_eq!(hit_center(&content, Action::Pause(2)), Some((293, 185)));
        assert_eq!(hit_center(&content, Action::Cancel(2)), Some((323, 185)));
        assert_eq!(hit_center(&content, Action::More(2)), Some((353, 185)));
        let active = &content.rows[2].rect;
        assert_eq!(
            action_at(&content, (active.left + active.right) / 2, (active.top + active.bottom) / 2),
            None
        );
        // Paused row shows Resume, not Pause.
        assert_eq!(hit_center(&content, Action::Resume(1)), Some((293, 245)));
        assert!(content.hits.iter().all(|(action, _)| *action != Action::Pause(1)));
        // Interrupted non-resumable row without a file only offers its menu.
        assert_eq!(hit_center(&content, Action::More(3)), Some((353, 125)));
        assert!(content
            .hits
            .iter()
            .all(|(action, _)| !matches!(action, Action::Open(3) | Action::Reveal(3) | Action::Pause(3) | Action::Resume(3))));
        // Every hit area stays inside the panel and the buttons do not overlap.
        for (action, rect) in &content.hits {
            assert!(
                rect.left >= 0 && rect.top >= 0 && rect.right <= width && rect.bottom <= content.height,
                "{action:?} outside panel"
            );
        }
        for row in &content.rows {
            for (index, (_, _, _, a)) in row.buttons.iter().enumerate() {
                for (_, _, _, b) in row.buttons.iter().skip(index + 1) {
                    assert!(a.right <= b.left || a.top >= b.bottom || a.bottom <= b.top);
                }
            }
        }
        assert_eq!(hit_center(&content, Action::Folder), Some((58, 306)));
        assert_eq!(hit_center(&content, Action::Clear), Some((155, 306)));
        // Four entries and room for four: nothing to expand, so no Show all.
        assert!(content.hits.iter().all(|(action, _)| *action != Action::ShowAll));
        assert!(content.show_all.right <= content.show_all.left);
    }

    #[test]
    fn downloads_panel_expands_scrolls_and_handles_empty_list() {
        // Six entries: Show all appears while collapsed, expanded shows all.
        let make = |count: usize| -> Vec<RowInfo> {
            (1..=count)
                .rev()
                .map(|id| row(id, false, false, false, false, id % 2 == 0))
                .collect()
        };
        let six = make(6);
        let collapsed = layout(PANEL_W, 96, &six[..MAX_ROWS], false, 0, 0, 6);
        assert_eq!(collapsed.rows.len(), 4);
        assert_eq!(hit_center(&collapsed, Action::ShowAll), Some((340, 28)));
        let expanded = layout(PANEL_W, 96, &six, true, 0, 0, 6);
        assert_eq!(expanded.rows.len(), 6);
        assert_eq!(expanded.height, 10 + 36 + 6 * 60 + 40 + 10);
        assert!(expanded.scrollbar.is_none());
        assert_eq!(hit_center(&expanded, Action::ShowAll), Some((340, 28)));
        // Twelve entries expanded: eight visible, four scroll steps, scrollbar.
        // The session list is oldest first, so the newest entry has the top id.
        let twelve: Vec<DownloadEntry> = (1..=12)
            .map(|id| row(id, false, false, false, false, false).entry)
            .collect();
        let (visible, max_scroll) = visible_rows(&twelve, true, 0, pending_time());
        assert_eq!(visible.len(), MAX_EXPANDED);
        assert_eq!(visible[0].entry.id, 12);
        assert_eq!(max_scroll, 4);
        let (scrolled, _) = visible_rows(&twelve, true, 4, pending_time());
        assert_eq!(scrolled[0].entry.id, 8);
        assert_eq!(scrolled.last().unwrap().entry.id, 1);
        let (clamped, _) = visible_rows(&twelve, true, 99, pending_time());
        assert_eq!(clamped[0].entry.id, 8);
        let (collapsed_rows, collapsed_scroll) = visible_rows(&twelve, false, 3, pending_time());
        assert_eq!(collapsed_scroll, 0);
        assert_eq!(collapsed_rows[0].entry.id, 12);
        let newest: Vec<RowInfo> = visible_rows(&twelve, true, 4, pending_time()).0;
        let deep = layout(PANEL_W, 96, &newest, true, 4, 4, 12);
        assert!(deep.scrollbar.is_some());
        assert_eq!(deep.rows[0].info.entry.id, 8);
        assert_eq!(deep.rows[deep.rows.len() - 1].info.entry.id, 1);
        assert_eq!(deep.scroll, 4);
        // Empty list: no rows, no Clear list, Open folder and the empty body.
        let empty = layout(PANEL_W, 96, &[], false, 0, 0, 0);
        assert!(empty.rows.is_empty());
        assert_eq!(empty.height, 156);
        assert_eq!(hit_center(&empty, Action::Folder), Some((58, 126)));
        assert!(empty.hits.iter().all(|(action, _)| !matches!(action, Action::Clear | Action::ShowAll)));
        assert!(empty.clear_btn.right <= empty.clear_btn.left);
        assert!(empty.scrollbar.is_none());
    }

    #[test]
    fn downloads_panel_primary_actions_and_icon_buttons() {
        let finished = row(1, false, false, false, false, false).entry;
        assert_eq!(primary_action(&finished), Some(Action::Open(1)));
        let buttons = row_buttons(&finished);
        assert_eq!(
            buttons.iter().map(|b| b.action).collect::<Vec<_>>(),
            vec![Action::Open(1), Action::Reveal(1), Action::More(1)]
        );
        assert!(buttons[0].primary);
        let checked = row(7, false, false, false, false, true).entry;
        assert!(!row_buttons(&checked)[0].primary);

        let active = row(2, true, false, false, false, false).entry;
        assert_eq!(primary_action(&active), None);
        assert_eq!(
            row_buttons(&active).iter().map(|b| b.action).collect::<Vec<_>>(),
            vec![Action::Pause(2), Action::Cancel(2), Action::More(2)]
        );
        let paused = row(8, true, true, false, false, false).entry;
        assert_eq!(
            row_buttons(&paused).iter().map(|b| b.action).collect::<Vec<_>>(),
            vec![Action::Resume(8), Action::Cancel(8), Action::More(8)]
        );

        let mut resumable = row(3, false, false, true, true, false);
        resumable.entry.can_resume = true;
        resumable.entry.operation = 1;
        assert_eq!(primary_action(&resumable.entry), Some(Action::Resume(3)));
        assert_eq!(
            row_buttons(&resumable.entry).iter().map(|b| b.action).collect::<Vec<_>>(),
            vec![Action::Resume(3), Action::More(3)]
        );
        // Without the retained operation Resume would be a dead button, so
        // neither the row action nor the buttons offer it.
        let mut stranded = row(3, false, false, true, true, false).entry;
        stranded.can_resume = true;
        assert_eq!(primary_action(&stranded), None);
        assert_eq!(
            row_buttons(&stranded).iter().map(|b| b.action).collect::<Vec<_>>(),
            vec![Action::More(3)]
        );
        let canceled = row(4, false, false, true, false, false).entry;
        assert_eq!(primary_action(&canceled), None);
        assert_eq!(
            row_buttons(&canceled).iter().map(|b| b.action).collect::<Vec<_>>(),
            vec![Action::More(4)]
        );
        // Only in-panel actions keep the panel open; Clear list leaves it
        // open in its empty state, Open and folder actions close it.
        assert!(Action::Pause(1).keeps_panel_open());
        assert!(Action::Resume(1).keeps_panel_open());
        assert!(Action::Cancel(1).keeps_panel_open());
        assert!(Action::Clear.keeps_panel_open());
        assert!(!Action::Open(1).keeps_panel_open());
        assert!(!Action::Reveal(1).keeps_panel_open());
        assert!(!Action::Folder.keeps_panel_open());
    }

    #[test]
    fn download_menu_matches_helium_states() {
        let types = vec!["pdf".to_string()];
        // In progress: check rows, Pause, Show in folder, Copy link, Cancel.
        let mut active = row(1, true, false, false, false, false).entry;
        active.uri = "https://example.com/file-1.txt".to_string();
        active.operation = 7;
        let rows = menu_rows_for(&active, &types);
        assert_eq!(
            labels(&rows),
            vec![
                "Open when done",
                "Always open files of this type",
                "Pause",
                "Show in folder",
                "Copy link",
                "Cancel"
            ]
        );
        // Rows: Open when done, Always open, separator, Pause, Show in
        // folder, Copy link, separator, Cancel.
        assert!(rows[2].is_none());
        assert!(rows[6].is_none());
        assert!(rows[0].as_ref().unwrap().icon.is_none());
        assert!(rows[1].as_ref().unwrap().enabled);
        assert!(rows[3].as_ref().unwrap().enabled);
        assert!(rows[4].as_ref().unwrap().enabled);
        assert!(rows[5].as_ref().unwrap().enabled);
        assert!(rows[7].as_ref().unwrap().enabled);
        // Paused: Resume instead of Pause; Open when done shows its check.
        let mut paused = active.clone();
        paused.paused = true;
        paused.open_when_done = true;
        let rows = menu_rows_for(&paused, &types);
        assert_eq!(
            labels(&rows),
            vec![
                "Open when done",
                "Always open files of this type",
                "Resume",
                "Show in folder",
                "Copy link",
                "Cancel"
            ]
        );
        assert!(matches!(rows[0].as_ref().unwrap().icon, Some(Icon::Check)));
        // Finished: Open, Always open (checked for a saved type), Show in
        // folder, Copy link, Remove from list.
        let mut done = row(2, false, false, false, false, false).entry;
        done.name = "notes.pdf".to_string();
        done.uri = "https://example.com/notes.pdf".to_string();
        let rows = menu_rows_for(&done, &types);
        assert_eq!(
            labels(&rows),
            vec![
                "Open",
                "Always open files of this type",
                "Show in folder",
                "Copy link",
                "Remove from list"
            ]
        );
        // Separators sit before Show in folder and before Remove from list.
        assert!(rows[2].is_none());
        assert!(rows[5].is_none());
        assert!(matches!(rows[1].as_ref().unwrap().icon, Some(Icon::Check)));
        assert!(rows[0].as_ref().unwrap().icon.is_some());
        // Executables cannot be set to always open.
        let mut exe = done.clone();
        exe.name = "Setup.exe".to_string();
        let rows = menu_rows_for(&exe, &types);
        assert!(!rows[1].as_ref().unwrap().enabled);
        // An entry without a source link disables Copy link.
        let mut local = done.clone();
        local.uri.clear();
        let rows = menu_rows_for(&local, &types);
        assert!(!rows[4].as_ref().unwrap().enabled);
        // Interrupted: Resume, Show in folder, Copy link, Remove from list.
        let mut interrupted = row(3, false, false, true, true, false).entry;
        interrupted.operation = 5;
        interrupted.uri = "https://example.com/file-3.txt".to_string();
        let rows = menu_rows_for(&interrupted, &types);
        assert_eq!(
            labels(&rows),
            vec!["Resume", "Show in folder", "Copy link", "Remove from list"]
        );
        assert!(rows[0].as_ref().unwrap().enabled);
        assert!(rows[3].is_none());
        // Without a resumable operation Resume stays visible but disabled.
        let mut dead = interrupted.clone();
        dead.operation = 0;
        let rows = menu_rows_for(&dead, &types);
        assert!(!rows[0].as_ref().unwrap().enabled);
        // Pause is disabled when the operation pointer is gone.
        let mut untracked = active.clone();
        untracked.operation = 0;
        let rows = menu_rows_for(&untracked, &types);
        assert!(!rows[3].as_ref().unwrap().enabled);
        assert!(!rows[7].as_ref().unwrap().enabled);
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
        let normal = layout(PANEL_W, 96, &[row(1, false, false, false, false, false)], false, 0, 0, 1);
        let big = layout(sc(144, PANEL_W), 144, &[row(1, false, false, false, false, false)], false, 0, 0, 1);
        assert!(big.height > normal.height);
        assert!(big.folder_btn.right > normal.folder_btn.right);
        assert_eq!(normal.folder_btn.left, PAD);
        assert_eq!((normal.folder_btn.left + normal.folder_btn.right) / 2, 58);
        assert_eq!((normal.clear_btn.left + normal.clear_btn.right) / 2, 155);
        assert_eq!(normal.folder_btn.top + (normal.folder_btn.bottom - normal.folder_btn.top) / 2, 126);
        assert_eq!(normal.height, 156);
        let wide = layout(PANEL_W, 96, &[row(1, false, false, false, false, false)], false, 0, 0, 9);
        assert_eq!((wide.show_all.left + wide.show_all.right) / 2, 340);
        assert_eq!((wide.show_all.top + wide.show_all.bottom) / 2, 28);
    }
}
