//! Native bookmark actions: right-click menu, clipboard copy and edit dialog.
//!
//! The bookmarks bar is painted by the main window, so the hit test uses the
//! same `book_hits` geometry as paint. Editing opens one small dark modal
//! window with two native EDIT controls; no web page or extra controller is
//! created for it.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::ptr;

use alice_core::{engine, resolve, resolve_with, Resolution};

use super::*;

use super::context_menu::{
    self, CMD_BOOKMARK_COPY as BMENU_COPY, CMD_BOOKMARK_DELETE as BMENU_DELETE,
    CMD_BOOKMARK_EDIT as BMENU_EDIT, CMD_BOOKMARK_OPEN as BMENU_OPEN,
};
const ID_BOOKMARK_SAVE: usize = 1;
const ID_BOOKMARK_CANCEL: usize = 2;
const KEY_A: i32 = 0x41;

struct BookmarkDialog {
    index: usize,
    title_edit: HWND,
    url_edit: HWND,
    cancel_button: HWND,
    saved: bool,
    result: Option<(String, String)>,
}

static mut DIALOG: *mut BookmarkDialog = ptr::null_mut();

/// Decode a WM_COMMAND word: control id in the low word and the notification
/// code (BN_CLICKED and friends) in the high word. The lParam carries the
/// control window handle, not the notification code.
pub(super) fn command_parts(w: WPARAM) -> (usize, u16) {
    ((w & 0xffff) as usize, ((w >> 16) & 0xffff) as u16)
}

/// Host name for a bookmark URL (lowercase, no port), or empty when the URL
/// has no usable HTTP(S) host.
pub(super) fn url_host(url: &str) -> String {
    Url::parse(url)
        .map(|parsed| parsed.host.to_ascii_lowercase())
        .filter(|host| {
            !host.is_empty()
                && host.len() <= 253
                && host
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        })
        .unwrap_or_default()
}

fn favicon_file_name(host: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in host.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}.ico")
}

fn favicon_dir() -> PathBuf {
    app_dir().join("icons")
}

fn favicon_cache_path(host: &str) -> PathBuf {
    favicon_dir().join(favicon_file_name(host))
}

/// Candidate icon URLs for a host, in quality order: the Apple touch icon
/// first (usually 120-180 px logo art), then the root favicon and the `www.`
/// host for a bare two-label domain (many sites serve the icon only there).
/// Subdomains and multi-label suffixes keep one favicon request.
pub(super) fn favicon_urls(host: &str) -> Vec<String> {
    let mut urls = vec![
        format!("https://{host}/apple-touch-icon.png"),
        format!("https://{host}/favicon.ico"),
    ];
    let bare_domain = !host.starts_with("www.") && host.split('.').count() == 2;
    if bare_domain {
        urls.push(format!("https://www.{host}/favicon.ico"));
    }
    urls
}

/// Minimum source frame that already looks crisp at 16 px. Below it the
/// worker also asks the page head, the manifest and the icon service for
/// higher-resolution art.
const GOOD_ICON: u32 = 48;

