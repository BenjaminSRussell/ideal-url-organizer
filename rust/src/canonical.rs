//! Rust port of `src/core/url_parser.py` (`URLParser`).
//!
//! Parses a URL, removes tracking query parameters, normalizes the result and
//! renders a canonical string. Parsing is delegated to the `url` crate, which
//! implements the WHATWG URL standard. Percent-escape handling and query
//! encoding are hand-written scanners, so no regular expressions are used
//! (the Python original's "no regex" rule is kept).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};

use thiserror::Error;
use url::Url;

/// Tracking parameters, mirroring `url_parsing.tracker_params` in
/// `config/global.yaml.example`.
pub const DEFAULT_TRACKER_PARAMS: &[&str] = &[
    "utm_source",
    "utm_medium",
    "utm_campaign",
    "utm_term",
    "utm_content",
    "utm_id",
    "fbclid",
    "gclid",
    "msclkid",
    "mc_cid",
    "mc_eid",
    "_ga",
    "_gid",
    "_hsenc",
    "_hsmi",
    "mkt_tok",
    "ref",
    "source",
];

/// Characters that `urllib.parse.quote` leaves alone in a path, on top of the
/// always-safe alphanumerics and `_.-~`.
const SAFE_PATH_CHARS: &str = "/:@!$&'()*+,;=-._~%";

/// Errors produced while parsing input URLs.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CanonicalError {
    #[error("invalid URL {input:?}: {source}")]
    InvalidUrl {
        input: String,
        #[source]
        source: url::ParseError,
    },
}

/// Query string as a map from parameter name to its values, in order.
/// A `BTreeMap` keeps keys sorted, matching `sort_query_params=True`.
pub type Query = BTreeMap<String, Vec<String>>;

/// Structured URL components (the Rust counterpart of `ParsedURL`).
///
/// `hostname` keeps IPv6 brackets (`[::1]`), as the `url` crate reports them.
/// Userinfo (`user:pass@`) is dropped, as the Python normalizer also does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    pub scheme: String,
    pub hostname: String,
    pub port: Option<u16>,
    pub path: String,
    pub query: Query,
    pub fragment: String,
}

impl ParsedUrl {
    /// Parse an absolute URL string into its components.
    pub fn parse(input: &str) -> Result<Self, CanonicalError> {
        let url = Url::parse(input).map_err(|source| CanonicalError::InvalidUrl {
            input: input.to_owned(),
            source,
        })?;
        Ok(Self {
            scheme: url.scheme().to_owned(),
            hostname: url.host_str().unwrap_or("").to_owned(),
            port: url.port(),
            path: url.path().to_owned(),
            query: parse_query(url.query().unwrap_or("")),
            fragment: url.fragment().unwrap_or("").to_owned(),
        })
    }

    /// Remove every query parameter whose name is in `tracker_params`.
    pub fn remove_tracker_params(&mut self, tracker_params: &BTreeSet<String>) {
        self.query.retain(|name, _| !tracker_params.contains(name));
    }

    /// Apply the Python `normalize()` defaults: lowercase host, strip `www.`,
    /// drop default ports, normalize path escapes, drop a trailing slash
    /// (kept for `/`), lowercase scheme, sort query (already sorted) and
    /// drop the fragment.
    pub fn normalize(mut self) -> Self {
        self.hostname = self.hostname.to_ascii_lowercase();
        let without_www = self.hostname.strip_prefix("www.").map(str::to_owned);
        if let Some(host) = without_www {
            self.hostname = host;
        }

        if matches!(
            (self.scheme.as_str(), self.port),
            ("http", Some(80)) | ("https", Some(443))
        ) {
            self.port = None;
        }

        self.path = normalize_path_encoding(&self.path);
        if self.path.len() > 1 && self.path.ends_with('/') {
            self.path = self.path.trim_end_matches('/').to_owned();
        }

        self.scheme = self.scheme.to_ascii_lowercase();
        self.fragment.clear();
        self
    }
}

impl fmt::Display for ParsedUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.hostname.is_empty() {
            write!(f, "{}:", self.scheme)?;
        } else {
            write!(f, "{}://{}", self.scheme, self.hostname)?;
            if let Some(port) = self.port {
                write!(f, ":{port}")?;
            }
        }
        f.write_str(&self.path)?;

        if !self.query.is_empty() {
            f.write_char('?')?;
            let mut first = true;
            for (name, values) in &self.query {
                for value in values {
                    if !first {
                        f.write_char('&')?;
                    }
                    first = false;
                    write!(f, "{}={}", quote_plus(name), quote_plus(value))?;
                }
            }
        }

        if !self.fragment.is_empty() {
            write!(f, "#{}", self.fragment)?;
        }
        Ok(())
    }
}

/// Canonicalizes URLs with a fixed tracker-parameter list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Canonicalizer {
    tracker_params: BTreeSet<String>,
}

