//! Toolbar icons drawn with GDI+.
//!
//! GDI strokes are aliased and have flat caps, so small toolbar glyphs look
//! rough. `gdiplus.dll` ships with Windows, so the icons load its flat API at
//! runtime and draw thin strokes with round caps and joins. Every glyph lives
//! on a 24-unit grid that scales with its button, so the icons stay crisp and
//! evenly weighted at every DPI. The same API decodes ICO favicons into crisp
//! box-filtered site icons and decodes page images to DIB pixels for the
//! wallpaper action.

use std::ffi::c_void;
use std::ptr;
use std::sync::OnceLock;

use crate::win32::{
    wide, CreateBitmap, CreateCompatibleDC, CreateDIBSection, CreateIconFromResourceEx,
    CreateIconIndirect, DeleteDC, DeleteObject, DestroyIcon, DrawIconEx, GetDIBits, GetProcAddress,
    HICON, HINSTANCE, HDC, ICONINFO, LoadLibraryW, RECT, SelectObject, DI_NORMAL,
};

#[derive(Clone, Copy)]
pub enum Icon {
    Back,
    Forward,
    Reload,
    Star,
    StarFilled,
    More,
    Close,
    Plus,
    Search,
    Zoom,
    Bookmark,
    Shield,
    Lock,
    Tag,
    Settings,
    Download,
    Check,
    Volume,
    Mute,
    Globe,
    Edit,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Image,
    Code,
    Usb,
    Pause,
    Play,
    Folder,
    Open,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PointF {
    x: f32,
    y: f32,
}

const fn point(x: f32, y: f32) -> PointF {
    PointF { x, y }
}

type Graphics = c_void;
type Pen = c_void;
type Brush = c_void;
type Path = c_void;
type Status = i32;

#[repr(C)]
struct StartupInput {
    version: u32,
    debug_callback: *mut c_void,
    suppress_background: i32,
    suppress_external_codecs: i32,
}

/// GDI+ flat API entry points used for icon drawing. The token keeps the
/// library started for the life of the process.
struct Api {
    _token: usize,
    create_from_hdc: unsafe extern "system" fn(HDC, *mut *mut Graphics) -> Status,
    delete_graphics: unsafe extern "system" fn(*mut Graphics) -> Status,
    set_smoothing: unsafe extern "system" fn(*mut Graphics, i32) -> Status,
    set_pixel_offset: unsafe extern "system" fn(*mut Graphics, i32) -> Status,
    create_pen: unsafe extern "system" fn(u32, f32, i32, *mut *mut Pen) -> Status,
    delete_pen: unsafe extern "system" fn(*mut Pen) -> Status,
    set_pen_start_cap: unsafe extern "system" fn(*mut Pen, i32) -> Status,
    set_pen_end_cap: unsafe extern "system" fn(*mut Pen, i32) -> Status,
    set_pen_line_join: unsafe extern "system" fn(*mut Pen, i32) -> Status,
    draw_line: unsafe extern "system" fn(*mut Graphics, *mut Pen, f32, f32, f32, f32) -> Status,
    draw_lines: unsafe extern "system" fn(*mut Graphics, *mut Pen, *const PointF, i32) -> Status,
    draw_arc:
        unsafe extern "system" fn(*mut Graphics, *mut Pen, f32, f32, f32, f32, f32, f32) -> Status,
    draw_bezier: unsafe extern "system" fn(
        *mut Graphics,
        *mut Pen,
        f32,
        f32,
        f32,
        f32,
        f32,
        f32,
        f32,
        f32,
    ) -> Status,
    create_fill: unsafe extern "system" fn(u32, *mut *mut Brush) -> Status,
    delete_brush: unsafe extern "system" fn(*mut Brush) -> Status,
    fill_ellipse:
        unsafe extern "system" fn(*mut Graphics, *mut Brush, f32, f32, f32, f32) -> Status,
    fill_polygon:
        unsafe extern "system" fn(*mut Graphics, *mut Brush, *const PointF, i32, i32) -> Status,
    create_path: unsafe extern "system" fn(i32, *mut *mut Path) -> Status,
    delete_path: unsafe extern "system" fn(*mut Path) -> Status,
    add_path_arc:
        unsafe extern "system" fn(*mut Path, f32, f32, f32, f32, f32, f32) -> Status,
    add_path_line: unsafe extern "system" fn(*mut Path, f32, f32, f32, f32) -> Status,
    close_path_figure: unsafe extern "system" fn(*mut Path) -> Status,
    fill_path: unsafe extern "system" fn(*mut Graphics, *mut Brush, *mut Path) -> Status,
    create_bitmap_from_hicon: unsafe extern "system" fn(HICON, *mut *mut c_void) -> Status,
    create_bitmap_from_file: unsafe extern "system" fn(*const u16, *mut *mut c_void) -> Status,
    get_image_width: unsafe extern "system" fn(*mut c_void, *mut u32) -> Status,
    get_image_height: unsafe extern "system" fn(*mut c_void, *mut u32) -> Status,
    create_hbitmap_from_bitmap:
        unsafe extern "system" fn(*mut c_void, *mut *mut c_void, u32) -> Status,
    dispose_image: unsafe extern "system" fn(*mut c_void) -> Status,
    bitmap_lock_bits: unsafe extern "system" fn(
        *mut c_void,
        *const GdipRect,
        u32,
        i32,
        *mut BitmapData,
    ) -> Status,
    bitmap_unlock_bits: unsafe extern "system" fn(*mut c_void, *mut BitmapData) -> Status,
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| unsafe { load() }).as_ref()
}

unsafe fn symbol<T: Copy>(module: HINSTANCE, name: &'static [u8]) -> Option<T> {
    let address = unsafe { GetProcAddress(module, name.as_ptr()) };
    if address.is_null() {
        return None;
    }
    Some(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&address) })
}

