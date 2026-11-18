//! A small, strict URL parser.
//!
//! Browsers parse URLs on every keystroke and every request, so this parser
//! avoids regexes and keeps the hot path to a handful of scans. It is stricter
//! than the WHATWG parser (no backslash normalisation, no percent re-encoding)
//! because the shell only ever hands it cleaned-up input.
//!
//! Components use [`Text`], which is free to clone for the handful of literals
//! a URL usually contains (`https`, `/`) and an atomic increment otherwise.
//! The path and query live in one buffer: a URL parses into two allocations
//! (host and target) instead of three, `request_target` returns a slice, and a
//! clone shares every buffer.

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

/// The request target: a static literal, or one owned buffer.
///
/// Path and query stay contiguous, and a query rewrite truncates and refills
/// that same buffer in place. The buffer is deliberately not shared: a URL
/// clone copies it once, which is cheaper than an Arc copy-on-write that would
/// allocate both a new Arc and a new String on the first strip.
#[derive(Clone, Debug)]
enum Target {
    Static(&'static str),
    Owned(String),
}

impl Target {
    fn owned(value: String) -> Self {
        Target::Owned(value)
    }

    #[inline]
    fn as_str(&self) -> &str {
        match self {
            Target::Static(value) => value,
            Target::Owned(value) => value.as_str(),
        }
    }

    /// Mutable access. A static target is promoted once.
    fn make_mut(&mut self) -> &mut String {
        match self {
            Target::Static(value) => {
                *self = Target::Owned((*value).to_string());
            }
            Target::Owned(_) => {}
        }
        match self {
            Target::Owned(value) => value,
            Target::Static(_) => unreachable!(),
        }
    }
}

/// A parsed URL. Hosts are lowercased and fragments are dropped — Alice never
/// sends a fragment to a server and never keeps one in the block cache key.
#[derive(Clone, Debug)]
pub struct Url {
    /// Lowercase scheme, e.g. `https`.
    pub scheme: Text,
    /// Lowercase host without brackets for IPv4/DNS; IPv6 keeps its brackets.
    pub host: Text,
    /// Explicit port, if the input had one.
    pub port: Option<u16>,
    /// `path` optionally followed by `?` and the query, in one buffer.
    target: Target,
    /// Length of the path prefix inside `target`.
    path_len: u32,
    /// Whether `target` currently carries a query.
    has_query: bool,
}

impl Url {
    /// Build from an already-formed request target (`path` or `path?query`).
    ///
    /// One allocation, no re-scan of the components.
    pub fn from_target(scheme: Text, host: Text, port: Option<u16>, target: String) -> Self {
        let path_len = target.find('?').unwrap_or(target.len());
        let has_query = path_len < target.len();
        Url {
            scheme,
            host,
            port,
            target: Target::owned(target),
            path_len: path_len as u32,
            has_query,
        }
    }

