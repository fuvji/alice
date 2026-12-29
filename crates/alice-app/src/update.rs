//! Automatic update check, download and verified install.
//!
//! Uses WinHTTP (no crates) to read the latest GitHub release, compares its
//! version with the running build, downloads `Alice-Setup.exe` and its SHA-256
//! from `SHA256SUMS.txt`, verifies the hash, then installs in the background
//! and restarts Alice. Only an installed build updates itself; portable and
//! check runs can still ask for the check result.

use std::ffi::c_void;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use alice_core::VERSION;

const API_LATEST: &str = "https://api.github.com/repos/fuvji/alice/releases/latest";
const DOWNLOAD_BASE: &str = "https://github.com/fuvji/alice/releases/download/";
const SETUP_NAME: &str = "Alice-Setup.exe";
const CHECKSUM_NAME: &str = "SHA256SUMS.txt";
const MAX_API_BYTES: usize = 512 * 1024;
const MAX_CHECKSUM_BYTES: usize = 128 * 1024;
const MAX_SETUP_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateInfo {
    pub tag: String,
    pub version: (u32, u32, u32),
    pub setup_url: String,
    pub checksum_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckResult {
    UpToDate(String),
    Available(UpdateInfo),
    Error(String),
}

impl CheckResult {
    pub fn summary(&self) -> String {
        match self {
            CheckResult::UpToDate(version) => format!("Alice {version} is up to date."),
            CheckResult::Available(info) => format!(
                "Alice {} is available. Downloading in the background.",
                info.tag.trim_start_matches(['v', 'V'])
            ),
            CheckResult::Error(message) => format!("Update check failed: {message}"),
        }
    }
}

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(
        agent: *const u16,
        access_type: u32,
        proxy: *const u16,
        proxy_bypass: *const u16,
        flags: u32,
    ) -> *mut c_void;
    fn WinHttpConnect(
        session: *mut c_void,
        server: *const u16,
        port: u16,
        reserved: u32,
    ) -> *mut c_void;
    fn WinHttpOpenRequest(
        connect: *mut c_void,
        verb: *const u16,
        target: *const u16,
        version: *const u16,
        referrer: *const u16,
        accept_types: *const *const u16,
        flags: u32,
    ) -> *mut c_void;
    fn WinHttpAddRequestHeaders(
        request: *mut c_void,
        headers: *const u16,
        headers_length: u32,
        modifiers: u32,
    ) -> i32;
    fn WinHttpSendRequest(
        request: *mut c_void,
        headers: *const u16,
        headers_length: u32,
        optional: *mut c_void,
        optional_length: u32,
        total_length: u32,
        context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(request: *mut c_void, reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(
        request: *mut c_void,
        info_level: u32,
        name: *const u16,
        buffer: *mut c_void,
        buffer_length: *mut u32,
        index: *mut u32,
    ) -> i32;
    fn WinHttpQueryDataAvailable(request: *mut c_void, available: *mut u32) -> i32;
    fn WinHttpReadData(
        request: *mut c_void,
        buffer: *mut c_void,
        to_read: u32,
        read: *mut u32,
    ) -> i32;
    fn WinHttpSetTimeouts(
        session: *mut c_void,
        resolve: i32,
        connect: i32,
        send: i32,
        receive: i32,
    ) -> i32;
    fn WinHttpSetOption(
        handle: *mut c_void,
        option: u32,
        buffer: *mut c_void,
        length: u32,
    ) -> i32;
    fn WinHttpCloseHandle(handle: *mut c_void) -> i32;
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// Fetch one HTTPS URL with a size cap. Redirects are followed by WinHTTP.
pub fn http_get(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    http_fetch(
        url,
        limit,
        &GetOptions {
            https_only: true,
            accept: None,
            referer: "",
            truncate: false,
        },
    )
    .map(|(body, _)| body)
}

/// Fetch the first `limit` bytes of an HTTPS URL. Used to read a page head
/// for icon links without downloading the whole document.
pub fn http_get_prefix(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    http_fetch(
        url,
        limit,
        &GetOptions {
            https_only: true,
            accept: None,
            referer: "",
            truncate: true,
        },
    )
    .map(|(body, _)| body)
}

/// Options for the one WinHTTP GET helper that serves updates, favicon probes
/// and the page menu's **Save image** command.
struct GetOptions<'a> {
    /// `true` allows only `https://`; `false` also allows plain `http://`.
    https_only: bool,
    /// `None` picks the JSON accept type for api.github.com and `*/*`
    /// otherwise.
    accept: Option<&'a str>,
    /// Origin-only referrer; empty or invalid means no Referer header.
    referer: &'a str,
    /// Stop at `limit` bytes instead of failing when the body is larger.
    truncate: bool,
}

/// Parts of an `http://` or `https://` URL for a plain GET request.
struct Target {
    https: bool,
    host: String,
    port: u16,
    path: String,
}

/// Split an `http://` or `https://` URL into host, port and request target.
/// User info, IPv6 literals and non-numeric ports are rejected; with
/// `https_only` a plain `http://` URL is refused too.
fn parse_target(url: &str, https_only: bool) -> Result<Target, String> {
    let (rest, https) = if let Some(rest) = url.strip_prefix("https://") {
        (rest, true)
    } else if let Some(rest) = url.strip_prefix("http://") {
        if https_only {
            return Err("unsupported URL".to_string());
        }
        (rest, false)
    } else {
        return Err("unsupported URL".to_string());
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let default_port = if https { 443 } else { 80 };
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => {
            let port = port
                .parse::<u16>()
                .ok()
                .filter(|port| *port > 0)
                .ok_or_else(|| "unsupported host".to_string())?;
            (host, port)
        }
        None => (authority, default_port),
    };
    if host.is_empty()
        || host.contains('@')
        || host.contains(':')
        || host.contains(' ')
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return Err("unsupported host".to_string());
    }
    let path = if tail.is_empty() {
        "/".to_string()
    } else if tail.starts_with('?') {
        format!("/{tail}")
    } else {
        tail.to_string()
    };
    // A fragment is never sent to a server.
    let path = match path.find('#') {
        Some(at) => path[..at].to_string(),
        None => path,
    };
    Ok(Target {
        https,
        host: host.to_string(),
        port,
        path,
    })
}

/// Fetch any `http://` or `https://` URL with a size cap and return the body
/// and its Content-Type header. Used by the page menu to save an image; the
/// referrer must be a bare origin or empty.
pub fn http_get_any(url: &str, referer: &str, limit: usize) -> Result<(Vec<u8>, String), String> {
    http_fetch(
        url,
        limit,
        &GetOptions {
            https_only: false,
            accept: Some("image/avif,image/webp,image/apng,image/*,*/*;q=0.8"),
            referer,
            truncate: false,
        },
    )
}

/// Resolve one HTTPS redirect target without following it or reading a body.
/// Used for Discord's proxied Medal videos: the origin answers with a 307 to
/// the H.264 MP4 on Medal's CDN. Timeouts are short because a page request
/// waits for the result. Only an HTTPS `Location` is returned.
pub fn resolve_redirect(url: &str) -> Result<String, String> {
    let target = parse_target(url, true)?;
    let agent = wide(&format!("Alice/{} (Windows)", VERSION));
    let session = unsafe { WinHttpOpen(agent.as_ptr(), 4, std::ptr::null(), std::ptr::null(), 0) };
    let session = if session.is_null() {
        unsafe { WinHttpOpen(agent.as_ptr(), 0, std::ptr::null(), std::ptr::null(), 0) }
    } else {
        session
    };
    if session.is_null() {
        return Err("could not open an HTTP session".to_string());
    }
    let session = Handle(session);
    unsafe {
        WinHttpSetTimeouts(session.0, 3000, 3000, 3000, 5000);
    }
    let host_w = wide(&target.host);
    let connect = Handle(unsafe { WinHttpConnect(session.0, host_w.as_ptr(), target.port, 0) });
    if connect.0.is_null() {
        return Err("could not connect".to_string());
    }
    let verb = wide("GET");
    let target_w = wide(&target.path);
    let request = Handle(unsafe {
        WinHttpOpenRequest(
            connect.0,
            verb.as_ptr(),
            target_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            0x0080_0000 | 0x0000_0100,
        )
    });
    if request.0.is_null() {
        return Err("could not create the request".to_string());
    }
    unsafe {
        // WINHTTP_DISABLE_REDIRECTS (WINHTTP_OPTION_DISABLE_FEATURE = 63).
        let mut disable: u32 = 2;
        WinHttpSetOption(
            request.0,
            63,
            &mut disable as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        );
        let headers = wide(&format!("Accept: */*\r\nUser-Agent: Alice/{VERSION}\r\n"));
        WinHttpAddRequestHeaders(request.0, headers.as_ptr(), u32::MAX, 0x2000_0000);
        if WinHttpSendRequest(
            request.0,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            0,
            0,
        ) == 0
        {
            return Err("could not send the request".to_string());
        }
        if WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0 {
            return Err("no response".to_string());
        }
    }
    let mut status: u32 = 0;
    let mut length = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            request.0,
            0x2000_0013,
            std::ptr::null(),
            &mut status as *mut u32 as *mut c_void,
            &mut length,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err("HTTP status unavailable".to_string());
    }
    if !matches!(status, 301 | 302 | 303 | 307 | 308) {
        return Err(format!("HTTP {status}"));
    }
    // WINHTTP_QUERY_LOCATION = 33.
    let mut buffer = [0u16; 1024];
    let mut size = (buffer.len() * 2) as u32;
    let got = unsafe {
        WinHttpQueryHeaders(
            request.0,
            33,
            std::ptr::null(),
            buffer.as_mut_ptr() as *mut c_void,
            &mut size,
            std::ptr::null_mut(),
        )
    };
    if got == 0 {
        return Err("redirect target missing".to_string());
    }
    let units = (size as usize / 2).min(buffer.len());
    let location = String::from_utf16_lossy(&buffer[..units])
        .trim_matches(|ch: char| ch == '\0' || ch.is_whitespace())
        .to_string();
    if !location.starts_with("https://") {
        return Err("redirect left HTTPS".to_string());
    }
    Ok(location)
}