unsafe fn load() -> Option<Api> {
    let module = unsafe { LoadLibraryW(wide("gdiplus.dll").as_ptr()) };
    if module.is_null() {
        return None;
    }
    let startup: unsafe extern "system" fn(*mut usize, *const StartupInput, *mut c_void) -> Status =
        unsafe { symbol(module, b"GdiplusStartup\0")? };
    let input = StartupInput {
        version: 1,
        debug_callback: ptr::null_mut(),
        suppress_background: 0,
        suppress_external_codecs: 0,
    };
    let mut token = 0usize;
    if unsafe { startup(&mut token, &input, ptr::null_mut()) } != 0 {
        return None;
    }
    Some(Api {
        _token: token,
        create_from_hdc: unsafe { symbol(module, b"GdipCreateFromHDC\0")? },
        delete_graphics: unsafe { symbol(module, b"GdipDeleteGraphics\0")? },
        set_smoothing: unsafe { symbol(module, b"GdipSetSmoothingMode\0")? },
        set_pixel_offset: unsafe { symbol(module, b"GdipSetPixelOffsetMode\0")? },
        create_pen: unsafe { symbol(module, b"GdipCreatePen1\0")? },
        delete_pen: unsafe { symbol(module, b"GdipDeletePen\0")? },
        set_pen_start_cap: unsafe { symbol(module, b"GdipSetPenStartCap\0")? },
        set_pen_end_cap: unsafe { symbol(module, b"GdipSetPenEndCap\0")? },
        set_pen_line_join: unsafe { symbol(module, b"GdipSetPenLineJoin\0")? },
        draw_line: unsafe { symbol(module, b"GdipDrawLine\0")? },
        draw_lines: unsafe { symbol(module, b"GdipDrawLines\0")? },
        draw_arc: unsafe { symbol(module, b"GdipDrawArc\0")? },
        draw_bezier: unsafe { symbol(module, b"GdipDrawBezier\0")? },
        create_fill: unsafe { symbol(module, b"GdipCreateSolidFill\0")? },
        delete_brush: unsafe { symbol(module, b"GdipDeleteBrush\0")? },
        fill_ellipse: unsafe { symbol(module, b"GdipFillEllipse\0")? },
        fill_polygon: unsafe { symbol(module, b"GdipFillPolygon\0")? },
        create_path: unsafe { symbol(module, b"GdipCreatePath\0")? },
        delete_path: unsafe { symbol(module, b"GdipDeletePath\0")? },
        add_path_arc: unsafe { symbol(module, b"GdipAddPathArc\0")? },
        add_path_line: unsafe { symbol(module, b"GdipAddPathLine\0")? },
        close_path_figure: unsafe { symbol(module, b"GdipClosePathFigure\0")? },
        fill_path: unsafe { symbol(module, b"GdipFillPath\0")? },
        create_bitmap_from_hicon: unsafe { symbol(module, b"GdipCreateBitmapFromHICON\0")? },
        create_bitmap_from_file: unsafe { symbol(module, b"GdipCreateBitmapFromFile\0")? },
        get_image_width: unsafe { symbol(module, b"GdipGetImageWidth\0")? },
        get_image_height: unsafe { symbol(module, b"GdipGetImageHeight\0")? },
        create_hbitmap_from_bitmap: unsafe {
            symbol(module, b"GdipCreateHBITMAPFromBitmap\0")?
        },
        dispose_image: unsafe { symbol(module, b"GdipDisposeImage\0")? },
        bitmap_lock_bits: unsafe { symbol(module, b"GdipBitmapLockBits\0")? },
        bitmap_unlock_bits: unsafe { symbol(module, b"GdipBitmapUnlockBits\0")? },
    })
}

/// Convert a GDI `COLORREF` (`0x00BBGGRR`) to a GDI+ ARGB value.
const fn argb(color: u32) -> u32 {
    let r = color & 0xff;
    let g = (color >> 8) & 0xff;
    let b = (color >> 16) & 0xff;
    0xff00_0000 | (r << 16) | (g << 8) | b
}

/// Paint one anti-aliased rounded rectangle. `radius` is clamped to half of
/// the shorter side, so a radius of half the height gives a true pill with
/// perfect circular end caps. Returns false when GDI+ is unavailable so the
/// caller can keep its GDI fallback.
pub unsafe fn fill_round_aa(dc: HDC, rect: &RECT, color: u32, radius: f32) -> bool {
    let Some(api) = api() else {
        return false;
    };
    let width = (rect.right - rect.left).max(1) as f32;
    let height = (rect.bottom - rect.top).max(1) as f32;
    let mut graphics: *mut Graphics = ptr::null_mut();
    if unsafe { (api.create_from_hdc)(dc, &mut graphics) } != 0 || graphics.is_null() {
        return false;
    }
    unsafe {
        (api.set_smoothing)(graphics, 4);
        (api.set_pixel_offset)(graphics, 2);
    }
    let ok = unsafe {
        fill_round_path(
            api,
            graphics,
            rect.left as f32,
            rect.top as f32,
            width,
            height,
            radius,
            color,
        )
    };
    unsafe {
        (api.delete_graphics)(graphics);
    }
    ok
}

/// Paint an anti-aliased pill with a border. The border is painted inside the
/// rect, so focus can thicken the ring without moving the field.
pub unsafe fn pill(dc: HDC, rect: &RECT, fill: u32, border: u32, border_width: f32) -> bool {
    let Some(api) = api() else {
        return false;
    };
    let width = (rect.right - rect.left) as f32;
    let height = (rect.bottom - rect.top) as f32;
    if width <= 0.0 || height <= 0.0 {
        return true;
    }
    let mut graphics: *mut Graphics = ptr::null_mut();
    if unsafe { (api.create_from_hdc)(dc, &mut graphics) } != 0 || graphics.is_null() {
        return false;
    }
    unsafe {
        (api.set_smoothing)(graphics, 4);
        (api.set_pixel_offset)(graphics, 2);
    }
    let ring = border_width
        .max(0.0)
        .min(width / 2.0 - 0.5)
        .min(height / 2.0 - 0.5);
    let x = rect.left as f32;
    let y = rect.top as f32;
    let ok = unsafe {
        if ring <= 0.0 {
            fill_round_path(api, graphics, x, y, width, height, height / 2.0, fill)
        } else {
            fill_round_path(api, graphics, x, y, width, height, height / 2.0, border)
                && fill_round_path(
                    api,
                    graphics,
                    x + ring,
                    y + ring,
                    width - 2.0 * ring,
                    height - 2.0 * ring,
                    (height - 2.0 * ring) / 2.0,
                    fill,
                )
        }
    };
    unsafe {
        (api.delete_graphics)(graphics);
    }
    ok
}

