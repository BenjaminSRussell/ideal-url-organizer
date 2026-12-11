//! Port of `src/core/web_crawler.py::PageContent`: the per-page record the page-level
//! organizers (methods 22-25) consume. Field order is the dataclass order, so
//! `to_value` matches Python's `asdict` output.
use anyhow::{Context, Result, bail};
use serde_json::{Map, Value};
use std::path::Path;

/// Dataclass field order (`asdict` output order).
const FIELDS: &[&str] = &[
    "url",
    "final_url",
    "status_code",
    "response_time_ms",
    "redirect_chain",
    "title",
    "meta_description",
    "h1_tags",
    "h2_tags",
    "text_content",
    "text_length",
    "json_ld",
    "schema_org_types",
    "outbound_links",
    "internal_links",
    "external_links",
    "content_type",
    "content_length",
    "language",
];
/// Fields without a dataclass default.
const REQUIRED: &[&str] = &["url", "final_url", "status_code", "response_time_ms", "redirect_chain"];
/// Fields whose `None` becomes `[]` in `__post_init__`.
const LIST_FIELDS: &[&str] = &[
    "redirect_chain",
    "h1_tags",
    "h2_tags",
    "json_ld",
    "schema_org_types",
    "outbound_links",
    "internal_links",
    "external_links",
];

#[derive(Debug, Clone)]
pub struct PageContent {
    fields: Map<String, Value>,
}

impl PageContent {
    /// Equivalent of `PageContent(**d)` followed by `__post_init__`.
    pub fn from_value(v: Value) -> Result<PageContent> {
        let Value::Object(mut m) = v else { bail!("page is not a JSON object") };
        if let Some(k) = m.keys().find(|k| !FIELDS.contains(&k.as_str())) {
            bail!("unexpected field {k:?}");
        }
        let mut fields = Map::new();
        for f in FIELDS {
            let raw = m.remove(*f);
            let value = match raw {
                Some(x) => x,
                None if REQUIRED.contains(f) => bail!("missing required field {f:?}"),
                None => default_for(f),
            };
            let value = if value.is_null() && LIST_FIELDS.contains(f) { Value::Array(vec![]) } else { value };
            fields.insert((*f).into(), value);
        }
        Ok(PageContent { fields })
    }

    pub fn url(&self) -> &str {
        self.fields["url"].as_str().unwrap_or_default()
    }

    /// Raw value of a page field (`Null` for an unknown name).
    pub fn get(&self, key: &str) -> &Value {
        self.fields.get(key).unwrap_or(&Value::Null)
    }

    pub fn status_code(&self) -> Result<i64> {
        self.fields["status_code"].as_i64().context("status_code must be an integer")
    }

    /// A list of strings field (`schema_org_types`, `internal_links`, ...).
    pub fn str_list(&self, key: &str) -> Result<Vec<String>> {
        match &self.fields[key] {
            Value::Array(a) => a
                .iter()
                .map(|x| x.as_str().map(str::to_string).with_context(|| format!("{key} must hold strings")))
                .collect(),
            _ => bail!("{key} must be a list"),
        }
    }

    /// `to_dict()`: the fields in dataclass order.
    pub fn to_value(&self) -> Value {
        Value::Object(self.fields.clone())
    }
}

fn default_for(f: &str) -> Value {
    match f {
        "text_length" | "content_length" => Value::from(0),
        "title" | "meta_description" | "text_content" | "content_type" | "language" => Value::Null,
        _ if LIST_FIELDS.contains(&f) => Value::Array(vec![]),
        _ => Value::Null,
    }
}

/// The page load used by `run_advanced_analysis` and the semantic step: a missing file is an
/// empty list, and a line that fails to parse or to build a `PageContent` is skipped
/// (Python's `except Exception: pass`).
pub fn load_lenient(path: &Path) -> Result<Vec<PageContent>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = std::fs::read_to_string(path)?;
    Ok(text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok().and_then(|v| PageContent::from_value(v).ok()))
        .collect())
}

/// Load a JSONL file of `asdict(PageContent)` rows (one page per non-blank line).
pub fn load(path: &Path) -> Result<Vec<PageContent>> {
    if !path.exists() {
        bail!("Pages file not found: {}", path.display());
    }
    let text = std::fs::read_to_string(path)?.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = Vec::new();
    for line in text.split('\n') {
        let line = crate::records::py_strip(line);
        if !line.is_empty() {
            out.push(PageContent::from_value(serde_json::from_str(line)?)?);
        }
    }
    Ok(out)
}
