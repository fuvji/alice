//! Minimal Win32 bindings for the native shell.
//!
//! The GNU toolchain here has import libraries but no assembler, so this module
//! declares only the functions Alice actually calls. It links against the
//! import libraries shipped in the rustup self-contained sysroot.

#![allow(non_snake_case, non_camel_case_types, dead_code)]

use std::ffi::c_void;

pub type HWND = *mut c_void;
pub type HINSTANCE = *mut c_void;
pub type HICON = *mut c_void;
pub type HCURSOR = *mut c_void;
pub type HBRUSH = *mut c_void;
pub type HFONT = *mut c_void;
pub type HDC = *mut c_void;
pub type HANDLE = *mut c_void;
pub type HMENU = *mut c_void;
pub type HRGN = *mut c_void;
pub type HMONITOR = *mut c_void;
pub type HKEY = *mut c_void;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type HRESULT = i32;
pub type WNDPROC = Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SIZE {
    pub cx: i32,
    pub cy: i32,
}

#[repr(C)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: u32,
    pub w_param: WPARAM,
    pub l_param: LPARAM,
    pub time: u32,
    pub pt: POINT,
    pub private: u32,
}

#[repr(C)]
pub struct TRACKMOUSEEVENT {
    pub cb_size: u32,
    pub flags: u32,
    pub hwnd: HWND,
    pub hover_time: u32,
}

#[repr(C)]
pub struct PROCESSENTRY32W {
    pub dw_size: u32,
    pub cnt_usage: u32,
    pub th32_process_id: u32,
    pub th32_default_heap_id: usize,
    pub th32_module_id: u32,
    pub cnt_threads: u32,
    pub th32_parent_process_id: u32,
    pub pc_pri_class_base: i32,
    pub dw_flags: u32,
    pub sz_exe_file: [u16; 260],
}

#[repr(C)]
pub struct STARTUPINFOW {
    pub cb: u32,
    pub lpReserved: *mut u16,
    pub lpDesktop: *mut u16,
    pub lpTitle: *mut u16,
    pub dwX: u32,
    pub dwY: u32,
    pub dwXSize: u32,
    pub dwYSize: u32,
    pub dwXCountChars: u32,
    pub dwYCountChars: u32,
    pub dwFillAttribute: u32,
    pub dwFlags: u32,
    pub wShowWindow: u16,
    pub cbReserved2: u16,
    pub lpReserved2: *mut u8,
    pub hStdInput: HANDLE,
    pub hStdOutput: HANDLE,
    pub hStdError: HANDLE,
}

#[repr(C)]
pub struct PROCESS_INFORMATION {
    pub hProcess: HANDLE,
    pub hThread: HANDLE,
    pub dwProcessId: u32,
    pub dwThreadId: u32,
}

#[repr(C)]
pub struct COPYDATASTRUCT {
    pub dw_data: usize,
    pub cb_data: u32,
    pub lp_data: *mut c_void,
}

#[repr(C)]
pub struct MONITORINFO {
    pub cb_size: u32,
    pub rc_monitor: RECT,
    pub rc_work: RECT,
    pub dw_flags: u32,
}

pub const MONITOR_DEFAULTTONEAREST: u32 = 2;

pub const TME_LEAVE: u32 = 0x0000_0002;
pub const SRCCOPY: u32 = 0x00CC_0020;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_ACTIVATE: u32 = 0x0006;
pub const WA_INACTIVE: usize = 0;

#[repr(C)]
pub struct WNDCLASSW {
    pub style: u32,
    pub lpfnWndProc: WNDPROC,
    pub cb_cls_extra: i32,
    pub cb_wnd_extra: i32,
    pub h_instance: HINSTANCE,
    pub h_icon: HICON,
    pub h_cursor: HCURSOR,
    pub hbr_background: HBRUSH,
    pub lpsz_menu_name: *const u16,
    pub lpsz_class_name: *const u16,
}

#[repr(C)]
pub struct PAINTSTRUCT {
    pub hdc: HDC,
    pub f_erase: i32,
    pub rc_paint: RECT,
    pub f_restore: i32,
    pub f_inc_update: i32,
    pub reserved: [u8; 32],
}

