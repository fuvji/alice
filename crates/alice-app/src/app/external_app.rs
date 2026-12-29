//! Page-initiated external app launches (Windows).
//!
//! WebView2 raises `LaunchingExternalUriScheme` when a page navigates to a
//! URI scheme registered with Windows. Alice cancels the engine launch and
//! its "open this app?" dialog in every case. The one exception is Roblox's
//! Play button: `roblox:` and `roblox-player:` links from an HTTPS
//! `roblox.com` origin are handed to the user's registered Roblox launcher
//! directly, so Miden (or the official handler) starts without a prompt.
//! Every other scheme and every other site stays blocked.

/// Longest external URI Alice hands to Windows. The Windows command line
/// limit is 32,767 characters; a Roblox launch link is normally under 3,000.
const URI_LIMIT: usize = 16_384;

/// Schemes that start the Roblox launcher. Roblox's Play button builds
/// `roblox-player:1+launchmode:play+…`; deep links use `roblox://…`.
const ROBLOX_SCHEMES: [&str; 2] = ["roblox", "roblox-player"];

/// True when a page-initiated external URI may start the Roblox launcher.
/// Only `roblox:` and `roblox-player:` links from an HTTPS `roblox.com`
/// origin pass; every other scheme and every other origin stays blocked.
pub fn roblox_launch(uri: &str, origin: &str) -> bool {
    if uri.is_empty() || uri.len() > URI_LIMIT || origin.is_empty() {
        return false;
    }
    if uri.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return false;
    }
    let Some((scheme, rest)) = uri.split_once(':') else {
        return false;
    };
    if rest.is_empty()
        || !ROBLOX_SCHEMES
            .iter()
            .any(|name| scheme.eq_ignore_ascii_case(name))
    {
        return false;
    }
    roblox_origin(origin)
}

/// `https://` plus a plain `roblox.com` host or one of its subdomains. The
/// rest may be `/` or a full top-level Source URL: WebView2 reports
/// `https://www.roblox.com/` for a child frame (Roblox's hidden launch
/// iframe) and the page URL for a top-level launch. The host is checked label
/// by label instead of through `alice_core::Url`, which drops userinfo, so
/// `https://www.roblox.com@evil.example/` cannot pass.
fn roblox_origin(origin: &str) -> bool {
    let Some(rest) = origin.strip_prefix("https://") else {
        return false;
    };
    if rest.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return false;
    }
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..host_end];
    if host.is_empty()
        || host.len() > 253
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
    {
        return false;
    }
    if !host
        .split('.')
        .all(|label| !label.is_empty() && !label.starts_with('-') && !label.ends_with('-'))
    {
        return false;
    }
    let host = host.to_ascii_lowercase();
    host == "roblox.com" || host.ends_with(".roblox.com")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roblox_play_link_from_roblox_is_allowed() {
        let play = "roblox-player:1+launchmode:play+gameinfo:eyJhbGciOiJIUzI1NiJ9+launchtime:1798539000000+placelauncherurl:https%3A%2F%2Fwww.roblox.com%2FGame%2FPlaceLauncher.ashx%3Frequest%3DRequestGame%26placeId%3D136801880565837+browsertrackerid:abc+robloxLocale:en_us+gameLocale:en_us+LaunchExp:InApp";
        assert!(roblox_launch(play, "https://www.roblox.com/"));
        assert!(roblox_launch(play, "https://www.roblox.com"));
        assert!(roblox_launch(
            "roblox://experiences/start?placeId=136801880565837&gameInstanceId=abc",
            "https://www.roblox.com/"
        ));
        assert!(roblox_launch("roblox://placeId=1818", "https://roblox.com/"));
        assert!(roblox_launch("ROBLOX-PLAYER:1+launchmode:play", "https://WWW.ROBLOX.COM/"));
        assert!(roblox_launch("roblox-player:1+launchmode:play", "https://play.roblox.com/"));
        assert!(roblox_launch("roblox:experiences/start?placeId=1", "https://web.roblox.com/"));
        // Top-level launches report the page Source URL instead of an origin.
        assert!(roblox_launch(play, "https://www.roblox.com/games/136801880565837/Flick"));
        assert!(roblox_launch(
            play,
            "https://www.roblox.com/games/136801880565837/Flick?serverId=abc#join"
        ));
    }

    #[test]
    fn other_schemes_and_origins_stay_blocked() {
        // Other apps and games.
        assert!(!roblox_launch("medal://clip/1C1jnLC8yOKwgyI8BTa", "https://medal.tv"));
        assert!(!roblox_launch("roblox-studio:1+launchmode:edit", "https://www.roblox.com"));
        assert!(!roblox_launch("roblox-playerx:1+launchmode:play", "https://www.roblox.com"));
        assert!(!roblox_launch("ms-settings:defaultapps", "https://www.roblox.com"));
        assert!(!roblox_launch("file:///C:/Windows/System32/calc.exe", "https://www.roblox.com"));
        // Roblox links from other sites.
        assert!(!roblox_launch("roblox-player:1+launchmode:play", "https://evil.example"));
        assert!(!roblox_launch("roblox-player:1+launchmode:play", "https://www.roblox.com.evil.example"));
        assert!(!roblox_launch("roblox-player:1+launchmode:play", "https://evilroblox.com"));
        assert!(!roblox_launch("roblox-player:1+launchmode:play", "https://www.roblox.com@evil.example"));
        assert!(!roblox_launch("roblox-player:1+launchmode:play", "https://www.roblox.com:8443"));
        assert!(!roblox_launch("roblox-player:1+launchmode:play", "https://www.roblox.com.evil.example/games/1"));
        assert!(!roblox_launch("roblox-player:1+launchmode:play", "https://evil.example/www.roblox.com/"));
        assert!(!roblox_launch("roblox-player:1+launchmode:play", "https://www.roblox.com@evil.example/games/1"));
        assert!(!roblox_launch("roblox-player:1+launchmode:play", "https://www.roblox.com:8443/games/1"));
        assert!(!roblox_launch("roblox-player:1+launchmode:play", "https://www.roblox.com%2f.evil.example/"));
        assert!(!roblox_launch("roblox-player:1+launchmode:play", "https://www.roblox.com/\n"));
        assert!(!roblox_launch("roblox-player:1+launchmode:play", "http://www.roblox.com"));
        assert!(!roblox_launch("roblox-player:1+launchmode:play", ""));
        assert!(!roblox_launch("roblox-player:1+launchmode:play", "null"));
        assert!(!roblox_launch("roblox-player:1+launchmode:play", "https://www.roblox.com."));
        assert!(!roblox_launch("roblox-player:1+launchmode:play", "https://.roblox.com"));
        assert!(!roblox_launch("roblox-player:1+launchmode:play", "https://www..roblox.com"));
        assert!(!roblox_launch("roblox-player:1+launchmode:play", "https://www.%72oblox.com"));
        // Malformed links.
        assert!(!roblox_launch("roblox-player:", "https://www.roblox.com"));
        assert!(!roblox_launch("roblox-player", "https://www.roblox.com"));
        assert!(!roblox_launch("roblox-player:1+launchmode:play\n", "https://www.roblox.com"));
        assert!(!roblox_launch(" roblox-player:1+launchmode:play", "https://www.roblox.com"));
        assert!(!roblox_launch("roblox-player:1+launchmode:play x", "https://www.roblox.com"));
        let long = format!("roblox-player:{}", "a".repeat(URI_LIMIT));
        assert!(!roblox_launch(&long, "https://www.roblox.com"));
    }
}