/// One-time cache migration: icons cached by older builds are usually 16 px
/// frames. Drop them once so every host fetches the high-resolution art, then
/// leave a marker so the clean-up never runs again.
fn prepare_favicon_cache() {
    static READY: OnceLock<()> = OnceLock::new();
    READY.get_or_init(|| {
        let dir = favicon_dir();
        if dir.join(".v2").is_file() {
            return;
        }
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                if entry.path().is_file() {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        if fs::create_dir_all(&dir).is_ok() {
            let _ = fs::write(dir.join(".v2"), "high-resolution site icons\n");
        }
    });
}

/// Load a cached icon file already scaled to `size` pixels; null when the
/// file is not a usable icon. The largest ICO frame is box-filtered down with
/// premultiplied alpha, so the returned HICON is ready for an exact-size blit.
fn load_icon_file(path: &std::path::Path, size: i32) -> HICON {
    unsafe { icons::favicon_icon(path, size) }
}

/// A complete ICO container: one reserved-zero header, 1–64 directory entries
/// and every image inside the file. Rejects HTML error pages and truncated
/// downloads before they reach the cache.
pub(super) fn valid_ico(data: &[u8]) -> bool {
    if data.len() < 6 || data[0] != 0 || data[1] != 0 || data[2] != 1 || data[3] != 0 {
        return false;
    }
    let count = u16::from_le_bytes([data[4], data[5]]) as usize;
    if count == 0 || count > 64 {
        return false;
    }
    let directory_end = 6 + count * 16;
    if data.len() < directory_end {
        return false;
    }
    for index in 0..count {
        let entry = 6 + index * 16;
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
        if size == 0 || offset < directory_end || offset.saturating_add(size) > data.len() {
            return false;
        }
    }
    true
}

/// Browsers declare icons as PNG as often as ICO, and some sites only list
/// them in the page head or a web app manifest (Discord, Gemini, Gmail).
/// LoadImage reads PNG-compressed ICO entries, so a PNG is wrapped in a
/// one-entry ICO container and cached as a normal `.ico` file.
///
/// (width, height) from a PNG header, or `None` when the bytes are not a
/// complete PNG with a sane IHDR chunk.
pub(super) fn png_size(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 33 || &data[..8] != b"\x89PNG\r\n\x1a\n" || &data[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
    let height = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
    if width == 0 || height == 0 || width > 4096 || height > 4096 {
        return None;
    }
    Some((width, height))
}

/// Wrap a PNG in a one-entry ICO container. Windows LoadImage reads
/// PNG-compressed icon entries at every requested size, so sites that serve
/// only PNG icons still get a real cached ICO file.
pub(super) fn png_to_ico(png: &[u8]) -> Option<Vec<u8>> {
    let (width, height) = png_size(png)?;
    let dim = |value: u32| if value >= 256 { 0u8 } else { value as u8 };
    let mut ico = Vec::with_capacity(22 + png.len());
    ico.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    ico.extend_from_slice(&[dim(width), dim(height), 0, 0, 1, 0, 32, 0]);
    ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend_from_slice(png);
    Some(ico)
}

/// Normalize one downloaded icon body to ICO bytes: complete ICO containers
/// pass through, PNG images are wrapped, everything else is rejected.
pub(super) fn icon_container(data: &[u8]) -> Option<Vec<u8>> {
    if valid_ico(data) {
        Some(data.to_vec())
    } else {
        png_to_ico(data)
    }
}

fn unescape_attr(text: &str) -> String {
    text.replace("&amp;", "&")
        .replace("&#38;", "&")
        .replace("&#x26;", "&")
        .replace("&#X26;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
}

/// Read one attribute from an HTML tag. `lower` is the ASCII-lowercase copy
/// of `tag`; the value keeps its original case.
fn tag_attr(tag: &str, lower: &str, name: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let lower_bytes = lower.as_bytes();
    let needle = name.as_bytes();
    if needle.is_empty() || needle.len() > lower_bytes.len() {
        return None;
    }
    let mut from = 0usize;
    while from + needle.len() <= lower_bytes.len() {
        let offset = lower_bytes[from..]
            .windows(needle.len())
            .position(|window| window == needle)?;
        let start = from + offset;
        let before_ok = start == 0 || lower_bytes[start - 1].is_ascii_whitespace();
        let mut at = start + needle.len();
        while at < lower_bytes.len() && lower_bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if before_ok && at < bytes.len() && bytes[at] == b'=' {
            at += 1;
            while at < bytes.len() && bytes[at].is_ascii_whitespace() {
                at += 1;
            }
            if at >= bytes.len() {
                return None;
            }
            let quote = bytes[at];
            if quote == b'"' || quote == b'\'' {
                let value_start = at + 1;
                let mut end = value_start;
                while end < bytes.len() && bytes[end] != quote {
                    end += 1;
                }
                let raw = std::str::from_utf8(&bytes[value_start..end]).ok()?;
                return Some(unescape_attr(raw));
            }
            let value_start = at;
            let mut end = value_start;
            while end < bytes.len() && !bytes[end].is_ascii_whitespace() {
                end += 1;
            }
            let raw = std::str::from_utf8(&bytes[value_start..end]).ok()?;
            return Some(unescape_attr(raw));
        }
        from = start + needle.len();
    }
    None
}

/// Turn an icon or manifest href into an HTTPS URL. Absolute HTTP(S) and
/// protocol-relative URLs stay valid; relative paths resolve against `base`.
pub(super) fn resolve_icon_url(base: &str, href: &str) -> Option<String> {
    let href = href.trim();
    if href.is_empty() || href.len() > 512 || href.bytes().any(|b| b.is_ascii_control()) {
        return None;
    }
    let lower = href.to_ascii_lowercase();
    if lower.starts_with("data:")
        || lower.starts_with("javascript:")
        || lower.starts_with("blob:")
        || lower.starts_with('#')
    {
        return None;
    }
    let absolute = if let Some(rest) = href.strip_prefix("//") {
        format!("https://{rest}")
    } else if lower.starts_with("https://") {
        href.to_string()
    } else if lower.starts_with("http://") {
        format!("https://{}", &href[7..])
    } else {
        String::new()
    };
    if !absolute.is_empty() {
        if absolute.bytes().any(|b| b.is_ascii_whitespace()) || absolute.len() > 512 {
            return None;
        }
        return Some(absolute);
    }
    if href.bytes().any(|b| b.is_ascii_whitespace()) {
        return None;
    }
    let rest = base.strip_prefix("https://")?;
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let origin = &base[..8 + authority_end];
    if href.starts_with('/') {
        return Some(format!("{origin}{href}"));
    }
    let dir = match base.rfind('/') {
        Some(index) if index > 8 => &base[..index],
        _ => origin,
    };
    let cleaned = href.strip_prefix("./").unwrap_or(href);
    Some(format!("{dir}/{cleaned}"))
}

/// Icon candidates declared by a page head, plus the web app manifest URL.
/// Mask icons and SVG art are skipped (the ICO cache cannot hold them), and
/// the rest is ordered by the size the page declares so large art wins.
pub(super) fn parse_icon_links(html: &str, host: &str) -> (Vec<String>, Option<String>) {
    let base = format!("https://{host}/");
    let lower = html.to_ascii_lowercase();
    let mut scored: Vec<(u32, String)> = Vec::new();
    let mut manifest: Option<String> = None;
    let mut from = 0usize;
    while let Some(offset) = lower[from..].find("<link") {
        let start = from + offset;
        let end = match lower[start..].find('>') {
            Some(close) => start + close,
            None => break,
        };
        let tag = &html[start..end];
        let ltag = &lower[start..end];
        if let Some(rel) = tag_attr(tag, ltag, "rel") {
            let rel = rel.trim().to_ascii_lowercase();
            if let Some(href) = tag_attr(tag, ltag, "href") {
                if rel.split_whitespace().any(|word| word == "manifest") {
                    if manifest.is_none() {
                        manifest = resolve_icon_url(&base, &href);
                    }
                } else if !rel.contains("mask-icon")
                    && rel.split_whitespace().any(|word| {
                        word == "icon"
                            || word == "apple-touch-icon"
                            || word == "apple-touch-icon-precomposed"
                            || word == "shortcut"
                    })
                {
                    let kind = tag_attr(tag, ltag, "type")
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    if kind.contains("svg") || is_svg_icon(&href) {
                        from = end + 1;
                        continue;
                    }
                    if let Some(url) = resolve_icon_url(&base, &href) {
                        if !scored.iter().any(|(_, seen)| seen == &url) {
                            let mut score = tag_attr(tag, ltag, "sizes")
                                .map(|sizes| largest_icon_size(&sizes))
                                .unwrap_or(0);
                            if rel.split_whitespace().any(|word| {
                                word == "apple-touch-icon"
                                    || word == "apple-touch-icon-precomposed"
                            }) {
                                score = score.max(180);
                            }
                            // Undeclared sizes fall behind explicitly sized art.
                            scored.push((if score == 0 { 16 } else { score }, url));
                        }
                    }
                }
            }
        }
        from = end + 1;
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    let icons = scored.into_iter().take(6).map(|(_, url)| url).collect();
    (icons, manifest)
}

/// Largest `NNxNN` dimension in a `sizes` attribute or manifest icon entry,
/// capped at 1024. `any` and unparsable text score zero.
fn largest_icon_size(text: &str) -> u32 {
    let bytes = text.as_bytes();
    let mut best = 0u32;
    let mut at = 0usize;
    while at < bytes.len() {
        if !bytes[at].is_ascii_digit() {
            at += 1;
            continue;
        }
        let start = at;
        while at < bytes.len() && bytes[at].is_ascii_digit() {
            at += 1;
        }
        if at < bytes.len() && (bytes[at] == b'x' || bytes[at] == b'X') {
            let width: u32 = text[start..at].parse().unwrap_or(0);
            let mut next = at + 1;
            let height_start = next;
            while next < bytes.len() && bytes[next].is_ascii_digit() {
                next += 1;
            }
            if next > height_start {
                let height: u32 = text[height_start..next].parse().unwrap_or(0);
                best = best.max(width.min(height).min(1024));
                at = next;
            }
        }
    }
    best
}

/// True when an icon URL points at SVG art, which the ICO cache cannot hold.
fn is_svg_icon(href: &str) -> bool {
    let lower = href.trim().to_ascii_lowercase();
    let path = lower.split(['?', '#']).next().unwrap_or("");
    path.ends_with(".svg") || path.ends_with(".svgz")
}

/// Icon sources from a web app manifest, resolved against the manifest URL and
/// ordered by declared size (largest first); SVG entries are skipped.
pub(super) fn manifest_icons(json: &str, manifest_url: &str) -> Vec<String> {
    let Some(key) = json.find("\"icons\"") else {
        return Vec::new();
    };
    let bytes = json.as_bytes();
    let mut at = key + 7;
    while at < bytes.len() && bytes[at] != b'[' {
        at += 1;
    }
    if at >= bytes.len() {
        return Vec::new();
    }
    let start = at + 1;
    let mut depth = 1i32;
    let mut end = bytes.len();
    let mut scan = start;
    while scan < bytes.len() {
        match bytes[scan] {
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    end = scan;
                    break;
                }
            }
            _ => {}
        }
        scan += 1;
    }
    let block = &json[start..end.min(json.len())];
    let mut scored: Vec<(u32, String)> = Vec::new();
    let mut from = 0usize;
    while let Some(offset) = block[from..].find("\"src\"") {
        let after = from + offset + 5;
        let Some(colon) = block[after..].find(':') else {
            break;
        };
        let value = block[after + colon + 1..].trim_start();
        let Some(quote) = value.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            from = after + colon + 1;
            continue;
        };
        let Some(close) = value[1..].find(quote) else {
            break;
        };
        let src = &value[1..1 + close];
        let look = &block[after..block.len().min(after + 240)];
        if !look.to_ascii_lowercase().contains("svg") && !is_svg_icon(src) {
            if let Some(url) = resolve_icon_url(manifest_url, src) {
                if !scored.iter().any(|(_, seen)| seen == &url) {
                    scored.push((largest_icon_size(look), url));
                }
            }
        }
        from = after + colon + 1;
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().take(4).map(|(_, url)| url).collect()
}

/// Extra icon candidates from the site's own HTML and manifest, largest
/// declared art first. This is the upgrade path for hosts whose root favicon
/// is only 16 or 32 px (Discord and Gemini, for example, declare PNG icons in
/// their page head).
fn page_icon_urls(host: &str) -> Vec<String> {
    let mut urls: Vec<String> = Vec::new();
    let Ok(bytes) = update::http_get_prefix(&format!("https://{host}/"), 256 * 1024) else {
        return urls;
    };
    let html = String::from_utf8_lossy(&bytes);
    let (icons, manifest) = parse_icon_links(&html, host);
    for url in icons {
        if !urls.contains(&url) {
            urls.push(url);
        }
    }
    if let Some(manifest_url) = manifest {
        if let Ok(bytes) = update::http_get(&manifest_url, 128 * 1024) {
            let json = String::from_utf8_lossy(&bytes);
            for url in manifest_icons(&json, &manifest_url) {
                if !urls.contains(&url) {
                    urls.push(url);
                }
            }
        }
    }
    urls.truncate(10);
    urls
}

/// Largest ICO frame side of a complete container (0 = not an icon).
fn icon_quality(container: &[u8]) -> u32 {
    icons::ico_largest_frame(container).map_or(0, |(side, _)| side)
}

/// Download candidates in order and cache the first usable icon whose source
/// frame is larger than `floor` pixels. Returns the stored frame size.
fn save_icon_from_urls(
    dir: &std::path::Path,
    host: &str,
    urls: &[String],
    floor: u32,
) -> Option<u32> {
    for url in urls {
        let Some(data) = update::http_get(url, 512 * 1024)
            .ok()
            .and_then(|data| icon_container(&data))
        else {
            continue;
        };
        let quality = icon_quality(&data);
        if quality <= floor {
            continue;
        }
        let tmp = dir.join(format!("{}.part", favicon_file_name(host)));
        if fs::write(&tmp, &data).is_err() {
            let _ = fs::remove_file(&tmp);
            continue;
        }
        // A valid container can still hold an image the loader rejects. Check
        // the sizes the window may ask for here, so the window thread never
        // deletes and refetches the same unusable icon in a loop. A rejected
        // candidate falls through to the next URL.
        let usable = [16, 32].iter().all(|&size| {
            let icon = load_icon_file(&tmp, size);
            if icon.is_null() {
                false
            } else {
                unsafe { DestroyIcon(icon) };
                true
            }
        });
        if usable && fs::rename(&tmp, favicon_cache_path(host)).is_ok() {
            prune_favicon_files(dir);
            return Some(quality);
        }
        let _ = fs::remove_file(&tmp);
    }
    None
}

/// Icon files kept in the on-disk cache; a long browsing session cannot grow
/// the folder past this bound.
const MAX_FAVICON_FILES: usize = 128;
/// Files kept after a prune, so the folder is not rescanned for every write.
const FAVICON_FILES_KEPT: usize = 112;
/// Hosts whose failed icon fetch is remembered per session.
const MAX_FAILED_ICONS: usize = 512;

/// Keep only the newest icon files in the cache folder; older ones go first.
fn prune_favicon_files(dir: &std::path::Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut icons: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "ico"))
        .filter_map(|entry| {
            let modified = entry.metadata().ok()?.modified().ok()?;
            Some((modified, entry.path()))
        })
        .collect();
    if icons.len() <= MAX_FAVICON_FILES {
        return;
    }
    icons.sort_by_key(|(modified, _)| *modified);
    for (_, path) in icons.iter().take(icons.len() - FAVICON_FILES_KEPT) {
        let _ = fs::remove_file(path);
    }
}