unsafe fn fill_round_path(
    api: &Api,
    graphics: *mut Graphics,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: f32,
    color: u32,
) -> bool {
    if width <= 0.0 || height <= 0.0 {
        return true;
    }
    let radius = radius.max(0.0).min(width / 2.0).min(height / 2.0);
    let mut brush: *mut Brush = ptr::null_mut();
    unsafe {
        if radius <= 0.0 {
            let corners = [
                PointF { x, y },
                PointF {
                    x: x + width,
                    y,
                },
                PointF {
                    x: x + width,
                    y: y + height,
                },
                PointF { x, y: y + height },
            ];
            if (api.create_fill)(argb(color), &mut brush) == 0 && !brush.is_null() {
                (api.fill_polygon)(graphics, brush, corners.as_ptr(), corners.len() as i32, 0);
                (api.delete_brush)(brush);
                return true;
            }
            return false;
        }
    }
    let mut path: *mut Path = ptr::null_mut();
    if unsafe { (api.create_path)(0, &mut path) } != 0 || path.is_null() {
        return false;
    }
    let diameter = radius * 2.0;
    let right = x + width;
    let bottom = y + height;
    let ok = unsafe {
        let built = (api.add_path_arc)(path, x, y, diameter, diameter, 180.0, 90.0) == 0
            && (api.add_path_line)(path, x + radius, y, right - radius, y) == 0
            && (api.add_path_arc)(path, right - diameter, y, diameter, diameter, 270.0, 90.0)
                == 0
            && (api.add_path_line)(path, right, y + radius, right, bottom - radius) == 0
            && (api.add_path_arc)(
                path,
                right - diameter,
                bottom - diameter,
                diameter,
                diameter,
                0.0,
                90.0,
            ) == 0
            && (api.add_path_line)(path, right - radius, bottom, x + radius, bottom) == 0
            && (api.add_path_arc)(
                path,
                x,
                bottom - diameter,
                diameter,
                diameter,
                90.0,
                90.0,
            ) == 0
            && (api.add_path_line)(path, x, bottom - radius, x, y + radius) == 0
            && (api.close_path_figure)(path) == 0;
        let filled = built
            && (api.create_fill)(argb(color), &mut brush) == 0
            && !brush.is_null();
        if filled {
            (api.fill_path)(graphics, brush, path);
            (api.delete_brush)(brush);
        }
        filled
    };
    unsafe {
        (api.delete_path)(path);
    }
    ok
}

/// Draw one thin-line icon centered in `rect`.
pub unsafe fn draw(dc: HDC, icon: Icon, rect: &RECT, color: u32) {
    let Some(api) = api() else {
        return;
    };
    let width = (rect.right - rect.left).max(1);
    let height = (rect.bottom - rect.top).max(1);
    let cx = (rect.left + rect.right) as f32 / 2.0;
    let cy = (rect.top + rect.bottom) as f32 / 2.0;
    // Glyphs use most of the button; the close cross fills its smaller hit box.
    let fill = if matches!(icon, Icon::Close) {
        1.0
    } else {
        0.9
    };
    let unit = width.min(height) as f32 * fill / 24.0;
    let stroke = (unit * 1.6).max(1.0);
    // Snap the glyph origin to the half-pixel grid so horizontal and vertical
    // strokes keep symmetric anti-aliasing on every button instead of drifting
    // between blurry phases as the layout changes.
    let snap = |value: f32| (value * 2.0).round() / 2.0;
    let origin_x = snap(cx - 12.0 * unit);
    let origin_y = snap(cy - 12.0 * unit);
    let mut graphics: *mut Graphics = ptr::null_mut();
    if unsafe { (api.create_from_hdc)(dc, &mut graphics) } != 0 || graphics.is_null() {
        return;
    }
    unsafe {
        (api.set_smoothing)(graphics, 4);
        (api.set_pixel_offset)(graphics, 2);
    }
    let mut pen: *mut Pen = ptr::null_mut();
    if unsafe { (api.create_pen)(argb(color), stroke, 2, &mut pen) } == 0 && !pen.is_null() {
        unsafe {
            (api.set_pen_start_cap)(pen, 2);
            (api.set_pen_end_cap)(pen, 2);
            (api.set_pen_line_join)(pen, 2);
            paint_shape(api, graphics, pen, icon, origin_x, origin_y, unit, color);
            (api.delete_pen)(pen);
        }
    }
    unsafe {
        (api.delete_graphics)(graphics);
    }
}