#[repr(C)]
pub struct DRAWITEMSTRUCT {
    pub ctl_type: u32,
    pub ctl_id: u32,
    pub item_id: u32,
    pub item_action: u32,
    pub item_state: u32,
    pub hwnd_item: HWND,
    pub hdc: HDC,
    pub rc_item: RECT,
    pub item_data: usize,
}

// Window styles and messages.
pub const CS_HREDRAW: u32 = 0x0002;
pub const CS_VREDRAW: u32 = 0x0001;
pub const CS_DROPSHADOW: u32 = 0x0002_0000;
pub const CS_DBLCLKS: u32 = 0x0008;
pub const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
pub const WS_POPUP: u32 = 0x8000_0000;
pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
pub const WS_CAPTION: u32 = 0x00C0_0000;
pub const WS_SYSMENU: u32 = 0x0008_0000;
pub const WS_EX_DLGMODALFRAME: u32 = 0x0000_0001;
pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const WS_CLIPCHILDREN: u32 = 0x0200_0000;
pub const WS_TABSTOP: u32 = 0x0001_0000;
pub const WS_BORDER: u32 = 0x0080_0000;
pub const WS_MAXIMIZE: u32 = 0x0100_0000;
pub const WS_MINIMIZE: u32 = 0x2000_0000;
pub const WS_EX_WINDOWEDGE: u32 = 0x0000_0100;
pub const WS_EX_CLIENTEDGE: u32 = 0x0000_0200;
pub const ES_AUTOHSCROLL: u32 = 0x0080;
pub const BS_OWNERDRAW: u32 = 0x0000_000B;
pub const BS_FLAT: u32 = 0x0000_8000;
pub const CW_USEDEFAULT: i32 = 0x8000_0000u32 as i32;
pub const SW_SHOW: i32 = 5;
pub const SW_SHOWNOACTIVATE: i32 = 4;
pub const SW_SHOWMAXIMIZED: i32 = 3;
pub const SW_MAXIMIZE: i32 = 3;
pub const SW_HIDE: i32 = 0;
pub const SW_RESTORE: i32 = 9;
pub const ERROR_ALREADY_EXISTS: u32 = 183;
pub const SWP_NOZORDER: u32 = 0x0004;
pub const SWP_NOACTIVATE: u32 = 0x0010;
pub const SWP_FRAMECHANGED: u32 = 0x0020;
pub const SWP_SHOWWINDOW: u32 = 0x0040;
pub const GWL_STYLE: i32 = -16;
pub const GWL_EXSTYLE: i32 = -20;
pub const HWND_TOPMOST: HWND = -1isize as HWND;
pub const HWND_NOTOPMOST: HWND = -2isize as HWND;
pub const SM_CXICON: i32 = 11;
pub const SM_CXSMICON: i32 = 49;

pub const WM_CREATE: u32 = 0x0001;
pub const WM_DESTROY: u32 = 0x0002;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_SETFOCUS: u32 = 0x0007;
pub const WM_KILLFOCUS: u32 = 0x0008;
pub const WM_PAINT: u32 = 0x000F;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_GETMINMAXINFO: u32 = 0x0024;
pub const WM_NULL: u32 = 0x0000;
pub const WM_DRAWITEM: u32 = 0x002B;
pub const WM_COMMAND: u32 = 0x0111;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_CHAR: u32 = 0x0102;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_COPYDATA: u32 = 0x004A;
pub const WM_CAPTURECHANGED: u32 = 0x0215;
pub const WM_MOUSELEAVE: u32 = 0x02A3;
pub const WM_DPICHANGED: u32 = 0x02E0;
pub const WM_MBUTTONDOWN: u32 = 0x0207;
pub const WM_CONTEXTMENU: u32 = 0x007B;
pub const WM_CTLCOLORSTATIC: u32 = 0x0138;
pub const WM_CUT: u32 = 0x0300;
pub const WM_COPY: u32 = 0x0301;
pub const WM_PASTE: u32 = 0x0302;
pub const WM_CLEAR: u32 = 0x0303;
pub const WM_UNDO: u32 = 0x0304;
pub const WM_SETFONT: u32 = 0x0030;
pub const WM_SETICON: u32 = 0x0080;
pub const WM_CTLCOLOREDIT: u32 = 0x0133;
pub const WM_CTLCOLORBTN: u32 = 0x0135;
pub const EM_SETSEL: u32 = 0x00B1;
pub const BN_CLICKED: u16 = 0;
pub const MF_STRING: u32 = 0x0000;
pub const MF_SEPARATOR: u32 = 0x0800;
pub const MF_CHECKED: u32 = 0x0008;
pub const MF_UNCHECKED: u32 = 0x0000;
pub const TPM_RETURNCMD: u32 = 0x0100;
pub const TPM_RIGHTBUTTON: u32 = 0x0002;
pub const TPM_RIGHTALIGN: u32 = 0x0008;
pub const GWLP_WNDPROC: i32 = -4;