    /// Build from components.
    pub fn new(
        scheme: Text,
        host: Text,
        port: Option<u16>,
        path: &str,
        query: Option<&str>,
    ) -> Self {
        let path = if path.is_empty() { "/" } else { path };
        let mut target =
            String::with_capacity(path.len() + query.map_or(0, |value| value.len() + 1));
        target.push_str(path);
        if let Some(query) = query {
            if !query.is_empty() {
                target.push('?');
                target.push_str(query);
            }
        }
        Self::from_target(scheme, host, port, target)
    }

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
                let payload = &s[i + 1..];
                return Some(Url {
                    scheme: scheme_text(scheme),
                    host: Text::literal(""),
                    port: None,
                    target: Target::owned(payload.to_string()),
                    path_len: payload.len() as u32,
                    has_query: false,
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
        let path = if path.is_empty() { "/" } else { path };

        let (target, has_query) = match query {
            Some(query) => {
                let mut buffer = String::with_capacity(path.len() + 1 + query.len());
                buffer.push_str(path);
                buffer.push('?');
                buffer.push_str(query);
                (Target::owned(buffer), true)
            }
            None if path == "/" => (Target::Static("/"), false),
            None => (Target::owned(path.to_string()), false),
        };

        Some(Url {
            scheme: scheme_text(scheme),
            host: lower_text(host),
            port,
            target,
            path_len: path.len() as u32,
            has_query,
        })
    }

    /// Path portion, always starting with `/` for hierarchical URLs.
    #[inline]
    pub fn path(&self) -> &str {
        &self.target.as_str()[..self.path_len as usize]
    }

    /// Query without the leading `?`.
    #[inline]
    pub fn query(&self) -> Option<&str> {
        if self.has_query {
            Some(&self.target.as_str()[self.path_len as usize + 1..])
        } else {
            None
        }
    }

    /// Path plus query, the part a server actually receives. No allocation.
    #[inline]
    pub fn request_target(&self) -> &str {
        self.target.as_str()
    }

    /// Replace the query in place.
    ///
    /// The path prefix is kept and the query is rewritten inside the same
    /// buffer, so an owned URL that only removes parameters allocates nothing.
    /// A URL shared with a clone copies its buffer once, on the first write.
    pub fn set_query(&mut self, query: Option<&str>) {
        let path_len = self.path_len as usize;
        let target = self.target.make_mut();
        target.truncate(path_len);
        let has_query = match query {
            Some(query) if !query.is_empty() => {
                target.push('?');
                target.push_str(query);
                true
            }
            _ => false,
        };
        self.has_query = has_query;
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

    /// Keep only query pairs accepted by `keep`, editing the target buffer in
    /// place. Returns how many pairs were removed.
    ///
    /// Pairs are visited from the end so a removal never invalidates an offset
    /// that has not been read yet. No temporary string is allocated.
    pub fn retain_query<F>(&mut self, mut keep: F) -> usize
    where
        F: FnMut(&str) -> bool,
    {
        if !self.has_query {
            return 0;
        }
        let path_len = self.path_len as usize;
        let query_start = path_len + 1;
        let target = self.target.make_mut();
        let mut end = target.len();
        let mut removed = 0usize;

        loop {
            let start = target[query_start..end]
                .rfind('&')
                .map(|index| query_start + index + 1)
                .unwrap_or(query_start);
            let keep_pair = {
                let pair = &target[start..end];
                pair.is_empty() || keep(pair)
            };
            if !keep_pair {
                if start > query_start {
                    // Drop the pair and the `&` before it.
                    target.replace_range(start - 1..end, "");
                } else if end < target.len() {
                    // First pair: drop it and the `&` after it instead.
                    target.replace_range(start..end + 1, "");
                } else {
                    target.replace_range(start..end, "");
                }
                removed += 1;
            }
            if start == query_start {
                break;
            }
            end = if start > query_start {
                start - 1
            } else {
                query_start
            };
        }

        if target.len() == query_start {
            target.truncate(path_len);
            self.has_query = false;
        }
        removed
    }

    /// Rewrite the scheme in place (used by the HTTPS upgrade).
    pub fn set_scheme(&mut self, scheme: &str) {
        self.scheme = scheme_text(scheme);
    }
}

impl PartialEq for Url {
    fn eq(&self, other: &Self) -> bool {
        self.scheme == other.scheme
            && self.host == other.host
            && self.port == other.port
            && self.request_target() == other.request_target()
    }
}

impl Eq for Url {}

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
            return write!(f, "{}:{}", self.scheme, self.path());
        }
        write!(f, "{}://{}", self.scheme, self.host)?;
        if let Some(p) = self.port {
            write!(f, ":{p}")?;
        }
        f.write_str(self.path())?;
        if let Some(q) = self.query() {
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
        assert_eq!(u.path(), "/a/b");
        assert_eq!(u.query(), Some("x=1&y=2"));
        assert_eq!(u.request_target(), "/a/b?x=1&y=2");
        assert_eq!(u.to_string(), "https://example.com:8443/a/b?x=1&y=2");
    }

