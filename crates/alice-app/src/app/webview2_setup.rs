//! WebView2 Runtime check and silent install/repair at startup.
//!
//! The check runs before Alice creates its window: registry `pv` entries for
//! the Evergreen Runtime plus the `GetAvailableCoreWebView2BrowserVersionString`
//! export of the embedded loader. A missing or broken runtime downloads the
//! official Microsoft Evergreen bootstrapper to a temporary file, runs it with
//! `/silent /install` (per-user, because Alice is not elevated) and deletes the
//! file again. The normal startup then continues with no restart.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use super::*;

pub(super) const BOOTSTRAPPER_URL: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";
const CLIENT_KEY: &str = r"Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
const MACHINE_CLIENT_KEY: &str =
    r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
const MACHINE_CLIENT_KEY64: &str =
    r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
const MAX_BOOTSTRAPPER_BYTES: usize = 16 * 1024 * 1024;
const MIN_BOOTSTRAPPER_BYTES: usize = 64 * 1024;
const MAX_INSTALLER_RUNS: u8 = 2;
const INSTALL_TIMEOUT_MS: u32 = 10 * 60 * 1000;
const OFFLINE_RETRY_MS: u64 = 3_000;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const WAIT_TIMEOUT: u32 = 0x0000_0102;
const WM_SETUP_STATUS: u32 = 0x8000 + 41;
const WM_SETUP_DONE: u32 = 0x8000 + 42;
const MB_RETRYCANCEL: u32 = 0x0000_0005;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RuntimeState {
    Ready,
    Missing,
    Broken,
}

impl RuntimeState {
    fn label(self) -> &'static str {
        match self {
            RuntimeState::Ready => "ready",
            RuntimeState::Missing => "missing",
            RuntimeState::Broken => "broken",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    Installing = 0,
    Repairing = 1,
    Offline = 2,
}

impl Status {
    fn text(self) -> &'static str {
        match self {
            Status::Installing => "Installing WebView2…",
            Status::Repairing => "Repairing WebView2…",
            Status::Offline => "No internet. Retrying when it's back.",
        }
    }

    fn from_u8(value: u8) -> Self {
        match value {
            1 => Status::Repairing,
            2 => Status::Offline,
            _ => Status::Installing,
        }
    }
}

enum FlowError {
    Cancelled,
    Failed(String),
}

enum Outcome {
    Ready(PathBuf),
    Cancelled,
    Failed(String),
}

struct Probe {
    state: RuntimeState,
    runtime: Option<PathBuf>,
    loader: Option<String>,
    registered: bool,
}

/// True when a `pv` value names an installed runtime: a version string with at
/// least one nonzero part. Empty, zeroed and malformed values are not installed.
fn pv_is_installed(value: &str) -> bool {
    let text = value.trim();
    if text.is_empty() {
        return false;
    }
    let parts: Vec<&str> = text.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return false;
    }
    if !parts.iter().all(|part| {
        let part = part.trim();
        !part.is_empty() && part.len() <= 6 && part.bytes().all(|b| b.is_ascii_digit())
    }) {
        return false;
    }
    parts
        .iter()
        .any(|part| part.bytes().any(|b| b != b'0'))
}

/// Combine the file check, registry entry and loader answer. A complete folder
/// is enough when no registry entry exists (runtimes installed without
/// EdgeUpdate); a registry entry with no complete folder, or a loader that
/// cannot find the runtime, is a broken install that needs repair.
fn classify(complete: bool, registered: bool, loader: bool, leftovers: bool) -> RuntimeState {
    if complete && (loader || !registered) {
        RuntimeState::Ready
    } else if registered || loader || leftovers {
        RuntimeState::Broken
    } else {
        RuntimeState::Missing
    }
}

fn runtime_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for name in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(name) {
            roots.push(PathBuf::from(base).join(r"Microsoft\EdgeWebView\Application"));
        }
    }
    roots
}

/// Any version-named folder under a runtime root while no complete runtime
/// exists means a partial or removed install, not a fresh machine.
fn runtime_leftovers() -> bool {
    for root in runtime_roots() {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.bytes().next().is_some_and(|b| b.is_ascii_digit()) {
                return true;
            }
        }
    }
    false
}