impl Canonicalizer {
    /// Build a canonicalizer from any list of tracker parameter names.
    pub fn new<I, S>(tracker_params: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            tracker_params: tracker_params.into_iter().map(Into::into).collect(),
        }
    }

    /// Canonicalizer using [`DEFAULT_TRACKER_PARAMS`].
    pub fn with_default_trackers() -> Self {
        Self::new(DEFAULT_TRACKER_PARAMS.iter().copied())
    }

    /// Parse, strip trackers, normalize and render (`get_canonical_url`).
    pub fn canonicalize(&self, input: &str) -> Result<String, CanonicalError> {
        let mut parsed = ParsedUrl::parse(input)?;
        parsed.remove_tracker_params(&self.tracker_params);
        Ok(parsed.normalize().to_string())
    }
}

/// Subdomain / domain / TLD split of a hostname (`get_domain_parts`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainParts {
    pub subdomain: String,
    pub domain: String,
    pub tld: String,
}

/// Split the hostname of `input` into subdomain, domain and TLD.
/// `archives.hartford.edu` gives `("archives", "hartford", "edu")`.
pub fn domain_parts(input: &str) -> Result<DomainParts, CanonicalError> {
    let parsed = ParsedUrl::parse(input)?;
    let labels: Vec<&str> = parsed.hostname.split('.').collect();
    let n = labels.len();

    Ok(if n >= 3 {
        DomainParts {
            subdomain: labels[..n - 2].join("."),
            domain: labels[n - 2].to_owned(),
            tld: labels[n - 1].to_owned(),
        }
    } else if n == 2 {
        DomainParts {
            subdomain: String::new(),
            domain: labels[0].to_owned(),
            tld: labels[1].to_owned(),
        }
    } else {
        DomainParts {
            subdomain: String::new(),
            domain: labels[0].to_owned(),
            tld: String::new(),
        }
    })
}

/// Port of `_normalize_path_encoding`: decode `%XX` escapes that stand for
/// unreserved ASCII characters, keep every other escape (uppercased), and
/// percent-encode any character outside the safe set.
pub fn normalize_path_encoding(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = String::with_capacity(path.len());
    let mut i = 0;

    while i < bytes.len() {
        if let Some(byte) = hex_escape_at(bytes, i) {
            if byte.is_ascii() && is_unreserved(byte) {
                out.push(byte as char);
            } else {
                let _ = write!(out, "%{byte:02X}");
            }
            i += 3;
            continue;
        }

        // Not an escape: take one whole character.
        let ch = path[i..]
            .chars()
            .next()
            .expect("index is inside the string");
        if ch.is_ascii_alphanumeric() || SAFE_PATH_CHARS.contains(ch) {
            out.push(ch);
        } else {
            let mut buf = [0u8; 4];
            for byte in ch.encode_utf8(&mut buf).bytes() {
                let _ = write!(out, "%{byte:02X}");
            }
        }
        i += ch.len_utf8();
    }
    out
}

/// Parse a query string like `parse_qs(keep_blank_values=True)`.
fn parse_query(raw: &str) -> Query {
    let mut query = Query::new();
    for segment in raw.split('&') {
        if segment.is_empty() {
            continue;
        }
        let (name, value) = segment.split_once('=').unwrap_or((segment, ""));
        query
            .entry(percent_decode(name, true))
            .or_default()
            .push(percent_decode(value, true));
    }
    query
}

/// `urllib.parse.quote_plus`: spaces become `+`, unreserved bytes stay,
/// everything else is `%XX` with uppercase hex.
fn quote_plus(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &byte in input.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-' | b'~') {
            out.push(byte as char);
        } else if byte == b' ' {
            out.push('+');
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Decode `%XX` escapes (and `+` as space when `plus_is_space`). Invalid UTF-8
/// becomes U+FFFD, like `unquote(errors="replace")`.
fn percent_decode(input: &str, plus_is_space: bool) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if let Some(byte) = hex_escape_at(bytes, i) {
            out.push(byte);
            i += 3;
        } else {
            let byte = bytes[i];
            out.push(if plus_is_space && byte == b'+' {
                b' '
            } else {
                byte
            });
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// If `bytes[i..]` starts with `%` followed by two hex digits, return the byte.
fn hex_escape_at(bytes: &[u8], i: usize) -> Option<u8> {
    if bytes.get(i) != Some(&b'%') {
        return None;
    }
    let hi = hex_value(*bytes.get(i + 1)?)?;
    let lo = hex_value(*bytes.get(i + 2)?)?;
    Some(hi * 16 + lo)
}

fn hex_value(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}

fn is_unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_escapes_follow_unreserved_rule() {
        assert_eq!(normalize_path_encoding("/a%7Eb"), "/a~b");
        assert_eq!(normalize_path_encoding("/a%2fb"), "/a%2Fb");
        assert_eq!(normalize_path_encoding("/a b"), "/a%20b");
        assert_eq!(normalize_path_encoding("/100%"), "/100%");
        assert_eq!(normalize_path_encoding("/caf\u{e9}"), "/caf%C3%A9");
    }

    #[test]
    fn query_round_trips_with_plus_and_blank_values() {
        let q = parse_query("flag&q=a+b%26c&q=2");
        assert_eq!(q["flag"], vec![""]);
        assert_eq!(q["q"], vec!["a b&c", "2"]);
    }
}
