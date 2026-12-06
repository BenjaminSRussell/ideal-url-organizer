//! Port of `server/aggregator.py`: per-site summaries and the cross-site rollup, read fresh from
//! disk on every call. Python truthiness (`if dq:`) and `None` handling are mirrored with
//! `pyfmt::truthy`; indexing errors (Python KeyError/TypeError) surface as `SidecarError::Other`.
use super::SidecarError;
use crate::pyfmt;
use serde_json::{Map, Value, json};
use std::{fs, path::Path};

pub const DATA_QUALITY_REPORT: &str = "analysis/data_quality_report.json";
pub const INTELLIGENCE_REPORT: &str = "reports/comprehensive_intelligence_report.json";
pub const DEDUP_SUMMARY: &str = "methods/method_16_canonical_deduplication/summary.json";

/// `_read_json`: None when the file is missing, unreadable as UTF-8, or not valid JSON.
fn read_json(path: &Path) -> Option<Value> {
    if !path.exists() {
        return None;
    }
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// Python `obj[key]` for a JSON value: KeyError/TypeError become an error.
fn index<'a>(v: &'a Value, key: &str) -> Result<&'a Value, SidecarError> {
    match v {
        Value::Object(m) => m.get(key).ok_or_else(|| SidecarError::Other(format!("KeyError: {key}"))),
        _ => Err(SidecarError::Other(format!("TypeError indexing with {key}"))),
    }
}

/// Python `x if cond else None` where `cond` is the truthiness of the parsed report.
fn when_truthy(
    report: &Option<Value>,
    f: impl FnOnce(&Value) -> Result<Value, SidecarError>,
) -> Result<Value, SidecarError> {
    match report {
        Some(v) if pyfmt::truthy(v) => f(v),
        _ => Ok(Value::Null),
    }
}

/// `aggregate_site`: one site's summary, tolerating any of its reports being missing.
pub fn aggregate_site(site_dir: &Path) -> Result<Value, SidecarError> {
    let name = site_dir.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut missing: Vec<&str> = Vec::new();

    let dq = read_json(&site_dir.join(DATA_QUALITY_REPORT));
    if dq.is_none() {
        missing.push(DATA_QUALITY_REPORT);
    }
    let intel = read_json(&site_dir.join(INTELLIGENCE_REPORT));
    if intel.is_none() {
        missing.push(INTELLIGENCE_REPORT);
    }
    let dedup = read_json(&site_dir.join(DEDUP_SUMMARY));
    if dedup.is_none() {
        missing.push(DEDUP_SUMMARY);
    }

    let total_urls = when_truthy(&dq, |d| Ok(index(index(d, "overview")?, "total_records")?.clone()))?;
    let unique_domains = when_truthy(&dq, |d| Ok(index(index(d, "overview")?, "unique_domains")?.clone()))?;
    let success_rate_pct = when_truthy(&dq, |d| Ok(index(index(d, "temporal_analysis")?, "crawl_rate")?.clone()))?;
    let avg_url_length =
        when_truthy(&dq, |d| Ok(index(index(index(d, "url_quality")?, "url_length")?, "avg")?.clone()))?;

    let mut duplication_rate_pct = Value::Null;
    let mut total_duplicates = Value::Null;
    let mut total_original_urls = Value::Null;
    if let Some(d) = dedup.as_ref().filter(|d| pyfmt::truthy(d)) {
        total_duplicates = index(d, "total_duplicates")?.clone();
        total_original_urls = index(d, "total_original_urls")?.clone();
        if pyfmt::truthy(&total_original_urls) {
            let num = pyfmt::num(&total_duplicates).map_err(|e| SidecarError::Other(e.to_string()))?;
            let den = pyfmt::num(&total_original_urls).map_err(|e| SidecarError::Other(e.to_string()))?;
            duplication_rate_pct = json!((num / den) * 100.0);
        }
    }

    let generated_at = when_truthy(&intel, |i| Ok(index(index(i, "metadata")?, "generated_date")?.clone()))?;

    let mut out = Map::new();
    out.insert("name".into(), json!(name));
    out.insert("total_urls".into(), total_urls);
    out.insert("unique_domains".into(), unique_domains);
    out.insert("success_rate_pct".into(), success_rate_pct);
    out.insert("duplication_rate_pct".into(), duplication_rate_pct);
    out.insert("total_duplicates".into(), total_duplicates);
    out.insert("total_original_urls".into(), total_original_urls);
    out.insert("avg_url_length".into(), avg_url_length);
    out.insert("generated_at".into(), generated_at);
    out.insert("partial".into(), json!(!missing.is_empty()));
    out.insert("missing_files".into(), json!(missing));
    Ok(Value::Object(out))
}