unsafe fn paint_shape(
    api: &Api,
    graphics: *mut Graphics,
    pen: *mut Pen,
    icon: Icon,
    origin_x: f32,
    origin_y: f32,
    unit: f32,
    color: u32,
) {
    let x = |value: f32| origin_x + value * unit;
    let y = |value: f32| origin_y + value * unit;
    let line = |x1: f32, y1: f32, x2: f32, y2: f32| unsafe {
        (api.draw_line)(graphics, pen, x(x1), y(y1), x(x2), y(y2));
    };
    let lines = |points: &[PointF]| unsafe {
        (api.draw_lines)(graphics, pen, points.as_ptr(), points.len() as i32);
    };
    let fill = |brush: *mut Brush, shape: &[PointF]| unsafe {
        (api.fill_polygon)(graphics, brush, shape.as_ptr(), shape.len() as i32, 0);
    };
    let dot = |cx: f32, cy: f32, radius: f32| {
        let mut brush: *mut Brush = ptr::null_mut();
        if unsafe { (api.create_fill)(argb(color), &mut brush) } == 0 && !brush.is_null() {
            unsafe {
                (api.fill_ellipse)(
                    graphics,
                    brush,
                    x(cx - radius),
                    y(cy - radius),
                    radius * 2.0 * unit,
                    radius * 2.0 * unit,
                );
                (api.delete_brush)(brush);
            }
        }
    };

    match icon {
        Icon::Back | Icon::Forward => {
            let back = matches!(icon, Icon::Back);
            let (tail, tip, arm) = if back { (19.0, 5.0, 11.0) } else { (5.0, 19.0, 13.0) };
            line(tail, 12.0, tip, 12.0);
            let chevron = [
                point(x(arm), y(5.6)),
                point(x(tip), y(12.0)),
                point(x(arm), y(18.4)),
            ];
            lines(&chevron);
        }
        Icon::Reload => {
            // Open circle with a clockwise arrowhead at the top right.
            let radius = 7.8;
            let center = 12.0;
            unsafe {
                (api.draw_arc)(
                    graphics,
                    pen,
                    x(center - radius),
                    y(center - radius),
                    radius * 2.0 * unit,
                    radius * 2.0 * unit,
                    0.0,
                    270.0,
                );
                (api.draw_bezier)(
                    graphics,
                    pen,
                    x(12.0),
                    y(center - radius),
                    x(15.6),
                    y(center - radius),
                    x(18.6),
                    y(5.6),
                    x(20.0),
                    y(8.0),
                );
            }
            let head = [
                point(x(20.0), y(3.4)),
                point(x(20.0), y(8.0)),
                point(x(15.4), y(8.0)),
            ];
            lines(&head);
        }
        Icon::Star | Icon::StarFilled => {
            let mut points = [point(0.0, 0.0); 10];
            for (index, entry) in points.iter_mut().enumerate() {
                let radius = if index % 2 == 0 { 8.3 } else { 4.0 };
                let angle = -std::f32::consts::FRAC_PI_2
                    + index as f32 * std::f32::consts::PI / 5.0;
                *entry = point(x(12.0 + angle.cos() * radius), y(12.4 + angle.sin() * radius));
            }
            let mut closed = [point(0.0, 0.0); 11];
            closed[..10].copy_from_slice(&points);
            closed[10] = points[0];
            if matches!(icon, Icon::StarFilled) {
                let mut brush: *mut Brush = ptr::null_mut();
                if unsafe { (api.create_fill)(argb(color), &mut brush) } == 0 && !brush.is_null() {
                    fill(brush, &points);
                    unsafe {
                        (api.delete_brush)(brush);
                    }
                }
                // The outline rounds the filled tips to match the hollow star.
                lines(&closed);
            } else {
                lines(&closed);
            }
        }
        Icon::More => {
            let mut brush: *mut Brush = ptr::null_mut();
            if unsafe { (api.create_fill)(argb(color), &mut brush) } == 0 && !brush.is_null() {
                let radius = 1.45 * unit;
                for offset in [-5.4f32, 0.0, 5.4] {
                    let left = x(12.0 + offset) - radius;
                    let top = y(12.0) - radius;
                    unsafe {
                        (api.fill_ellipse)(
                            graphics,
                            brush,
                            left,
                            top,
                            radius * 2.0,
                            radius * 2.0,
                        );
                    }
                }
                unsafe {
                    (api.delete_brush)(brush);
                }
            }
        }
        Icon::Close => {
            line(6.6, 6.6, 17.4, 17.4);
            line(17.4, 6.6, 6.6, 17.4);
        }
        Icon::Pause => {
            line(9.0, 5.6, 9.0, 18.4);
            line(15.0, 5.6, 15.0, 18.4);
        }
        Icon::Play => {
            lines(&[
                point(x(8.4), y(5.4)),
                point(x(18.4), y(12.0)),
                point(x(8.4), y(18.6)),
                point(x(8.4), y(5.4)),
            ]);
        }
        Icon::Folder => {
            lines(&[
                point(x(3.6), y(6.4)),
                point(x(9.4), y(6.4)),
                point(x(11.4), y(8.8)),
                point(x(20.4), y(8.8)),
                point(x(20.4), y(18.8)),
                point(x(3.6), y(18.8)),
                point(x(3.6), y(6.4)),
            ]);
        }
        Icon::Open => {
            lines(&[
                point(x(13.4), y(5.2)),
                point(x(18.8), y(5.2)),
                point(x(18.8), y(10.6)),
            ]);
            line(18.8, 5.2, 11.2, 12.8);
            lines(&[
                point(x(10.4), y(7.2)),
                point(x(5.4), y(7.2)),
                point(x(5.4), y(18.6)),
                point(x(16.8), y(18.6)),
                point(x(16.8), y(13.8)),
            ]);
        }
        Icon::Plus => {
            line(12.0, 5.6, 12.0, 18.4);
            line(5.6, 12.0, 18.4, 12.0);
        }
        Icon::Search => {
            let radius = 6.2;
            unsafe {
                (api.draw_arc)(
                    graphics,
                    pen,
                    x(10.0 - radius),
                    y(10.0 - radius),
                    radius * 2.0 * unit,
                    radius * 2.0 * unit,
                    0.0,
                    360.0,
                );
            }
            line(14.8, 14.8, 20.2, 20.2);
        }
        Icon::Zoom => {
            let radius = 5.8;
            let cx = 10.4;
            let cy = 10.4;
            unsafe {
                (api.draw_arc)(
                    graphics,
                    pen,
                    x(cx - radius),
                    y(cy - radius),
                    radius * 2.0 * unit,
                    radius * 2.0 * unit,
                    0.0,
                    360.0,
                );
            }
            line(14.7, 14.7, 20.2, 20.2);
            line(cx, cy - 2.8, cx, cy + 2.8);
            line(cx - 2.8, cy, cx + 2.8, cy);
        }
        Icon::Bookmark => {
            lines(&[
                point(x(7.0), y(4.2)),
                point(x(17.0), y(4.2)),
                point(x(17.0), y(20.2)),
                point(x(12.0), y(16.0)),
                point(x(7.0), y(20.2)),
                point(x(7.0), y(4.2)),
            ]);
        }
        Icon::Shield => {
            lines(&[
                point(x(12.0), y(3.6)),
                point(x(19.0), y(6.4)),
                point(x(19.0), y(11.8)),
                point(x(17.4), y(15.4)),
                point(x(12.0), y(20.4)),
                point(x(6.6), y(15.4)),
                point(x(5.0), y(11.8)),
                point(x(5.0), y(6.4)),
                point(x(12.0), y(3.6)),
            ]);
            lines(&[
                point(x(8.8), y(11.6)),
                point(x(11.2), y(14.0)),
                point(x(15.4), y(9.2)),
            ]);
        }
        Icon::Lock => {
            lines(&[
                point(x(6.4), y(11.0)),
                point(x(17.6), y(11.0)),
                point(x(17.6), y(20.0)),
                point(x(6.4), y(20.0)),
                point(x(6.4), y(11.0)),
            ]);
            unsafe {
                (api.draw_arc)(
                    graphics,
                    pen,
                    x(8.2),
                    y(4.4),
                    7.6 * unit,
                    11.0 * unit,
                    180.0,
                    180.0,
                );
            }
            line(8.2, 9.9, 8.2, 11.0);
            line(15.8, 9.9, 15.8, 11.0);
            dot(12.0, 15.0, 1.3);
            line(12.0, 15.6, 12.0, 17.4);
        }
        Icon::Tag => {
            lines(&[
                point(x(4.0), y(12.0)),
                point(x(12.0), y(4.0)),
                point(x(20.0), y(4.0)),
                point(x(20.0), y(12.0)),
                point(x(12.0), y(20.0)),
                point(x(4.0), y(12.0)),
            ]);
            dot(15.9, 8.1, 1.25);
        }
        Icon::Edit => {
            lines(&[
                point(x(4.6), y(19.4)),
                point(x(5.6), y(15.2)),
                point(x(15.6), y(5.2)),
                point(x(18.8), y(8.4)),
                point(x(8.8), y(18.4)),
                point(x(4.6), y(19.4)),
            ]);
            line(13.5, 7.3, 16.7, 10.5);
        }
        Icon::Cut => {
            for cy in [8.2f32, 15.8] {
                let radius = 2.4;
                unsafe {
                    (api.draw_arc)(
                        graphics,
                        pen,
                        x(6.4 - radius),
                        y(cy - radius),
                        radius * 2.0 * unit,
                        radius * 2.0 * unit,
                        0.0,
                        360.0,
                    );
                }
            }
            line(8.6, 9.0, 19.4, 17.4);
            line(8.6, 15.0, 19.4, 6.6);
        }
        Icon::Copy => {
            lines(&[
                point(x(14.6), y(5.4)),
                point(x(5.4), y(5.4)),
                point(x(5.4), y(14.6)),
            ]);
            lines(&[
                point(x(9.2), y(9.2)),
                point(x(18.8), y(9.2)),
                point(x(18.8), y(18.8)),
                point(x(9.2), y(18.8)),
                point(x(9.2), y(9.2)),
            ]);
        }
        Icon::Paste => {
            lines(&[
                point(x(5.6), y(6.4)),
                point(x(18.4), y(6.4)),
                point(x(18.4), y(19.6)),
                point(x(5.6), y(19.6)),
                point(x(5.6), y(6.4)),
            ]);
            lines(&[
                point(x(9.2), y(6.4)),
                point(x(9.2), y(4.2)),
                point(x(14.8), y(4.2)),
                point(x(14.8), y(6.4)),
            ]);
            line(9.2, 11.0, 14.8, 11.0);
            line(9.2, 14.8, 13.2, 14.8);
        }
        Icon::SelectAll => {
            for bracket in [
                [point(x(4.8), y(8.4)), point(x(4.8), y(4.8)), point(x(8.4), y(4.8))],
                [point(x(15.6), y(4.8)), point(x(19.2), y(4.8)), point(x(19.2), y(8.4))],
                [point(x(19.2), y(15.6)), point(x(19.2), y(19.2)), point(x(15.6), y(19.2))],
                [point(x(8.4), y(19.2)), point(x(4.8), y(19.2)), point(x(4.8), y(15.6))],
            ] {
                lines(&bracket);
            }
            lines(&[
                point(x(7.8), y(12.3)),
                point(x(10.6), y(15.1)),
                point(x(16.2), y(9.4)),
            ]);
        }
        Icon::Code => {
            lines(&[
                point(x(8.4), y(7.2)),
                point(x(3.6), y(12.0)),
                point(x(8.4), y(16.8)),
            ]);
            lines(&[
                point(x(15.6), y(7.2)),
                point(x(20.4), y(12.0)),
                point(x(15.6), y(16.8)),
            ]);
            line(13.6, 5.2, 10.4, 18.8);
        }
        Icon::Settings => {
            line(4.4, 7.4, 19.6, 7.4);
            line(4.4, 12.0, 19.6, 12.0);
            line(4.4, 16.6, 19.6, 16.6);
            dot(9.0, 7.4, 2.2);
            dot(15.2, 12.0, 2.2);
            dot(8.2, 16.6, 2.2);
        }
        Icon::Download => {
            line(12.0, 4.0, 12.0, 14.8);
            lines(&[
                point(x(7.8), y(10.6)),
                point(x(12.0), y(14.8)),
                point(x(16.2), y(10.6)),
            ]);
            line(5.4, 19.4, 18.6, 19.4);
        }
        Icon::Check => {
            lines(&[
                point(x(5.2), y(12.4)),
                point(x(10.0), y(17.2)),
                point(x(18.8), y(7.2)),
            ]);
        }
        Icon::Volume | Icon::Mute => {
            lines(&[
                point(x(4.4), y(9.4)),
                point(x(8.2), y(9.4)),
                point(x(12.2), y(5.8)),
                point(x(12.2), y(18.2)),
                point(x(8.2), y(14.6)),
                point(x(4.4), y(14.6)),
                point(x(4.4), y(9.4)),
            ]);
            if matches!(icon, Icon::Mute) {
                line(15.2, 9.4, 19.8, 14.8);
                line(19.8, 9.4, 15.2, 14.8);
            } else {
                unsafe {
                    (api.draw_bezier)(
                        graphics,
                        pen,
                        x(14.8),
                        y(8.8),
                        x(18.2),
                        y(10.2),
                        x(18.2),
                        y(13.8),
                        x(14.8),
                        y(15.2),
                    );
                }
            }
        }
        Icon::Globe => {
            let radius = 8.2;
            unsafe {
                (api.draw_arc)(
                    graphics,
                    pen,
                    x(12.0 - radius),
                    y(12.0 - radius),
                    radius * 2.0 * unit,
                    radius * 2.0 * unit,
                    0.0,
                    360.0,
                );
                (api.draw_arc)(
                    graphics,
                    pen,
                    x(8.0),
                    y(3.8),
                    8.0 * unit,
                    16.4 * unit,
                    0.0,
                    360.0,
                );
            }
            line(3.9, 12.0, 20.1, 12.0);
        }
        Icon::Usb => {
            // USB trident with solid terminals so it stays sharp at 16-18 px:
            // arrow tip, stem, round left branch, square right branch and a
            // round foot.
            line(12.0, 8.4, 12.0, 19.4);
            lines(&[
                point(x(12.0), y(14.2)),
                point(x(7.0), y(11.2)),
                point(x(7.0), y(9.6)),
            ]);
            lines(&[
                point(x(12.0), y(16.8)),
                point(x(17.0), y(13.8)),
                point(x(17.0), y(12.6)),
            ]);
            dot(7.0, 8.0, 1.9);
            dot(12.0, 19.6, 1.9);
            let mut brush: *mut Brush = ptr::null_mut();
            if unsafe { (api.create_fill)(argb(color), &mut brush) } == 0 && !brush.is_null() {
                let tip = [
                    point(x(12.0), y(3.2)),
                    point(x(8.2), y(8.6)),
                    point(x(15.8), y(8.6)),
                ];
                let square = [
                    point(x(15.1), y(8.7)),
                    point(x(18.9), y(8.7)),
                    point(x(18.9), y(12.5)),
                    point(x(15.1), y(12.5)),
                ];
                unsafe {
                    (api.fill_polygon)(graphics, brush, tip.as_ptr(), tip.len() as i32, 0);
                    (api.fill_polygon)(graphics, brush, square.as_ptr(), square.len() as i32, 0);
                    (api.delete_brush)(brush);
                }
            }
        }
        Icon::Image => {
            lines(&[
                point(x(3.8), y(5.4)),
                point(x(20.2), y(5.4)),
                point(x(20.2), y(18.6)),
                point(x(3.8), y(18.6)),
                point(x(3.8), y(5.4)),
            ]);
            dot(8.6, 9.6, 1.3);
            lines(&[
                point(x(4.6), y(17.2)),
                point(x(9.8), y(12.4)),
                point(x(13.0), y(15.4)),
                point(x(15.8), y(12.6)),
                point(x(19.4), y(16.4)),
            ]);
        }
    }
}

