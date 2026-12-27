//! Fetch images for the page right-click menu: **Save image** writes the file
//! into the Downloads folder and **Set as desktop wallpaper** hands the same
//! bytes to `wallpaper`.
//!
//! The image address comes from the page script (`img.currentSrc || img.src`).
//! `data:` URLs are decoded here; `http://` and `https://` URLs are fetched with
//! WinHTTP on a worker thread so the window never blocks. Each saved file is
//! created with a new free name in the download folder (`create_new`, so an
//! existing file is never replaced) and then joins the session Downloads list,
//! like an engine download.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::{percent_decode, update};

/// Largest image Alice saves from the page menu.
pub(super) const MAX_IMAGE_BYTES: usize = 64 * 1024 * 1024;
/// Longest image address accepted from the page (so a `data:` URL carries at
/// most about 48 KiB of image data).
const MAX_URL_BYTES: usize = 64 * 1024;

/// File extension for an image MIME type, if Alice knows one.
pub(super) fn extension_for_type(content_type: &str) -> Option<&'static str> {
    let mime = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match mime.as_str() {
        "image/png" => Some("png"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        "image/svg+xml" => Some("svg"),
        "image/avif" => Some("avif"),
        "image/bmp" => Some("bmp"),
        "image/apng" => Some("apng"),
        "image/tiff" => Some("tif"),
        "image/x-icon" | "image/vnd.microsoft.icon" => Some("ico"),
        _ => None,
    }
}

/// Image MIME type from the first bytes, for servers that send a wrong or
/// missing Content-Type (or a `data:` URL without a media type).
pub(super) fn sniff_image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("image/png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.starts_with(b"BM") {
        return Some("image/bmp");
    }
    if bytes.starts_with(&[0, 0, 1, 0]) {
        return Some("image/x-icon");
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" && matches!(&bytes[8..12], b"avif" | b"avis") {
        return Some("image/avif");
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]);
    let text = head.trim_start();
    if text.starts_with("<svg")
        || text.starts_with("<!DOCTYPE svg")
        || (text.starts_with("<?xml") && text.contains("<svg"))
    {
        return Some("image/svg+xml");
    }
    None
}

/// Percent-decode to bytes, for `data:` URLs that are not base64.
fn percent_bytes(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            let high = (bytes[at + 1] as char).to_digit(16);
            let low = (bytes[at + 2] as char).to_digit(16);
            if let (Some(high), Some(low)) = (high, low) {
                out.push((high * 16 + low) as u8);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    out
}

/// Decode standard base64 (either alphabet, with or without padding) and
/// ignore ASCII whitespace. `=` padding ends the data.
fn base64_bytes(input: &str, limit: usize) -> Result<Vec<u8>, String> {
    let bad = || "image data is not valid base64".to_string();
    let mut out = Vec::new();
    let mut quad = [0u8; 4];
    let mut have = 0usize;
    let mut done = false;
    for byte in input.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if done {
            return Err(bad());
        }
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => 0x40,
            _ => return Err(bad()),
        };
        quad[have] = value;
        have += 1;
        if have == 4 {
            let pad = quad.iter().filter(|&&q| q == 0x40).count();
            if pad > 2 || quad[..4 - pad].iter().any(|&q| q == 0x40) {
                return Err(bad());
            }
            out.push((quad[0] << 2) | (quad[1] >> 4));
            if pad < 2 {
                out.push(((quad[1] & 0x0f) << 4) | (quad[2] >> 2));
            }
            if pad < 1 {
                out.push(((quad[2] & 0x03) << 6) | quad[3]);
            }
            if out.len() > limit {
                return Err("image is too large".to_string());
            }
            if pad > 0 {
                done = true;
            }
            have = 0;
        }
    }
    // Unpadded base64 can end with 2 or 3 symbols; a single symbol carries
    // no whole byte and is invalid.
    match have {
        0 => {}
        1 => return Err(bad()),
        2 => out.push((quad[0] << 2) | (quad[1] >> 4)),
        _ => {
            out.push((quad[0] << 2) | (quad[1] >> 4));
            out.push(((quad[1] & 0x0f) << 4) | (quad[2] >> 2));
        }
    }
    if out.len() > limit {
        return Err("image is too large".to_string());
    }
    Ok(out)
}