/// One WinHTTP GET for every caller: updates, favicon probes and Save image.
/// A loopback host skips any proxy; other hosts use the system proxy when
/// there is one and fall back to direct access. Only status 200 is accepted,
/// and an HTTPS request never downgrades to HTTP on a redirect.
fn http_fetch(
    url: &str,
    limit: usize,
    options: &GetOptions<'_>,
) -> Result<(Vec<u8>, String), String> {
    let target = parse_target(url, options.https_only)?;
    let loopback = target.host == "localhost" || target.host.starts_with("127.");
    let agent = wide(&format!("Alice/{} (Windows)", VERSION));
    let session = unsafe {
        WinHttpOpen(
            agent.as_ptr(),
            if loopback { 1 } else { 4 },
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    let session = if session.is_null() && !loopback {
        unsafe { WinHttpOpen(agent.as_ptr(), 0, std::ptr::null(), std::ptr::null(), 0) }
    } else {
        session
    };
    if session.is_null() {
        return Err("could not open an HTTP session".to_string());
    }
    let session = Handle(session);
    unsafe {
        WinHttpSetTimeouts(session.0, 5000, 8000, 15000, 30000);
        // Refuse an HTTPS-to-HTTP downgrade on a redirect.
        let mut policy: u32 = 1;
        WinHttpSetOption(
            session.0,
            88,
            &mut policy as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        );
    }
    let host_w = wide(&target.host);
    let connect = Handle(unsafe { WinHttpConnect(session.0, host_w.as_ptr(), target.port, 0) });
    if connect.0.is_null() {
        return Err("could not connect".to_string());
    }
    let verb = wide("GET");
    let target_w = wide(&target.path);
    let flags = if target.https {
        0x0080_0000 | 0x0000_0100
    } else {
        0x0000_0100
    };
    let request = Handle(unsafe {
        WinHttpOpenRequest(
            connect.0,
            verb.as_ptr(),
            target_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
        )
    });
    if request.0.is_null() {
        return Err("could not create the request".to_string());
    }
    let accept = match options.accept {
        Some(accept) => accept,
        None if target.host == "api.github.com" => "application/vnd.github+json",
        None => "*/*",
    };
    let mut headers = format!("Accept: {accept}\r\nUser-Agent: Alice/{VERSION}\r\n");
    if options.referer.len() <= 4096
        && (options.referer.starts_with("http://") || options.referer.starts_with("https://"))
        && !options.referer.contains(['\r', '\n'])
    {
        headers.push_str(&format!("Referer: {}\r\n", options.referer));
    }
    let headers = wide(&headers);
    unsafe {
        WinHttpAddRequestHeaders(request.0, headers.as_ptr(), u32::MAX, 0x2000_0000);
        if WinHttpSendRequest(
            request.0,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            0,
            0,
        ) == 0
        {
            return Err("could not send the request".to_string());
        }
        if WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0 {
            return Err("no response".to_string());
        }
    }
    let mut status: u32 = 0;
    let mut length = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        WinHttpQueryHeaders(
            request.0,
            0x2000_0013, // WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER
            std::ptr::null(),
            &mut status as *mut u32 as *mut c_void,
            &mut length,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err("HTTP status unavailable".to_string());
    }
    if status != 200 {
        return Err(format!("HTTP {status}"));
    }
    // Content-Type, when the server sends one (WINHTTP_QUERY_CONTENT_TYPE = 1).
    let mut kind = String::new();
    let mut buffer = [0u16; 128];
    let mut size = (buffer.len() * 2) as u32;
    let got = unsafe {
        WinHttpQueryHeaders(
            request.0,
            1,
            std::ptr::null(),
            buffer.as_mut_ptr() as *mut c_void,
            &mut size,
            std::ptr::null_mut(),
        )
    };
    if got != 0 {
        let units = (size as usize / 2).min(buffer.len());
        kind = String::from_utf16_lossy(&buffer[..units]).trim().to_string();
    }
    let mut body: Vec<u8> = Vec::new();
    loop {
        let mut available: u32 = 0;
        if unsafe { WinHttpQueryDataAvailable(request.0, &mut available) } == 0 {
            return Err("read failed".to_string());
        }
        if available == 0 {
            break;
        }
        let mut chunk = vec![0u8; available.min(64 * 1024) as usize];
        let mut read: u32 = 0;
        if unsafe {
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr() as *mut c_void,
                chunk.len() as u32,
                &mut read,
            )
        } == 0
        {
            return Err("read failed".to_string());
        }
        if read == 0 {
            break;
        }
        if body.len() + read as usize > limit {
            if options.truncate {
                let take = limit.saturating_sub(body.len()).min(read as usize);
                body.extend_from_slice(&chunk[..take]);
                break;
            }
            return Err("response is too large".to_string());
        }
        body.extend_from_slice(&chunk[..read as usize]);
    }
    Ok((body, kind))
}

/// Parse `v1.2.3` into a comparable tuple. Pre-release or build suffixes are
/// ignored; only release tags are published by Alice's workflow.
pub fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let clean = text.trim().trim_start_matches(['v', 'V']);
    let mut parts = clean.split(['.', '-', '+']);
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer(current: (u32, u32, u32), latest: (u32, u32, u32)) -> bool {
    latest > current
}

/// Read the tag from GitHub's latest-release JSON without a JSON crate.
pub fn parse_latest_tag(json: &str) -> Option<String> {
    let key = "\"tag_name\"";
    let start = json.find(key)? + key.len();
    let rest = &json[start..];
    let colon = rest.find(':')?;
    let rest = rest[colon + 1..].trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    let tag = &rest[..end];
    if tag.is_empty()
        || tag.len() > 32
        || !tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')
    {
        return None;
    }
    Some(tag.to_string())
}

pub fn parse_checksum(text: &str, name: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(hash), Some(file)) = (parts.next(), parts.next()) else {
            continue;
        };
        if file.trim_start_matches('*') == name
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn check() -> CheckResult {
    let body = match http_get(API_LATEST, MAX_API_BYTES) {
        Ok(body) => body,
        Err(error) => return CheckResult::Error(error),
    };
    let text = String::from_utf8_lossy(&body);
    let Some(tag) = parse_latest_tag(&text) else {
        return CheckResult::Error("latest release tag was not found".to_string());
    };
    let Some(latest) = parse_version(&tag) else {
        return CheckResult::Error("latest release tag is invalid".to_string());
    };
    let current = parse_version(VERSION).unwrap_or((0, 0, 0));
    if !is_newer(current, latest) {
        return CheckResult::UpToDate(VERSION.to_string());
    }
    CheckResult::Available(UpdateInfo {
        setup_url: format!("{DOWNLOAD_BASE}{tag}/{SETUP_NAME}"),
        checksum_url: format!("{DOWNLOAD_BASE}{tag}/{CHECKSUM_NAME}"),
        tag,
        version: latest,
    })
}

/// Append one timestamped line to `<dir>/update.log`. Update errors and install
/// steps stay on disk so a failed update can be diagnosed after the app exits.
pub fn write_log(dir: &Path, line: &str) {
    let _ = fs::create_dir_all(dir);
    if let Ok(mut file) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("update.log"))
    {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(file, "{stamp} {line}");
    }
}