/// Largest frame of a complete ICO container: `(side, frame bytes)`, where a
/// zero width byte means 256 px. Highest resolution keeps the most logo
/// detail before the icon is box-filtered down to the UI size.
pub fn ico_largest_frame(data: &[u8]) -> Option<(u32, &[u8])> {
    if data.len() < 6 || data[0] != 0 || data[1] != 0 || data[2] != 1 || data[3] != 0 {
        return None;
    }
    let count = u16::from_le_bytes([data[4], data[5]]) as usize;
    if count == 0 || count > 64 {
        return None;
    }
    let directory_end = 6 + count * 16;
    if data.len() < directory_end {
        return None;
    }
    let mut best: Option<(u32, &[u8])> = None;
    for index in 0..count {
        let entry = 6 + index * 16;
        let side = match data[entry] {
            0 => 256u32,
            value => value as u32,
        };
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
        if size == 0
            || offset < directory_end
            || offset.checked_add(size).map_or(true, |end| end > data.len())
        {
            continue;
        }
        if best.map_or(true, |(finest, _)| side > finest) {
            best = Some((side, &data[offset..offset + size]));
        }
    }
    best
}

#[repr(C)]
struct GdipRect {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

/// GDI+ `BitmapData`, filled by `GdipBitmapLockBits` with a pixel pointer.
#[repr(C)]
struct BitmapData {
    width: u32,
    height: u32,
    stride: i32,
    format: i32,
    scan0: *mut c_void,
    reserved: usize,
}

/// Scale straight-alpha BGRA pixels (top-down, 4 bytes per pixel) to the target
/// size and return premultiplied BGRA pixels ready for a 32-bit DIB. Downscaling
/// averages the source area each target pixel covers (box filter), so thin logo
/// strokes stay crisp instead of aliasing; upscaling interpolates linearly in
/// premultiplied space so transparent edges keep clean colours.
fn scale_icon_pixels(src: &[u8], src_w: usize, src_h: usize, dst_w: usize, dst_h: usize) -> Vec<u8> {
    let mut out = vec![0u8; dst_w * dst_h * 4];
    if src_w == 0
        || src_h == 0
        || dst_w == 0
        || dst_h == 0
        || src.len() < src_w * src_h * 4
    {
        return out;
    }
    let write = |dst: &mut [u8], a: f32, b: f32, g: f32, r: f32| {
        let alpha = a.round().clamp(0.0, 255.0);
        dst[0] = (b / 255.0).round().clamp(0.0, alpha) as u8;
        dst[1] = (g / 255.0).round().clamp(0.0, alpha) as u8;
        dst[2] = (r / 255.0).round().clamp(0.0, alpha) as u8;
        dst[3] = alpha as u8;
    };
    if src_w == dst_w && src_h == dst_h {
        for (dst, pixel) in out.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
            let a = pixel[3] as f32;
            write(dst, a, pixel[0] as f32 * a, pixel[1] as f32 * a, pixel[2] as f32 * a);
        }
        return out;
    }
    if dst_w >= src_w && dst_h >= src_h {
        for y in 0..dst_h {
            let fy = (((y as f32 + 0.5) * src_h as f32 / dst_h as f32) - 0.5)
                .clamp(0.0, (src_h - 1) as f32);
            let y0 = fy.floor() as usize;
            let y1 = (y0 + 1).min(src_h - 1);
            let ty = fy - y0 as f32;
            for x in 0..dst_w {
                let fx = (((x as f32 + 0.5) * src_w as f32 / dst_w as f32) - 0.5)
                    .clamp(0.0, (src_w - 1) as f32);
                let x0 = fx.floor() as usize;
                let x1 = (x0 + 1).min(src_w - 1);
                let tx = fx - x0 as f32;
                let (mut a, mut b, mut g, mut r) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
                for (sy, wy) in [(y0, 1.0 - ty), (y1, ty)] {
                    for (sx, wx) in [(x0, 1.0 - tx), (x1, tx)] {
                        let p = &src[(sy * src_w + sx) * 4..];
                        let pa = p[3] as f32;
                        let w = wx * wy;
                        a += pa * w;
                        b += p[0] as f32 * pa * w;
                        g += p[1] as f32 * pa * w;
                        r += p[2] as f32 * pa * w;
                    }
                }
                write(&mut out[(y * dst_w + x) * 4..], a, b, g, r);
            }
        }
        return out;
    }
    let spans = |src_n: usize, dst_n: usize| -> Vec<Vec<(usize, f32)>> {
        (0..dst_n)
            .map(|i| {
                let start = i as f32 * src_n as f32 / dst_n as f32;
                let end = (i + 1) as f32 * src_n as f32 / dst_n as f32;
                let mut span = Vec::new();
                let mut s = start.floor() as usize;
                while s < src_n && (s as f32) < end {
                    let lo = start.max(s as f32);
                    let hi = end.min((s + 1) as f32);
                    if hi > lo {
                        span.push((s, (hi - lo) / (end - start)));
                    }
                    s += 1;
                }
                span
            })
            .collect()
    };
    let xs = spans(src_w, dst_w);
    let ys = spans(src_h, dst_h);
    for y in 0..dst_h {
        for x in 0..dst_w {
            let (mut a, mut b, mut g, mut r) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for &(sy, wy) in &ys[y] {
                for &(sx, wx) in &xs[x] {
                    let p = &src[(sy * src_w + sx) * 4..];
                    let pa = p[3] as f32;
                    let w = wx * wy;
                    a += pa * w;
                    b += p[0] as f32 * pa * w;
                    g += p[1] as f32 * pa * w;
                    r += p[2] as f32 * pa * w;
                }
            }
            write(&mut out[(y * dst_w + x) * 4..], a, b, g, r);
        }
    }
    out
}