/// Hosts whose cache file was written since the window thread last looked.
fn updated_icons() -> &'static Mutex<HashSet<String>> {
    static UPDATED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    UPDATED.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Icon fetch state shared by the window thread and the `alice-favicon`
/// workers: the hosts queued for a fetch, the hosts still pending (queued or
/// being fetched) and the number of live workers. Workers take hosts from the
/// front; the worker that finds the queue empty takes itself off the count
/// and exits in the same critical section, so a host pushed at any moment is
/// either taken by a live worker or finds a free worker slot. This keeps the
/// thread count at four or less on a fresh profile with many tabs or
/// bookmarks instead of one waiting thread per host.
#[derive(Default)]
struct FaviconState {
    pending: HashSet<String>,
    hosts: VecDeque<String>,
    workers: usize,
}

/// At most this many `alice-favicon` workers run network work at once.
const MAX_FAVICON_WORKERS: usize = 4;

impl FaviconState {
    /// Queue a host unless it is already pending. Returns true when the
    /// caller must start a worker.
    fn enqueue(&mut self, host: String) -> bool {
        if !self.pending.insert(host.clone()) {
            return false;
        }
        self.hosts.push_back(host);
        if self.workers >= MAX_FAVICON_WORKERS {
            return false;
        }
        self.workers += 1;
        true
    }

