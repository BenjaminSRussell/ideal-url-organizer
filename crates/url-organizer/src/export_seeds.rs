//! Port of `src/export/seeds.py` and `scripts/export_seeds.py` (`organize export-seeds`).
//! Seed rows are written as `json.dumps(row, ensure_ascii=False)` lines, as the Python version does.
use crate::pyfmt;
use anyhow::{Result, bail};
use serde_json::{Map, Value, json};
use std::{fs, io::Write, path::Path};

/// `SEED_SCHEMA_DOC`: the module docstring of `src/export/seeds.py`, printed by `--schema`.
pub const SEED_SCHEMA_DOC: &str = "Seed-url JSONL export for Scrapy / Rust-sitemap handoff.

Schema (one JSON object per line):
  {
    \"url\": \"https://example.com/path\",
    \"labels\": [\"by_domain:example.com\", ...],
    \"priority\": 1.0,
    \"method\": \"by_domain\",
    \"bucket\": \"example.com\"
  }

Rust-sitemap can consume via `--start-url` lists (url field).
Scrapy seed_manager can read url + priority + labels.
";

/// Python `len(v or [])` for a JSON value.
fn len_or_empty(v: &Value) -> Result<usize> {
    if !pyfmt::truthy(v) {
        return Ok(0);
    }
    Ok(match v {
        Value::Array(a) => a.len(),
        Value::Object(o) => o.len(),
        Value::String(s) => s.chars().count(),
        other => bail!("object of type {other} has no len()"),
    })
}

/// Python iteration over a value in `for page in pages or []`.
fn iterate(v: &Value) -> Result<Vec<Value>> {
    if !pyfmt::truthy(v) {
        return Ok(Vec::new());
    }
    Ok(match v {
        Value::Array(a) => a.clone(),
        Value::Object(o) => o.keys().map(|k| json!(k)).collect(),
        Value::String(s) => s.chars().map(|c| json!(c.to_string())).collect(),
        other => bail!("'{other}' object is not iterable"),
    })
}

/// `seeds_from_organized`: flatten `{bucket: [page, ...]}` into seed rows.
pub fn seeds_from_organized(organized: &Map<String, Value>, method: &str) -> Result<Vec<Value>> {
    let mut sizes: Vec<(String, usize)> = Vec::new();
    for (k, v) in organized {
        sizes.push((k.clone(), len_or_empty(v)?));
    }
    let max_size = sizes.iter().map(|(_, s)| *s).max().unwrap_or(1);
    let mut rows = Vec::new();
    for (bucket, pages) in organized {
        let size = sizes.iter().find(|(k, _)| k == bucket).map(|(_, s)| *s).unwrap_or(0);
        let size = if size == 0 { 1 } else { size } as f64;
        let raw = 1.0 - (size / (max_size as f64 + 1.0)) * 0.5;
        let priority = pyfmt::round(&json!(raw.max(0.1)), 4)?;
        for page in iterate(pages)? {
            let url = match &page {
                Value::String(s) => json!(s),
                Value::Object(o) => {
                    let first = o.get("url").filter(|v| pyfmt::truthy(v)).cloned();
                    first
                        .or_else(|| o.get("final_url").filter(|v| pyfmt::truthy(v)).cloned())
                        .unwrap_or_else(|| json!(""))
                }
                _ => json!(""),
            };
            if !pyfmt::truthy(&url) {
                continue;
            }
            rows.push(json!({
                "url": url,
                "labels": [format!("{method}:{bucket}")],
                "priority": priority,
                "method": method,
                "bucket": bucket,
            }));
        }
    }
    Ok(rows)
}

/// `write_seeds_jsonl`: one `json.dumps(row, ensure_ascii=False)` per line. Text mode on Windows writes CRLF.
pub fn write_seeds_jsonl(rows: &[Value], out: &Path) -> Result<usize> {
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent)?;
    }
    let eol = if cfg!(windows) { "\r\n" } else { "\n" };
    let mut f = fs::File::create(out)?;
    for row in rows {
        f.write_all(crate::pyjson::dumps_utf8(row).as_bytes())?;
        f.write_all(eol.as_bytes())?;
    }
    Ok(rows.len())
}

/// `load_organized_json`: `{"buckets": {...}}` or a plain bucket object.
pub fn load_organized_json(path: &Path) -> Result<Map<String, Value>> {
    let data: Value = serde_json::from_str(&fs::read_to_string(path)?)?;
    match data {
        Value::Object(mut m) => match m.remove("buckets") {
            Some(Value::Object(b)) => Ok(b),
            Some(_) => bail!("buckets must be an object"),
            None => Ok(m),
        },
        _ => bail!("Unsupported organized JSON shape: {}", path.display()),
    }
}