/// Build a 32-bit alpha HICON from premultiplied BGRA pixels (top-down rows).
unsafe fn icon_from_premultiplied(pixels: &[u8], size: usize) -> HICON {
    if size == 0 || size > 256 || pixels.len() < size * size * 4 {
        return ptr::null_mut();
    }
    let dc = unsafe { CreateCompatibleDC(ptr::null_mut()) };
    if dc.is_null() {
        return ptr::null_mut();
    }
    let mut info = BitmapInfo {
        header: BitmapInfoHeader {
            size: 40,
            width: size as i32,
            // Negative height asks for top-down rows, the order of `pixels`.
            height: -(size as i32),
            planes: 1,
            bit_count: 32,
            compression: 0,
            size_image: 0,
            x_ppm: 0,
            y_ppm: 0,
            clr_used: 0,
            clr_important: 0,
        },
        colors: [0],
    };
    let mut bits: *mut c_void = ptr::null_mut();
    let color = unsafe {
        CreateDIBSection(
            dc,
            &mut info as *mut BitmapInfo as *const c_void,
            0,
            &mut bits,
            ptr::null_mut(),
            0,
        )
    };
    let mut icon: HICON = ptr::null_mut();
    if !color.is_null() && !bits.is_null() {
        unsafe { ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u8, size * size * 4) };
        let mask_stride = ((size + 15) / 16) * 2;
        let mask = vec![0u8; mask_stride * size];
        let hbm_mask = unsafe {
            CreateBitmap(size as i32, size as i32, 1, 1, mask.as_ptr() as *const c_void)
        };
        if !hbm_mask.is_null() {
            let icon_info = ICONINFO {
                f_icon: 1,
                x_hotspot: 0,
                y_hotspot: 0,
                hbm_mask,
                hbm_color: color,
            };
            icon = unsafe { CreateIconIndirect(&icon_info) };
            unsafe { DeleteObject(hbm_mask) };
        }
        unsafe { DeleteObject(color) };
    }
    unsafe { DeleteDC(dc) };
    icon
}