/// Python `sum()` over a list of ints and floats (start 0): stays int until a float appears.
#[derive(Clone, Copy)]
enum Acc {
    Int(i64),
    Float(f64),
}

impl Acc {
    fn add(self, v: &Value) -> Result<Acc, SidecarError> {
        let bad = || SidecarError::Other(format!("unsupported operand in sum: {v}"));
        Ok(match (self, v) {
            (Acc::Int(a), Value::Bool(b)) => Acc::Int(a + i64::from(*b)),
            (Acc::Int(a), Value::Number(n)) => match n.as_i64() {
                Some(i) => Acc::Int(a + i),
                None => Acc::Float(a as f64 + n.as_f64().ok_or_else(bad)?),
            },
            (Acc::Float(a), Value::Bool(b)) => Acc::Float(a + f64::from(u8::from(*b))),
            (Acc::Float(a), Value::Number(n)) => Acc::Float(a + n.as_f64().ok_or_else(bad)?),
            _ => return Err(bad()),
        })
    }

    fn as_f64(self) -> f64 {
        match self {
            Acc::Int(i) => i as f64,
            Acc::Float(f) => f,
        }
    }

    fn to_value(self) -> Value {
        match self {
            Acc::Int(i) => json!(i),
            Acc::Float(f) => json!(f),
        }
    }
}

fn sum_present(sites: &[Value], key: &str) -> Result<Acc, SidecarError> {
    let mut acc = Acc::Int(0);
    for s in sites {
        let v = &s[key];
        if !v.is_null() {
            acc = acc.add(v)?;
        }
    }
    Ok(acc)
}

/// `aggregate_all`: every site directory under `results_dir`, plus the rollup.
pub fn aggregate_all(results_dir: &Path) -> Result<Value, SidecarError> {
    if !results_dir.exists() {
        return Ok(json!({
            "sites": [],
            "rollup": {
                "site_count": 0,
                "total_urls": 0,
                "unique_domains_total": 0,
                "aggregate_duplication_rate_pct": null,
            },
        }));
    }

    let mut site_dirs: Vec<std::path::PathBuf> =
        fs::read_dir(results_dir)?.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_dir()).collect();
    // Python sorts Path objects; on Windows PureWindowsPath comparison is case-insensitive.
    let key = |p: &std::path::PathBuf| {
        let n = p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if cfg!(windows) { n.to_lowercase() } else { n }
    };
    site_dirs.sort_by_key(key);

    let sites: Vec<Value> = site_dirs.iter().map(|d| aggregate_site(d)).collect::<Result<_, _>>()?;

    let total_urls = sum_present(&sites, "total_urls")?;
    let unique_domains_total = sum_present(&sites, "unique_domains")?;
    let dup_num = sum_present(&sites, "total_duplicates")?;
    let dup_den = sum_present(&sites, "total_original_urls")?;
    let rate = if dup_den.as_f64() != 0.0 { json!((dup_num.as_f64() / dup_den.as_f64()) * 100.0) } else { Value::Null };

    Ok(json!({
        "sites": sites,
        "rollup": {
            "site_count": sites.len(),
            "total_urls": total_urls.to_value(),
            "unique_domains_total": unique_domains_total.to_value(),
            "aggregate_duplication_rate_pct": rate,
        },
    }))
}