    /// Take the front host for a worker; `None` means the queue is empty and
    /// the worker has left the count.
    fn next(&mut self) -> Option<String> {
        match self.hosts.pop_front() {
            Some(host) => Some(host),
            None => {
                self.workers = self.workers.saturating_sub(1);
                None
            }
        }
    }

    /// Clear a host from the pending set after its fetch finished.
    fn finish(&mut self, host: &str) {
        self.pending.remove(host);
    }

    /// A worker thread could not start: return its slot and, when no worker
    /// is left, unqueue its hosts and clear them from the pending set so a
    /// later refresh retries them.
    fn spawn_failed(&mut self) {
        self.workers = self.workers.saturating_sub(1);
        if self.workers == 0 {
            for host in self.hosts.drain(..) {
                self.pending.remove(&host);
            }
        }
    }
}

fn favicons() -> std::sync::MutexGuard<'static, FaviconState> {
    static STATE: OnceLock<Mutex<FaviconState>> = OnceLock::new();
    STATE
        .get_or_init(|| Mutex::new(FaviconState::default()))
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Download one site's icon in the background, validate it and make sure it
/// decodes before caching it under the app data folder. The Apple touch icon
/// and the root favicon come first; when the result is still small, page head
/// and manifest icons are tried for higher-resolution art, then DuckDuckGo's
/// icon file as a last resort. The window thread loads the cached file later.
/// Hosts join a shared queue drained by at most `MAX_FAVICON_WORKERS`
/// `alice-favicon` workers; a worker exits as soon as the queue is empty.
fn fetch_favicon_async(hwnd: HWND, host: String) {
    if !favicons().enqueue(host) {
        return;
    }
    let hwnd = hwnd as usize;
    let spawned = std::thread::Builder::new()
        .name("alice-favicon".to_string())
        .spawn(move || loop {
            let next = favicons().next();
            let Some(host) = next else {
                return;
            };
            fetch_favicon_now(hwnd as HWND, &host);
            favicons().finish(&host);
        });
    if spawned.is_err() {
        favicons().spawn_failed();
    }
}

/// Network work of one icon fetch: Apple touch icon and root favicon first,
/// then the page head and manifest, and DuckDuckGo's icon file only when the
/// site gave nothing at 32 px or larger. Runs on an `alice-favicon` worker.
fn fetch_favicon_now(hwnd: HWND, host: &str) {
    let dir = favicon_dir();
    let mut saved: Option<u32> = None;
    if fs::create_dir_all(&dir).is_ok() {
        saved = save_icon_from_urls(&dir, host, &favicon_urls(host), 0);
        if saved.map_or(true, |quality| quality < GOOD_ICON) {
            let floor = saved.unwrap_or(0);
            let mut candidates = page_icon_urls(host);
            candidates.retain(|url| !url.ends_with("/favicon.ico"));
            // Last resort for sites that declare no usable icon (for example
            // gmail.com, whose root page redirects to a sign-in page without
            // icon links): DuckDuckGo's public icon file.
            if floor < 32 {
                candidates.push(format!("https://icons.duckduckgo.com/ip3/{host}.ico"));
            }
            if let Some(quality) = save_icon_from_urls(&dir, host, &candidates, floor) {
                saved = Some(quality);
            }
        }
    }
    if saved.is_some() {
        if let Ok(mut set) = updated_icons().lock() {
            set.insert(host.to_string());
        }
        unsafe {
            PostMessageW(hwnd, WM_APP_ICONS, 0, 0);
        }
    } else if let Ok(mut failed) = failed_icons().lock() {
        // A host with no usable icon is asked for once per session,
        // not again after every navigation or URL change. The set is capped
        // so a host per site cannot grow it without a limit.
        if failed.len() >= MAX_FAILED_ICONS {
            failed.clear();
        }
        failed.insert(host.to_string());
    }
}

/// Hosts whose icon fetch already failed in this session.
fn failed_icons() -> &'static Mutex<HashSet<String>> {
    static FAILED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    FAILED.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Load one cached site icon into the icon map, or queue a fetch for it.
/// Returns true when the icon map changed. A host whose fresh cache file was
/// just written reloads even when it already had a (smaller) icon.
fn ensure_favicon(app: &mut App, host: &str, size: i32, missing: &mut Vec<String>) -> bool {
    if host.is_empty() {
        return false;
    }
    if let Ok(mut updated) = updated_icons().lock() {
        if updated.remove(host) {
            if let Some(old) = app.favicons.remove(host) {
                if !old.is_null() {
                    unsafe { DestroyIcon(old) };
                }
            }
        }
    }
    if app.favicons.contains_key(host) {
        return false;
    }
    if let Ok(failed) = failed_icons().lock() {
        if failed.contains(host) {
            return false;
        }
    }
    let path = favicon_cache_path(host);
    if path.is_file() {
        // The worker accepted the file at 16 and 32 px; fall back to 32 if
        // this DPI's exact size is rejected, so a usable cache entry is never
        // deleted and refetched in a loop.
        let mut icon = load_icon_file(&path, size);
        if icon.is_null() {
            icon = load_icon_file(&path, 32);
        }
        if !icon.is_null() {
            app.favicons.insert(host.to_string(), icon);
            return true;
        }
        // A corrupt cached file is dropped and fetched again.
        let _ = fs::remove_file(&path);
    }
    if !missing.iter().any(|queued| queued == host) {
        missing.push(host.to_string());
    }
    false
}