/// Split a `data:` URL into its media type and bytes.
fn decode_data_url(url: &str, limit: usize) -> Result<(String, Vec<u8>), String> {
    let rest = url
        .strip_prefix("data:")
        .ok_or_else(|| "unsupported image address".to_string())?;
    let (meta, data) = rest
        .split_once(',')
        .ok_or_else(|| "image data is incomplete".to_string())?;
    let base64 = meta.to_ascii_lowercase().ends_with(";base64");
    let kind = meta
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let bytes = if base64 {
        base64_bytes(data, limit)?
    } else {
        let decoded = percent_bytes(data);
        if decoded.len() > limit {
            return Err("image is too large".to_string());
        }
        decoded
    };
    Ok((kind, bytes))
}

/// Clean one file name: drop control and bidi-override characters and the
/// characters Windows refuses, trim spaces and dots, and keep reserved device
/// names (`CON`, `NUL`, `COM1`, ...) from becoming a device path.
fn clean_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|ch| {
            !ch.is_control()
                && !matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*' | '/' | '\\')
                && !matches!(
                    *ch,
                    '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
                )
        })
        .collect();
    let base = cleaned.trim().trim_matches('.').to_string();
    if base.is_empty() {
        return base;
    }
    let stem = base.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6"
            | "COM7" | "COM8" | "COM9" | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6"
            | "LPT7" | "LPT8" | "LPT9"
    );
    if reserved {
        format!("image-{base}")
    } else {
        base
    }
}

/// File name for a saved image: the URL's last path segment (percent-decoded)
/// or `image`; an extension from the Content-Type is added when the name has
/// none. Names never contain a path separator, a Windows-reserved character, a
/// bidi control or a reserved device name.
pub(super) fn image_name(url: &str, content_type: &str) -> String {
    let extension = extension_for_type(content_type);
    let fallback = match extension {
        Some(ext) => format!("image.{ext}"),
        None => "image".to_string(),
    };
    if url.starts_with("data:") {
        return fallback;
    }
    let trimmed = url.split(['?', '#']).next().unwrap_or("");
    let after_scheme = match trimmed.find("://") {
        Some(at) => &trimmed[at + 3..],
        None => trimmed,
    };
    let segment = match after_scheme.find('/') {
        Some(at) => after_scheme[at..].rsplit('/').next().unwrap_or(""),
        None => "",
    };
    let decoded = percent_decode(segment);
    let base = clean_name(&decoded);
    if base.is_empty() {
        return fallback;
    }
    match extension {
        Some(ext) if !base.contains('.') => format!("{base}.{ext}"),
        _ => base,
    }
}

/// Create a new file in `dir` for `name` (or the first free `stem (n)ext`
/// name) without ever replacing an existing file.
fn write_new(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let (stem, extension) = match name.rfind('.') {
        Some(at) if at > 0 => (&name[..at], &name[at..]),
        _ => (name, ""),
    };
    for number in 0..10_000u32 {
        let candidate = if number == 0 {
            name.to_string()
        } else {
            format!("{stem} ({number}){extension}")
        };
        let path = dir.join(candidate);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                return match file.write_all(bytes) {
                    Ok(()) => Ok(path),
                    Err(error) => {
                        drop(file);
                        let _ = fs::remove_file(&path);
                        Err(format!("could not write the file: {error}"))
                    }
                };
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("could not write the file: {error}")),
        }
    }
    Err("could not find a free file name".to_string())
}

/// One fetched or decoded image from the page menu: the raw bytes and the
/// image MIME type (from the server, the `data:` URL or the bytes themselves).
pub(super) struct FetchedImage {
    pub bytes: Vec<u8>,
    pub content_type: String,
}

