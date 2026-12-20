//! Omnibox resolution: one keystroke path, no network, no autocomplete service.
//!
//! Alice decides locally whether the text in the address bar is a URL, a
//! search or a bang. Nothing is sent anywhere to make that decision, and no
//! suggestion endpoint is wired into it.
//!
//! Five search engines can be the default. Bangs (`!gh alice`, `!w rust`,
//! `!yt`) turn one query into a search on another site without changing the
//! default and without a round trip.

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
    /// Key stored in `settings.conf`.
    pub key: &'static str,
    pub template: &'static str,
    pub scheme: &'static str,
    pub host: &'static str,
    pub path: &'static str,
    pub query_key: &'static str,
}

/// Default: DuckDuckGo, no suggestions, no redirect wrapper.
pub const DUCKDUCKGO: SearchEngine = SearchEngine {
    name: "DuckDuckGo",
    key: "ddg",
    template: "https://duckduckgo.com/?q=",
    scheme: "https",
    host: "duckduckgo.com",
    path: "/",
    query_key: "q",
};

/// Brave Search, independent index.
pub const BRAVE: SearchEngine = SearchEngine {
    name: "Brave Search",
    key: "brave",
    template: "https://search.brave.com/search?q=",
    scheme: "https",
    host: "search.brave.com",
    path: "/search",
    query_key: "q",
};

/// Startpage, Google results without the profile.
pub const STARTPAGE: SearchEngine = SearchEngine {
    name: "Startpage",
    key: "startpage",
    template: "https://www.startpage.com/sp/search?query=",
    scheme: "https",
    host: "www.startpage.com",
    path: "/sp/search",
    query_key: "query",
};

/// Google.
pub const GOOGLE: SearchEngine = SearchEngine {
    name: "Google",
    key: "google",
    template: "https://www.google.com/search?q=",
    scheme: "https",
    host: "www.google.com",
    path: "/search",
    query_key: "q",
};

/// Bing.
pub const BING: SearchEngine = SearchEngine {
    name: "Bing",
    key: "bing",
    template: "https://www.bing.com/search?q=",
    scheme: "https",
    host: "www.bing.com",
    path: "/search",
    query_key: "q",
};

/// Every selectable engine, in settings-cycle order.
pub static ENGINES: &[SearchEngine] = &[DUCKDUCKGO, BRAVE, STARTPAGE, GOOGLE, BING];

impl SearchEngine {
    /// Origin plus path, suitable for an HTML form action.
    pub fn action(&self) -> String {
        format!("{}://{}{}", self.scheme, self.host, self.path)
    }
}

/// Engine for a settings key; DuckDuckGo when the key is unknown.
pub fn engine(key: &str) -> &'static SearchEngine {
    ENGINES
        .iter()
        .find(|candidate| candidate.key.eq_ignore_ascii_case(key.trim()))
        .unwrap_or(&ENGINES[0])
}

/// Next engine in the settings cycle.
pub fn next_engine(key: &str) -> &'static SearchEngine {
    let position = ENGINES
        .iter()
        .position(|candidate| candidate.key.eq_ignore_ascii_case(key.trim()))
        .unwrap_or(0);
    &ENGINES[(position + 1) % ENGINES.len()]
}

/// One bang: `!tag query` searches `host` at `path`.
#[derive(Clone, Debug)]
pub struct Bang {
    pub tag: &'static str,
    pub name: &'static str,
    pub host: &'static str,
    pub path: &'static str,
    pub query_key: &'static str,
    pub suffix: &'static str,
}