/// How many bookmarks the bar paints, caches icons for and keeps them for.
pub(super) const SHOWN_BOOKMARKS: usize = 24;

/// Destroy cached icons no open tab or shown bookmark uses, so the HICON map
/// and its GDI handles stay bounded while the user browses many sites.
pub(super) fn prune_favicons(app: &mut App) {
    // A pending reload only matters for a host whose older icon is still in
    // the map; other finished fetches would load from the cache file anyway.
    if let Ok(mut updated) = updated_icons().lock() {
        updated.retain(|host| app.favicons.contains_key(host));
    }
    if app.favicons.is_empty() {
        return;
    }
    let bookmark_hosts: Vec<String> = app
        .bookmarks
        .iter()
        .take(SHOWN_BOOKMARKS)
        .map(|bookmark| url_host(&bookmark.url))
        .collect();
    let mut stale: Vec<String> = Vec::new();
    for host in app.favicons.keys() {
        let used = app.tabs.iter().any(|tab| tab.host == *host)
            || bookmark_hosts.iter().any(|bookmark| bookmark == host);
        if !used {
            stale.push(host.clone());
        }
    }
    for host in stale {
        if let Some(icon) = app.favicons.remove(&host) {
            if !icon.is_null() {
                unsafe { DestroyIcon(icon) };
            }
        }
    }
}

/// Load cached favicons for the bookmarks bar and the open tabs, and fetch
/// any missing hosts. Called at startup, after a bookmark changes and when a
/// fetch finishes.
pub(super) fn refresh_favicons(app: &mut App) {
    prepare_favicon_cache();
    let size = scaled(app, FAVICON);
    let mut missing: Vec<String> = Vec::new();
    let bookmark_hosts: Vec<String> = app
        .bookmarks
        .iter()
        .take(SHOWN_BOOKMARKS)
        .map(|bookmark| url_host(&bookmark.url))
        .collect();
    let tab_hosts: Vec<String> = app.tabs.iter().map(|tab| tab.host.clone()).collect();
    for host in bookmark_hosts.iter().chain(tab_hosts.iter()) {
        ensure_favicon(app, host, size, &mut missing);
    }
    prune_favicons(app);
    for host in missing {
        fetch_favicon_async(app.hwnd, host);
    }
    unsafe {
        InvalidateRect(app.hwnd, ptr::null(), 0);
    }
}

/// Load site icons for the hosts of the open tabs after a navigation.
pub(super) fn refresh_tab_icons(app: &mut App) {
    prepare_favicon_cache();
    let size = scaled(app, FAVICON);
    let hosts: Vec<String> = app.tabs.iter().map(|tab| tab.host.clone()).collect();
    let mut changed = false;
    let mut missing: Vec<String> = Vec::new();
    for host in &hosts {
        changed |= ensure_favicon(app, host, size, &mut missing);
    }
    prune_favicons(app);
    for host in missing {
        fetch_favicon_async(app.hwnd, host);
    }
    if changed {
        unsafe {
            InvalidateRect(app.hwnd, ptr::null(), 0);
        }
    }
}

/// Return the bookmark index under a client point on the bookmarks bar, or
/// `None` when the point is outside a chip.
pub(super) fn bookmark_index_at(app: &App, x: i32, y: i32, width: i32) -> Option<usize> {
    let top = scaled(app, BAR_H);
    if y < top || y >= top + books_height(app) {
        return None;
    }
    book_hits(app, width)
        .iter()
        .find(|hit| x >= hit.rect.left && x < hit.rect.right && y >= hit.rect.top && y < hit.rect.bottom)
        .map(|hit| hit.index)
}

/// Normalize a user-typed bookmark address. Bare hosts become HTTPS URLs;
/// search phrases and non-web schemes are rejected.
pub(super) fn normalize_bookmark_url(input: &str) -> Option<String> {
    let text = input.trim();
    if text.is_empty() {
        return None;
    }
    match resolve_with(text, engine("ddg"))? {
        Resolution::Navigate(url) if url.scheme == "http" || url.scheme == "https" => {
            Some(url.to_string())
        }
        _ => None,
    }
}

pub(super) fn delete_bookmark(app: &mut App, index: usize) {
    if index >= app.bookmarks.len() {
        return;
    }
    let removed = app.bookmarks.remove(index);
    save_bookmarks(&app.bookmarks);
    log(&format!("bookmark deleted · {}", removed.url));
    unsafe {
        update_star(app);
        layout(app);
    }
}

pub(super) fn copy_to_clipboard(text: &str) -> bool {
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = units.len() * std::mem::size_of::<u16>();
    unsafe {
        if OpenClipboard(ptr::null_mut()) == 0 {
            return false;
        }
        let ok = if EmptyClipboard() != 0 {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if memory.is_null() {
                false
            } else {
                let target = GlobalLock(memory) as *mut u16;
                if target.is_null() {
                    GlobalFree(memory);
                    false
                } else {
                    ptr::copy_nonoverlapping(units.as_ptr(), target, units.len());
                    GlobalUnlock(memory);
                    if SetClipboardData(CF_UNICODETEXT, memory).is_null() {
                        GlobalFree(memory);
                        false
                    } else {
                        true
                    }
                }
            }
        } else {
            false
        };
        CloseClipboard();
        ok
    }
}