pub const ODS_SELECTED: u32 = 0x0001;
pub const ODS_DISABLED: u32 = 0x0004;
pub const DT_CENTER: u32 = 0x0001;
pub const DT_VCENTER: u32 = 0x0004;
pub const DT_TOP: u32 = 0x0000;
pub const DT_BOTTOM: u32 = 0x0008;
pub const DT_SINGLELINE: u32 = 0x0020;
pub const DT_LEFT: u32 = 0x0000;
pub const DT_RIGHT: u32 = 0x0002;
pub const DT_END_ELLIPSIS: u32 = 0x8000;
pub const DT_NOPREFIX: u32 = 0x0800;
pub const DT_CALCRECT: u32 = 0x0400;
pub const CF_UNICODETEXT: u32 = 13;
pub const GMEM_MOVEABLE: u32 = 0x0002;
pub const SPI_SETDESKWALLPAPER: u32 = 0x0014;
pub const SPIF_UPDATEINIFILE: u32 = 0x01;
pub const SPIF_SENDCHANGE: u32 = 0x02;

pub const VK_LBUTTON: i32 = 0x01;
pub const MK_LBUTTON: u32 = 0x0001;
pub const VK_RETURN: i32 = 0x0D;
pub const VK_ESCAPE: i32 = 0x1B;
pub const VK_UP: i32 = 0x26;
pub const VK_DOWN: i32 = 0x28;
pub const VK_END: i32 = 0x23;
pub const VK_HOME: i32 = 0x24;
pub const VK_SHIFT: i32 = 0x10;
pub const VK_TAB: i32 = 0x09;
pub const VK_LEFT: i32 = 0x25;
pub const VK_RIGHT: i32 = 0x27;
pub const VK_F5: i32 = 0x74;
pub const VK_F11: i32 = 0x7A;
pub const VK_CONTROL: i32 = 0x11;
pub const VK_MENU: i32 = 0x12;
pub const VK_L: i32 = 0x4C;
pub const VK_R: i32 = 0x52;
pub const VK_T: i32 = 0x54;
pub const VK_W: i32 = 0x57;

pub const DEFAULT_CHARSET: u32 = 1;
pub const CLEARTYPE_QUALITY: u32 = 5;
pub const FF_DONTCARE: u32 = 0;
pub const DEFAULT_PITCH: u32 = 0;
pub const FW_THIN: i32 = 100;
pub const FW_LIGHT: i32 = 300;
pub const FW_NORMAL: i32 = 400;
pub const FW_SEMIBOLD: i32 = 600;

pub const IDC_ARROW: *const u16 = 32512 as *const u16;
pub const IMAGE_ICON: u32 = 1;
pub const LR_LOADFROMFILE: u32 = 0x0010;
pub const DI_NORMAL: u32 = 0x0003;
pub const SW_SHOWNORMAL: i32 = 1;
pub const ICON_SMALL: usize = 0;
pub const ICON_BIG: usize = 1;
pub const S_OK: HRESULT = 0;

pub const MB_OK: u32 = 0x0000;
pub const MB_ICONERROR: u32 = 0x0010;

#[repr(C)]
pub struct ICONINFO {
    pub f_icon: i32,
    pub x_hotspot: u32,
    pub y_hotspot: u32,
    pub hbm_mask: *mut c_void,
    pub hbm_color: *mut c_void,
}

#[repr(C)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