fn registry_pv(root: HKEY, subkey: &str) -> Option<String> {
    let sub = wide(subkey);
    let mut key: HKEY = ptr::null_mut();
    // KEY_READ: query access works for HKLM keys as a standard user.
    let opened = unsafe { RegOpenKeyExW(root, sub.as_ptr(), 0, 0x0002_0019, &mut key) };
    if opened != 0 || key.is_null() {
        return None;
    }
    let name = wide("pv");
    let mut kind = 0u32;
    let mut buffer = [0u16; 128];
    let mut bytes = (buffer.len() * 2) as u32;
    let queried = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            ptr::null_mut(),
            &mut kind,
            buffer.as_mut_ptr() as *mut u8,
            &mut bytes,
        )
    };
    unsafe { RegCloseKey(key) };
    if queried != 0 || kind != 1 {
        return None;
    }
    let units = (bytes as usize / 2).min(buffer.len());
    Some(
        String::from_utf16_lossy(&buffer[..units])
            .trim_matches('\0')
            .to_string(),
    )
}

fn registry_installed() -> bool {
    [
        (hkey_local_machine(), MACHINE_CLIENT_KEY),
        (hkey_local_machine(), MACHINE_CLIENT_KEY64),
        (hkey_current_user(), CLIENT_KEY),
    ]
    .into_iter()
    .filter_map(|(root, key)| registry_pv(root, key))
    .any(|pv| pv_is_installed(&pv))
}


/// The loader's own answer to "is an Evergreen Runtime installed". The loader
/// is the same embedded copy the engine uses, unpacked on demand.
fn loader_version() -> Option<String> {
    let path = ensure_loader()?;
    let path_w = wide(&path.to_string_lossy());
    let module = unsafe { LoadLibraryW(path_w.as_ptr()) };
    if module.is_null() {
        return None;
    }
    let symbol = unsafe {
        GetProcAddress(
            module,
            b"GetAvailableCoreWebView2BrowserVersionString\0".as_ptr(),
        )
    };
    let version = if symbol.is_null() {
        None
    } else {
        let get: unsafe extern "system" fn(*const u16, *mut *mut u16) -> i32 =
            unsafe { std::mem::transmute(symbol) };
        let mut info: *mut u16 = ptr::null_mut();
        let hr = unsafe { get(ptr::null(), &mut info) };
        if hr < 0 || info.is_null() {
            None
        } else {
            let text = unsafe { take_com_string(info) };
            let text = text.trim().to_string();
            (!text.is_empty()).then_some(text)
        }
    };
    unsafe { FreeLibrary(module) };
    version
}

/// `--webview2-setup-check`: the first two probes (startup check and the flow's
/// own first look) report a fresh machine with no runtime. The probe after the
/// installer runs is real, so the complete first-run path executes while the
/// installed runtime stays untouched on this machine.
static CHECK_MISSING: AtomicUsize = AtomicUsize::new(0);

pub(super) fn force_missing_for_check() {
    CHECK_MISSING.store(2, Ordering::SeqCst);
}

fn probe() -> Probe {
    if CHECK_MISSING
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| left.checked_sub(1))
        .is_ok()
    {
        return Probe {
            state: RuntimeState::Missing,
            runtime: None,
            loader: None,
            registered: false,
        };
    }
    let runtime = find_runtime();
    let registered = registry_installed();
    let loader = loader_version();
    let leftovers = runtime.is_none() && runtime_leftovers();
    let state = classify(runtime.is_some(), registered, loader.is_some(), leftovers);
    Probe {
        state,
        runtime,
        loader,
        registered,
    }
}

/// Read-only probe for the `--webview2-check` mode and CI. Writes the state,
/// runtime folder and loader version to `webview2-check.txt` in the data
/// folder and returns true when the runtime is ready.
pub(super) fn check_report() -> bool {
    let result = probe();
    let mut text = format!("state={}\n", result.state.label());
    if let Some(dir) = &result.runtime {
        text.push_str(&format!("runtime={}\n", dir.display()));
    }
    if let Some(version) = &result.loader {
        text.push_str(&format!("loader={version}\n"));
    }
    text.push_str(&format!("registered={}\n", result.registered));
    let _ = fs::create_dir_all(app_dir());
    let _ = fs::write(app_dir().join("webview2-check.txt"), text);
    result.state == RuntimeState::Ready
}

fn valid_bootstrapper(bytes: &[u8]) -> bool {
    if bytes.len() < MIN_BOOTSTRAPPER_BYTES
        || bytes.len() > MAX_BOOTSTRAPPER_BYTES
        || &bytes[..2] != b"MZ"
    {
        return false;
    }
    let offset = u32::from_le_bytes([bytes[0x3c], bytes[0x3d], bytes[0x3e], bytes[0x3f]]) as usize;
    offset
        .checked_add(4)
        .is_some_and(|end| end <= bytes.len() && &bytes[offset..end] == b"PE\0\0")
}