/// Right-click menu for one bookmark chip on the always-on bookmarks bar.
/// Uses the shared rounded context menu popup.
pub(super) unsafe fn show_bookmark_menu(app: &mut App, index: usize, x: i32, y: i32) {
    if index >= app.bookmarks.len() {
        return;
    }
    let mut open = context_menu::item(BMENU_OPEN, "Open bookmark");
    open.icon = Some(Icon::Globe);
    let mut copy = context_menu::item(BMENU_COPY, "Copy link");
    copy.icon = Some(Icon::Tag);
    let mut edit = context_menu::item(BMENU_EDIT, "Edit bookmark\u{2026}");
    edit.icon = Some(Icon::Edit);
    let mut delete = context_menu::item(BMENU_DELETE, "Delete bookmark");
    delete.icon = Some(Icon::Close);
    delete.danger = true;
    let rows = vec![Some(open), Some(copy), None, Some(edit), Some(delete)];
    unsafe {
        context_menu::show(
            app,
            context_menu::Target::Bookmark(index),
            rows,
            x,
            y,
        )
    };
}

/// Run one chosen bookmark menu row.
pub(super) unsafe fn bookmark_menu_command(app: &mut App, index: usize, command: usize) {
    let Some(bookmark) = app.bookmarks.get(index).cloned() else {
        return;
    };
    unsafe {
        match command {
            BMENU_OPEN => {
                if let Some(resolution) = resolve(&bookmark.url) {
                    let url = match resolution {
                        Resolution::Navigate(url) => url,
                        Resolution::Search { url, .. } => url,
                    };
                    navigate_url(app, &url);
                }
            }
            BMENU_COPY => {
                if copy_to_clipboard(&bookmark.url) {
                    log(&format!("bookmark copied · {}", bookmark.url));
                } else {
                    log("bookmark copy failed · clipboard busy");
                }
            }
            BMENU_EDIT => {
                let mut point = POINT { x: 0, y: 0 };
                GetCursorPos(&mut point);
                edit_bookmark_dialog(app, index, point.x, point.y);
            }
            BMENU_DELETE => delete_bookmark(app, index),
            _ => {}
        }
    }
}