#[link(name = "user32")]
unsafe extern "system" {
    pub fn RegisterClassW(class: *const WNDCLASSW) -> u16;
    pub fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: HWND,
        menu: HMENU,
        instance: HINSTANCE,
        param: *mut c_void,
    ) -> HWND;
    pub fn DefWindowProcW(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    pub fn ShowWindow(hwnd: HWND, command: i32) -> i32;
    pub fn UpdateWindow(hwnd: HWND) -> i32;
    pub fn GetMessageW(msg: *mut MSG, hwnd: HWND, min: u32, max: u32) -> i32;
    pub fn TranslateMessage(msg: *const MSG) -> i32;
    pub fn DispatchMessageW(msg: *const MSG) -> LRESULT;
    pub fn PostQuitMessage(code: i32);
    pub fn DestroyWindow(hwnd: HWND) -> i32;
    pub fn LoadCursorW(instance: HINSTANCE, name: *const u16) -> HCURSOR;
    pub fn DestroyIcon(icon: HICON) -> i32;
    pub fn CreateIconIndirect(info: *const ICONINFO) -> HICON;
    pub fn CreateIconFromResourceEx(
        bits: *const u8,
        size: u32,
        icon: i32,
        version: u32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> HICON;
    pub fn GetSystemMetrics(index: i32) -> i32;
    pub fn GetDpiForSystem() -> u32;
    pub fn SystemParametersInfoW(
        action: u32,
        param: u32,
        data: *mut c_void,
        win_ini: u32,
    ) -> i32;
    pub fn SetWindowPos(
        hwnd: HWND,
        insert_after: HWND,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
    pub fn LoadImageW(
        instance: HINSTANCE,
        name: *const u16,
        kind: u32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> *mut c_void;
    pub fn SetWindowLongPtrW(hwnd: HWND, index: i32, value: isize) -> isize;
    pub fn GetWindowLongPtrW(hwnd: HWND, index: i32) -> isize;
    pub fn CallWindowProcW(proc_: WNDPROC, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    pub fn SetWindowTextW(hwnd: HWND, text: *const u16) -> i32;
    pub fn GetWindowTextW(hwnd: HWND, buffer: *mut u16, max: i32) -> i32;
    pub fn GetClassNameW(hwnd: HWND, buffer: *mut u16, max: i32) -> i32;
    pub fn GetWindowThreadProcessId(hwnd: HWND, pid: *mut u32) -> u32;
    pub fn GetWindowTextLengthW(hwnd: HWND) -> i32;
    pub fn SetFocus(hwnd: HWND) -> HWND;
    pub fn GetFocus() -> HWND;
    pub fn GetClientRect(hwnd: HWND, rect: *mut RECT) -> i32;
    pub fn GetDC(hwnd: HWND) -> HDC;
    pub fn ReleaseDC(hwnd: HWND, dc: HDC) -> i32;
    pub fn MoveWindow(hwnd: HWND, x: i32, y: i32, w: i32, h: i32, repaint: i32) -> i32;
    pub fn InvalidateRect(hwnd: HWND, rect: *const RECT, erase: i32) -> i32;
    pub fn BeginPaint(hwnd: HWND, paint: *mut PAINTSTRUCT) -> HDC;
    pub fn EndPaint(hwnd: HWND, paint: *const PAINTSTRUCT) -> i32;
    pub fn FillRect(dc: HDC, rect: *const RECT, brush: HBRUSH) -> i32;
    pub fn DrawTextW(dc: HDC, text: *const u16, len: i32, rect: *mut RECT, flags: u32) -> i32;
    pub fn SetBkMode(dc: HDC, mode: i32) -> i32;
    pub fn SetTextColor(dc: HDC, color: u32) -> u32;
    pub fn SetBkColor(dc: HDC, color: u32) -> u32;
    pub fn MessageBoxW(hwnd: HWND, text: *const u16, caption: *const u16, flags: u32) -> i32;
    pub fn SendMessageW(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    pub fn EnableWindow(hwnd: HWND, enable: i32) -> i32;
    pub fn GetKeyState(key: i32) -> i16;
    pub fn IsWindow(hwnd: HWND) -> i32;
    pub fn PostMessageW(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> i32;
    pub fn GetDpiForWindow(hwnd: HWND) -> u32;
    pub fn SetProcessDpiAwarenessContext(context: isize) -> i32;
    pub fn GetCursorPos(point: *mut POINT) -> i32;
    pub fn GetWindowRect(hwnd: HWND, rect: *mut RECT) -> i32;
    pub fn GetWindow(hwnd: HWND, command: u32) -> HWND;
    pub fn ClientToScreen(hwnd: HWND, point: *mut POINT) -> i32;
    pub fn ScreenToClient(hwnd: HWND, point: *mut POINT) -> i32;
    pub fn TrackMouseEvent(track: *mut TRACKMOUSEEVENT) -> i32;
    pub fn AdjustWindowRectEx(rect: *mut RECT, style: u32, menu: i32, ex_style: u32) -> i32;
    pub fn IsDialogMessageW(hwnd: HWND, msg: *mut MSG) -> i32;
    pub fn OpenClipboard(owner: HWND) -> i32;
    pub fn EmptyClipboard() -> i32;
    pub fn SetClipboardData(format: u32, data: HANDLE) -> HANDLE;
    pub fn GetClipboardData(format: u32) -> HANDLE;
    pub fn CloseClipboard() -> i32;
    pub fn SetForegroundWindow(hwnd: HWND) -> i32;
    pub fn FindWindowW(class_name: *const u16, window_name: *const u16) -> HWND;
    pub fn SetWindowRgn(hwnd: HWND, region: HRGN, redraw: i32) -> i32;
    pub fn SetCapture(hwnd: HWND) -> HWND;
    pub fn ReleaseCapture() -> i32;
    pub fn CreatePopupMenu() -> HMENU;
    pub fn DestroyMenu(menu: HMENU) -> i32;
    pub fn AppendMenuW(menu: HMENU, flags: u32, id: usize, text: *const u16) -> i32;
    pub fn TrackPopupMenu(
        menu: HMENU,
        flags: u32,
        x: i32,
        y: i32,
        reserved: i32,
        hwnd: HWND,
        rect: *const RECT,
    ) -> i32;
    pub fn DrawIconEx(
        dc: HDC,
        x: i32,
        y: i32,
        icon: HICON,
        width: i32,
        height: i32,
        step: i32,
        flicker: HBRUSH,
        flags: u32,
    ) -> i32;
    pub fn SetTimer(hwnd: HWND, id: usize, elapse: u32, func: *mut c_void) -> usize;
    pub fn KillTimer(hwnd: HWND, id: usize) -> i32;
    pub fn GetForegroundWindow() -> HWND;
    pub fn IsIconic(hwnd: HWND) -> i32;
    pub fn MonitorFromWindow(hwnd: HWND, flags: u32) -> HMONITOR;
    pub fn GetMonitorInfoW(monitor: HMONITOR, info: *mut MONITORINFO) -> i32;
    pub fn EnumWindows(
        callback: unsafe extern "system" fn(HWND, LPARAM) -> i32,
        lparam: LPARAM,
    ) -> i32;
    pub fn SetWindowsHookExW(
        id_hook: i32,
        proc_: *mut c_void,
        instance: HINSTANCE,
        thread_id: u32,
    ) -> *mut c_void;
    pub fn UnhookWindowsHookEx(hook: *mut c_void) -> i32;
    pub fn CallNextHookEx(hook: *mut c_void, code: i32, w: WPARAM, l: LPARAM) -> LRESULT;
    pub fn GetAsyncKeyState(key: i32) -> i16;
    pub fn IsWindowVisible(hwnd: HWND) -> i32;
    pub fn IsZoomed(hwnd: HWND) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    pub fn CreateSolidBrush(color: u32) -> HBRUSH;
    pub fn CreateRoundRectRgn(
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        width: i32,
        height: i32,
    ) -> HRGN;
    pub fn FillRgn(dc: HDC, region: HRGN, brush: HBRUSH) -> i32;
    pub fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike_out: u32,
        charset: u32,
        out_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch: u32,
        face: *const u16,
    ) -> HFONT;
    pub fn SelectObject(dc: HDC, object: *mut c_void) -> *mut c_void;
    pub fn GetTextExtentPoint32W(
        dc: HDC,
        text: *const u16,
        length: i32,
        size: *mut SIZE,
    ) -> i32;
    pub fn DeleteObject(object: *mut c_void) -> i32;
    pub fn CreateCompatibleDC(dc: HDC) -> HDC;
    pub fn CreateCompatibleBitmap(dc: HDC, width: i32, height: i32) -> *mut c_void;
    pub fn CreateBitmap(
        width: i32,
        height: i32,
        planes: u32,
        bit_count: u32,
        bits: *const c_void,
    ) -> *mut c_void;
    pub fn CreateDIBSection(
        dc: HDC,
        info: *const c_void,
        usage: u32,
        bits: *mut *mut c_void,
        section: *mut c_void,
        offset: u32,
    ) -> *mut c_void;
    pub fn BitBlt(
        dst: HDC,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        src: HDC,
        src_x: i32,
        src_y: i32,
        rop: u32,
    ) -> i32;
    pub fn DeleteDC(dc: HDC) -> i32;
    pub fn GetDIBits(
        dc: HDC,
        bitmap: *mut c_void,
        start: u32,
        lines: u32,
        bits: *mut c_void,
        info: *mut c_void,
        usage: u32,
    ) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn GetModuleHandleW(name: *const u16) -> HINSTANCE;
    pub fn LoadLibraryW(path: *const u16) -> HINSTANCE;
    pub fn GetProcAddress(module: HINSTANCE, name: *const u8) -> *mut c_void;
    pub fn FreeLibrary(module: HINSTANCE) -> i32;
    pub fn CreateMutexW(attributes: *mut c_void, owner: i32, name: *const u16) -> HANDLE;
    pub fn GetLastError() -> u32;
    pub fn CloseHandle(handle: HANDLE) -> i32;
    pub fn ExitProcess(code: u32) -> !;
    pub fn GetTickCount64() -> u64;
    pub fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> HANDLE;
    pub fn Process32FirstW(snapshot: HANDLE, entry: *mut PROCESSENTRY32W) -> i32;
    pub fn Process32NextW(snapshot: HANDLE, entry: *mut PROCESSENTRY32W) -> i32;
    pub fn OpenProcess(access: u32, inherit: i32, pid: u32) -> HANDLE;
    pub fn GetCurrentProcess() -> HANDLE;
    pub fn SetProcessInformation(
        process: HANDLE,
        class: i32,
        info: *mut c_void,
        size: u32,
    ) -> i32;
    pub fn SetProcessWorkingSetSize(
        process: HANDLE,
        minimum: usize,
        maximum: usize,
    ) -> i32;
    pub fn GlobalAlloc(flags: u32, bytes: usize) -> HANDLE;
    pub fn GlobalLock(handle: HANDLE) -> *mut c_void;
    pub fn GlobalUnlock(handle: HANDLE) -> i32;
    pub fn GlobalFree(handle: HANDLE) -> HANDLE;
    pub fn FindResourceW(module: HINSTANCE, name: *const u16, kind: *const u16) -> *mut c_void;
    pub fn LoadResource(module: HINSTANCE, resource: *mut c_void) -> *mut c_void;
    pub fn LockResource(resource: *mut c_void) -> *mut c_void;
    pub fn SizeofResource(module: HINSTANCE, resource: *mut c_void) -> u32;
    pub fn CreateProcessW(
        application_name: *const u16,
        command_line: *mut u16,
        process_attributes: *mut c_void,
        thread_attributes: *mut c_void,
        inherit_handles: i32,
        creation_flags: u32,
        environment: *mut c_void,
        current_directory: *const u16,
        startup_info: *mut STARTUPINFOW,
        process_information: *mut PROCESS_INFORMATION,
    ) -> i32;
    pub fn WaitForSingleObject(handle: HANDLE, milliseconds: u32) -> u32;
    pub fn GetExitCodeProcess(process: HANDLE, exit_code: *mut u32) -> i32;
    pub fn TerminateProcess(process: HANDLE, exit_code: u32) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    pub fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> HRESULT;
    pub fn ShellExecuteW(
        hwnd: HWND,
        operation: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show: i32,
    ) -> HINSTANCE;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    pub fn RegCreateKeyExW(
        key: HKEY,
        subkey: *const u16,
        reserved: u32,
        class: *const u16,
        options: u32,
        sam: u32,
        security: *mut c_void,
        result: *mut HKEY,
        disposition: *mut u32,
    ) -> i32;
    pub fn RegSetValueExW(
        key: HKEY,
        value_name: *const u16,
        reserved: u32,
        kind: u32,
        data: *const u8,
        bytes: u32,
    ) -> i32;
    pub fn RegQueryValueExW(
        key: HKEY,
        value_name: *const u16,
        reserved: *mut u32,
        kind: *mut u32,
        data: *mut u8,
        bytes: *mut u32,
    ) -> i32;
    pub fn RegOpenKeyExW(
        key: HKEY,
        subkey: *const u16,
        options: u32,
        sam: u32,
        result: *mut HKEY,
    ) -> i32;
    pub fn RegCloseKey(key: HKEY) -> i32;
}

/// Predefined `HKEY_CURRENT_USER` (a sign-extended pseudo handle).
pub fn hkey_current_user() -> HKEY {
    (-0x7fff_ffffisize) as HKEY
}

/// Predefined `HKEY_LOCAL_MACHINE` (a sign-extended pseudo handle).
pub fn hkey_local_machine() -> HKEY {
    (-0x7fff_fffeisize) as HKEY
}

#[link(name = "ole32")]
unsafe extern "system" {
    pub fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> HRESULT;
    pub fn CoUninitialize();
    pub fn CoTaskMemAlloc(bytes: usize) -> *mut c_void;
    pub fn CoTaskMemFree(ptr: *mut c_void);
    pub fn CoCreateInstance(
        clsid: *const c_void,
        outer: *mut c_void,
        context: u32,
        iid: *const c_void,
        out: *mut *mut c_void,
    ) -> HRESULT;
}

#[link(name = "oleaut32")]
unsafe extern "system" {
    pub fn SysFreeString(bstr: *mut u16);
}

pub const COINIT_APARTMENTTHREADED: u32 = 0x2;
pub const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: isize = -4;

/// `PROCESS_INFORMATION_CLASS::ProcessPowerThrottling` and the
/// `PROCESS_POWER_THROTTLING_STATE` bits used by Windows efficiency mode
/// (EcoQoS): `EXECUTION_SPEED` schedules the process on low-power cores and
/// `IGNORE_TIMER_RESOLUTION` lets Windows drop high-resolution timer requests.
pub const PROCESS_INFORMATION_CLASS_POWER_THROTTLING: i32 = 4;
pub const PROCESS_POWER_THROTTLING_CURRENT_VERSION: u32 = 1;
pub const PROCESS_POWER_THROTTLING_EXECUTION_SPEED: u32 = 0x1;
pub const PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION: u32 = 0x4;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PROCESS_POWER_THROTTLING_STATE {
    pub version: u32,
    pub control_mask: u32,
    pub state_mask: u32,
}

const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
const PROCESS_SET_QUOTA: u32 = 0x0100;
const PROCESS_SET_INFORMATION: u32 = 0x0200;
const PROCESS_QUERY_INFORMATION: u32 = 0x0400;

/// Running descendants of `root_pid` (the WebView2 browser, renderer, GPU,
/// utility and crashpad helper processes), from one Toolhelp snapshot.
pub unsafe fn descendant_pids(root_pid: u32) -> Vec<u32> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot.is_null() || snapshot == (-1isize) as HANDLE {
        return Vec::new();
    }
    let mut pairs: Vec<(u32, u32)> = Vec::with_capacity(256);
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dw_size = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    if unsafe { Process32FirstW(snapshot, &mut entry) } != 0 {
        loop {
            if entry.th32_process_id != root_pid {
                pairs.push((entry.th32_process_id, entry.th32_parent_process_id));
            }
            if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
                break;
            }
        }
    }
    unsafe { CloseHandle(snapshot) };
    let mut selected: Vec<u32> = vec![root_pid];
    let mut index = 0usize;
    while index < selected.len() {
        let parent = selected[index];
        index += 1;
        for &(pid, ppid) in &pairs {
            if ppid == parent && !selected.contains(&pid) {
                selected.push(pid);
            }
        }
    }
    selected.split_off(1)
}

/// Ask Windows for an efficiency-mode (EcoQoS) state on one process handle.
/// `control_mask` covers both bits, so a zero `state_mask` returns the process
/// to normal speed.
pub unsafe fn set_power_throttling(process: HANDLE, state_mask: u32) -> bool {
    let info = PROCESS_POWER_THROTTLING_STATE {
        version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        control_mask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        state_mask,
    };
    (unsafe {
        SetProcessInformation(
            process,
            PROCESS_INFORMATION_CLASS_POWER_THROTTLING,
            &info as *const PROCESS_POWER_THROTTLING_STATE as *mut c_void,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    }) != 0
}

/// Apply an efficiency-mode state to every descendant of `root_pid`, so the
/// whole app tree (Alice's WebView2 processes) runs at the same power level.
/// Returns how many child processes accepted the state.
pub unsafe fn set_tree_power_throttling(root_pid: u32, state_mask: u32) -> usize {
    let mut applied = 0usize;
    for pid in unsafe { descendant_pids(root_pid) } {
        let handle = unsafe { OpenProcess(PROCESS_SET_INFORMATION, 0, pid) };
        if handle.is_null() {
            continue;
        }
        if unsafe { set_power_throttling(handle, state_mask) } {
            applied += 1;
        }
        unsafe { CloseHandle(handle) };
    }
    applied
}

/// Trim the working set of this process and every descendant (the WebView2
/// browser, renderer and helper processes). Pages move out of physical RAM
/// while their committed data stays valid; they fault back in on wake.
pub unsafe fn trim_process_tree(root_pid: u32) -> usize {
    let mut pids = unsafe { descendant_pids(root_pid) };
    pids.push(root_pid);
    let mut trimmed = 0usize;
    for pid in pids {
        let handle = unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_QUERY_INFORMATION, 0, pid) };
        if handle.is_null() {
            continue;
        }
        if unsafe { SetProcessWorkingSetSize(handle, usize::MAX, usize::MAX) } != 0 {
            trimmed += 1;
        }
        unsafe { CloseHandle(handle) };
    }
    trimmed
}

/// Trim only this process. Pages move out of physical RAM while their
/// committed data stays valid; used after a hidden tab's view is released.
pub unsafe fn trim_own_working_set() -> bool {
    unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) != 0 }
}