/// Download the setup and checksum, verify SHA-256 and save the installer.
pub fn prepare_update(info: &UpdateInfo, dir: &Path) -> Result<PathBuf, String> {
    write_log(dir, &format!("downloading checksum for {}", info.tag));
    let checksum_body = match http_get(&info.checksum_url, MAX_CHECKSUM_BYTES) {
        Ok(body) => body,
        Err(error) => {
            let message = format!("checksum download failed: {error}");
            write_log(dir, &message);
            return Err(message);
        }
    };
    let checksum_text = String::from_utf8_lossy(&checksum_body);
    let Some(expected) = parse_checksum(&checksum_text, SETUP_NAME) else {
        let message = "checksum for the setup was not found".to_string();
        write_log(dir, &message);
        return Err(message);
    };
    write_log(dir, &format!("downloading setup for {}", info.tag));
    let setup = match http_get(&info.setup_url, MAX_SETUP_BYTES) {
        Ok(body) => body,
        Err(error) => {
            let message = format!("setup download failed: {error}");
            write_log(dir, &message);
            return Err(message);
        }
    };
    let actual = sha256_hex(&setup);
    if actual != expected {
        let message = "setup checksum does not match".to_string();
        write_log(dir, &message);
        return Err(message);
    }
    if let Err(error) = fs::create_dir_all(dir) {
        let message = format!("cannot create update folder: {error}");
        write_log(dir, &message);
        return Err(message);
    }
    let path = dir.join(SETUP_NAME);
    let partial = dir.join("Alice-Setup.part");
    if let Err(error) = fs::write(&partial, &setup) {
        let message = format!("cannot save setup: {error}");
        write_log(dir, &message);
        return Err(message);
    }
    if let Err(error) = fs::rename(&partial, &path) {
        let message = format!("cannot finish setup download: {error}");
        let _ = fs::remove_file(&partial);
        write_log(dir, &message);
        return Err(message);
    }
    let _ = fs::write(dir.join("ready.txt"), format!("{}\n", info.tag));
    write_log(
        dir,
        &format!(
            "ready {} ({} bytes, sha256 {})",
            info.tag,
            setup.len(),
            actual
        ),
    );
    Ok(path)
}