/// Fetch or decode one image URL. `referer` is the origin-only Referer chosen
/// by the caller's policy (empty for none). Only image data is accepted, so an
/// HTML error page or a program never reaches the disk.
pub(super) fn fetch_image(url: &str, referer: &str) -> Result<FetchedImage, String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("no image address".to_string());
    }
    if url.len() > MAX_URL_BYTES {
        return Err("image address is too long".to_string());
    }
    let (kind, bytes) = if url.starts_with("data:") {
        decode_data_url(url, MAX_IMAGE_BYTES)?
    } else if url.starts_with("https://") || url.starts_with("http://") {
        let (bytes, kind) = update::http_get_any(url, referer, MAX_IMAGE_BYTES)?;
        (kind, bytes)
    } else {
        return Err("unsupported image address".to_string());
    };
    if bytes.is_empty() {
        return Err("image is empty".to_string());
    }
    // Accept the type the server or `data:` URL names, or else the bytes
    // themselves; an HTML error page or a program is not an image.
    let content_type = match extension_for_type(&kind) {
        Some(_) => kind,
        None => sniff_image_type(&bytes)
            .ok_or_else(|| {
                if url.starts_with("data:") {
                    "image data is not an image".to_string()
                } else {
                    "the response is not an image".to_string()
                }
            })?
            .to_string(),
    };
    Ok(FetchedImage { bytes, content_type })
}