fn is_offline_error(error: &str) -> bool {
    matches!(
        error,
        "could not open an HTTP session"
            | "could not connect"
            | "could not create the request"
            | "could not send the request"
            | "no response"
            | "HTTP status unavailable"
            | "read failed"
    ) || error.starts_with("HTTP 5")
        || error.starts_with("HTTP 408")
        || error.starts_with("HTTP 429")
}

fn temp_bootstrapper_path() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let seq = NEXT.fetch_add(1, Ordering::SeqCst);
    std::env::temp_dir().join(format!(
        "alice-webview2-setup-{}-{seq}.exe",
        std::process::id()
    ))
}

/// Removes the downloaded bootstrapper on every exit path.
struct TempExe {
    path: PathBuf,
}

impl TempExe {
    fn new(path: PathBuf) -> Self {
        let _ = fs::remove_file(&path);
        Self { path }
    }
}

impl Drop for TempExe {
    fn drop(&mut self) {
        // The just-exited bootstrapper can stay locked for a moment (scanner
        // or installer child), so retry briefly instead of leaving the file.
        for _ in 0..10 {
            if fs::remove_file(&self.path).is_ok() || !self.path.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

fn download_bootstrapper(path: &Path) -> Result<(), String> {
    let bytes = update::http_get(BOOTSTRAPPER_URL, MAX_BOOTSTRAPPER_BYTES)?;
    if !valid_bootstrapper(&bytes) {
        return Err("the downloaded WebView2 installer is not valid".to_string());
    }
    fs::write(path, &bytes).map_err(|error| format!("could not save the WebView2 installer: {error}"))
}

/// Run the downloaded bootstrapper silently, wait for it to finish and return
/// its exit code. No elevation is requested, so the bootstrapper installs the
/// Runtime per-user when Alice is not elevated. A hung installer is stopped
/// after the timeout so startup never waits forever.
fn run_installer_with(
    path: &Path,
    args: &str,
    timeout_ms: u32,
    cancelled: Option<&AtomicBool>,
) -> Result<u32, String> {
    let mut command = wide(&format!("\"{}\" {}", path.display(), args));
    let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
    startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    let mut process: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    let started = unsafe {
        CreateProcessW(
            ptr::null(),
            command.as_mut_ptr(),
            ptr::null_mut(),
            ptr::null_mut(),
            0,
            CREATE_NO_WINDOW,
            ptr::null_mut(),
            ptr::null(),
            &mut startup,
            &mut process,
        )
    };
    if started == 0 {
        return Err(format!(
            "could not start the WebView2 installer (error {})",
            unsafe { GetLastError() }
        ));
    }
    unsafe { CloseHandle(process.hThread) };
    let mut waited = 0u32;
    let code = loop {
        let state = unsafe { WaitForSingleObject(process.hProcess, 200) };
        if state == 0 {
            let mut code = 0u32;
            unsafe { GetExitCodeProcess(process.hProcess, &mut code) };
            break code;
        }
        if state != WAIT_TIMEOUT {
            unsafe {
                CloseHandle(process.hProcess);
            }
            return Err("could not wait for the WebView2 installer".to_string());
        }
        if cancelled.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
            unsafe {
                TerminateProcess(process.hProcess, 1);
                WaitForSingleObject(process.hProcess, 5_000);
                CloseHandle(process.hProcess);
            }
            return Err("the WebView2 installer was cancelled".to_string());
        }
        waited = waited.saturating_add(200);
        if waited >= timeout_ms {
            unsafe {
                TerminateProcess(process.hProcess, 1);
                WaitForSingleObject(process.hProcess, 5_000);
                CloseHandle(process.hProcess);
            }
            return Err("the WebView2 installer timed out".to_string());
        }
    };
    unsafe { CloseHandle(process.hProcess) };
    Ok(code)
}

fn run_installer(path: &Path) -> Result<u32, String> {
    run_installer_with(path, "/silent /install", INSTALL_TIMEOUT_MS, Some(&SETUP_CANCEL))
}

fn wait_retry(milliseconds: u64, cancelled: &AtomicBool) -> bool {
    let mut left = milliseconds;
    while left > 0 {
        if cancelled.load(Ordering::SeqCst) {
            return true;
        }
        let step = left.min(100);
        std::thread::sleep(std::time::Duration::from_millis(step));
        left -= step;
    }
    cancelled.load(Ordering::SeqCst)
}

/// Probe, install or repair until the runtime is ready. Bounded to two
/// installer runs; network failures show the offline status and retry until
/// the connection returns or the user cancels.
fn ensure_flow<P, D, I, S>(
    mut probe: P,
    mut download: D,
    mut install: I,
    mut status: S,
    cancelled: &AtomicBool,
    retry_ms: u64,
    force_repair: bool,
) -> Result<(), FlowError>
where
    P: FnMut() -> RuntimeState,
    D: FnMut(&Path) -> Result<(), String>,
    I: FnMut(&Path) -> Result<u32, String>,
    S: FnMut(Status),
{
    let mut state = probe();
    let mut force = force_repair;
    if state == RuntimeState::Ready && !force {
        return Ok(());
    }
    let temp = TempExe::new(temp_bootstrapper_path());
    let mut runs = 0u8;
    loop {
        if cancelled.load(Ordering::SeqCst) {
            return Err(FlowError::Cancelled);
        }
        if state == RuntimeState::Ready && !force {
            return Ok(());
        }
        if runs >= MAX_INSTALLER_RUNS {
            return Err(FlowError::Failed(
                "WebView2 is still not available after setup.".to_string(),
            ));
        }
        let repairing = runs > 0 || force || state == RuntimeState::Broken;
        let active = if repairing {
            Status::Repairing
        } else {
            Status::Installing
        };
        status(active);
        let mut offline = false;
        loop {
            if cancelled.load(Ordering::SeqCst) {
                return Err(FlowError::Cancelled);
            }
            match download(&temp.path) {
                Ok(()) => break,
                Err(error) if is_offline_error(&error) => {
                    if !offline {
                        status(Status::Offline);
                        offline = true;
                    }
                    if wait_retry(retry_ms, cancelled) {
                        return Err(FlowError::Cancelled);
                    }
                }
                Err(error) => {
                    return Err(FlowError::Failed(format!(
                        "Could not download the WebView2 installer: {error}"
                    )))
                }
            }
        }
        status(active);
        match install(&temp.path) {
            Ok(0) => {}
            Ok(code) => {
                if probe() == RuntimeState::Ready {
                    return Ok(());
                }
                return Err(FlowError::Failed(format!(
                    "The WebView2 installer failed (exit code {code})."
                )));
            }
            Err(error) => {
                if cancelled.load(Ordering::SeqCst) {
                    return Err(FlowError::Cancelled);
                }
                return Err(FlowError::Failed(error));
            }
        }
        runs += 1;
        force = false;
        state = probe();
    }
}

// ---------------------------------------------------------------------------
// Status window: a small dark rounded card with one thin line of text, shown
// only while the runtime is being installed, repaired or retried offline.
// ---------------------------------------------------------------------------

static SETUP_STATUS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static SETUP_CANCEL: AtomicBool = AtomicBool::new(false);
static SETUP_RESULT: Mutex<Option<Result<(), FlowError>>> = Mutex::new(None);

unsafe extern "system" fn setup_wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                paint_setup(hwnd);
                0
            }
            WM_SETUP_STATUS => {
                InvalidateRect(hwnd, ptr::null(), 0);
                0
            }
            WM_SETUP_DONE => {
                DestroyWindow(hwnd);
                0
            }
            WM_CLOSE => {
                SETUP_CANCEL.store(true, Ordering::SeqCst);
                0
            }
            WM_KEYDOWN if w as i32 == VK_ESCAPE => {
                SETUP_CANCEL.store(true, Ordering::SeqCst);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

unsafe fn paint_setup(hwnd: HWND) {
    let mut paint: PAINTSTRUCT = unsafe { std::mem::zeroed() };
    let dc = unsafe { BeginPaint(hwnd, &mut paint) };
    if dc.is_null() {
        return;
    }
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(hwnd, &mut rect) };
    let brush = unsafe { CreateSolidBrush(BG) };
    unsafe { FillRect(dc, &rect, brush) };
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let face = wide("Segoe UI");
    let font = unsafe {
        CreateFontW(
            -sc(dpi, 13),
            0,
            0,
            0,
            UI_FONT_WEIGHT,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            0,
            0,
            CLEARTYPE_QUALITY,
            DEFAULT_PITCH | FF_DONTCARE,
            face.as_ptr(),
        )
    };
    let old = unsafe { SelectObject(dc, font) };
    unsafe {
        SetBkMode(dc, 1);
        SetTextColor(dc, TEXT);
    }
    let status = Status::from_u8(SETUP_STATUS.load(Ordering::SeqCst));
    let text = wide(status.text());
    let flags = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX;
    unsafe { DrawTextW(dc, text.as_ptr(), -1, &mut rect, flags) };
    unsafe {
        SelectObject(dc, old);
        DeleteObject(font as *mut c_void);
        DeleteObject(brush as *mut c_void);
        EndPaint(hwnd, &paint);
    }
}

fn blocking_flow(force_repair: bool) -> Result<(), FlowError> {
    ensure_flow(
        || probe().state,
        download_bootstrapper,
        run_installer,
        |_| {},
        &SETUP_CANCEL,
        OFFLINE_RETRY_MS,
        force_repair,
    )
}

/// Show the status card and run the install flow on a worker thread while the
/// card's message loop keeps the window responsive.
fn setup_window_flow() -> Outcome {
    let force_repair = REPAIR_FORCED.swap(false, Ordering::SeqCst);
    SETUP_CANCEL.store(false, Ordering::SeqCst);
    SETUP_STATUS.store(Status::Installing as u8, Ordering::SeqCst);
    if let Ok(mut slot) = SETUP_RESULT.lock() {
        *slot = None;
    }
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let class_name = wide("AliceSetupWindow");
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(setup_wndproc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: instance,
            h_icon: ptr::null_mut(),
            h_cursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbr_background: ptr::null_mut(),
            lpsz_menu_name: ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
        };
        RegisterClassW(&class);

        let dpi = GetDpiForSystem().max(96);
        let width = sc(dpi, 360);
        let height = sc(dpi, 84);
        let x = (GetSystemMetrics(0) - width) / 2;
        let y = (GetSystemMetrics(1) - height) / 2;
        let title = wide("Alice");
        // Topmost so the setup card also shows over a fullscreen app.
        const WS_EX_TOPMOST: u32 = 0x0000_0008;
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP | WS_VISIBLE,
            x,
            y,
            width,
            height,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::null_mut(),
        );
        if hwnd.is_null() {
            log("webview2 setup · status card unavailable");
            return match blocking_flow(force_repair) {
                Ok(()) => ready_outcome(),
                Err(FlowError::Cancelled) => Outcome::Cancelled,
                Err(FlowError::Failed(message)) => Outcome::Failed(message),
            };
        }
        log("webview2 setup · status card shown");
        let radius = sc(dpi, 14);
        let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, radius, radius);
        if !region.is_null() {
            SetWindowRgn(hwnd, region, 1);
        }
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        SetForegroundWindow(hwnd);

        let hwnd_value = hwnd as isize;
        let spawned = std::thread::Builder::new()
            .name("alice-webview2-setup".to_string())
            .spawn(move || {
                let hwnd = hwnd_value as HWND;
                let result = ensure_flow(
                    || probe().state,
                    download_bootstrapper,
                    run_installer,
                    |status| {
                        SETUP_STATUS.store(status as u8, Ordering::SeqCst);
                        PostMessageW(hwnd, WM_SETUP_STATUS, status as usize, 0);
                    },
                    &SETUP_CANCEL,
                    OFFLINE_RETRY_MS,
                    force_repair,
                );
                if let Ok(mut slot) = SETUP_RESULT.lock() {
                    *slot = Some(result);
                }
                PostMessageW(hwnd, WM_SETUP_DONE, 0, 0);
            });
        if spawned.is_err() {
            let result = blocking_flow(force_repair);
            if let Ok(mut slot) = SETUP_RESULT.lock() {
                *slot = Some(result);
            }
            PostMessageW(hwnd, WM_SETUP_DONE, 0, 0);
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if let Ok(handle) = spawned {
            let _ = handle.join();
        }
        let result = SETUP_RESULT
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
            .unwrap_or_else(|| {
                Err(FlowError::Failed(
                    "WebView2 setup stopped unexpectedly.".to_string(),
                ))
            });
        match result {
            Ok(()) => ready_outcome(),
            Err(FlowError::Cancelled) => Outcome::Cancelled,
            Err(FlowError::Failed(message)) => Outcome::Failed(message),
        }
    }
}