fn ps_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// Build the hidden installer helper. It waits for Alice to exit, runs the
/// verified setup silently, logs every step, and relaunches Alice even when
/// installation fails so the user is never left without a browser.
pub fn install_script(setup: &Path, exe: &Path, pid: u32, log_path: &Path) -> String {
    let setup_q = ps_quote(&setup.to_string_lossy());
    let exe_q = ps_quote(&exe.to_string_lossy());
    let log_q = ps_quote(&log_path.to_string_lossy());
    format!(
        r#"$ErrorActionPreference = 'Stop'
$log = {log_q}
function Write-UpdateLog([string]$text) {{
    try {{ Add-Content -LiteralPath $log -Value ((Get-Date).ToString('o') + ' ' + $text) -Encoding UTF8 }} catch {{}}
}}
Write-UpdateLog 'helper started'
$installed = $false
try {{
    Wait-Process -Id {pid} -Timeout 60 -ErrorAction SilentlyContinue
    Write-UpdateLog 'running setup'
    $setup = Start-Process -FilePath {setup_q} -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/TASKS=desktopicon' -Wait -PassThru
    Write-UpdateLog ('setup exit code ' + $setup.ExitCode)
    if ($setup.ExitCode -eq 0) {{ $installed = $true }} else {{ Write-UpdateLog ('setup failed with code ' + $setup.ExitCode) }}
}} catch {{
    Write-UpdateLog ('install error: ' + $_.Exception.Message)
}}
$target = {exe_q}
if ((-not (Test-Path -LiteralPath $target)) -and $env:LOCALAPPDATA) {{ $target = Join-Path $env:LOCALAPPDATA 'Alice\App\Alice.exe' }}
if (Test-Path -LiteralPath $target) {{
    try {{ Start-Process -FilePath $target | Out-Null; Write-UpdateLog 'relaunched' }} catch {{ Write-UpdateLog ('relaunch error: ' + $_.Exception.Message) }}
}} else {{
    Write-UpdateLog 'relaunch target missing'
}}
if ($installed) {{ try {{ Remove-Item -LiteralPath {setup_q} -Force -ErrorAction SilentlyContinue }} catch {{}} }}
"#
    )
}

