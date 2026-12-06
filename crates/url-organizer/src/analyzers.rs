//! Ports of the analyzers in `src/analyzers/`. Only `data_quality_analyzer` so far.
//!
//! Python numeric semantics that matter for byte parity: `int` and `float` stay distinct
//! (a `discovered_at` read as float gives a float span), `sum / len` is always a float, and
//! an empty input yields the int `0` for percentages and averages.
use crate::organizers::py_isalnum;
use crate::parser::UrlParser;
use crate::pyjson::{dumps_indent, float_repr};
use crate::records::Record;
use anyhow::{Result, bail};
use indexmap::IndexMap;
use serde_json::{Value, json};
use std::{collections::HashSet, fs, path::Path};

/// A Python `int` or `float` taken from a JSON value.
#[derive(Clone, Copy, Debug)]
enum Num {
    I(i64),
    F(f64),
}

impl Num {
    fn of(v: &Value) -> Result<Num> {
        match v {
            Value::Number(n) if n.is_i64() => Ok(Num::I(n.as_i64().unwrap_or_default())),
            Value::Number(n) => Ok(Num::F(n.as_f64().unwrap_or(f64::NAN))),
            _ => bail!("expected a number, got {v}"),
        }
    }
    fn f(self) -> f64 {
        match self {
            Num::I(i) => i as f64,
            Num::F(f) => f,
        }
    }
    fn value(self) -> Value {
        match self {
            Num::I(i) => json!(i),
            Num::F(f) => json!(f),
        }
    }
    fn sub(self, o: Num) -> Num {
        match (self, o) {
            (Num::I(a), Num::I(b)) => Num::I(a - b),
            _ => Num::F(self.f() - o.f()),
        }
    }
    fn lt(self, o: Num) -> bool {
        match (self, o) {
            (Num::I(a), Num::I(b)) => a < b,
            _ => self.f() < o.f(),
        }
    }
}

/// Python `bool(v)` for a JSON value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Python `max()` / `min()` over numbers: the first extreme element wins ties.
fn extreme(vals: &[Num], want_max: bool) -> Num {
    let mut best = vals[0];
    for &v in &vals[1..] {
        let better = if want_max { best.lt(v) } else { v.lt(best) };
        if better {
            best = v;
        }
    }
    best
}

/// `count / total * 100` as a float, or the int `0` when there are no records.
fn pct(part: usize, total: usize) -> Value {
    if total > 0 { json!((part as f64 / total as f64) * 100.0) } else { json!(0) }
}

/// Python `str(value)` for the values written into the markdown overview.
fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) => match n.as_i64() {
            Some(i) => i.to_string(),
            None => float_repr(n.as_f64().unwrap_or(f64::NAN)),
        },
        Value::String(s) => s.clone(),
        Value::Array(_) | Value::Object(_) => py_repr(v),
    }
}

/// Python `repr()` for the JSON-shaped values in the overview (dict of ints and floats).
fn py_repr(v: &Value) -> String {
    match v {
        Value::String(s) => format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'")),
        Value::Array(a) => format!("[{}]", a.iter().map(py_repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => {
            format!("{{{}}}", o.iter().map(|(k, x)| format!("'{k}': {}", py_repr(x))).collect::<Vec<_>>().join(", "))
        }
        other => py_str(other),
    }
}

/// `Counter.most_common(n)`: highest counts first, ties keep first-seen order.
fn most_common(c: &IndexMap<String, usize>, n: usize) -> Vec<(String, usize)> {
    let mut items: Vec<(String, usize)> = c.iter().map(|(k, v)| (k.clone(), *v)).collect();
    items.sort_by_key(|a| std::cmp::Reverse(a.1));
    items.truncate(n);
    items
}

/// A `dict` of counts in insertion order.
fn counts_json(c: &IndexMap<String, usize>) -> Value {
    Value::Object(c.iter().map(|(k, v)| (k.clone(), json!(v))).collect())
}

fn bump(c: &mut IndexMap<String, usize>, k: String) {
    *c.entry(k).or_insert(0) += 1;
}

const COMPLETENESS_FIELDS: &[&str] = &[
    "url",
    "url_normalized",
    "depth",
    "parent_url",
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

fn field<'a>(r: &'a Record, name: &str) -> &'a Value {
    static NULL: Value = Value::Null;
    r.fields.get(name).unwrap_or(&NULL)
}

fn overview(records: &[Record], parser: &UrlParser) -> Result<Value> {
    let n = records.len();
    let urls: HashSet<&str> = records.iter().map(|r| r.url.as_str()).collect();
    let normalized: HashSet<String> = records.iter().map(|r| field(r, "url_normalized").to_string()).collect();
    let mut domains: HashSet<String> = HashSet::new();
    for r in records {
        domains.insert(parser.parse(&r.url)?.hostname);
    }
    let depth_range = if n == 0 {
        json!({"min": 0, "max": 0, "avg": 0})
    } else {
        let depths: Vec<Num> = records.iter().map(|r| Num::I(r.depth)).collect();
        let sum: i64 = records.iter().map(|r| r.depth).sum();
        json!({
            "min": extreme(&depths, false).value(),
            "max": extreme(&depths, true).value(),
            "avg": sum as f64 / n as f64,
        })
    };
    Ok(json!({
        "total_records": n,
        "unique_urls": urls.len(),
        "unique_normalized_urls": normalized.len(),
        "unique_domains": domains.len(),
        "depth_range": depth_range,
    }))
}

fn completeness(records: &[Record]) -> Value {
    let n = records.len();
    let mut out = serde_json::Map::new();
    for name in COMPLETENESS_FIELDS {
        let non_null = records
            .iter()
            .filter(|r| {
                let v = field(r, name);
                !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty())
            })
            .count();
        out.insert((*name).into(), json!({"count": non_null, "percentage": pct(non_null, n)}));
    }
    Value::Object(out)
}