/// Load a cached ICO file as a HICON already scaled to `target` pixels. The
/// largest frame is decoded with GDI+ and box-filtered down with premultiplied
/// alpha, so painting is one exact-size `DrawIconEx` blit with no per-frame
/// GDI+ work. Null when the file is not a usable icon.
pub unsafe fn favicon_icon(path: &std::path::Path, target: i32) -> HICON {
    let Ok(data) = std::fs::read(path) else {
        return ptr::null_mut();
    };
    let Some((side, frame)) = ico_largest_frame(&data) else {
        return ptr::null_mut();
    };
    let target = target.clamp(1, 256) as usize;
    let side = side.clamp(1, 256) as i32;
    let source = unsafe {
        CreateIconFromResourceEx(frame.as_ptr(), frame.len() as u32, 1, 0x0003_0000, side, side, 0)
    };
    if source.is_null() {
        return ptr::null_mut();
    }
    let Some(api) = api() else {
        unsafe { DestroyIcon(source) };
        return ptr::null_mut();
    };
    let mut bitmap: *mut c_void = ptr::null_mut();
    if unsafe { (api.create_bitmap_from_hicon)(source, &mut bitmap) } != 0 || bitmap.is_null() {
        unsafe { DestroyIcon(source) };
        return ptr::null_mut();
    }
    let mut width = 0u32;
    let mut height = 0u32;
    let sized = unsafe {
        (api.get_image_width)(bitmap, &mut width) == 0
            && (api.get_image_height)(bitmap, &mut height) == 0
    };
    if !sized || width == 0 || height == 0 || width > 1024 || height > 1024 {
        unsafe {
            (api.dispose_image)(bitmap);
            DestroyIcon(source);
        }
        return ptr::null_mut();
    }
    // Straight 32bpp ARGB is the GDI+ canonical format; lock it read-only and
    // copy the rows top-down (stride can be negative for bottom-up bitmaps).
    let rect = GdipRect {
        x: 0,
        y: 0,
        width: width as i32,
        height: height as i32,
    };
    let mut locked = BitmapData {
        width: 0,
        height: 0,
        stride: 0,
        format: 0,
        scan0: ptr::null_mut(),
        reserved: 0,
    };
    let mut pixels: Vec<u8> = Vec::new();
    const PIXEL_FORMAT_32BPP_ARGB: i32 = 0x0026_200A;
    const IMAGE_LOCK_READ: u32 = 1;
    let locked_ok = unsafe {
        (api.bitmap_lock_bits)(bitmap, &rect, IMAGE_LOCK_READ, PIXEL_FORMAT_32BPP_ARGB, &mut locked)
    } == 0
        && !locked.scan0.is_null();
    if locked_ok {
        let stride = locked.stride;
        let row_bytes = width as usize * 4;
        if (stride.unsigned_abs() as usize) >= row_bytes {
            pixels.resize(row_bytes * height as usize, 0);
            for y in 0..height as usize {
                let row = unsafe { locked.scan0.cast::<u8>().offset(y as isize * stride as isize) };
                unsafe {
                    ptr::copy_nonoverlapping(row, pixels.as_mut_ptr().add(y * row_bytes), row_bytes)
                };
            }
        }
        unsafe { (api.bitmap_unlock_bits)(bitmap, &mut locked) };
    }
    unsafe {
        (api.dispose_image)(bitmap);
        DestroyIcon(source);
    }
    if pixels.is_empty() {
        return ptr::null_mut();
    }
    // Center-crop to a square (wrapped PNGs may not be square), then scale.
    let (src_w, src_h) = (width as usize, height as usize);
    let crop = src_w.min(src_h);
    let square = if src_w == crop && src_h == crop {
        pixels
    } else {
        let ox = (src_w - crop) / 2;
        let oy = (src_h - crop) / 2;
        let mut cropped = vec![0u8; crop * crop * 4];
        for y in 0..crop {
            let from = ((y + oy) * src_w + ox) * 4;
            cropped[y * crop * 4..(y + 1) * crop * 4]
                .copy_from_slice(&pixels[from..from + crop * 4]);
        }
        cropped
    };
    let scaled = scale_icon_pixels(&square, crop, crop, target, target);
    unsafe { icon_from_premultiplied(&scaled, target) }
}

/// Draw a pre-scaled site icon at exactly `size` x `size` pixels. This is one
/// GDI icon blit that honours the alpha channel, so painting a tab strip or
/// bookmark row allocates nothing.
pub unsafe fn draw_favicon(dc: HDC, hicon: HICON, x: i32, y: i32, size: i32) -> bool {
    !hicon.is_null()
        && size > 0
        && unsafe { DrawIconEx(dc, x, y, hicon, size, size, 0, ptr::null_mut(), DI_NORMAL) } != 0
}

/// Header of a 24-bit DIB (`BITMAPINFOHEADER` plus one palette slot).
#[repr(C)]
struct BitmapInfoHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    size_image: u32,
    x_ppm: i32,
    y_ppm: i32,
    clr_used: u32,
    clr_important: u32,
}