unsafe fn register_dialog_class() -> bool {
    static mut REGISTERED: bool = false;
    unsafe {
        if REGISTERED {
            return true;
        }
        let instance = GetModuleHandleW(ptr::null());
        let class_name = wide("AliceBookmarkDialog");
        let brush = CreateSolidBrush(BG);
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(dialog_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: instance,
            h_icon: ptr::null_mut(),
            h_cursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbr_background: brush,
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

struct DialogLayout {
    title: RECT,
    url: RECT,
    cancel: RECT,
    save: RECT,
}

fn dialog_layout(dpi: u32, width: i32, height: i32) -> DialogLayout {
    let scale = |value: i32| (value * dpi as i32 / 96).max(1);
    let pad = scale(24);
    let field_height = scale(30);
    let inner_width = (width - 2 * pad).max(scale(160));
    let title_top = scale(42);
    let url_top = title_top + field_height + scale(36);
    let button_height = scale(32);
    let button_width = scale(92);
    let gap = scale(10);
    let save = RECT {
        left: width - pad - button_width,
        top: height - scale(24) - button_height,
        right: width - pad,
        bottom: height - scale(24),
    };
    let cancel = RECT {
        left: save.left - gap - button_width,
        top: save.top,
        right: save.left - gap,
        bottom: save.bottom,
    };
    DialogLayout {
        title: RECT {
            left: pad,
            top: title_top,
            right: pad + inner_width,
            bottom: title_top + field_height,
        },
        url: RECT {
            left: pad,
            top: url_top,
            right: pad + inner_width,
            bottom: url_top + field_height,
        },
        cancel,
        save,
    }
}

/// Rounded field rect in the native edit dialog: the child EDIT sits in a
/// centered band inset past the pill's curved ends, like the address bar.
fn edit_field_rect(field: &RECT, dpi: u32) -> RECT {
    let scale = |value: i32| (value * dpi as i32 / 96).max(1);
    let height = (field.bottom - field.top).max(2);
    let inset = scale(8).min((field.right - field.left).max(2) / 4);
    let band = scale(18).min(height);
    let top = field.top + (height - band) / 2;
    RECT {
        left: field.left + inset,
        top,
        right: field.right - inset,
        bottom: top + band,
    }
}

fn create_child(
    class: &str,
    text: &str,
    style: u32,
    rect: &RECT,
    parent: HWND,
    id: usize,
    font: HFONT,
) -> HWND {
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let class = wide(class);
        let text = wide(text);
        let child = CreateWindowExW(
            0,
            class.as_ptr(),
            text.as_ptr(),
            style,
            rect.left,
            rect.top,
            (rect.right - rect.left).max(1),
            (rect.bottom - rect.top).max(1),
            parent,
            id as HMENU,
            instance,
            ptr::null_mut(),
        );
        if !child.is_null() {
            SendMessageW(child, WM_SETFONT, font as WPARAM, 1);
        }
        child
    }
}

/// Place the dialog near the clicked chip (or centred when no point is
/// given), then clamp it inside the monitor work area so it is fully visible
/// at every screen edge and when Alice is maximized.
pub(super) fn dialog_position(work: &RECT, width: i32, height: i32, x: i32, y: i32) -> (i32, i32) {
    let (mut left, mut top) = if x != 0 || y != 0 {
        (x - width / 2, y - height - 12)
    } else {
        (
            work.left + (work.right - work.left - width) / 2,
            work.top + (work.bottom - work.top - height) / 2,
        )
    };
    let max_left = (work.right - width).max(work.left);
    let max_top = (work.bottom - height).max(work.top);
    left = left.clamp(work.left, max_left);
    top = top.clamp(work.top, max_top);
    (left, top)
}

/// Open a dark modal window for one bookmark. Saving normalizes the address,
/// updates the vector and rewrites `bookmarks.tsv` immediately.
pub(super) unsafe fn edit_bookmark_dialog(app: &mut App, index: usize, x: i32, y: i32) {
    let Some(bookmark) = app.bookmarks.get(index).cloned() else {
        return;
    };
    if !unsafe { register_dialog_class() } {
        return;
    }
    unsafe {
        let dpi = app.dpi.max(96);
        let layout = dialog_layout(dpi, scaled(app, 470), scaled(app, 218));
        let pad = scaled(app, 24);

        let mut client = RECT {
            left: 0,
            top: 0,
            right: layout.title.right + pad,
            bottom: layout.save.bottom + scaled(app, 24),
        };
        let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
        AdjustWindowRectEx(&mut client, style, 0, 0);
        let width = client.right - client.left;
        let height = client.bottom - client.top;

        let mut owner: RECT = std::mem::zeroed();
        GetWindowRect(app.hwnd, &mut owner);
        let mut info = MONITORINFO {
            cb_size: std::mem::size_of::<MONITORINFO>() as u32,
            rc_monitor: owner,
            rc_work: owner,
            dw_flags: 0,
        };
        let monitor = MonitorFromWindow(app.hwnd, MONITOR_DEFAULTTONEAREST);
        let work = if !monitor.is_null() && GetMonitorInfoW(monitor, &mut info) != 0 {
            info.rc_work
        } else {
            owner
        };
        let (left, top) = dialog_position(&work, width, height, x, y);
        let instance = GetModuleHandleW(ptr::null());
        let class_name = wide("AliceBookmarkDialog");
        let title = wide("Edit bookmark");
        let dialog = CreateWindowExW(
            WS_EX_DLGMODALFRAME,
            class_name.as_ptr(),
            title.as_ptr(),
            style | WS_CLIPCHILDREN | WS_VISIBLE,
            left,
            top,
            width,
            height,
            app.hwnd,
            ptr::null_mut(),
            instance,
            ptr::null_mut(),
        );
        if dialog.is_null() {
            return;
        }
        dark_frame(dialog);

        let state = Box::new(BookmarkDialog {
            index,
            title_edit: ptr::null_mut(),
            url_edit: ptr::null_mut(),
            cancel_button: ptr::null_mut(),
            saved: false,
            result: None,
        });
        let state_ptr = Box::into_raw(state);
        DIALOG = state_ptr;

        let title_rect = edit_field_rect(&layout.title, dpi);
        let url_rect = edit_field_rect(&layout.url, dpi);
        let title_edit = create_child(
            "EDIT",
            &bookmark.title,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL,
            &title_rect,
            dialog,
            11,
            app.font_ui,
        );
        let url_edit = create_child(
            "EDIT",
            &bookmark.url,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL,
            &url_rect,
            dialog,
            12,
            app.font_ui,
        );
        let cancel_button = create_child(
            "BUTTON",
            "Cancel",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
            &layout.cancel,
            dialog,
            ID_BOOKMARK_CANCEL,
            app.font_ui,
        );
        create_child(
            "BUTTON",
            "Save",
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW,
            &layout.save,
            dialog,
            ID_BOOKMARK_SAVE,
            app.font_ui,
        );
        let margin = (scaled(app, 2) as isize) | ((scaled(app, 2) as isize) << 16);
        for edit in [title_edit, url_edit] {
            if !edit.is_null() {
                SendMessageW(edit, EM_SETMARGINS, 3, margin);
            }
        }
        (*state_ptr).title_edit = title_edit;
        (*state_ptr).url_edit = url_edit;
        (*state_ptr).cancel_button = cancel_button;

        ShowWindow(dialog, SW_SHOW);
        EnableWindow(app.hwnd, 0);
        SetForegroundWindow(dialog);
        SetFocus(title_edit);
        SendMessageW(title_edit, EM_SETSEL, 0, -1);
        InvalidateRect(dialog, ptr::null(), 1);

        let mut msg: MSG = std::mem::zeroed();
        while IsWindow(dialog) != 0 && GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            if msg.message == WM_KEYDOWN {
                let key = msg.w_param as i32;
                if key == VK_RETURN {
                    // Enter in a field saves; Enter on the focused Cancel
                    // button cancels, as the button label says.
                    if !DIALOG.is_null() && GetFocus() == (*DIALOG).cancel_button {
                        DestroyWindow(dialog);
                    } else {
                        save_dialog(dialog);
                    }
                    continue;
                }
                if key == VK_ESCAPE {
                    DestroyWindow(dialog);
                    continue;
                }
                // The plain single-line EDIT control does not select all on
                // Ctrl+A by itself; make it behave like the address bar.
                if key == KEY_A && GetKeyState(VK_CONTROL) < 0 && !DIALOG.is_null() {
                    let state = &*DIALOG;
                    let focus = GetFocus();
                    if focus == state.title_edit || focus == state.url_edit {
                        SendMessageW(focus, EM_SETSEL, 0, -1);
                        continue;
                    }
                }
            }
            if IsDialogMessageW(dialog, &mut msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        let state = Box::from_raw(DIALOG);
        DIALOG = ptr::null_mut();
        if IsWindow(dialog) != 0 {
            DestroyWindow(dialog);
        }
        if state.saved {
            if let Some((title, url)) = state.result {
                if let Some(slot) = app.bookmarks.get_mut(state.index) {
                    *slot = Bookmark {
                        title,
                        url: url.clone(),
                    };
                    save_bookmarks(&app.bookmarks);
                    log(&format!("bookmark edited · {url}"));
                    update_star(app);
                    InvalidateRect(app.hwnd, ptr::null(), 0);
                }
            }
        }
        // Re-enable the main window only after the edited bookmark is saved,
        // so a caller that waits for the dialog to close sees the new file.
        EnableWindow(app.hwnd, 1);
        SetForegroundWindow(app.hwnd);
    }
}

unsafe fn save_dialog(dialog: HWND) {
    if DIALOG.is_null() {
        return;
    }
    unsafe {
        let state = &mut *DIALOG;
        let raw_url = get_text(state.url_edit);
        let Some(url) = normalize_bookmark_url(&raw_url) else {
            let text = wide("Enter a valid web address, for example example.com.");
            let title = wide("Edit bookmark");
            MessageBoxW(dialog, text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
            SetFocus(state.url_edit);
            SendMessageW(state.url_edit, EM_SETSEL, 0, -1);
            return;
        };
        // An empty title is valid: the chip becomes a compact icon-only
        // bookmark, as in Chromium and Helium, and the bookmarks page shows
        // the host name in its place.
        let title = get_text(state.title_edit).trim().to_string();
        state.result = Some((title, url));
        state.saved = true;
        DestroyWindow(dialog);
    }
}

unsafe fn paint_dialog(app: &App, hwnd: HWND, dc: HDC) {
    unsafe {
        let mut client: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut client);
        FillRect(dc, &client, app.brush_bg);
        let layout = dialog_layout(app.dpi.max(96), client.right, client.bottom);
        let pad = scaled(app, 24);
        let ring = scaled(app, 1) as f32;
        for field in [&layout.title, &layout.url] {
            if !icons::pill(dc, field, FIELD_BG, FIELD_LINE, ring) {
                fill_round(
                    dc,
                    field,
                    app.brush_field,
                    (field.bottom - field.top) / 2,
                );
            }
        }
        let old = SelectObject(dc, app.font_ui as *mut c_void);
        SetBkMode(dc, 1);
        SetTextColor(dc, TEXT_DIM);
        let title_label = wide("Title (optional)");
        let url_label = wide("Address");
        let field_h = scaled(app, 18);
        let mut title_rect = RECT {
            left: pad,
            top: scaled(app, 18),
            right: client.right - pad,
            bottom: scaled(app, 18) + field_h,
        };
        let mut url_rect = RECT {
            left: pad,
            top: layout.url.top - field_h - scaled(app, 8),
            right: client.right - pad,
            bottom: layout.url.top - scaled(app, 8),
        };
        DrawTextW(
            dc,
            title_label.as_ptr(),
            -1,
            &mut title_rect,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        DrawTextW(
            dc,
            url_label.as_ptr(),
            -1,
            &mut url_rect,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(dc, old);
    }
}

unsafe extern "system" fn dialog_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut paint: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(hwnd, &mut paint);
                if !dc.is_null() && !APP.is_null() {
                    let app = app();
                    if !buffered_paint(hwnd, &paint, |memory| {
                        paint_dialog(app, hwnd, memory);
                    }) {
                        paint_dialog(app, hwnd, dc);
                    }
                }
                EndPaint(hwnd, &paint);
                0
            }
            WM_ERASEBKGND => 1,
            WM_CTLCOLOREDIT => {
                if APP.is_null() {
                    return DefWindowProcW(hwnd, msg, w, l);
                }
                let dc = w as HDC;
                SetTextColor(dc, TEXT);
                SetBkColor(dc, FIELD_BG);
                app().brush_field as LRESULT
            }
            WM_CTLCOLORBTN => {
                // Ownerdraw buttons leave their rounded corners unpainted;
                // return the dialog background so those corners blend in.
                if APP.is_null() {
                    return DefWindowProcW(hwnd, msg, w, l);
                }
                app().brush_bg as LRESULT
            }
            WM_DRAWITEM => {
                if l == 0 || APP.is_null() {
                    return 0;
                }
                let draw = &*(l as *const DRAWITEMSTRUCT);
                let app = app();
                let save = draw.ctl_id as usize == ID_BOOKMARK_SAVE;
                let pressed = draw.item_state & ODS_SELECTED != 0;
                let brush = if save {
                    app.brush_accent
                } else if pressed {
                    app.brush_hot
                } else {
                    app.brush_button
                };
                let radius = ((draw.rc_item.bottom - draw.rc_item.top) as f32 / 2.0).max(1.0);
                let fill = if save {
                    ACCENT
                } else if pressed {
                    BUTTON_HOT
                } else {
                    BUTTON_BG
                };
                if !icons::fill_round_aa(draw.hdc, &draw.rc_item, fill, radius) {
                    fill_round(draw.hdc, &draw.rc_item, brush, radius as i32);
                }
                let old = SelectObject(draw.hdc, app.font_ui as *mut c_void);
                SetBkMode(draw.hdc, 1);
                SetTextColor(
                    draw.hdc,
                    if save { rgb(0x0e, 0x0f, 0x14) } else { TEXT },
                );
                let label = if save { wide("Save") } else { wide("Cancel") };
                let mut rect = draw.rc_item;
                DrawTextW(
                    draw.hdc,
                    label.as_ptr(),
                    -1,
                    &mut rect,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                SelectObject(draw.hdc, old);
                1
            }
            WM_COMMAND => {
                let (id, code) = command_parts(w);
                if code == BN_CLICKED {
                    if id == ID_BOOKMARK_SAVE {
                        save_dialog(hwnd);
                    } else if id == ID_BOOKMARK_CANCEL {
                        DestroyWindow(hwnd);
                    }
                }
                0
            }
            WM_CLOSE => {
                DestroyWindow(hwnd);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favicon_state_bounds_workers_and_keeps_fifo_order() {
        let mut state = FaviconState::default();
        for host in ["a", "b", "c", "d"] {
            assert!(state.enqueue(host.to_string()));
        }
        // Four workers run; later hosts only queue, and repeats are ignored.
        assert!(!state.enqueue("e".to_string()));
        assert!(!state.enqueue("a".to_string()));
        assert_eq!(state.workers, MAX_FAVICON_WORKERS);
        assert_eq!(state.hosts.len(), 5);
        for host in ["a", "b", "c", "d", "e"] {
            let next = state.next();
            assert_eq!(next.as_deref(), Some(host));
            state.finish(host);
        }
        assert_eq!(state.workers, MAX_FAVICON_WORKERS);
        assert!(state.pending.is_empty());
        // An empty queue makes workers leave, and a new host starts one again.
        for _ in 0..MAX_FAVICON_WORKERS {
            assert_eq!(state.next(), None);
        }
        assert_eq!(state.workers, 0);
        assert!(state.enqueue("e".to_string()));
        assert_eq!(state.workers, 1);
        let next = state.next();
        assert_eq!(next.as_deref(), Some("e"));
        state.finish("e");
        assert!(state.pending.is_empty());
    }

    #[test]
    fn favicon_spawn_failure_requeues_only_when_no_worker_is_left() {
        let mut state = FaviconState::default();
        assert!(state.enqueue("a".to_string()));
        assert!(state.enqueue("b".to_string()));
        // The second worker thread fails to start: the first one still takes
        // both hosts in order.
        state.spawn_failed();
        assert_eq!(state.workers, 1);
        assert_eq!(state.hosts.len(), 2);
        for host in ["a", "b"] {
            let next = state.next();
            assert_eq!(next.as_deref(), Some(host));
            state.finish(host);
        }
        assert_eq!(state.next(), None);
        assert_eq!(state.workers, 0);
        // The only worker fails to start: its host leaves the pending set so a
        // later refresh retries it.
        assert!(state.enqueue("c".to_string()));
        state.spawn_failed();
        assert_eq!(state.workers, 0);
        assert!(state.hosts.is_empty());
        assert!(state.pending.is_empty());
        assert!(state.enqueue("c".to_string()));
    }
}