fn url_quality(records: &[Record], parser: &UrlParser) -> Result<Value> {
    let mut protocols: IndexMap<String, usize> = IndexMap::new();
    let mut ports: IndexMap<String, usize> = IndexMap::new();
    let mut exts: IndexMap<String, usize> = IndexMap::new();
    let mut lengths: Vec<usize> = Vec::new();
    for r in records {
        let parsed = parser.parse(&r.url)?;
        bump(&mut protocols, parsed.scheme.clone());
        // `parsed.port or 'default'`: a port of 0 counts as no port.
        bump(&mut ports, parsed.port.filter(|&p| p != 0).map_or("default".to_string(), |p| p.to_string()));
        lengths.push(r.url.chars().count());
        if parsed.path.contains('.') {
            let tail = parsed.path.rsplit('.').next().unwrap_or_default();
            let ext = tail.split('?').next().unwrap_or_default();
            let len = ext.chars().count();
            if len <= 6 && !ext.is_empty() && ext.chars().all(py_isalnum) {
                bump(&mut exts, ext.to_string());
            }
        }
    }
    let url_length = if lengths.is_empty() {
        json!({"min": 0, "max": 0, "avg": 0})
    } else {
        json!({
            "min": lengths.iter().min().copied().unwrap_or_default(),
            "max": lengths.iter().max().copied().unwrap_or_default(),
            "avg": lengths.iter().sum::<usize>() as f64 / lengths.len() as f64,
        })
    };
    let mut issues: Vec<String> = Vec::new();
    let http = protocols.get("http").copied().unwrap_or(0);
    if http > 0 {
        issues.push(format!("{http} URLs use insecure HTTP protocol"));
    }
    Ok(json!({
        "protocols": counts_json(&protocols),
        "ports": counts_json(&ports),
        "file_extensions": Value::Object(most_common(&exts, 10).into_iter().map(|(k, v)| (k, json!(v))).collect()),
        "url_length": url_length,
        "issues": issues,
    }))
}

fn relationships(records: &[Record]) -> Value {
    let orphans = records.iter().filter(|r| r.parent_url.is_none()).count();
    let mut parents: IndexMap<String, usize> = IndexMap::new();
    for r in records {
        if let Some(p) = &r.parent_url {
            bump(&mut parents, p.clone());
        }
    }
    let mut ranked: Vec<(String, usize)> = parents.iter().map(|(k, v)| (k.clone(), *v)).collect();
    ranked.sort_by_key(|a| std::cmp::Reverse(a.1));
    ranked.truncate(5);
    json!({
        "orphan_count": orphans,
        "has_parent_count": records.len() - orphans,
        "unique_parents": parents.len(),
        "most_prolific_parents": ranked.into_iter().map(|(u, c)| json!([u, c])).collect::<Vec<_>>(),
    })
}

