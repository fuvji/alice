//! H.264 fallback for Medal clips embedded on Discord web.
//!
//! The WebView2 runtime has no HEVC decoder without a Windows HEVC extension.
//! Discord's media proxy answers a Medal embeds video with an HEVC (H.265)
//! transcode, so the player runs (audio and time move) while the picture stays
//! on the poster. Medal's own `socialVideoUrl` redirects to the H.264 MP4. The
//! request handler rewrites the proxied request to that signed CDN URL before
//! the engine checks the page CSP, so the clip plays as H.264.
//!
//! Pure helpers plus a small cache of resolved CDN URLs keyed by the original
//! `socialVideoUrl`. Signed CDN URLs expire (`exp=` in the query), so entries
//! are dropped shortly before that time.

use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const PROXY_HOSTS: [&str; 3] = [
    "images-ext-1.discordapp.net",
    "images-ext-2.discordapp.net",
    "media.discordapp.net",
];
const CACHE_LIMIT: usize = 16;
const FALLBACK_TTL_SECS: u64 = 300;

/// Seconds since the Unix epoch.
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// True when `host` is discord.com or one of its subdomains.
pub fn is_discord_top(host: &str) -> bool {
    host == "discord.com" || host.ends_with(".discord.com")
}

/// Decode a Discord external-proxy URL that wraps a Medal social video:
/// `https://images-ext-1.discordapp.net/external/<hash>/[<encoded query>/]https/medal.tv/api/content/<id>/socialVideoUrl`
/// becomes `https://medal.tv/api/content/<id>/socialVideoUrl[?<query>]`.
/// Returns `None` for every other URL.
pub fn medal_social_url(proxy: &str) -> Option<String> {
    let rest = proxy.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/')?;
    let host = host.to_ascii_lowercase();
    if !PROXY_HOSTS.contains(&host.as_str()) {
        return None;
    }
    let tail = format!("/{path}").strip_prefix("/external/")?.to_string();
    let (_hash, tail) = tail.split_once('/')?;
    let (query, wrapped) = if tail.starts_with("https/") {
        ("", tail)
    } else {
        let (query, wrapped) = tail.split_once('/')?;
        (query, wrapped)
    };
    let inner = wrapped.strip_prefix("https/")?;
    let mut parts = inner.split('/');
    if !parts.next()?.eq_ignore_ascii_case("medal.tv") {
        return None;
    }
    let segments: Vec<&str> = parts.collect();
    if segments.len() != 4
        || segments[0] != "api"
        || segments[1] != "content"
        || segments[3] != "socialVideoUrl"
    {
        return None;
    }
    let id = segments[2];
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    let mut url = format!("https://medal.tv/api/content/{id}/socialVideoUrl");
    if !query.is_empty() {
        let decoded = percent_decode(query)?;
        let query = decoded.strip_prefix('?')?;
        if query.is_empty() || query.len() > 512 || !safe_query(query) {
            return None;
        }
        url.push('?');
        url.push_str(query);
    }
    Some(url)
}

/// Percent-decode a URL segment; `+` stays `+` and a broken escape fails.
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Printable query characters without anything that changes the request.
fn safe_query(query: &str) -> bool {
    query
        .bytes()
        .all(|b| (0x21..=0x7e).contains(&b) && !b"#\"<>\\^`{|}".contains(&b))
}

/// The redirect target from `socialVideoUrl` must stay on Medal over HTTPS and
/// point at an MP4 file.
pub fn valid_cdn(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let Some((host, path)) = rest.split_once('/') else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    // Plain host name only: no userinfo, port, backslash or percent escape
    // that could make the engine parse a different host than checked here.
    if host.is_empty()
        || host.len() > 253
        || !host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
    {
        return false;
    }
    if host != "medal.tv" && !host.ends_with(".medal.tv") {
        return false;
    }
    let path = &path[..path.find(['?', '#']).unwrap_or(path.len())];
    url.len() <= 2048
        && path.len() > 4
        && path.ends_with(".mp4")
        && !url.bytes().any(|b| b <= 0x20 || b == 0x7f)
}

/// Clip id from a `socialVideoUrl`, for short log lines.
pub fn clip_id(social: &str) -> &str {
    social
        .strip_prefix("https://medal.tv/api/content/")
        .and_then(|rest| rest.split('/').next())
        .unwrap_or("clip")
}

/// Signed CDN URLs carry `exp=<unix seconds>`; keep them until 30 s before
/// that, or five minutes when the query has no usable `exp`.
fn expiry_from_url(url: &str, now: u64) -> u64 {
    if let Some(at) = url.find("exp=") {
        let digits: String = url[at + 4..]
            .bytes()
            .take_while(|b| b.is_ascii_digit())
            .map(|b| b as char)
            .collect();
        if let Ok(exp) = digits.parse::<u64>() {
            if exp > now + 30 {
                return exp - 30;
            }
        }
    }
    now + FALLBACK_TTL_SECS
}

static RESOLVED: Mutex<Vec<(String, String, u64)>> = Mutex::new(Vec::new());

/// Cached CDN URL for an original `socialVideoUrl`, if it is still valid.
pub fn cached(original: &str, now: u64) -> Option<String> {
    let mut cache = RESOLVED.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|(_, _, expires)| *expires > now);
    cache
        .iter()
        .find(|(key, _, _)| key == original)
        .map(|(_, cdn, _)| cdn.clone())
}

