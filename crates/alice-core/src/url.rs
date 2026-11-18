//! A small, strict URL parser.
//!
//! Browsers parse URLs on every keystroke and every request, so this parser
//! avoids regexes and keeps the hot path to a handful of scans. It is stricter
//! than the WHATWG parser (no backslash normalisation, no percent re-encoding)
//! because the shell only ever hands it cleaned-up input.
//!
//! Components use [`Text`], which is free to clone for the handful of literals
//! a URL usually contains (`https`, `/`) and an atomic increment otherwise.
//! Rewriting a URL therefore copies almost nothing.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::sync::Arc;

#[derive(Clone, Debug)]
enum TextRepr {
    Static(&'static str),
    Shared(Arc<str>),
}

/// An immutable string that is either a static literal or shared.
///
/// Equality and hashing are by content, so `Text::literal("https")` equals a
/// heap-allocated `Text` holding the same bytes.
#[derive(Clone, Debug)]
pub struct Text(TextRepr);

impl Text {
    /// Wrap a `'static` literal with no allocation.
    pub const fn literal(value: &'static str) -> Self {
        Text(TextRepr::Static(value))
    }

    /// Wrap a borrowed string in shared storage.
    pub fn shared(value: &str) -> Self {
        Text(TextRepr::Shared(Arc::from(value)))
    }

    /// Borrow the contents.
    pub fn as_str(&self) -> &str {
        match &self.0 {
            TextRepr::Static(value) => value,
            TextRepr::Shared(value) => value,
        }
    }
}

impl Deref for Text {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for Text {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for Text {}

impl Hash for Text {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<Text> for &str {
    fn eq(&self, other: &Text) -> bool {
        *self == other.as_str()
    }
}

impl From<&str> for Text {
    fn from(value: &str) -> Self {
        Text::shared(value)
    }
}

impl From<String> for Text {
    fn from(value: String) -> Self {
        Text(TextRepr::Shared(Arc::from(value)))
    }
}

/// A parsed URL. Hosts are lowercased and fragments are dropped — Alice never
/// sends a fragment to a server and never keeps one in the block cache key.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Url {
    /// Lowercase scheme, e.g. `https`.
    pub scheme: Text,
    /// Lowercase host without brackets for IPv4/DNS; IPv6 keeps its brackets.
    pub host: Text,
    /// Explicit port, if the input had one.
    pub port: Option<u16>,
    /// Always begins with `/`, or holds the opaque payload for `about:`/`alice:`.
    pub path: Text,
    /// Query string without the leading `?`.
    pub query: Option<Text>,
}

impl Url {
    /// Parse `input`. Returns `None` for anything that is not a usable URL.
    pub fn parse(input: &str) -> Option<Self> {
        let s = input.trim();
        if s.is_empty() || s.len() > 8192 {
            return None;
        }
        // One byte pass rejects controls, spaces and tabs before any scanning.
        if s.bytes().any(|b| b <= 0x20 || b == 0x7f) {
            return None;
        }

        let (scheme, rest) = match s.find("://") {
            Some(i) => {
                let scheme = &s[..i];
                if !is_scheme(scheme) {
                    return None;
                }
                (scheme, &s[i + 3..])
            }
            None => {
                // Opaque URL: `about:blank`, `alice:home`, `mailto:…`.
                let i = s.find(':')?;
                let scheme = &s[..i];
                if !is_scheme(scheme) {
                    return None;
                }
                return Some(Url {
                    scheme: scheme_text(scheme),
                    host: Text::literal(""),
                    port: None,
                    path: Text::from(&s[i + 1..]),
                    query: None,
                });
            }
        };

        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        let tail = &rest[authority_end..];

        // Drop userinfo wholesale: Alice never stores credentials in a URL.
        let authority = match authority.rfind('@') {
            Some(i) => &authority[i + 1..],
            None => authority,
        };

        if authority.is_empty() && scheme != "file" {
            return None;
        }

        let (host, port) = split_authority(authority)?;
        if host.is_empty() && scheme != "file" {
            return None;
        }
        if !host_is_valid(host) {
            return None;
        }

        // Fragments are stripped before the query split so `#a?b` cannot leak a
        // phantom query.
        let tail = match tail.find('#') {
            Some(i) => &tail[..i],
            None => tail,
        };
        let (path, query) = match tail.split_once('?') {
            Some((p, q)) => (p, if q.is_empty() { None } else { Some(q) }),
            None => (tail, None),
        };

        Some(Url {
            scheme: scheme_text(scheme),
            host: lower_text(host),
            port,
            path: if path.is_empty() || path == "/" {
                Text::literal("/")
            } else {
                Text::from(path)
            },
            query: query.map(Text::from),
        })
    }

    /// Scheme/host/port triple, e.g. `https://example.com:8443`.
    pub fn origin(&self) -> String {
        match self.port {
            Some(p) => format!("{}://{}:{}", self.scheme, self.host, p),
            None => format!("{}://{}", self.scheme, self.host),
        }
    }

    /// Default port for the scheme, if the scheme has one.
    pub fn default_port(&self) -> Option<u16> {
        match self.scheme.as_str() {
            "http" => Some(80),
            "https" => Some(443),
            _ => None,
        }
    }

    /// Port actually connected to.
    pub fn effective_port(&self) -> Option<u16> {
        self.port.or_else(|| self.default_port())
    }

    /// `true` when the URL is encrypted.
    pub fn is_secure(&self) -> bool {
        self.scheme == "https" || self.scheme == "alice" || self.scheme == "about"
    }

    /// `true` for loopback and private-network hosts, where an HTTPS upgrade
    /// would usually break local development.
    pub fn is_local(&self) -> bool {
        let h = self.host.as_str();
        h == "localhost"
            || h == "[::1]"
            || h.starts_with("127.")
            || h.starts_with("10.")
            || h.starts_with("192.168.")
            || h.starts_with("169.254.")
            || (h.starts_with("172.") && private_172(h))
    }

