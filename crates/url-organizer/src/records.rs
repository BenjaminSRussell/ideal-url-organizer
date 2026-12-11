//! Port of `src/core/data_loader.py` (URLRecord + DataLoader.load).
use anyhow::{Context, Result, bail};
use serde_json::{Map, Value};
use std::path::Path;

const FIELDS: &[&str] = &[
    "schema_version",
    "url",
    "url_normalized",
    "depth",
    "parent_url",
    "fragments",
    "discovered_at",
    "queued_at",
    "crawled_at",
    "response_time_ms",
    "status_code",
    "content_type",
    "content_length",
    "title",
    "link_count",
];
const REQUIRED: usize = 8;

#[derive(Debug, Clone)]
pub struct Record {
    /// All dataclass fields in declaration order (`asdict` output).
    pub fields: Map<String, Value>,
    pub url: String,
    pub depth: i64,
    pub parent_url: Option<String>,
}

/// Python `str.strip()` whitespace.
pub fn py_strip(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

impl Record {
    pub fn from_value(v: Value) -> Result<Record> {
        let Value::Object(mut m) = v else { bail!("record is not a JSON object") };
        for k in m.keys() {
            if !FIELDS.contains(&k.as_str()) {
                bail!("unexpected field {k:?}");
            }
        }
        let mut fields = Map::new();
        for (i, f) in FIELDS.iter().enumerate() {
            match m.remove(*f) {
                Some(x) => {
                    fields.insert((*f).into(), x);
                }
                None if i < REQUIRED => bail!("missing required field {f:?}"),
                None => {
                    fields.insert((*f).into(), Value::Null);
                }
            }
        }
        let url = fields["url"].as_str().context("url must be a string")?.to_string();
        let depth = fields["depth"].as_i64().context("depth must be an integer")?;
        let parent_url = match &fields["parent_url"] {
            Value::Null => None,
            Value::String(s) if s.is_empty() => None,
            Value::String(s) => Some(s.clone()),
            _ => bail!("parent_url must be a string or null"),
        };
        Ok(Record { fields, url, depth, parent_url })
    }

    pub fn is_crawled(&self) -> bool {
        !self.fields["crawled_at"].is_null()
    }

    pub fn to_value(&self) -> Value {
        Value::Object(self.fields.clone())
    }
}

pub fn load(path: &Path) -> Result<Vec<Record>> {
    if !path.exists() {
        bail!("Data file not found: {}", path.display());
    }
    // Python text mode: universal newlines (\r\n and \r become \n)
    let text = std::fs::read_to_string(path)?.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = Vec::new();
    for line in text.split('\n') {
        let line = py_strip(line);
        if !line.is_empty() {
            let rec = Record::from_value(serde_json::from_str(line)?)?;
            // A url the parser rejects (bad IPv6 brackets, out-of-range port) is skipped with a warning, as the
            // Python loader does; otherwise one bad row aborts every method that parses URLs.
            let checked = crate::urlparse::urlparse(&rec.url).and_then(|split| crate::urlparse::port(&split.netloc));
            if let Err(e) = checked {
                eprintln!("skipping invalid URL {:?}: {e}", rec.url);
                continue;
            }
            out.push(rec);
        }
    }
    Ok(out)
}