/// Built-in bangs. No network, no suggestion call, no remote keyword list.
pub static BANGS: &[Bang] = &[
    Bang { tag: "gh", name: "GitHub", host: "github.com", path: "/search", query_key: "q", suffix: "&type=repositories" },
    Bang { tag: "w", name: "Wikipedia", host: "en.wikipedia.org", path: "/w/index.php", query_key: "search", suffix: "" },
    Bang { tag: "yt", name: "YouTube", host: "www.youtube.com", path: "/results", query_key: "search_query", suffix: "" },
    Bang { tag: "so", name: "Stack Overflow", host: "stackoverflow.com", path: "/search", query_key: "q", suffix: "" },
    Bang { tag: "npm", name: "npm", host: "www.npmjs.com", path: "/search", query_key: "q", suffix: "" },
    Bang { tag: "crates", name: "crates.io", host: "crates.io", path: "/search", query_key: "q", suffix: "" },
    Bang { tag: "mdn", name: "MDN", host: "developer.mozilla.org", path: "/en-US/search", query_key: "q", suffix: "" },
    Bang { tag: "aw", name: "Arch Wiki", host: "wiki.archlinux.org", path: "/index.php", query_key: "search", suffix: "" },
    Bang { tag: "osm", name: "OpenStreetMap", host: "www.openstreetmap.org", path: "/search", query_key: "query", suffix: "" },
    Bang { tag: "g", name: "Google", host: "www.google.com", path: "/search", query_key: "q", suffix: "" },
    Bang { tag: "ddg", name: "DuckDuckGo", host: "duckduckgo.com", path: "/", query_key: "q", suffix: "" },
    Bang { tag: "b", name: "Brave Search", host: "search.brave.com", path: "/search", query_key: "q", suffix: "" },
    Bang { tag: "sp", name: "Startpage", host: "www.startpage.com", path: "/sp/search", query_key: "query", suffix: "" },
    Bang { tag: "bing", name: "Bing", host: "www.bing.com", path: "/search", query_key: "q", suffix: "" },
];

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

    // A bang is a deliberate one-off search, checked before host heuristics.
    if let Some(url) = resolve_bang(text) {
        return Some(Resolution::Navigate(url));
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

/// Find and expand a `!tag query` bang. Unknown tags fall through to a normal
/// search, so `!hello world` searches for the literal text.
fn resolve_bang(text: &str) -> Option<Url> {
    let rest = text.strip_prefix('!')?;
    let mut parts = rest.splitn(2, char::is_whitespace);
    let tag = parts.next()?;
    let bang = BANGS
        .iter()
        .find(|candidate| candidate.tag.eq_ignore_ascii_case(tag))?;
    let query = parts.next().unwrap_or("").trim();
    if query.is_empty() {
        return Some(Url::from_target(
            Text::literal("https"),
            Text::literal(bang.host),
            None,
            "/".to_string(),
        ));
    }
    let encoded = encode_query(query);
    let mut target = String::with_capacity(
        bang.path.len() + bang.query_key.len() + encoded.len() + bang.suffix.len() + 2,
    );
    target.push_str(bang.path);
    target.push('?');
    target.push_str(bang.query_key);
    target.push('=');
    target.push_str(&encoded);
    target.push_str(bang.suffix);
    Some(Url::from_target(
        Text::literal("https"),
        Text::literal(bang.host),
        None,
        target,
    ))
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

    fn nav_with(input: &str, engine: &SearchEngine) -> String {
        match resolve_with(input, engine).unwrap() {
            Resolution::Navigate(u) | Resolution::Search { url: u, .. } => u.to_string(),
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

    #[test]
    fn engines_build_the_right_search_url() {
        assert_eq!(
            nav_with("quiet browser", &DUCKDUCKGO),
            "https://duckduckgo.com/?q=quiet+browser"
        );
        assert_eq!(
            nav_with("quiet browser", &BRAVE),
            "https://search.brave.com/search?q=quiet+browser"
        );
        assert_eq!(
            nav_with("quiet browser", &STARTPAGE),
            "https://www.startpage.com/sp/search?query=quiet+browser"
        );
        assert_eq!(
            nav_with("quiet browser", &GOOGLE),
            "https://www.google.com/search?q=quiet+browser"
        );
        assert_eq!(
            nav_with("quiet browser", &BING),
            "https://www.bing.com/search?q=quiet+browser"
        );
    }

    #[test]
    fn engine_lookup_and_cycle() {
        assert_eq!(engine("brave").name, "Brave Search");
        assert_eq!(engine("unknown").key, "ddg");
        assert_eq!(next_engine("ddg").key, "brave");
        assert_eq!(next_engine("bing").key, "ddg");
        assert_eq!(engine("google").action(), "https://www.google.com/search");
    }

    #[test]
    fn bangs_route_to_their_site() {
        assert_eq!(nav("!gh alice"), "https://github.com/search?q=alice&type=repositories");
        assert_eq!(nav("!w quiet browser"), "https://en.wikipedia.org/w/index.php?search=quiet+browser");
        assert_eq!(nav("!yt lofi"), "https://www.youtube.com/results?search_query=lofi");
        assert_eq!(nav("!g rust"), "https://www.google.com/search?q=rust");
        assert_eq!(nav("!crates serde"), "https://crates.io/search?q=serde");
        assert_eq!(nav("!GH alice"), "https://github.com/search?q=alice&type=repositories");
        assert_eq!(nav("!yt"), "https://www.youtube.com/");
    }

    #[test]
    fn unknown_bang_is_a_normal_search() {
        match resolve("!notabang quiet").unwrap() {
            Resolution::Search { query, url } => {
                assert_eq!(query, "!notabang quiet");
                assert!(url.to_string().starts_with("https://duckduckgo.com/?q="));
            }
            other => panic!("expected search, got {other:?}"),
        }
    }
}