    /// Path plus query, the part a server actually receives.
    pub fn request_target(&self) -> String {
        match &self.query {
            Some(q) => format!("{}?{}", self.path, q),
            None => self.path.to_string(),
        }
    }

    /// Rewrite the scheme in place (used by the HTTPS upgrade).
    pub fn set_scheme(&mut self, scheme: &str) {
        self.scheme = scheme_text(scheme);
    }
}

/// Known schemes are interned as literals, so the common case allocates nothing.
fn scheme_text(raw: &str) -> Text {
    const KNOWN: &[&str] = &[
        "http", "https", "file", "about", "alice", "ws", "wss", "ftp", "data", "blob",
    ];
    for &known in KNOWN {
        if raw.eq_ignore_ascii_case(known) {
            return Text::literal(known);
        }
    }
    Text::from(raw.to_ascii_lowercase())
}

fn lower_text(raw: &str) -> Text {
    if raw.bytes().any(|b| b.is_ascii_uppercase()) {
        Text::from(raw.to_ascii_lowercase())
    } else {
        Text::from(raw)
    }
}

fn split_authority(authority: &str) -> Option<(&str, Option<u16>)> {
    if let Some(rest) = authority.strip_prefix('[') {
        let close = rest.find(']')?;
        let host = &authority[..close + 2];
        let tail = &authority[close + 2..];
        let port = match tail.strip_prefix(':') {
            Some(p) if !p.is_empty() => Some(p.parse::<u16>().ok()?),
            Some(_) => None,
            None => None,
        };
        return Some((host, port));
    }

    match authority.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() => Some((h, Some(p.parse::<u16>().ok()?))),
        Some(_) => None,
        None => Some((authority, None)),
    }
}

fn host_is_valid(host: &str) -> bool {
    if host.starts_with('[') {
        return host.ends_with(']') && host.len() > 2;
    }
    if host.len() > 253 {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })
}

fn private_172(host: &str) -> bool {
    let mut parts = host.split('.');
    let _ = parts.next();
    match parts.next().and_then(|p| p.parse::<u8>().ok()) {
        Some(second) => (16..=31).contains(&second),
        None => false,
    }
}

fn is_scheme(s: &str) -> bool {
    let mut bytes = s.bytes();
    match bytes.next() {
        Some(b) if b.is_ascii_alphabetic() => {}
        _ => return false,
    }
    s.len() <= 32
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'-' || b == b'.')
}

impl fmt::Display for Url {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.host.is_empty() {
            return write!(f, "{}:{}", self.scheme, self.path);
        }
        write!(f, "{}://{}", self.scheme, self.host)?;
        if let Some(p) = self.port {
            write!(f, ":{p}")?;
        }
        f.write_str(&self.path)?;
        if let Some(q) = &self.query {
            write!(f, "?{q}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_full_url() {
        let u = Url::parse("https://Example.COM:8443/a/b?x=1&y=2#frag").unwrap();
        assert_eq!(u.scheme, "https");
        assert_eq!(u.host, "example.com");
        assert_eq!(u.port, Some(8443));
        assert_eq!(u.path, "/a/b");
        assert_eq!(u.query.as_deref(), Some("x=1&y=2"));
        assert_eq!(u.request_target(), "/a/b?x=1&y=2");
        assert_eq!(u.to_string(), "https://example.com:8443/a/b?x=1&y=2");
    }

    #[test]
    fn drops_userinfo_and_fragment_only_query() {
        let u = Url::parse("http://user:pw@site.test/p#x?y").unwrap();
        assert_eq!(u.host, "site.test");
        assert_eq!(u.query, None);
        assert_eq!(u.path, "/p");
    }

    #[test]
    fn handles_ipv6() {
        let u = Url::parse("http://[::1]:8080/health").unwrap();
        assert_eq!(u.host, "[::1]");
        assert_eq!(u.port, Some(8080));
        assert!(u.is_local());
    }

    #[test]
    fn handles_opaque_urls() {
        let u = Url::parse("about:blank").unwrap();
        assert_eq!(u.scheme, "about");
        assert_eq!(u.to_string(), "about:blank");
        let home = Url::parse("alice:home").unwrap();
        assert!(home.host.is_empty());
    }

    #[test]
    fn rejects_junk() {
        assert!(Url::parse("").is_none());
        assert!(Url::parse("https://").is_none());
        assert!(Url::parse("https://exa mple.com").is_none());
        assert!(Url::parse("1http://x.test").is_none());
        assert!(Url::parse("https://x.test:notaport").is_none());
    }

    #[test]
    fn strips_default_port_from_origin() {
        let u = Url::parse("https://a.test/x").unwrap();
        assert_eq!(u.origin(), "https://a.test");
        assert_eq!(u.effective_port(), Some(443));
    }

    #[test]
    fn clone_shares_backing_strings() {
        let u = Url::parse("https://example.com/a/b?x=1").unwrap();
        let v = u.clone();
        assert_eq!(u, v);
        assert_eq!(u.host.as_str().as_ptr(), v.host.as_str().as_ptr());
        assert_eq!(u.path.as_str().as_ptr(), v.path.as_str().as_ptr());
        assert_eq!(
            u.query.as_deref().unwrap().as_ptr(),
            v.query.as_deref().unwrap().as_ptr()
        );
    }

    #[test]
    fn root_path_and_scheme_are_static() {
        let u = Url::parse("https://example.com/").unwrap();
        assert_eq!(u.path, "/");
        // Literal storage must not allocate a buffer of its own.
        assert!(matches!(u.path.0, TextRepr::Static("/")));
    }
}