fn ready_outcome() -> Outcome {
    match probe().runtime {
        Some(path) => Outcome::Ready(path),
        None => Outcome::Failed("WebView2 was installed but was not found.".to_string()),
    }
}

fn retry_prompt(message: &str) -> bool {
    const MB_ICONERROR: u32 = 0x0000_0010;
    const IDRETRY: i32 = 4;
    let text = wide(&format!(
        "Alice could not install WebView2.\n\n{message}\n\nRetry, or close Alice and try again later."
    ));
    let title = wide("Alice");
    let answer = unsafe {
        MessageBoxW(
            ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_RETRYCANCEL | MB_ICONERROR,
        )
    };
    answer == IDRETRY
}

/// Check the runtime before Alice creates its window. Returns the runtime
/// folder when it is ready, or None when setup failed or the user cancelled.
pub(super) fn ensure_runtime() -> Option<PathBuf> {
    let first = probe();
    if first.state == RuntimeState::Ready {
        if let Some(runtime) = first.runtime.as_ref() {
            log(&format!("runtime · {}", runtime.display()));
        }
        return first.runtime;
    }
    log(&format!("webview2 setup · {}", first.state.label()));
    loop {
        match setup_window_flow() {
            Outcome::Ready(path) => {
                log(&format!("runtime · {}", path.display()));
                return Some(path);
            }
            Outcome::Cancelled => {
                log("webview2 setup cancelled");
                return None;
            }
            Outcome::Failed(message) => {
                log(&format!("webview2 setup failed: {message}"));
                if !retry_prompt(&message) {
                    return None;
                }
            }
        }
    }
}

