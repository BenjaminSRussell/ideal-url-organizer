//! Port of `src/core/web_crawler.py` (`WebCrawler.fetch`, `_extract_html_content`, `_extract_links`)
//! and `src/core/http_cache.py` (`HttpContentCache`).
//!
//! Behaviour mirrored on purpose (see DECISIONS_FOR_REVIEW pending entries):
//! - Cache replay reads `final_url`, `status_code`, `redirect_chain`, `content_type` from the top
//!   level of the meta file, but `put()` stores them under `headers`. A replay is therefore always
//!   status 200, final_url = requested URL, redirect_chain = [], content_type = `text/html`.
//! - Retries mirror urllib3 `Retry(total=max_retries, backoff_factor=1,
//!   status_forcelist=[429,500,502,503,504])`: no sleep before the first retry, then 2, 4, 8 s.
//!   When retries run out requests raises, so `fetch` returns None.
//! - Body text follows requests' `Response.text`: a `text/*` response without a charset parameter
//!   is decoded as ISO-8859-1; an explicit charset other than Latin-1 is decoded as UTF-8.
//!
//! Approximations (documented, not exercised by the parity driver):
//! - `scraper` (html5ever) replaces BeautifulSoup `html.parser`; identical for well-formed pages.
//! - urllib3 `Retry-After` handling is not implemented.
//! - `response_time_ms` measures one attempt, not the whole retry loop.

use crate::pyjson::dumps_indent;
use crate::records::py_strip;
use crate::urlparse::{urlparse, urlunparse};
use anyhow::Result;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const USES_RELATIVE: &[&str] = &[
    "", "ftp", "http", "gopher", "nntp", "imap", "wais", "file", "https", "shttp", "mms", "prospero", "rtsp", "rtspu",
    "sftp", "svn", "svn+ssh", "ws", "wss",
];
const USES_NETLOC: &[&str] = &[
    "", "ftp", "http", "gopher", "nntp", "telnet", "imap", "wais", "file", "mms", "https", "shttp", "snews",
    "prospero", "rtsp", "rtspu", "rsync", "svn", "svn+ssh", "sftp", "nfs", "git", "git+ssh", "ws", "wss",
];
const RETRY_STATUS: &[u16] = &[429, 500, 502, 503, 504];
const MAX_REDIRECTS: usize = 30;
const CACHE_TTL_SECS: f64 = 3600.0;
pub const DEFAULT_USER_AGENT: &str =
    "Mozilla/5.0 (compatible; URLOrganizer/1.0; +https://github.com/ideal-url-organizer)";

/// Python `urllib.parse.urljoin(base, url)` (CPython 3.11 algorithm).
pub fn urljoin(base: &str, url: &str) -> Result<String> {
    if base.is_empty() {
        return Ok(url.to_string());
    }
    if url.is_empty() {
        return Ok(base.to_string());
    }
    let b = urlparse(base)?;
    let mut u = urlparse(url)?;
    if u.scheme.is_empty() {
        u.scheme = b.scheme.clone();
    }
    if u.scheme != b.scheme || !USES_RELATIVE.contains(&u.scheme.as_str()) {
        return Ok(url.to_string());
    }
    let mut netloc = u.netloc.clone();
    if USES_NETLOC.contains(&u.scheme.as_str()) {
        if !netloc.is_empty() {
            return Ok(urlunparse(&u.scheme, &netloc, &u.path, &u.params, &u.query, &u.fragment));
        }
        netloc = b.netloc.clone();
    }
    if u.path.is_empty() && u.params.is_empty() {
        let query = if u.query.is_empty() { b.query.clone() } else { u.query.clone() };
        return Ok(urlunparse(&u.scheme, &netloc, &b.path, &b.params, &query, &u.fragment));
    }
    let mut base_parts: Vec<String> = b.path.split('/').map(str::to_string).collect();
    if base_parts.last().map(String::as_str) != Some("") {
        base_parts.pop();
    }
    let segments: Vec<String> = if u.path.starts_with('/') {
        u.path.split('/').map(str::to_string).collect()
    } else {
        let mut s = base_parts;
        s.extend(u.path.split('/').map(str::to_string));
        let n = s.len();
        if n > 2 {
            let mut out = vec![s[0].clone()];
            out.extend(s[1..n - 1].iter().filter(|x| !x.is_empty()).cloned());
            out.push(s[n - 1].clone());
            out
        } else {
            s
        }
    };
    let mut resolved: Vec<String> = Vec::new();
    for seg in &segments {
        if seg == ".." {
            resolved.pop();
        } else if seg != "." {
            resolved.push(seg.clone());
        }
    }
    if matches!(segments.last().map(String::as_str), Some(".") | Some("..")) {
        resolved.push(String::new());
    }
    let joined = resolved.join("/");
    let path = if joined.is_empty() { "/".to_string() } else { joined };
    Ok(urlunparse(&u.scheme, &netloc, &path, &u.params, &u.query, &u.fragment))
}

