//! Port of `src/core/url_parser.py` (URLParser / ParsedURL).
use crate::urlparse::{hostname, parse_qs, port, quote_path, urlencode, urlparse as split, urlunparse};
use anyhow::Result;
use indexmap::IndexMap;
use std::collections::HashSet;

#[derive(Debug, Clone)]
pub struct ParsedUrl {
    pub scheme: String,
    pub netloc: String,
    pub hostname: String,
    pub port: Option<u32>,
    pub path: String,
    pub params: String,
    pub query: String,
    pub query_dict: IndexMap<String, Vec<String>>,
    pub fragment: String,
}

impl ParsedUrl {
    /// `str(parsed)`: the query is always rebuilt from `query_dict`.
    pub fn to_url(&self) -> String {
        let q = urlencode(&self.query_dict);
        urlunparse(&self.scheme, &self.netloc, &self.path, &self.params, &q, &self.fragment)
    }
}

pub struct Components {
    pub scheme: String,
    pub query_params: IndexMap<String, Vec<String>>,
    pub path_segments: Vec<String>,
    pub path_depth: usize,
}

#[derive(Default, Clone)]
pub struct UrlParser {
    tracker_params: HashSet<String>,
}

fn unreserved(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-._~".contains(c)
}

/// `_normalize_path_encoding`: decode only unreserved escapes, uppercase the rest.
fn normalize_path_encoding(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let b = path.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    let mut last = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() {
            out.push_str(&path[last..i]);
            let hex = &path[i + 1..i + 3];
            let v = u8::from_str_radix(hex, 16).unwrap();
            if v < 0x80 && unreserved(v as char) {
                out.push(v as char);
            } else {
                out.push('%');
                out.push_str(&hex.to_uppercase());
            }
            i += 3;
            last = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&path[last..]);
    quote_path(&out)
}

impl UrlParser {
    pub fn new(tracker_params: &[String]) -> Self {
        Self { tracker_params: tracker_params.iter().cloned().collect() }
    }

    pub fn parse(&self, url: &str) -> Result<ParsedUrl> {
        let s = split(url)?;
        let query_dict = parse_qs(&s.query);
        let port = port(&s.netloc)?;
        Ok(ParsedUrl {
            hostname: hostname(&s.netloc),
            port,
            scheme: s.scheme,
            netloc: s.netloc,
            path: s.path,
            params: s.params,
            query: s.query,
            query_dict,
            fragment: s.fragment,
        })
    }

    pub fn remove_tracker_params(&self, p: &ParsedUrl) -> ParsedUrl {
        let mut n = p.clone();
        n.query_dict.retain(|k, _| !self.tracker_params.contains(k));
        n
    }

    pub fn normalize(&self, p: &ParsedUrl) -> ParsedUrl {
        let mut n = p.clone();
        n.hostname = n.hostname.to_lowercase();
        if let Some(rest) = n.hostname.strip_prefix("www.") {
            n.hostname = rest.to_string();
        }
        if (n.scheme == "http" && n.port == Some(80)) || (n.scheme == "https" && n.port == Some(443)) {
            n.port = None;
        }
        let mut host = n.hostname.clone();
        if host.contains(':') && !host.starts_with('[') {
            host = format!("[{host}]");
        }
        n.netloc = match n.port {
            Some(p) if p != 0 => format!("{host}:{p}"),
            _ => host,
        };
        n.path = normalize_path_encoding(&n.path);
        if n.path.chars().count() > 1 && n.path.ends_with('/') {
            n.path = n.path.trim_end_matches('/').to_string();
        }
        n.scheme = n.scheme.to_lowercase();
        if !n.query_dict.is_empty() {
            n.query_dict.sort_keys();
        }
        n.fragment.clear();
        n
    }

    pub fn get_canonical_url(&self, url: &str) -> Result<String> {
        let p = self.parse(url)?;
        let p = self.remove_tracker_params(&p);
        Ok(self.normalize(&p).to_url())
    }

    pub fn extract_components(&self, url: &str) -> Result<Components> {
        let p = self.parse(url)?;
        let segs: Vec<String> = p.path.split('/').filter(|s| !s.is_empty()).map(String::from).collect();
        Ok(Components { scheme: p.scheme, query_params: p.query_dict, path_depth: segs.len(), path_segments: segs })
    }

    /// (subdomain, domain, tld)
    pub fn get_domain_parts(&self, url: &str) -> Result<(String, String, String)> {
        let p = self.parse(url)?;
        // An IP address has no subdomain and no TLD ('127.0.0.1' is not subdomain '127.0', TLD '1').
        if p.hostname.parse::<std::net::Ipv4Addr>().is_ok() {
            return Ok((String::new(), p.hostname.clone(), String::new()));
        }
        let parts: Vec<&str> = p.hostname.split('.').collect();
        Ok(if parts.len() >= 3 {
            (parts[..parts.len() - 2].join("."), parts[parts.len() - 2].into(), parts[parts.len() - 1].into())
        } else if parts.len() == 2 {
            (String::new(), parts[0].into(), parts[1].into())
        } else {
            (String::new(), parts[0].into(), String::new())
        })
    }
}
