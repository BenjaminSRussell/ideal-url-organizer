//! Faithful port of the parts of CPython 3.11 `urllib.parse` that the Python
//! implementation relied on (urlparse, parse_qs, unquote, quote, urlencode,
//! urlunparse and the `hostname` / `port` accessors).
//!
//! The original is defined by urllib's behaviour, not the WHATWG URL
//! standard, so the `url` crate cannot be used for the canonical output
//! (it punycodes IDN hosts, rewrites ports, reorders nothing, etc.). It is
//! used instead as an independent cross-check in the test-suite.
use anyhow::{Result, bail};
use indexmap::IndexMap;
use std::net::Ipv6Addr;
use unicode_normalization::UnicodeNormalization;

const USES_PARAMS: &[&str] = &[
    "", "ftp", "hdl", "prospero", "http", "imap", "https", "shttp", "rtsp", "rtspu", "sip", "sips", "mms", "sftp",
    "tel",
];
const USES_NETLOC: &[&str] = &[
    "", "ftp", "http", "gopher", "nntp", "telnet", "imap", "wais", "file", "mms", "https", "shttp", "snews",
    "prospero", "rtsp", "rtspu", "rsync", "svn", "svn+ssh", "sftp", "nfs", "git", "git+ssh", "ws", "wss",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Split {
    pub scheme: String,
    pub netloc: String,
    pub path: String,
    pub params: String,
    pub query: String,
    pub fragment: String,
}

fn check_bracketed_host(h: &str) -> Result<()> {
    if let Some(rest) = h.strip_prefix('v') {
        // \Av[a-fA-F0-9]+\..+\Z  (`.` does not match \n)
        let hex = rest.chars().take_while(|c| c.is_ascii_hexdigit()).count();
        let after = &rest[hex..];
        if hex > 0 && after.starts_with('.') && after.len() > 1 && !after[1..].contains('\n') {
            return Ok(());
        }
        bail!("IPvFuture address is invalid");
    }
    let (addr, sep, scope) = match h.split_once('%') {
        Some((a, s)) => (a, true, s),
        None => (h, false, ""),
    };
    if sep && (scope.is_empty() || scope.contains('%')) {
        bail!("invalid IPv6 scope");
    }
    if addr.parse::<Ipv6Addr>().is_err() {
        bail!("not a valid IPv6 address in brackets");
    }
    Ok(())
}

/// CPython >= 3.11.(security patches) `_check_bracketed_netloc`.
fn check_bracketed_netloc(netloc: &str) -> Result<()> {
    let hp = netloc.rsplit_once('@').map_or(netloc, |x| x.1);
    let host = if let Some((before, bracketed)) = hp.split_once('[') {
        if !before.is_empty() {
            bail!("Invalid IPv6 URL");
        }
        let (h, rest) = bracketed.split_once(']').unwrap_or((bracketed, ""));
        if !rest.is_empty() && !rest.starts_with(':') {
            bail!("Invalid IPv6 URL");
        }
        h
    } else {
        hp.split_once(':').map_or(hp, |x| x.0)
    };
    check_bracketed_host(host)
}

fn check_netloc(netloc: &str) -> Result<()> {
    if netloc.is_empty() || netloc.is_ascii() {
        return Ok(());
    }
    let n: String = netloc.chars().filter(|c| !matches!(c, '@' | ':' | '#' | '?')).collect();
    let n2: String = n.nfkc().collect();
    if n == n2 {
        return Ok(());
    }
    if n2.chars().any(|c| "/?#@:".contains(c)) {
        bail!("netloc contains invalid characters under NFKC normalization");
    }
    Ok(())
}

pub fn urlparse(input: &str) -> Result<Split> {
    let url: &str = input.trim_start_matches(|c: char| c <= ' ');
    let url: String = url.chars().filter(|c| !matches!(c, '\t' | '\r' | '\n')).collect();
    let mut url = url.as_str();
    let mut scheme = String::new();
    if let Some(i) = url.find(':')
        && i > 0
    {
        let first = url.chars().next().unwrap();
        if first.is_ascii_alphabetic() && url[..i].chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)) {
            scheme = url[..i].to_lowercase();
            url = &url[i + 1..];
        }
    }
    let mut netloc = "";
    if url.starts_with("//") {
        let rest = &url[2..];
        let delim = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        netloc = &rest[..delim];
        url = &rest[delim..];
        if (netloc.contains('[') && !netloc.contains(']')) || (netloc.contains(']') && !netloc.contains('[')) {
            bail!("Invalid IPv6 URL");
        }
        if netloc.contains('[') && netloc.contains(']') {
            check_bracketed_netloc(netloc)?;
        }
    }
    let mut fragment = "";
    if let Some((a, b)) = url.split_once('#') {
        url = a;
        fragment = b;
    }
    let mut query = "";
    if let Some((a, b)) = url.split_once('?') {
        url = a;
        query = b;
    }
    check_netloc(netloc)?;
    let mut path = url.to_string();
    let mut params = String::new();
    if USES_PARAMS.contains(&scheme.as_str()) && path.contains(';') {
        let i =
            if let Some(slash) = path.rfind('/') { path[slash..].find(';').map(|x| x + slash) } else { path.find(';') };
        if let Some(i) = i {
            params = path[i + 1..].to_string();
            path.truncate(i);
        }
    }
    Ok(Split {
        scheme,
        netloc: netloc.to_string(),
        path,
        params,
        query: query.to_string(),
        fragment: fragment.to_string(),
    })
}