/// Python `str.splitlines()` line boundaries.
fn splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let is_break =
            matches!(c, '\n' | '\r' | '\x0b' | '\x0c' | '\x1c'..='\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}');
        if is_break {
            out.push(&s[start..i]);
            let mut end = i + c.len_utf8();
            if c == '\r'
                && let Some(&(j, '\n')) = it.peek()
            {
                it.next();
                end = j + 1;
            }
            start = end;
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

fn sel(s: &str) -> scraper::Selector {
    scraper::Selector::parse(s).expect("static selector")
}

/// `Tag.get_text()`: text nodes below the element, skipping script/style subtrees and comments.
fn text_of(el: scraper::ElementRef) -> String {
    let mut out = String::new();
    collect_text(el, &mut out);
    out
}

fn collect_text(el: scraper::ElementRef, out: &mut String) {
    for child in el.children() {
        match child.value() {
            scraper::Node::Text(t) => out.push_str(t),
            scraper::Node::Element(e) if e.name() != "script" && e.name() != "style" => {
                if let Some(c) = scraper::ElementRef::wrap(child) {
                    collect_text(c, out);
                }
            }
            _ => {}
        }
    }
}

/// Fields of a fresh `PageContent`, inserted in dataclass field order (the `to_dict()` key order).
fn blank(url: &str, final_url: &str, status: i64, ms: i64, chain: Vec<String>) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("url".into(), json!(url));
    m.insert("final_url".into(), json!(final_url));
    m.insert("status_code".into(), json!(status));
    m.insert("response_time_ms".into(), json!(ms));
    m.insert("redirect_chain".into(), json!(chain));
    m.insert("title".into(), Value::Null);
    m.insert("meta_description".into(), Value::Null);
    m.insert("h1_tags".into(), json!([]));
    m.insert("h2_tags".into(), json!([]));
    m.insert("text_content".into(), Value::Null);
    m.insert("text_length".into(), json!(0));
    m.insert("json_ld".into(), json!([]));
    m.insert("schema_org_types".into(), json!([]));
    m.insert("outbound_links".into(), json!([]));
    m.insert("internal_links".into(), json!([]));
    m.insert("external_links".into(), json!([]));
    m.insert("content_type".into(), Value::Null);
    m.insert("content_length".into(), json!(0));
    m.insert("language".into(), Value::Null);
    m
}