#[repr(C)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colors: [u32; 1],
}

/// Decode one image file (PNG, JPEG, GIF, BMP, TIFF and friends) with GDI+
/// into a 24-bit bottom-up DIB: `(width, height, pixels)` where each row is
/// padded to a 4-byte boundary. Transparent pixels become opaque black.
pub unsafe fn decode_image_dib(
    path: &std::path::Path,
) -> Result<(u32, u32, Vec<u8>), String> {
    let Some(api) = api() else {
        return Err("image decoder unavailable".to_string());
    };
    let wide_path = wide(&path.to_string_lossy());
    let mut bitmap: *mut c_void = ptr::null_mut();
    if unsafe { (api.create_bitmap_from_file)(wide_path.as_ptr(), &mut bitmap) } != 0
        || bitmap.is_null()
    {
        return Err("image format is not supported".to_string());
    }
    let mut width = 0u32;
    let mut height = 0u32;
    let sized = unsafe {
        (api.get_image_width)(bitmap, &mut width) == 0
            && (api.get_image_height)(bitmap, &mut height) == 0
    };
    if !sized || width == 0 || height == 0 {
        unsafe {
            (api.dispose_image)(bitmap);
        }
        return Err("image has no usable size".to_string());
    }
    if width > 16_384 || height > 16_384 || width as u64 * height as u64 > 80_000_000 {
        unsafe {
            (api.dispose_image)(bitmap);
        }
        return Err("image is too large".to_string());
    }
    let mut hbitmap: *mut c_void = ptr::null_mut();
    let converted = unsafe {
        (api.create_hbitmap_from_bitmap)(bitmap, &mut hbitmap, 0xFF00_0000) == 0
            && !hbitmap.is_null()
    };
    unsafe {
        (api.dispose_image)(bitmap);
    }
    if !converted {
        return Err("image could not be decoded".to_string());
    }
    let stride = ((width as usize * 3) + 3) & !3;
    let mut pixels = vec![0u8; stride * height as usize];
    let mut info = BitmapInfo {
        header: BitmapInfoHeader {
            size: 40,
            width: width as i32,
            height: height as i32,
            planes: 1,
            bit_count: 24,
            compression: 0,
            size_image: 0,
            x_ppm: 2835,
            y_ppm: 2835,
            clr_used: 0,
            clr_important: 0,
        },
        colors: [0],
    };
    let dc = unsafe { CreateCompatibleDC(ptr::null_mut()) };
    let mut lines = 0i32;
    if !dc.is_null() {
        let old = unsafe { SelectObject(dc, hbitmap) };
        lines = unsafe {
            GetDIBits(
                dc,
                hbitmap,
                0,
                height,
                pixels.as_mut_ptr() as *mut c_void,
                &mut info as *mut BitmapInfo as *mut c_void,
                0,
            )
        };
        unsafe {
            SelectObject(dc, old);
            DeleteDC(dc);
        }
    }
    unsafe {
        DeleteObject(hbitmap);
    }
    if lines != height as i32 {
        return Err("image could not be decoded".to_string());
    }
    Ok((width, height, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ico(frames: &[(u8, &[u8])]) -> Vec<u8> {
        let mut out = vec![0, 0, 1, 0];
        out.extend_from_slice(&(frames.len() as u16).to_le_bytes());
        let mut offset = 6 + frames.len() * 16;
        for (side, frame) in frames {
            out.extend_from_slice(&[*side, *side, 0, 0, 1, 0, 32, 0]);
            out.extend_from_slice(&(frame.len() as u32).to_le_bytes());
            out.extend_from_slice(&(offset as u32).to_le_bytes());
            offset += frame.len();
        }
        for (_, frame) in frames {
            out.extend_from_slice(frame);
        }
        out
    }

    #[test]
    fn ico_largest_frame_prefers_the_highest_resolution_art() {
        let data = ico(&[(16, b"sixteen"), (32, b"thirtytwo"), (48, b"forty-each"), (0, b"big")]);
        assert_eq!(ico_largest_frame(&data), Some((256, &b"big"[..])));
        let no_big = ico(&[(16, b"sixteen"), (48, b"forty-each"), (32, b"thirtytwo")]);
        assert_eq!(ico_largest_frame(&no_big), Some((48, &b"forty-each"[..])));
        let lone = ico(&[(16, b"only")]);
        assert_eq!(ico_largest_frame(&lone), Some((16, &b"only"[..])));
        assert_eq!(ico_largest_frame(b"not an icon"), None);
        assert_eq!(ico_largest_frame(&[0, 0, 1, 0, 0, 0]), None);
        let mut truncated = data.clone();
        truncated.truncate(truncated.len() - 3);
        assert_eq!(ico_largest_frame(&truncated), Some((48, &b"forty-each"[..])));
    }

    #[test]
    fn icon_scaling_averages_area_and_keeps_premultiplied_alpha() {
        // Two opaque pixels, red and blue, average to premultiplied BGRA.
        let src = [0, 0, 255, 255, 255, 0, 0, 255];
        let out = scale_icon_pixels(&src, 2, 1, 1, 1);
        assert_eq!(out, vec![128, 0, 128, 255]);
        // A transparent pixel contributes no colour, only its zero alpha.
        let half = [255, 255, 255, 255, 0, 0, 0, 0];
        let out = scale_icon_pixels(&half, 2, 1, 1, 1);
        assert_eq!(out, vec![128, 128, 128, 128]);
        // 1:1 keeps pixels but premultiplies partially transparent ones.
        let one = [200, 100, 50, 128];
        assert_eq!(scale_icon_pixels(&one, 1, 1, 1, 1), vec![100, 50, 25, 128]);
        // 2x2 block scaling: two opaque white, one opaque black and one
        // transparent pixel average to half-white colour at 75% coverage.
        let block = [
            0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 0, 0,
        ];
        let out = scale_icon_pixels(&block, 2, 2, 1, 1);
        assert_eq!(out, vec![128, 128, 128, 191]);
        // Upscaling a single opaque pixel repeats it; transparent edges stay clean.
        let up = scale_icon_pixels(&[10, 20, 30, 255], 1, 1, 2, 2);
        assert_eq!(up, vec![10, 20, 30, 255, 10, 20, 30, 255, 10, 20, 30, 255, 10, 20, 30, 255]);
        // Degenerate input never panics.
        assert!(scale_icon_pixels(&[], 0, 0, 2, 2).iter().all(|byte| *byte == 0));
    }
}