/// Encode the helper as UTF-8 with a byte-order mark. Windows PowerShell 5.1
/// reads a BOM-less .ps1 as ANSI, which corrupts profile paths that contain
/// non-ASCII characters.
pub fn install_script_bytes(setup: &Path, exe: &Path, pid: u32, log_path: &Path) -> Vec<u8> {
    let script = install_script(setup, exe, pid, log_path);
    let mut bytes = Vec::with_capacity(script.len() + 3);
    bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    bytes.extend_from_slice(script.as_bytes());
    bytes
}

/// Start a hidden helper that waits for this process to exit, installs the
/// verified setup, and opens the new version. Returns true when launched.
pub fn install_and_restart(setup: &Path) -> bool {
    let dir = setup
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(error) => {
            write_log(&dir, &format!("cannot find Alice executable: {error}"));
            return false;
        }
    };
    let script = install_script_bytes(setup, &exe, std::process::id(), &dir.join("install.log"));
    let script_path = dir.join("install-update.ps1");
    if let Err(error) = fs::write(&script_path, script) {
        write_log(&dir, &format!("cannot write install helper: {error}"));
        return false;
    }
    write_log(&dir, "starting install helper");
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    match std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(&script_path)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        Ok(_) => true,
        Err(error) => {
            write_log(&dir, &format!("cannot start install helper: {error}"));
            false
        }
    }
}