/// `_extract_html_content`. `final_url` is the base for link resolution (`content.final_url`).
pub fn extract_html(html: &str, final_url: &str, content: &mut Map<String, Value>) -> Result<()> {
    let doc = scraper::Html::parse_document(html);

    if let Some(t) = doc.select(&sel("title")).next() {
        content.insert("title".into(), json!(py_strip(&text_of(t))));
    }
    if let Some(m) = doc.select(&sel("meta[name=\"description\"]")).next() {
        content.insert("meta_description".into(), json!(py_strip(m.value().attr("content").unwrap_or(""))));
    }
    // html.parser only creates an <html> node when the source has one; html5ever always does.
    if html.to_ascii_lowercase().contains("<html")
        && let Some(h) = doc.select(&sel("html")).next()
    {
        content.insert("language".into(), json!(h.value().attr("lang").unwrap_or("")));
    }
    let h1: Vec<String> = doc.select(&sel("h1")).map(|e| py_strip(&text_of(e)).to_string()).collect();
    let h2: Vec<String> = doc.select(&sel("h2")).take(10).map(|e| py_strip(&text_of(e)).to_string()).collect();
    content.insert("h1_tags".into(), json!(h1));
    content.insert("h2_tags".into(), json!(h2));

    // The original decomposes <script>/<style> before this point, so the JSON-LD search finds
    // nothing; collect_text skips those subtrees for the same effect.
    let mut text = String::new();
    collect_text(doc.root_element(), &mut text);
    let mut chunks: Vec<&str> = Vec::new();
    for line in splitlines(&text) {
        for part in py_strip(line).split("  ") {
            let p = py_strip(part);
            if !p.is_empty() {
                chunks.push(p);
            }
        }
    }
    let joined = chunks.join(" ");
    content.insert("text_length".into(), json!(joined.chars().count()));
    content.insert("text_content".into(), json!(joined));

    let base_netloc = urlparse(final_url)?.netloc;
    let mut outbound = Vec::new();
    let mut internal = Vec::new();
    let mut external = Vec::new();
    for a in doc.select(&sel("a[href]")) {
        let href = a.value().attr("href").unwrap_or("");
        // Deliberate divergence from web_crawler.py, where urljoin's ValueError escapes and aborts the
        // whole crawl: an unparseable href (e.g. "http://[::1") is skipped and the page keeps its other links.
        let absolute = match urljoin(final_url, href) {
            Ok(u) => u,
            Err(e) => {
                eprintln!("skipping invalid link {href:?} on {final_url}: {e}");
                continue;
            }
        };
        if absolute.starts_with("http://") || absolute.starts_with("https://") {
            let link_netloc = match urlparse(&absolute) {
                Ok(p) => p.netloc,
                Err(e) => {
                    eprintln!("skipping invalid link {href:?} on {final_url}: {e}");
                    continue;
                }
            };
            if link_netloc == base_netloc {
                internal.push(absolute.clone());
            } else {
                external.push(absolute.clone());
            }
            outbound.push(absolute);
        }
    }
    content.insert("outbound_links".into(), json!(outbound));
    content.insert("internal_links".into(), json!(internal));
    content.insert("external_links".into(), json!(external));
    Ok(())
}

/// requests' `Response.text` decoding: explicit charset, else ISO-8859-1 for any `text` type.
pub fn decode_body(body: &[u8], content_type: &str) -> String {
    let charset = content_type.split(';').skip(1).find_map(|p| {
        p.trim().strip_prefix("charset=").map(|c| c.trim_matches(|ch| ch == '"' || ch == '\'').to_ascii_lowercase())
    });
    let latin1 = match charset {
        Some(c) => matches!(c.as_str(), "iso-8859-1" | "latin-1" | "latin1" | "iso8859-1"),
        None => content_type.contains("text"),
    };
    if latin1 { body.iter().map(|&b| char::from(b)).collect() } else { String::from_utf8_lossy(body).into_owned() }
}

/// `HttpContentCache`: sha256-keyed `<root>/<aa>/<digest>.body` and `.meta.json`.
pub struct Cache {
    root: PathBuf,
}

pub struct Hit {
    pub body: Vec<u8>,
}

impl Cache {
    pub fn new(root: &Path) -> Result<Cache> {
        fs::create_dir_all(root)?;
        Ok(Cache { root: root.to_path_buf() })
    }

    fn paths(&self, url: &str) -> (PathBuf, PathBuf) {
        let digest = format!("{:x}", Sha256::digest(url.as_bytes()));
        let dir = self.root.join(&digest[..2]);
        (dir.join(format!("{digest}.body")), dir.join(format!("{digest}.meta.json")))
    }

