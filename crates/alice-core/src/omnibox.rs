//! Omnibox resolution: one keystroke path, no network, no autocomplete service.
//!
//! Alice decides locally whether the text in the address bar is a URL or a
//! search. Nothing is sent anywhere to make that decision, and the default
//! engine has no suggestion endpoint wired into it.

use crate::url::{Text, Url};

/// What the address bar resolved to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolution {
    Navigate(Url),
    Search { query: String, url: Url },
}

/// A search provider.
///
/// The components exist so a search URL can be built without formatting a
/// string and parsing it again; `template` is the human-readable form.
#[derive(Clone, Debug)]
pub struct SearchEngine {
    pub name: &'static str,
    pub template: &'static str,
    pub scheme: &'static str,
    pub host: &'static str,
    pub path: &'static str,
    pub query_key: &'static str,
}

/// Default: DuckDuckGo, no suggestions, no redirect wrapper.
pub const DUCKDUCKGO: SearchEngine = SearchEngine {
    name: "DuckDuckGo",
    template: "https://duckduckgo.com/?q=",
    scheme: "https",
    host: "duckduckgo.com",
    path: "/",
    query_key: "q",
};

/// Resolve address-bar text with the default engine.
pub fn resolve(input: &str) -> Option<Resolution> {
    resolve_with(input, &DUCKDUCKGO)
}

/// Resolve address-bar text with an explicit engine.
pub fn resolve_with(input: &str, engine: &SearchEngine) -> Option<Resolution> {
    let text = input.trim();
    if text.is_empty() {
        return None;
    }

    // Internal pages.
    if let Some(rest) = text.strip_prefix("alice:") {
        return Url::parse(&format!("alice:{rest}")).map(Resolution::Navigate);
    }
    if let Some(rest) = text.strip_prefix("about:") {
        return Url::parse(&format!("about:{rest}")).map(Resolution::Navigate);
    }

    // A scheme-qualified URL is unambiguous. Bare hosts are checked before
    // opaque parsing so `localhost:8787` is a host and port, not a scheme.
    if text.contains("://") {
        return Url::parse(text).map(Resolution::Navigate);
    }

    // Local hosts get http:// — an HTTPS upgrade on localhost breaks dev servers.
    if is_local_host(text) {
        return Url::parse(&format!("http://{text}")).map(Resolution::Navigate);
    }

    if looks_like_host(text) {
        return Url::parse(&format!("https://{text}")).map(Resolution::Navigate);
    }

    if let Some(url) = Url::parse(text) {
        return Some(Resolution::Navigate(url));
    }

    let encoded = encode_query(text);
    // Build the combined target directly: one buffer, no format-then-parse.
    let mut target =
        String::with_capacity(engine.path.len() + engine.query_key.len() + encoded.len() + 2);
    target.push_str(engine.path);
    target.push('?');
    target.push_str(engine.query_key);
    target.push('=');
    target.push_str(&encoded);
    let url = Url::from_target(
        Text::literal(engine.scheme),
        Text::literal(engine.host),
        None,
        target,
    );
    Some(Resolution::Search {
        query: text.to_string(),
        url,
    })
}

fn is_local_host(text: &str) -> bool {
    let host_port = text.split('/').next().unwrap_or(text);
    let host = host_port.split(':').next().unwrap_or(host_port);
    host == "localhost"
        || host == "[::1]"
        || host.starts_with("127.")
        || host.starts_with("192.168.")
        || host.starts_with("10.")
}

/// Host-shaped: no whitespace, a dot, and an alphabetic TLD of at least two
/// characters. `hello.world` is a host; `hello world` is a search.
fn looks_like_host(text: &str) -> bool {
    if text.contains(char::is_whitespace) || text.contains('"') {
        return false;
    }
    let host_port = text.split(['/', '?', '#']).next().unwrap_or(text);
    let host = host_port.split(':').next().unwrap_or(host_port);
    let mut labels = host.split('.');
    let Some(first) = labels.next() else {
        return false;
    };
    if first.is_empty() {
        return false;
    }
    let mut last = first;
    let mut count = 1;
    for label in labels {
        if label.is_empty() {
            return false;
        }
        last = label;
        count += 1;
    }
    count >= 2 && last.len() >= 2 && last.bytes().all(|b| b.is_ascii_alphabetic())
}

/// Minimal query encoding: unreserved characters pass through, space becomes
/// `+`, everything else is percent-encoded as UTF-8.
pub fn encode_query(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len() + 8);
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            _ => {
                out.push('%');
                out.push(HEX[(byte >> 4) as usize] as char);
                out.push(HEX[(byte & 0x0f) as usize] as char);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nav(input: &str) -> String {
        match resolve(input).unwrap() {
            Resolution::Navigate(u) => u.to_string(),
            other => panic!("expected navigation, got {other:?}"),
        }
    }

    #[test]
    fn explicit_url_wins() {
        assert_eq!(nav("https://example.com/a"), "https://example.com/a");
        assert_eq!(nav("http://a.test"), "http://a.test/");
    }

    #[test]
    fn bare_host_gets_https() {
        assert_eq!(nav("helium.computer"), "https://helium.computer/");
        assert_eq!(nav("github.com/fuvji/alice"), "https://github.com/fuvji/alice");
    }

    #[test]
    fn localhost_stays_plain_http() {
        assert_eq!(nav("localhost:8787"), "http://localhost:8787/");
        assert_eq!(nav("127.0.0.1:3000/app"), "http://127.0.0.1:3000/app");
    }

    #[test]
    fn words_become_a_search() {
        match resolve("fastest private browser").unwrap() {
            Resolution::Search { query, url } => {
                assert_eq!(query, "fastest private browser");
                assert_eq!(
                    url.to_string(),
                    "https://duckduckgo.com/?q=fastest+private+browser"
                );
            }
            other => panic!("expected search, got {other:?}"),
        }
    }

    #[test]
    fn internal_pages_resolve() {
        assert_eq!(nav("alice:home"), "alice:home");
        assert_eq!(nav("about:blank"), "about:blank");
    }

    #[test]
    fn encodes_unicode_queries() {
        assert_eq!(encode_query("ça va"), "%C3%A7a+va");
    }
}