static REPAIR_FORCED: AtomicBool = AtomicBool::new(false);

/// Called once when engine creation fails even though the runtime looked
/// ready. Repairs the runtime silently and returns the folder for one retry.
pub(super) fn repair_after_failure() -> Option<PathBuf> {
    log("webview2 repair · engine start failed");
    REPAIR_FORCED.store(true, Ordering::SeqCst);
    match setup_window_flow() {
        Outcome::Ready(path) => Some(path),
        Outcome::Cancelled => None,
        Outcome::Failed(message) => {
            log(&format!("webview2 repair failed: {message}"));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn pv_values_mark_only_real_versions_installed() {
        for good in ["159.0.4402.78", "1.0.0.0", " 120.0.1.0 ", "0.0.0.1"] {
            assert!(pv_is_installed(good), "{good}");
        }
        for bad in ["", "  ", "0.0.0.0", "0.0", "abc", "1..2", "1.2.3.4.5.6.7", "-1.0"] {
            assert!(!pv_is_installed(bad), "{bad}");
        }
    }

    #[test]
    fn runtime_state_covers_ready_missing_and_broken() {
        assert_eq!(classify(true, true, true, false), RuntimeState::Ready);
        assert_eq!(classify(true, false, false, false), RuntimeState::Ready);
        assert_eq!(classify(true, false, true, false), RuntimeState::Ready);
        // Registry says installed but the loader cannot find it or files vanish.
        assert_eq!(classify(true, true, false, false), RuntimeState::Broken);
        assert_eq!(classify(false, true, false, false), RuntimeState::Broken);
        assert_eq!(classify(false, false, true, false), RuntimeState::Broken);
        // A leftover version folder with no registry and no loader is partial.
        assert_eq!(classify(false, false, false, true), RuntimeState::Broken);
        assert_eq!(classify(false, false, false, false), RuntimeState::Missing);
    }

    #[test]
    fn bootstrapper_must_be_a_pe_executable() {
        let mut good = vec![0u8; MIN_BOOTSTRAPPER_BYTES];
        good[..2].copy_from_slice(b"MZ");
        good[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        good[0x80..0x84].copy_from_slice(b"PE\0\0");
        assert!(valid_bootstrapper(&good));
        let mut html = vec![b'<' ; MIN_BOOTSTRAPPER_BYTES];
        assert!(!valid_bootstrapper(&html));
        html[..2].copy_from_slice(b"MZ");
        assert!(!valid_bootstrapper(&html));
        let mut tiny = good[..100].to_vec();
        tiny[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        assert!(!valid_bootstrapper(&tiny));
    }

    #[test]
    fn offline_errors_are_told_apart_from_hard_failures() {
        for offline in [
            "could not connect",
            "no response",
            "read failed",
            "could not open an HTTP session",
            "HTTP 503",
            "HTTP 408",
            "HTTP 429",
        ] {
            assert!(is_offline_error(offline), "{offline}");
        }
        for hard in ["HTTP 404", "HTTP 403", "response is too large", "unsupported URL"] {
            assert!(!is_offline_error(hard), "{hard}");
        }
    }

    fn run_mock(
        states: Vec<RuntimeState>,
        downloads: Vec<Result<(), String>>,
        exits: Vec<Result<u32, String>>,
        cancel_after_downloads: Option<usize>,
    ) -> (Result<(), FlowError>, Vec<Status>, usize, usize, Option<PathBuf>) {
        let mut states = states.into_iter();
        let mut downloads = downloads.into_iter();
        let mut exits = exits.into_iter();
        let mut download_count = 0usize;
        let mut install_count = 0usize;
        let seen = Rc::new(RefCell::new(None));
        let seen_path = Rc::clone(&seen);
        let cancelled = AtomicBool::new(false);
        let mut statuses = Vec::new();
        let result = ensure_flow(
            || states.next().unwrap_or(RuntimeState::Ready),
            |path| {
                download_count += 1;
                if cancel_after_downloads == Some(download_count) {
                    cancelled.store(true, Ordering::SeqCst);
                }
                let result = downloads.next().unwrap_or(Ok(()));
                if result.is_ok() {
                    *seen_path.borrow_mut() = Some(path.to_path_buf());
                    let _ = fs::write(path, b"MZ");
                }
                result
            },
            |_| {
                install_count += 1;
                exits.next().unwrap_or(Ok(0))
            },
            |status| statuses.push(status),
            &cancelled,
            0,
            false,
        );
        let captured = seen.borrow().clone();
        (result, statuses, download_count, install_count, captured)
    }

    #[test]
    fn ready_runtime_needs_no_download_or_installer() {
        let (result, statuses, downloads, installs, _) =
            run_mock(vec![RuntimeState::Ready], vec![], vec![], None);
        assert!(result.is_ok());
        assert!(statuses.is_empty());
        assert_eq!(downloads, 0);
        assert_eq!(installs, 0);
    }

    #[test]
    fn missing_runtime_downloads_installs_once_and_deletes_temp_file() {
        let (result, statuses, downloads, installs, path) = run_mock(
            vec![RuntimeState::Missing, RuntimeState::Ready],
            vec![Ok(())],
            vec![Ok(0)],
            None,
        );
        assert!(result.is_ok());
        assert_eq!(statuses, vec![Status::Installing, Status::Installing]);
        assert_eq!(downloads, 1);
        assert_eq!(installs, 1);
        let path = path.expect("download path captured");
        assert!(!path.exists(), "bootstrapper temp file must be removed");
        assert!(path.file_name().unwrap().to_string_lossy().starts_with("alice-webview2-setup-"));
    }

    #[test]
    fn forced_repair_runs_after_engine_failure_even_when_probe_looks_ready() {
        let mut installs = 0usize;
        let mut statuses = Vec::new();
        let cancelled = AtomicBool::new(false);
        let result = ensure_flow(
            || RuntimeState::Ready,
            |path| {
                let _ = fs::write(path, b"MZ");
                Ok(())
            },
            |_| {
                installs += 1;
                Ok(0)
            },
            |status| statuses.push(status),
            &cancelled,
            0,
            true,
        );
        assert!(result.is_ok());
        assert_eq!(installs, 1);
        assert_eq!(statuses, vec![Status::Repairing, Status::Repairing]);
    }

    #[test]
    fn broken_runtime_repairs_once() {
        let (result, statuses, downloads, installs, _) = run_mock(
            vec![RuntimeState::Broken, RuntimeState::Ready],
            vec![Ok(())],
            vec![Ok(0)],
            None,
        );
        assert!(result.is_ok());
        assert_eq!(statuses, vec![Status::Repairing, Status::Repairing]);
        assert_eq!(downloads, 1);
        assert_eq!(installs, 1);
    }

    #[test]
    fn offline_download_shows_one_line_and_retries_until_network_returns() {
        let (result, statuses, downloads, installs, _) = run_mock(
            vec![RuntimeState::Missing, RuntimeState::Ready],
            vec![
                Err("could not connect".to_string()),
                Err("no response".to_string()),
                Ok(()),
            ],
            vec![Ok(0)],
            None,
        );
        assert!(result.is_ok());
        assert_eq!(
            statuses,
            vec![Status::Installing, Status::Offline, Status::Installing]
        );
        assert_eq!(downloads, 3);
        assert_eq!(installs, 1);
    }

    #[test]
    fn offline_wait_can_be_cancelled() {
        let (result, statuses, downloads, installs, _) = run_mock(
            vec![RuntimeState::Missing],
            vec![Err("could not connect".to_string())],
            vec![],
            Some(1),
        );
        assert!(matches!(result, Err(FlowError::Cancelled)));
        assert_eq!(statuses, vec![Status::Installing, Status::Offline]);
        assert_eq!(downloads, 1);
        assert_eq!(installs, 0);
    }

    #[test]
    fn failed_installer_reports_exit_code_without_retry_loop() {
        let (result, statuses, downloads, installs, _) = run_mock(
            vec![RuntimeState::Missing, RuntimeState::Missing, RuntimeState::Missing],
            vec![Ok(())],
            vec![Ok(5)],
            None,
        );
        match result {
            Err(FlowError::Failed(message)) => assert!(message.contains("exit code 5"), "{message}"),
            _ => panic!("expected installer failure"),
        }
        assert_eq!(statuses, vec![Status::Installing, Status::Installing]);
        assert_eq!(downloads, 1);
        assert_eq!(installs, 1);
    }

    #[test]
    fn broken_runtime_after_install_is_repaired_once_then_stops() {
        let (result, statuses, downloads, installs, _) = run_mock(
            vec![RuntimeState::Missing, RuntimeState::Broken, RuntimeState::Broken],
            vec![Ok(()), Ok(())],
            vec![Ok(0), Ok(0)],
            None,
        );
        match result {
            Err(FlowError::Failed(message)) => assert!(message.contains("still not available"), "{message}"),
            _ => panic!("expected setup to stop after two runs"),
        }
        assert_eq!(
            statuses,
            vec![
                Status::Installing,
                Status::Installing,
                Status::Repairing,
                Status::Repairing
            ]
        );
        assert_eq!(downloads, 2);
        assert_eq!(installs, 2);
    }

    #[test]
    fn download_failure_never_runs_the_installer() {
        let (result, _, downloads, installs, _) = run_mock(
            vec![RuntimeState::Missing],
            vec![Err("HTTP 404".to_string())],
            vec![Ok(0)],
            None,
        );
        match result {
            Err(FlowError::Failed(message)) => assert!(message.contains("Could not download"), "{message}"),
            _ => panic!("expected download failure"),
        }
        assert_eq!(downloads, 1);
        assert_eq!(installs, 0);
    }

    #[test]
    fn wrong_installer_exit_code_but_ready_runtime_is_accepted() {
        let (result, _, _, installs, _) = run_mock(
            vec![RuntimeState::Broken, RuntimeState::Ready],
            vec![Ok(())],
            vec![Ok(1)],
            None,
        );
        assert!(result.is_ok());
        assert_eq!(installs, 1);
    }

    #[test]
    fn installer_runner_waits_for_exit_code() {
        let shell = std::env::var_os("ComSpec")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\cmd.exe"));
        if !shell.is_file() {
            return;
        }
        assert_eq!(
            run_installer_with(&shell, "/C exit 0", 10_000, None).unwrap(),
            0
        );
        assert_eq!(
            run_installer_with(&shell, "/C exit 7", 10_000, None).unwrap(),
            7
        );
    }

    #[test]
    fn installer_runner_stops_when_cancelled() {
        let shell = std::env::var_os("ComSpec")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\cmd.exe"));
        if !shell.is_file() {
            return;
        }
        let cancelled = AtomicBool::new(false);
        let started = std::time::Instant::now();
        let flag = &cancelled;
        std::thread::scope(|scope| {
            scope.spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(400));
                flag.store(true, Ordering::SeqCst);
            });
            let error = run_installer_with(
                &shell,
                "/C ping -n 30 127.0.0.1 >NUL",
                30_000,
                Some(&cancelled),
            )
            .unwrap_err();
            assert!(error.contains("cancelled"), "{error}");
        });
        assert!(started.elapsed().as_secs() < 10);
    }

    #[test]
    #[ignore = "network: downloads the official Microsoft WebView2 bootstrapper"]
    fn live_official_bootstrapper_downloads_valid_and_is_deleted() {
        let guard = TempExe::new(temp_bootstrapper_path());
        download_bootstrapper(&guard.path).expect("download official bootstrapper");
        let bytes = fs::read(&guard.path).expect("read bootstrapper");
        assert!(valid_bootstrapper(&bytes), "official bootstrapper must be a valid PE");
        assert!(bytes.len() > 1_000_000, "bootstrapper is about 1.8 MB, got {}", bytes.len());
        let path = guard.path.clone();
        drop(guard);
        assert!(!path.exists(), "bootstrapper temp file must be removed");
    }

    #[test]
    #[ignore = "downloads and runs the real Microsoft WebView2 bootstrapper silently"]
    fn live_official_bootstrapper_runs_silently() {
        let guard = TempExe::new(temp_bootstrapper_path());
        download_bootstrapper(&guard.path).expect("download official bootstrapper");
        let code = run_installer_with(&guard.path, "/silent /install", 5 * 60 * 1000, None)
            .expect("run official bootstrapper");
        assert_eq!(code, 0, "official bootstrapper exit code");
        assert!(probe().state == RuntimeState::Ready, "runtime must be ready after setup");
        let path = guard.path.clone();
        drop(guard);
        assert!(!path.exists(), "bootstrapper temp file must be removed");
    }

    #[test]
    fn installer_runner_stops_a_hung_installer_at_the_timeout() {
        let shell = std::env::var_os("ComSpec")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\cmd.exe"));
        if !shell.is_file() {
            return;
        }
        let started = std::time::Instant::now();
        let error = run_installer_with(&shell, "/C ping -n 30 127.0.0.1 >NUL", 600, None).unwrap_err();
        assert!(error.contains("timed out"), "{error}");
        assert!(started.elapsed().as_secs() < 10);
    }
}