    /// `get`: a hit needs both files, a parseable meta, and an age within the TTL.
    pub fn get(&self, url: &str) -> Option<Hit> {
        let (bp, mp) = self.paths(url);
        if !bp.exists() || !mp.exists() {
            return None;
        }
        let meta: Value = serde_json::from_str(&fs::read_to_string(&mp).ok()?).ok()?;
        let stored = meta.get("stored_at").and_then(Value::as_f64).unwrap_or(0.0);
        if now_secs() - stored > CACHE_TTL_SECS {
            return None;
        }
        Some(Hit { body: fs::read(&bp).ok()? })
    }

    pub fn put(&self, url: &str, body: &[u8], headers: Value) -> Result<()> {
        let (bp, mp) = self.paths(url);
        if let Some(parent) = bp.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&bp, body)?;
        let meta = json!({
            "url": url,
            "stored_at": now_secs(),
            "headers": headers,
            "sha256": format!("{:x}", Sha256::digest(body)),
            "nbytes": body.len(),
        });
        fs::write(&mp, dumps_indent(&meta, 2))?;
        Ok(())
    }
}

fn now_secs() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// The URL as `requests` reports it (`response.url`): scheme lowercased, dot segments removed, non-ASCII and
/// space and control characters percent-encoded. Before this, final_url kept the raw spelling ('café', '/a/../b'),
/// so flag-on output differed from the Python crawler on the same input (run-and-use pass, 2026-12-08).
/// Known difference: an invalid percent escape ('%zz') stays as is here, while requests encodes the '%'.
pub fn canonical_final_url(raw: &str) -> String {
    // requests (urllib3) percent-encodes a '%' that does not start a valid escape; the url crate keeps it.
    let mut fixed = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    for (i, c) in raw.char_indices() {
        let valid_escape =
            bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit) && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit);
        if c == '%' && !valid_escape {
            fixed.push_str("%25");
        } else {
            fixed.push(c);
        }
    }
    match url::Url::parse(&fixed) {
        Ok(u) => u.to_string(),
        Err(_) => raw.to_string(),
    }
}

/// The error text requests gives when urllib3 runs out of retries on a retryable status (`RETRY_STATUS`), so
/// a failed fetch reads as it does in the Python crawler:
/// `HTTPConnectionPool(host='h', port=p): Max retries exceeded with url: /path (Caused by ResponseError(...))`.
pub fn retry_exhausted_message(url: &str, status: u16) -> String {
    let (host, port, path) = match crate::urlparse::urlparse(url) {
        Ok(split) => {
            let (host, port) = match split.netloc.rsplit_once(':') {
                Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => {
                    (h.to_string(), p.to_string())
                }
                _ => (split.netloc.clone(), if split.scheme == "https" { "443".into() } else { "80".into() }),
            };
            let mut path = if split.path.is_empty() { "/".to_string() } else { split.path.clone() };
            if !split.query.is_empty() {
                path = format!("{path}?{}", split.query);
            }
            (host, port, path)
        }
        Err(_) => (String::new(), String::new(), "/".to_string()),
    };
    format!(
        "HTTPConnectionPool(host='{host}', port={port}): Max retries exceeded with url: {path} (Caused by ResponseError('too many {status} error responses'))"
    )
}

pub struct Config {
    pub timeout_s: u64,
    pub max_retries: u32,
    pub delay_s: f64,
    pub user_agent: String,
    pub cache: Option<Cache>,
}

pub struct Crawler {
    cfg: Config,
    last_request: Option<Instant>,
}

struct Raw {
    status: u16,
    final_url: String,
    chain: Vec<String>,
    content_type: String,
    content_length: i64,
    body: Vec<u8>,
    elapsed_ms: i64,
}

impl Crawler {
    pub fn new(cfg: Config) -> Crawler {
        Crawler { cfg, last_request: None }
    }

    /// `_respect_rate_limit`: sleep the remainder of `delay` since the previous request.
    fn rate_limit(&mut self) {
        if let Some(last) = self.last_request {
            let elapsed = last.elapsed().as_secs_f64();
            if elapsed < self.cfg.delay_s {
                thread::sleep(Duration::from_secs_f64(self.cfg.delay_s - elapsed));
            }
        }
        self.last_request = Some(Instant::now());
    }

