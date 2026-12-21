//! Automatic update check, download and verified install.
//!
//! Uses WinHTTP (no crates) to read the latest GitHub release, compares its
//! version with the running build, downloads `Alice-Setup.exe` and its SHA-256
//! from `SHA256SUMS.txt`, verifies the hash, then installs in the background
//! and restarts Alice. Only an installed build updates itself; portable and
//! check runs can still ask for the check result.

use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};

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
    if !url.starts_with("https://") {
        return Err("only https URLs are allowed".to_string());
    }
    let (host, path) = split_https(url)?;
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
        WinHttpSetTimeouts(session.0, 5000, 8000, 15000, 20000);
        // WINHTTP_OPTION_REDIRECT_POLICY / WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP
        let mut policy: u32 = 1;
        WinHttpSetOption(
            session.0,
            88,
            &mut policy as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        );
    }
    let host_w = wide(&host);
    let connect = Handle(unsafe { WinHttpConnect(session.0, host_w.as_ptr(), 443, 0) });
    if connect.0.is_null() {
        return Err("could not connect".to_string());
    }
    let verb = wide("GET");
    let target = wide(&path);
    let request = Handle(unsafe {
        // WINHTTP_FLAG_SECURE | WINHTTP_FLAG_REFRESH
        WinHttpOpenRequest(
            connect.0,
            verb.as_ptr(),
            target.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            0x0080_0000 | 0x0000_0100,
        )
    });
    if request.0.is_null() {
        return Err("could not create the request".to_string());
    }
    let accept = if host == "api.github.com" {
        "application/vnd.github+json"
    } else {
        "*/*"
    };
    let headers = wide(&format!(
        "Accept: {accept}\r\nUser-Agent: Alice/{VERSION}\r\n"
    ));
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
    if ok == 0 || status != 200 {
        return Err(format!("HTTP {status}"));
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
            return Err("response is too large".to_string());
        }
        body.extend_from_slice(&chunk[..read as usize]);
    }
    Ok(body)
}

fn split_https(url: &str) -> Result<(String, String), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| "unsupported URL".to_string())?;
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    if authority.is_empty()
        || authority.contains('@')
        || authority.contains(':')
        || authority.contains(' ')
        || !authority
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return Err("unsupported host".to_string());
    }
    Ok((authority.to_string(), path.to_string()))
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

/// Download the setup and checksum, verify SHA-256 and save the installer.
pub fn prepare_update(info: &UpdateInfo, dir: &Path) -> Result<PathBuf, String> {
    let checksum_body = http_get(&info.checksum_url, MAX_CHECKSUM_BYTES)?;
    let checksum_text = String::from_utf8_lossy(&checksum_body);
    let expected = parse_checksum(&checksum_text, SETUP_NAME)
        .ok_or_else(|| "checksum for the setup was not found".to_string())?;
    let setup = http_get(&info.setup_url, MAX_SETUP_BYTES)?;
    let actual = sha256_hex(&setup);
    if actual != expected {
        return Err("setup checksum does not match".to_string());
    }
    fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let path = dir.join(SETUP_NAME);
    fs::write(&path, &setup).map_err(|error| error.to_string())?;
    let _ = fs::write(dir.join("ready.txt"), format!("{}\n", info.tag));
    Ok(path)
}

/// Start a hidden helper that waits for this process to exit, installs the
/// verified setup, and opens the new version. Returns true when launched.
pub fn install_and_restart(setup: &Path) -> bool {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(_) => return false,
    };
    let setup_text = setup.to_string_lossy().replace('\'', "''");
    let exe_text = exe.to_string_lossy().replace('\'', "''");
    let pid = std::process::id();
    let script = format!(
        "Wait-Process -Id {pid} -ErrorAction SilentlyContinue; \
         Start-Process -FilePath '{setup_text}' -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/TASKS=desktopicon' -Wait; \
         $target='{exe_text}'; if ((-not (Test-Path $target)) -and $env:LOCALAPPDATA) {{ $target=Join-Path $env:LOCALAPPDATA 'Alice\\App\\Alice.exe' }}; \
         if (Test-Path $target) {{ Start-Process -FilePath $target }}"
    );
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .is_ok()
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
    exe.parent().map(|dir| dir == app_dir).unwrap_or(false)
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
    fn only_https_urls_are_split() {
        assert_eq!(
            split_https("https://api.github.com/repos/fuvji/alice").unwrap(),
            ("api.github.com".to_string(), "/repos/fuvji/alice".to_string())
        );
        assert!(split_https("http://example.com/x").is_err());
        assert!(split_https("https://user@example.com/x").is_err());
        assert!(split_https("https://example.com:8443/x").is_err());
    }
}