fn hostinfo(netloc: &str) -> (String, Option<String>) {
    let hi = netloc.rsplit_once('@').map_or(netloc, |x| x.1);
    let (host, port) = if let Some((_, br)) = hi.split_once('[') {
        let (h, rest) = br.split_once(']').unwrap_or((br, ""));
        let p = rest.split_once(':').map_or("", |x| x.1);
        (h, p)
    } else {
        hi.split_once(':').unwrap_or((hi, ""))
    };
    (host.to_string(), if port.is_empty() { None } else { Some(port.to_string()) })
}

/// `ParseResult.hostname` (None -> "").
pub fn hostname(netloc: &str) -> String {
    let (h, _) = hostinfo(netloc);
    if h.is_empty() {
        return String::new();
    }
    match h.split_once('%') {
        Some((a, z)) => format!("{}%{}", a.to_lowercase(), z),
        None => h.to_lowercase(),
    }
}

/// `ParseResult.port`; Err mirrors the ValueError.
pub fn port(netloc: &str) -> Result<Option<u32>> {
    let (_, p) = hostinfo(netloc);
    let Some(p) = p else { return Ok(None) };
    // str.isdigit() and isascii()
    if p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()) {
        bail!("Port could not be cast to integer value as {p:?}");
    }
    match p.parse::<u64>() {
        Ok(n) if n <= 65535 => Ok(Some(n as u32)),
        _ => bail!("Port out of range 0-65535"),
    }
}

fn hexval(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

/// `urllib.parse.unquote(s)` (utf-8, errors='replace').
pub fn unquote(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let mut out = String::new();
    let mut chunk = Vec::<u8>::new();
    let flush = |chunk: &mut Vec<u8>, out: &mut String| {
        if !chunk.is_empty() {
            let mut bytes = Vec::new();
            let mut i = 0;
            while i < chunk.len() {
                if chunk[i] == b'%'
                    && i + 2 < chunk.len()
                    && let (Some(h), Some(l)) = (hexval(chunk[i + 1]), hexval(chunk[i + 2]))
                {
                    bytes.push(h * 16 + l);
                    i += 3;
                    continue;
                }
                bytes.push(chunk[i]);
                i += 1;
            }
            out.push_str(&String::from_utf8_lossy(&bytes));
            chunk.clear();
        }
    };
    for c in s.chars() {
        if c.is_ascii() {
            chunk.push(c as u8);
        } else {
            flush(&mut chunk, &mut out);
            out.push(c);
        }
    }
    flush(&mut chunk, &mut out);
    out
}

/// `parse_qs(q, keep_blank_values=True)`.
pub fn parse_qs(q: &str) -> IndexMap<String, Vec<String>> {
    let mut m: IndexMap<String, Vec<String>> = IndexMap::new();
    for nv in q.split('&') {
        if nv.is_empty() {
            continue;
        }
        let (n, v) = nv.split_once('=').unwrap_or((nv, ""));
        let name = unquote(&n.replace('+', " "));
        let value = unquote(&v.replace('+', " "));
        m.entry(name).or_default().push(value);
    }
    m
}

fn quote(s: &str, safe: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || "_.-~".contains(c) || (c.is_ascii() && safe.contains(c)) {
            out.push(c);
        } else {
            let mut b = [0u8; 4];
            for x in c.encode_utf8(&mut b).bytes() {
                out.push_str(&format!("%{x:02X}"));
            }
        }
    }
    out
}

/// `quote(s, safe=...)` as used for path normalisation.
pub fn quote_path(s: &str) -> String {
    quote(s, "/:@!$&'()*+,;=-._~%")
}

fn quote_plus(s: &str) -> String {
    quote(s, " ").replace(' ', "+")
}

/// `urlencode(d, doseq=True)`.
pub fn urlencode(d: &IndexMap<String, Vec<String>>) -> String {
    let mut parts = Vec::new();
    for (k, vs) in d {
        let k = quote_plus(k);
        for v in vs {
            parts.push(format!("{}={}", k, quote_plus(v)));
        }
    }
    parts.join("&")
}

/// `urlunparse`.
pub fn urlunparse(scheme: &str, netloc: &str, path: &str, params: &str, query: &str, fragment: &str) -> String {
    let mut url = path.to_string();
    if !params.is_empty() {
        url = format!("{url};{params}");
    }
    if !netloc.is_empty() || (!scheme.is_empty() && USES_NETLOC.contains(&scheme)) || url.starts_with("//") {
        if !url.is_empty() && !url.starts_with('/') {
            url = format!("/{url}");
        }
        url = format!("//{netloc}{url}");
    }
    if !scheme.is_empty() {
        url = format!("{scheme}:{url}");
    }
    if !query.is_empty() {
        url = format!("{url}?{query}");
    }
    if !fragment.is_empty() {
        url = format!("{url}#{fragment}");
    }
    url
}