    /// One GET, following redirects by hand so each hop is recorded like `response.history`.
    fn get_once(&self, url: &str) -> std::result::Result<Raw, String> {
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout(Duration::from_secs(self.cfg.timeout_s))
            .user_agent(&self.cfg.user_agent)
            .build();
        let start = Instant::now();
        let mut current = url.to_string();
        let mut chain: Vec<String> = Vec::new();
        loop {
            let resp = match agent.get(&current).call() {
                Ok(r) => r,
                Err(ureq::Error::Status(_, r)) => r,
                Err(e) => return Err(e.to_string()),
            };
            let status = resp.status();
            if (300..400).contains(&status)
                && let Some(loc) = resp.header("Location").map(str::to_string)
            {
                if chain.len() >= MAX_REDIRECTS {
                    return Err(format!("Exceeded {MAX_REDIRECTS} redirects"));
                }
                chain.push(canonical_final_url(&current));
                current = urljoin(&current, &loc).map_err(|e| e.to_string())?;
                continue;
            }
            let content_type = resp.header("Content-Type").unwrap_or("").to_string();
            let content_length = resp.header("Content-Length").and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(0);
            let mut body = Vec::new();
            resp.into_reader().read_to_end(&mut body).map_err(|e| e.to_string())?;
            return Ok(Raw {
                status,
                final_url: canonical_final_url(&current),
                chain,
                content_type,
                content_length,
                body,
                elapsed_ms: start.elapsed().as_millis() as i64,
            });
        }
    }

    /// `fetch(url)`: `Ok(None)` where the original returns None (RequestException after retries).
    pub fn fetch(&mut self, url: &str) -> Result<Option<Map<String, Value>>> {
        self.rate_limit();
        if let Some(cache) = &self.cfg.cache
            && let Some(hit) = cache.get(url)
        {
            // Replay: see the module docs for why the requested URL and status 200 are used.
            let mut m = blank(url, url, 200, 0, vec![]);
            m.insert("content_type".into(), json!("text/html"));
            m.insert("content_length".into(), json!(hit.body.len()));
            let text = String::from_utf8_lossy(&hit.body).into_owned();
            extract_html(&text, url, &mut m)?;
            return Ok(Some(m));
        }

        let mut retries = 0u32;
        let raw = loop {
            let failure = match self.get_once(url) {
                Ok(raw) if !RETRY_STATUS.contains(&raw.status) => break raw,
                Ok(raw) => retry_exhausted_message(url, raw.status),
                Err(e) => e,
            };
            if retries >= self.cfg.max_retries {
                println!("Error fetching {url}: {failure}");
                return Ok(None);
            }
            retries += 1;
            // urllib3 backoff: factor 1 * 2^(consecutive-1), with no sleep before the first retry.
            if retries >= 2 {
                thread::sleep(Duration::from_secs(1u64 << (retries - 1)));
            }
        };

        let mut m = blank(url, &raw.final_url, i64::from(raw.status), raw.elapsed_ms, raw.chain.clone());
        m.insert("content_type".into(), json!(raw.content_type));
        m.insert("content_length".into(), json!(raw.content_length));
        if raw.content_type.contains("text/html") {
            let text = decode_body(&raw.body, &raw.content_type);
            extract_html(&text, &raw.final_url, &mut m)?;
        }
        if let Some(cache) = &self.cfg.cache {
            cache.put(
                url,
                &raw.body,
                json!({
                    "status_code": raw.status,
                    "final_url": raw.final_url,
                    "content_type": raw.content_type,
                    "redirect_chain": raw.chain,
                }),
            )?;
        }
        Ok(Some(m))
    }
}

/// `ContentExtractor.extract_from_urls`: URL -> page, in first-seen order (later duplicates overwrite).
pub fn crawl_all(crawler: &mut Crawler, urls: &[String]) -> Result<indexmap::IndexMap<String, Map<String, Value>>> {
    let mut out = indexmap::IndexMap::new();
    for u in urls {
        if let Some(m) = crawler.fetch(u)? {
            out.insert(u.clone(), m);
        }
    }
    Ok(out)
}