fn temporal(records: &[Record]) -> Result<Value> {
    let n = records.len();
    let discovered: Vec<Num> =
        records.iter().map(|r| field(r, "discovered_at")).filter(|v| truthy(v)).map(Num::of).collect::<Result<_>>()?;
    let crawled = records.iter().filter(|r| truthy(field(r, "crawled_at"))).count();
    let span = if discovered.is_empty() {
        json!(0)
    } else {
        extreme(&discovered, true).sub(extreme(&discovered, false)).value()
    };
    Ok(json!({
        "discovery_span_seconds": span,
        "crawled_count": crawled,
        "not_crawled_count": n - crawled,
        "crawl_rate": pct(crawled, n),
    }))
}

/// Port of `_identify_strengths_weaknesses`: returns (strengths, weaknesses, recommendations).
fn judge(a: &Value) -> (Vec<String>, Vec<String>, Vec<String>) {
    let pct_of = |section: &str, field: &str| a[section][field]["percentage"].as_f64().unwrap_or(0.0);
    let mut strengths = Vec::new();
    let mut weaknesses = Vec::new();
    let mut recs = Vec::new();
    if pct_of("completeness", "discovered_at") == 100.0 {
        strengths.push("All URLs have discovery timestamps".to_string());
    }
    if pct_of("completeness", "queued_at") == 100.0 {
        strengths.push("All URLs have queue timestamps".to_string());
    }
    if a["overview"]["unique_urls"] == a["overview"]["total_records"] {
        strengths.push("No duplicate URLs in dataset".to_string());
    }
    let protocols = a["url_quality"]["protocols"].as_object().cloned().unwrap_or_default();
    if protocols.len() == 1 {
        strengths.push("Consistent protocol usage across all URLs".to_string());
    }
    let crawl_rate = a["temporal_analysis"]["crawl_rate"].as_f64().unwrap_or(0.0);
    if crawl_rate == 0.0 {
        weaknesses.push("No URLs have been crawled yet (all crawled_at timestamps are null)".to_string());
        recs.push("Begin crawling queued URLs to populate response data".to_string());
    }
    let ct = pct_of("completeness", "content_type");
    if ct < 10.0 {
        weaknesses.push(format!("Content-type data is {ct:.1}% complete"));
    }
    let title = pct_of("completeness", "title");
    if title < 10.0 {
        weaknesses.push(format!("Title data is {title:.1}% complete"));
        recs.push("Extract page titles during crawling for better content analysis".to_string());
    }
    if protocols.contains_key("http") {
        weaknesses.push("Some URLs use insecure HTTP protocol".to_string());
        recs.push("Consider upgrading HTTP URLs to HTTPS where possible".to_string());
    }
    (strengths, weaknesses, recs)
}

/// Full analysis; same key order as the Python dict.
pub fn analyze_data_quality(records: &[Record], parser: &UrlParser) -> Result<Value> {
    let mut a = serde_json::Map::new();
    a.insert("overview".into(), overview(records, parser)?);
    a.insert("completeness".into(), completeness(records));
    a.insert("url_quality".into(), url_quality(records, parser)?);
    a.insert("relationships".into(), relationships(records));
    a.insert("temporal_analysis".into(), temporal(records)?);
    let (s, w, r) = judge(&Value::Object(a.clone()));
    a.insert("strengths".into(), json!(s));
    a.insert("weaknesses".into(), json!(w));
    a.insert("recommendations".into(), json!(r));
    Ok(Value::Object(a))
}

/// `save()`: `data_quality_report.json` plus the markdown report, in `out`.
pub fn save_data_quality(analysis: &Value, out: &Path) -> Result<()> {
    fs::create_dir_all(out)?;
    fs::write(out.join("data_quality_report.json"), dumps_indent(analysis, 2))?;
    let mut md = String::from("# Data Quality Analysis Report\n\n## Overview\n\n");
    for (k, v) in analysis["overview"].as_object().into_iter().flatten() {
        md.push_str(&format!("- **{k}**: {}\n", py_str(v)));
    }
    md.push_str("\n## Strengths\n\n");
    for s in analysis["strengths"].as_array().into_iter().flatten() {
        md.push_str(&format!("[+] {}\n\n", s.as_str().unwrap_or_default()));
    }
    md.push_str("\n## Weaknesses\n\n");
    for s in analysis["weaknesses"].as_array().into_iter().flatten() {
        md.push_str(&format!("[-] {}\n\n", s.as_str().unwrap_or_default()));
    }
    md.push_str("\n## Recommendations\n\n");
    for s in analysis["recommendations"].as_array().into_iter().flatten() {
        md.push_str(&format!("[>] {}\n\n", s.as_str().unwrap_or_default()));
    }
    fs::write(out.join("data_quality_report.md"), md)?;
    Ok(())
}