/// NUL-terminated UTF-16, owned by the caller.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub unsafe fn take_com_string(ptr: *mut u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while unsafe { *ptr.add(len) } != 0 {
        len += 1;
    }
    let text = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(ptr, len) });
    unsafe { CoTaskMemFree(ptr as *mut c_void) };
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Child, Command, Stdio};

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtQueryInformationProcess(
            process: HANDLE,
            class: i32,
            info: *mut c_void,
            size: u32,
            len: *mut u32,
        ) -> i32;
    }

    unsafe fn read_flags(pid: u32) -> Option<u32> {
        let handle = unsafe { OpenProcess(PROCESS_QUERY_INFORMATION, 0, pid) };
        if handle.is_null() {
            return None;
        }
        let mut state: PROCESS_POWER_THROTTLING_STATE = unsafe { std::mem::zeroed() };
        let mut len = 0u32;
        let status = unsafe {
            NtQueryInformationProcess(
                handle,
                77,
                &mut state as *mut PROCESS_POWER_THROTTLING_STATE as *mut c_void,
                std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
                &mut len,
            )
        };
        unsafe { CloseHandle(handle) };
        (status == 0).then_some(state.state_mask)
    }

    fn stop(mut child: Child) {
        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn tree_power_throttling_reaches_a_child_process_and_clears_it() {
        // A real child process stands in for the WebView2 helpers, so the
        // walk, the PROCESS_SET_INFORMATION open, the set and the clear are
        // all checked without a browser.
        let child = Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn ping");
        let pid = child.id();
        let root = std::process::id();
        let mut found = false;
        for _ in 0..40 {
            if unsafe { descendant_pids(root) }.contains(&pid) {
                found = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        if !found {
            stop(child);
            panic!("descendant_pids did not list the spawned child");
        }
        assert_eq!(unsafe { read_flags(pid) }, Some(0));
        if unsafe { set_tree_power_throttling(root, 5) } == 0 {
            stop(child);
            panic!("set_tree_power_throttling did not reach the child");
        }
        assert_eq!(unsafe { read_flags(pid) }, Some(5));
        assert!(unsafe { set_tree_power_throttling(root, 0) } >= 1);
        assert_eq!(unsafe { read_flags(pid) }, Some(0));
        stop(child);
    }
}