/// True when this executable runs from the per-user install folder.
pub fn is_installed_build() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return false;
    };
    let app_dir = PathBuf::from(local).join("Alice").join("App");
    match (exe.parent(), app_dir.to_str()) {
        (Some(parent), Some(dir)) => parent.to_string_lossy().eq_ignore_ascii_case(dir),
        _ => false,
    }
}

/// Pure Rust SHA-256, used to verify the downloaded installer.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = String::with_capacity(64);
    for word in h {
        out.push_str(&format!("{word:08x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn version_compare_detects_newer_releases() {
        let current = parse_version(VERSION).unwrap();
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("2.0"), Some((2, 0, 0)));
        assert!(is_newer(current, (current.0, current.1, current.2 + 1)));
        assert!(!is_newer(current, current));
        assert!(!is_newer(current, (current.0, current.1, current.2.saturating_sub(1))));
    }

    #[test]
    fn latest_tag_is_read_from_github_json() {
        let json = r#"{"url":"x","tag_name": "v1.4.2","name":"Alice v1.4.2"}"#;
        assert_eq!(parse_latest_tag(json).as_deref(), Some("v1.4.2"));
        assert_eq!(parse_latest_tag(r#"{"tag_name":"bad tag!"}"#), None);
        assert_eq!(parse_latest_tag("{}"), None);
    }

    #[test]
    fn checksum_line_is_parsed_and_rejects_bad_hashes() {
        let text = "abc  Alice-Portable.exe\nba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  Alice-Setup.exe\n";
        let hash = parse_checksum(text, "Alice-Setup.exe").unwrap();
        assert_eq!(hash.len(), 64);
        assert!(parse_checksum(text, "missing.exe").is_none());
        assert!(parse_checksum("short  Alice-Setup.exe\n", "Alice-Setup.exe").is_none());
    }

    #[test]
    fn install_script_logs_failures_and_relaunches() {
        let script = install_script(
            Path::new("C:\\Users\\A B\\Alice\\update\\Alice-Setup.exe"),
            Path::new("C:\\Users\\A B\\Alice\\App\\Alice.exe"),
            1234,
            Path::new("C:\\Users\\A B\\Alice\\update\\install.log"),
        );
        assert!(script.contains("Wait-Process -Id 1234"));
        assert!(script.contains("'C:\\Users\\A B\\Alice\\update\\Alice-Setup.exe'"));
        assert!(script.contains("install.log"));
        assert!(script.contains("install error:"));
        assert!(script.contains("setup exit code"));
        assert!(script.contains("relaunched"));
        assert!(script.contains("Remove-Item -LiteralPath 'C:\\Users\\A B\\Alice\\update\\Alice-Setup.exe'"));
        let quoted = install_script(
            Path::new("C:\\O'Brien\\update\\Alice-Setup.exe"),
            Path::new("C:\\Alice.exe"),
            7,
            Path::new("C:\\O'Brien\\update\\install.log"),
        );
        assert!(quoted.contains("'C:\\O''Brien\\update\\Alice-Setup.exe'"));
    }

    #[test]
    fn install_script_is_utf8_with_bom_for_non_ascii_paths() {
        let bytes = install_script_bytes(
            Path::new("C:\\Users\\Jörg\\Alice\\update\\Alice-Setup.exe"),
            Path::new("C:\\Users\\Jörg\\Alice\\App\\Alice.exe"),
            99,
            Path::new("C:\\Users\\Jörg\\Alice\\update\\install.log"),
        );
        assert!(bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        let text = std::str::from_utf8(&bytes[3..]).unwrap();
        assert!(text.contains("'C:\\Users\\Jörg\\Alice\\update\\Alice-Setup.exe'"));
        assert!(text.contains("'C:\\Users\\Jörg\\Alice\\App\\Alice.exe'"));
        assert!(text.contains("'C:\\Users\\Jörg\\Alice\\update\\install.log'"));
    }

    #[test]
    fn update_log_appends_lines() {
        let dir = std::env::temp_dir().join(format!("alice-update-log-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        write_log(&dir, "first");
        write_log(&dir, "second");
        let text = fs::read_to_string(dir.join("update.log")).unwrap();
        assert!(text.contains(" first"));
        assert!(text.contains(" second"));
        assert_eq!(text.lines().count(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_targets_must_be_https() {
        let api = parse_target("https://api.github.com/repos/fuvji/alice", true).unwrap();
        assert!(api.https);
        assert_eq!(api.host, "api.github.com");
        assert_eq!(api.port, 443);
        assert_eq!(api.path, "/repos/fuvji/alice");
        assert!(parse_target("http://example.com/x", true).is_err());
        assert!(parse_target("https://user@example.com/x", true).is_err());
        assert_eq!(
            parse_target("https://example.com:8443/x", true).unwrap().port,
            8443
        );
    }

    #[test]
    fn targets_accept_http_and_https_but_keep_https_only_for_updates() {
        let plain = parse_target("http://127.0.0.1:8787/art/pixel.png?size=2#top", false).unwrap();
        assert!(!plain.https);
        assert_eq!(plain.host, "127.0.0.1");
        assert_eq!(plain.port, 8787);
        assert_eq!(plain.path, "/art/pixel.png?size=2");
        let secure = parse_target("https://cdn.example.com", false).unwrap();
        assert!(secure.https);
        assert_eq!(secure.port, 443);
        assert_eq!(secure.path, "/");
        let query = parse_target("http://example.com?a=1", false).unwrap();
        assert_eq!(query.port, 80);
        assert_eq!(query.path, "/?a=1");
        assert!(parse_target("http://example.com/x", true).is_err());
        assert!(parse_target("ftp://example.com/x", false).is_err());
        assert!(parse_target("https://user@example.com/x", true).is_err());
        assert!(parse_target("https://example.com:0/x", false).is_err());
        assert!(parse_target("https://example.com:99999/x", false).is_err());
        assert!(parse_target("https://[::1]/x", false).is_err());
    }
}