/// Remember a resolved H.264 CDN URL until its signature expires.
pub fn remember(original: &str, cdn: &str, now: u64) {
    let mut cache = RESOLVED.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|(key, _, expires)| key != original && *expires > now);
    if cache.len() >= CACHE_LIMIT {
        cache.remove(0);
    }
    cache.push((
        original.to_string(),
        cdn.to_string(),
        expiry_from_url(cdn, now),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROXY: &str = "https://images-ext-1.discordapp.net/external/8dPvUCPtk2H96-pz2Jl6QYbmx_frTAa9YHVLxlgViTo/%3Fv%3D23.85%26i%3Dc93f73a6-722d-4ebb-bedf-98132b233e42/https/medal.tv/api/content/1C1jnLC8yOKwgyI8BTa/socialVideoUrl";

    #[test]
    fn discord_medal_proxy_url_decodes_to_the_social_video() {
        assert_eq!(
            medal_social_url(PROXY).as_deref(),
            Some("https://medal.tv/api/content/1C1jnLC8yOKwgyI8BTa/socialVideoUrl?v=23.85&i=c93f73a6-722d-4ebb-bedf-98132b233e42")
        );
        assert_eq!(
            medal_social_url("https://images-ext-2.discordapp.net/external/abc/https/medal.tv/api/content/1C1jnLC8yOKwgyI8BTa/socialVideoUrl").as_deref(),
            Some("https://medal.tv/api/content/1C1jnLC8yOKwgyI8BTa/socialVideoUrl")
        );
        assert_eq!(clip_id("https://medal.tv/api/content/1C1jnLC8yOKwgyI8BTa/socialVideoUrl?v=1"), "1C1jnLC8yOKwgyI8BTa");
    }

    #[test]
    fn other_urls_are_left_alone() {
        for uri in [
            "https://images-ext-1.discordapp.net/external/8KXMEwOq_kiRUq1EBNAV7oWapP4KuTTheL5/%3Fauth%3Dexp%3D1/https/cdn.medal.tv/ugcc/content-thumbnail/x.jpg",
            "https://images-ext-1.discordapp.net/external/abc/https/medal.tv/api/content/1C1jnLC8yOKwgyI8BTa/videoUrl",
            "https://evil.example/external/abc/https/medal.tv/api/content/1C1jnLC8yOKwgyI8BTa/socialVideoUrl",
            "http://images-ext-1.discordapp.net/external/abc/https/medal.tv/api/content/1C1jnLC8yOKwgyI8BTa/socialVideoUrl",
            "https://images-ext-1.discordapp.net/external/abc/%3Fv%3D1%2/https/medal.tv/api/content/1C1jnLC8yOKwgyI8BTa/socialVideoUrl",
            "https://images-ext-1.discordapp.net/external/abc/%3Fv%3D1%20x/https/medal.tv/api/content/1C1jnLC8yOKwgyI8BTa/socialVideoUrl",
            "https://images-ext-1.discordapp.net/external/abc/https/medal.tv/api/content/bad%2Fid/socialVideoUrl",
        ] {
            assert_eq!(medal_social_url(uri), None, "{uri}");
        }
    }

    #[test]
    fn cdn_target_stays_on_medal_https_mp4() {
        assert!(valid_cdn("https://cdn.medal.tv/ugcc/content-social/jep57OXiQEbkuadeG1pD0Q.mp4?auth=exp=1798551000~hmac=abc"));
        assert!(!valid_cdn("http://cdn.medal.tv/ugcc/content-social/x.mp4"));
        assert!(!valid_cdn("https://cdn.medal.tv.evil.example/ugcc/x.mp4"));
        assert!(!valid_cdn("https://cdn.medal.tv/ugcc/content-social/x.m3u8"));
        assert!(!valid_cdn("https://cdn.discordapp.com/x.mp4"));
        assert!(!valid_cdn("https://evil.com\\@cdn.medal.tv/x.mp4"));
        assert!(!valid_cdn("https://cdn.medal.tv@evil.com/x.mp4"));
        assert!(!valid_cdn("https://cdn.medal.tv:8443/x.mp4"));
        assert!(!valid_cdn("https://cdn.medal.tv%2eevil.com/x.mp4"));
    }

    #[test]
    fn cache_honours_signature_expiry() {
        let now = 1_000_000;
        remember("https://medal.tv/api/content/a/socialVideoUrl", "https://cdn.medal.tv/ugcc/a.mp4?auth=exp=1000600~hmac=x", now);
        assert_eq!(
            cached("https://medal.tv/api/content/a/socialVideoUrl", now).as_deref(),
            Some("https://cdn.medal.tv/ugcc/a.mp4?auth=exp=1000600~hmac=x")
        );
        assert_eq!(cached("https://medal.tv/api/content/a/socialVideoUrl", 1_000_570), None);
        remember("https://medal.tv/api/content/b/socialVideoUrl", "https://cdn.medal.tv/ugcc/b.mp4", now);
        assert!(cached("https://medal.tv/api/content/b/socialVideoUrl", now + 299).is_some());
        assert_eq!(cached("https://medal.tv/api/content/b/socialVideoUrl", now + 301), None);
        assert!(is_discord_top("discord.com"));
        assert!(is_discord_top("ptb.discord.com"));
        assert!(!is_discord_top("notdiscord.com"));
    }
}