/// Fetch or decode one image URL and write it into `dir` under a new name.
/// Returns the written path and its size in bytes.
pub(super) fn save_image(url: &str, referer: &str, dir: &Path) -> Result<(PathBuf, u64), String> {
    let image = fetch_image(url, referer)?;
    let name = image_name(url.trim(), &image.content_type);
    fs::create_dir_all(dir)
        .map_err(|error| format!("could not create the download folder: {error}"))?;
    let path = write_new(dir, &name, &image.bytes)?;
    Ok((path, image.bytes.len() as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "alice-image-save-{tag}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn extensions_follow_common_image_types() {
        assert_eq!(extension_for_type("image/png"), Some("png"));
        assert_eq!(extension_for_type("image/jpeg; charset=binary"), Some("jpg"));
        assert_eq!(extension_for_type("IMAGE/WEBP"), Some("webp"));
        assert_eq!(extension_for_type("image/svg+xml"), Some("svg"));
        assert_eq!(extension_for_type("text/html"), None);
        assert_eq!(extension_for_type(""), None);
    }

    #[test]
    fn image_bytes_are_sniffed_when_the_type_is_missing() {
        assert_eq!(sniff_image_type(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
        assert_eq!(sniff_image_type(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(sniff_image_type(b"GIF89a....."), Some("image/gif"));
        assert_eq!(sniff_image_type(b"RIFF\x10\x00\x00\x00WEBPVP8 "), Some("image/webp"));
        assert_eq!(sniff_image_type(b"\x00\x00\x01\x00\x01\x00"), Some("image/x-icon"));
        assert_eq!(sniff_image_type(b"\x00\x00\x00\x1cftypavif\x00\x00"), Some("image/avif"));
        assert_eq!(sniff_image_type(b"  <svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"), Some("image/svg+xml"));
        assert_eq!(sniff_image_type(b"<?xml version=\"1.0\"?><svg></svg>"), Some("image/svg+xml"));
        assert_eq!(sniff_image_type(b"<!DOCTYPE html><html><body>404</body></html>"), None);
        assert_eq!(sniff_image_type(b"MZ\x90\x00program"), None);
    }

    #[test]
    fn image_names_come_from_the_url_path() {
        assert_eq!(
            image_name("https://cdn.example.com/photos/sunset%20rock.jpg?w=600", "image/jpeg"),
            "sunset rock.jpg"
        );
        assert_eq!(
            image_name("https://example.com/render?id=4", "image/png"),
            "render.png"
        );
        assert_eq!(image_name("https://example.com/", "image/png"), "image.png");
        assert_eq!(image_name("https://example.com/", "text/plain"), "image");
        assert_eq!(
            image_name("https://example.com/a/..%2F..%2Fevil.png", "image/png"),
            "evil.png"
        );
        assert_eq!(image_name("data:image/gif;base64,R0lGOD", "image/gif"), "image.gif");
    }

    #[test]
    fn image_names_avoid_device_names_and_bidi_controls() {
        assert_eq!(image_name("https://example.com/CON.png", ""), "image-CON.png");
        assert_eq!(image_name("https://example.com/nul", "image/jpeg"), "image-nul.jpg");
        assert_eq!(image_name("https://example.com/COM1", ""), "image-COM1");
        assert_eq!(
            image_name("https://example.com/a%E2%80%AEb.png", "image/png"),
            "ab.png"
        );
        assert_eq!(
            image_name("https://example.com/x%00y%0Az.png", "image/png"),
            "xyz.png"
        );
        assert_eq!(image_name("https://example.com/console.png", ""), "console.png");
    }

    #[test]
    fn base64_and_data_urls_decode() {
        assert_eq!(
            decode_data_url("data:image/png;base64,aGVsbG8=", 64).unwrap(),
            ("image/png".to_string(), b"hello".to_vec())
        );
        assert_eq!(
            base64_bytes("aGVs\nbG8=", 64).unwrap(),
            b"hello".to_vec()
        );
        assert_eq!(base64_bytes("aGVsbG8", 64).unwrap(), b"hello".to_vec());
        assert_eq!(
            decode_data_url("data:image/svg+xml,%3Csvg%3E%3C/svg%3E", 64).unwrap(),
            ("image/svg+xml".to_string(), b"<svg></svg>".to_vec())
        );
        assert!(decode_data_url("data:image/png;base64,aGVsb", 64).is_err());
        assert!(decode_data_url("data:image/png;base64,aGVsbG8=", 4).is_err());
        assert!(decode_data_url("data:image/png;base64,aGV$bG8=", 64).is_err());
        assert!(decode_data_url("data:image/png;base64,aGVsbG8=", 3).is_err());
        assert!(decode_data_url("data:image/png", 64).is_err());
    }

    #[test]
    fn save_image_writes_data_urls_with_free_names() {
        let dir = temp_dir("names");
        let first = save_image("data:image/png;base64,aGVsbG8=", "", &dir).unwrap();
        let second = save_image("data:image/png;base64,aGVsbG8=", "", &dir).unwrap();
        assert_eq!(first.0.file_name().unwrap(), "image.png");
        assert_eq!(second.0.file_name().unwrap(), "image (1).png");
        assert_eq!(first.1, 5);
        assert_eq!(fs::read(&first.0).unwrap(), b"hello");
        assert!(save_image("data:image/png;base64,", "", &dir).is_err());
        assert!(save_image("javascript:alert(1)", "", &dir).is_err());
        assert!(save_image("", "", &dir).is_err());
        let long = format!("https://example.com/{}.png", "a".repeat(MAX_URL_BYTES));
        assert_eq!(save_image(&long, "", &dir).unwrap_err(), "image address is too long");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_image_never_replaces_an_existing_file() {
        let dir = temp_dir("replace");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("image.png"), b"keep").unwrap();
        fs::write(dir.join("image (1).png"), b"keep too").unwrap();
        let (path, _) = save_image("data:image/png;base64,aGVsbG8=", "", &dir).unwrap();
        assert_eq!(path.file_name().unwrap(), "image (2).png");
        assert_eq!(fs::read(dir.join("image.png")).unwrap(), b"keep");
        assert_eq!(fs::read(dir.join("image (1).png")).unwrap(), b"keep too");
        assert_eq!(fs::read(&path).unwrap(), b"hello");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_image_rejects_data_that_is_not_an_image() {
        let dir = temp_dir("reject");
        assert_eq!(
            save_image("data:text/html,<b>404</b>", "", &dir).unwrap_err(),
            "image data is not an image"
        );
        assert_eq!(
            save_image("data:application/octet-stream;base64,aGVsbG8=", "", &dir).unwrap_err(),
            "image data is not an image"
        );
        // A data: URL with no media type is accepted when the bytes are an image.
        let png = "data:;base64,iVBORw0KGgo=";
        let saved = save_image(png, "", &dir).unwrap();
        assert_eq!(saved.0.file_name().unwrap(), "image.png");
        let _ = fs::remove_dir_all(&dir);
    }
}