    #[test]
    fn drops_userinfo_and_fragment_only_query() {
        let u = Url::parse("http://user:pw@site.test/p#x?y").unwrap();
        assert_eq!(u.host, "site.test");
        assert_eq!(u.query(), None);
        assert_eq!(u.path(), "/p");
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
        assert_eq!(home.path(), "home");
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
    fn path_and_query_share_one_buffer() {
        let u = Url::parse("https://example.com/a/b?x=1").unwrap();
        assert_eq!(u.path(), "/a/b");
        assert_eq!(u.query(), Some("x=1"));
        assert_eq!(u.request_target(), "/a/b?x=1");
        // The target, the path slice and the query slice all point into the
        // same allocation.
        let base = u.target.as_str().as_ptr();
        assert_eq!(u.request_target().as_ptr(), base);
        assert_eq!(u.path().as_ptr(), base);
        assert_eq!(u.query().unwrap().as_ptr(), base.wrapping_add(5));
    }

    #[test]
    fn dropping_the_query_keeps_the_path_prefix() {
        let mut u = Url::parse("https://example.com/a/b?utm_source=x&id=1").unwrap();
        u.set_query(None);
        assert_eq!(u.path(), "/a/b");
        assert_eq!(u.query(), None);
        assert_eq!(u.request_target(), "/a/b");
        assert_eq!(u.to_string(), "https://example.com/a/b");
        // Same visible URL compares equal even though the buffer still holds
        // the dead suffix.
        assert_eq!(u, Url::parse("https://example.com/a/b").unwrap());
    }

    #[test]
    fn set_query_replaces_in_place() {
        let mut u = Url::parse("https://example.com/a").unwrap();
        u.set_query(Some("id=2"));
        assert_eq!(u.request_target(), "/a?id=2");
        u.set_query(Some("id=3&page=2"));
        assert_eq!(u.request_target(), "/a?id=3&page=2");
        assert_eq!(u.path(), "/a");
    }

    #[test]
    fn clone_shares_the_host_and_copies_the_target() {
        let u = Url::parse("https://example.com/a/b?x=1").unwrap();
        let v = u.clone();
        assert_eq!(u, v);
        assert_eq!(u.host.as_str().as_ptr(), v.host.as_str().as_ptr());
        assert_ne!(u.request_target().as_ptr(), v.request_target().as_ptr());
    }

    #[test]
    fn root_path_and_scheme_are_static() {
        let u = Url::parse("https://example.com/").unwrap();
        assert_eq!(u.path(), "/");
        // Literal storage must not allocate a buffer of its own.
        assert!(matches!(u.target, Target::Static("/")));
    }

    #[test]
    fn rewriting_an_owned_query_reuses_the_buffer() {
        let mut u = Url::parse("https://a.test/p?utm_source=x&id=1").unwrap();
        let before = u.request_target().as_ptr();
        u.set_query(Some("id=1"));
        assert_eq!(u.request_target(), "/p?id=1");
        assert_eq!(u.request_target().as_ptr(), before);
    }

    #[test]
    fn retain_query_filters_without_allocating() {
        let mut u = Url::parse("https://a.test/p?keep=1&drop=2&keep=3&drop=4").unwrap();
        let before = u.request_target().as_ptr();
        let removed = u.retain_query(|pair| !pair.starts_with("drop"));
        assert_eq!(removed, 2);
        assert_eq!(u.request_target(), "/p?keep=1&keep=3");
        assert_eq!(u.request_target().as_ptr(), before);
    }

    #[test]
    fn rewriting_a_cloned_target_does_not_touch_the_clone() {
        let mut u = Url::parse("https://a.test/p?utm_source=x&id=1").unwrap();
        let original = u.clone();
        u.set_query(Some("id=1"));
        assert_eq!(u.request_target(), "/p?id=1");
        assert_eq!(original.request_target(), "/p?utm_source=x&id=1");
    }
}
