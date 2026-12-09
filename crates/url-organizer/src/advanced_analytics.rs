//! Port of `src/analyzers/advanced_analytics.py`: the discovery and crawl timelines
//! (`TimeSeriesAnalyzer`) and the page-type classifier (`PredictivePageClassifier`).
//!
//! The classifier is heuristic in Python as well (its sklearn imports are never used), so
//! no model is involved and nothing here needs a stub.
//!
//! Parity notes:
//! - Counts, dates, feature values and the page-type heuristic are exact.
//! - Feature means are an exact integer sum divided by n, which is what numpy computes.
//! - The population std uses numpy's pairwise summation (`0.0 + pairwise(a)`, verified
//!   bit for bit against `np.std`), so it matches Python exactly.
//! - The trend comes from `np.polyfit(x, y, 1)`. Only the sign is used; see `trend`.
//! - Dates are local calendar dates, as Python's `datetime.fromtimestamp` gives.
//! - Like Python, `predictions` is keyed by URL, so a duplicate URL shares one entry, and
//!   features are zipped against the unique predictions (Python's `zip` misalignment kept).

use crate::page::PageContent;
use crate::pyjson::dumps_indent;
use crate::records::Record;
use anyhow::Result;
use chrono::{Local, NaiveDate, TimeZone};
use indexmap::IndexMap;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::Path;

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

/// `isinstance(v, int)` for a timestamp, with bool as int (Python's `True` is an `int`).
fn int_ts(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(n) => n.as_i64(),
        _ => None,
    }
}

/// `datetime.fromtimestamp(ts).date()` in local time; `None` where Python would raise.
fn local_date(ts: i64) -> Option<NaiveDate> {
    Local.timestamp_opt(ts, 0).single().map(|d| d.date_naive())
}

/// numpy's `DOUBLE_pairwise_sum` over a contiguous slice.
fn pairwise(a: &[f64]) -> f64 {
    let n = a.len();
    if n < 8 {
        let mut res = 0.0;
        for &x in a {
            res += x;
        }
        res
    } else if n <= 128 {
        let mut r = [0.0f64; 8];
        r.copy_from_slice(&a[..8]);
        let mut i = 8;
        while i < n - (n % 8) {
            for (rj, aj) in r.iter_mut().zip(&a[i..i + 8]) {
                *rj += aj;
            }
            i += 8;
        }
        let mut res = ((r[0] + r[1]) + (r[2] + r[3])) + ((r[4] + r[5]) + (r[6] + r[7]));
        for &x in &a[i..] {
            res += x;
        }
        res
    } else {
        let mut n2 = n / 2;
        n2 -= n2 % 8;
        pairwise(&a[..n2]) + pairwise(&a[n2..])
    }
}

/// `np.add.reduce` over float64: numpy starts from the identity 0.0.
fn np_sum(a: &[f64]) -> f64 {
    0.0 + pairwise(a)
}

/// `float(np.mean(ints))`: the integer sum is exact, so this is sum / n.
fn mean_of(v: &[i64]) -> f64 {
    v.iter().sum::<i64>() as f64 / v.len() as f64
}

/// `float(np.std(ints))` (population std).
fn std_of(v: &[i64]) -> f64 {
    let n = v.len() as f64;
    let m = mean_of(v);
    let sq: Vec<f64> = v
        .iter()
        .map(|&c| {
            let d = c as f64 - m;
            d * d
        })
        .collect();
    (np_sum(&sq) / n).sqrt()
}

/// The trend word from `np.polyfit(range(n), counts, 1)`: the sign of the slope.
///
/// Computed with the centred least-squares formula, not numpy's SVD-based lstsq. The
/// sign agrees with numpy on the corpora in `tests/parity/run_advanced_parity.py`; a
/// constant series is the case where the two could round differently.
fn trend(daily: &[i64]) -> &'static str {
    let n = daily.len();
    if n < 2 {
        return "insufficient data";
    }
    let xs: Vec<f64> = (0..n).map(|i| i as f64).collect();
    let xm = (n * (n - 1) / 2) as f64 / n as f64;
    let ym = mean_of(daily);
    let mut num = 0.0;
    let mut den = 0.0;
    for (x, &c) in xs.iter().zip(daily) {
        let dx = x - xm;
        num += dx * (c as f64 - ym);
        den += dx * dx;
    }
    let slope = num / den;
    if slope > 0.0 {
        "increasing"
    } else if slope < 0.0 {
        "decreasing"
    } else {
        "stable"
    }
}

/// Per-day counts from timestamps (sorted by date). Non-int timestamps are skipped, as the
/// Python `except Exception: pass` path does.
fn counts_by_day<'a>(stamps: impl Iterator<Item = &'a Value>) -> BTreeMap<NaiveDate, i64> {
    let mut by_date = BTreeMap::new();
    for v in stamps {
        if let Some(date) = int_ts(v).and_then(local_date) {
            *by_date.entry(date).or_insert(0) += 1;
        }
    }
    by_date
}

/// `TimeSeriesAnalyzer.analyze_discovery_timeline`.
fn discovery_timeline(records: &[Record]) -> Option<Value> {
    if records.is_empty() {
        return None;
    }
    let discovered: Vec<&Record> = records.iter().filter(|r| truthy(&r.fields["discovered_at"])).collect();
    if discovered.is_empty() {
        return None;
    }
    let by_date = counts_by_day(discovered.iter().map(|r| &r.fields["discovered_at"]));
    let sorted: Vec<(NaiveDate, i64)> = by_date.into_iter().collect();
    let daily: Vec<i64> = sorted.iter().map(|&(_, c)| c).collect();
    if daily.is_empty() {
        return None;
    }
    let mean = mean_of(&daily);
    let std = std_of(&daily);
    let mut anomalies = Vec::new();
    if daily.len() > 2 {
        for &(date, count) in &sorted {
            if count as f64 > mean + 2.0 * std {
                anomalies.push(json!({"date": date.to_string(), "count": count}));
            }
        }
    }
    let timeline: Vec<Value> = sorted.iter().map(|&(d, c)| json!({"date": d.to_string(), "count": c})).collect();
    Some(json!({
        "total_discovery_days": sorted.len(),
        "total_discovered": discovered.len(),
        "daily_stats": {
            "min": daily.iter().min().copied().unwrap_or(0),
            "max": daily.iter().max().copied().unwrap_or(0),
            "mean": mean,
            "std": std,
        },
        "trend": trend(&daily),
        "anomalies": anomalies,
        "daily_timeline": timeline,
    }))
}

/// `TimeSeriesAnalyzer.analyze_crawl_timeline`.
fn crawl_timeline(records: &[Record]) -> Option<Value> {
    if records.is_empty() {
        return None;
    }
    let crawled: Vec<&Record> = records.iter().filter(|r| truthy(&r.fields["crawled_at"])).collect();
    if crawled.is_empty() {
        return None;
    }
    let by_date = counts_by_day(crawled.iter().map(|r| &r.fields["crawled_at"]));
    let mut cumulative = 0i64;
    let progress: Vec<Value> = by_date
        .iter()
        .map(|(date, &count)| {
            cumulative += count;
            json!({"date": date.to_string(), "daily_count": count, "cumulative_crawled": cumulative})
        })
        .collect();
    let counts: Vec<i64> = by_date.values().copied().collect();
    let rate = if counts.is_empty() {
        json!({"min": 0, "max": 0, "mean": 0})
    } else {
        json!({
            "min": counts.iter().min().copied().unwrap_or(0),
            "max": counts.iter().max().copied().unwrap_or(0),
            "mean": mean_of(&counts),
        })
    };
    let coverage = crawled.len() as f64 / records.len() as f64 * 100.0;
    Some(json!({
        "total_crawled": crawled.len(),
        "crawl_coverage": coverage,
        "crawl_progress": progress,
        "crawl_rate_per_day": rate,
    }))
}

/// Python `len(x) if x else 0` for a string field (chars, not bytes).
fn str_len(v: &Value) -> i64 {
    v.as_str().map_or(0, |s| s.chars().count() as i64)
}

/// Python `len(x) if x else 0` for a list field.
fn list_len(v: &Value) -> i64 {
    v.as_array().map_or(0, |a| a.len() as i64)
}

/// `_classify_page_type`: the heuristic, in Python's order of checks.
fn classify_type(url: &str, text_len: i64, internal_len: i64) -> &'static str {
    let lower = url.to_lowercase();
    let any = |pats: &[&str]| pats.iter().any(|p| lower.contains(p));
    if any(&["category", "archive", "tag", "listing"]) {
        "category_page"
    } else if any(&["product", "item", "sku"]) {
        "product_page"
    } else if any(&["profile", "user", "account"]) {
        "user_profile"
    } else if any(&["article", "post", "blog"]) {
        "article"
    } else if any(&["api", "service", "endpoint"]) {
        "api_endpoint"
    } else if any(&[".pdf", ".doc", ".xls", ".zip"]) {
        "document"
    } else {
        let depth = lower.matches('/').count() as i64 - 3;
        if depth <= 1 {
            "homepage_or_root"
        } else if text_len > 5000 {
            "article"
        } else if internal_len > 20 {
            "hub_page"
        } else {
            "content_page"
        }
    }
}

/// `_extract_features`, in dict order.
fn features(p: &PageContent) -> [(&'static str, i64); 9] {
    let url = p.get("url").as_str().unwrap_or_default();
    let internal = list_len(p.get("internal_links"));
    let external = list_len(p.get("external_links"));
    [
        ("url_depth", url.matches('/').count() as i64 - 3),
        ("url_length", url.chars().count() as i64),
        ("has_query_params", i64::from(url.contains('?'))),
        ("text_length", str_len(p.get("text_content"))),
        ("title_length", str_len(p.get("title"))),
        ("link_count", internal + external),
        ("internal_links_count", internal),
        // Python reads `page.images`, which PageContent never has, so it raised on any page. PageContent
        // stores no image data, so the count is 0 (see DECISIONS_FOR_REVIEW.md, "images").
        ("image_count", 0),
        ("has_meta_description", i64::from(truthy(p.get("meta_description")))),
    ]
}

/// `PredictivePageClassifier.predict_page_types`.
fn classify_pages(pages: &[PageContent]) -> Value {
    // dict keyed by URL: a repeated URL keeps its first position and the last value
    let mut predictions: IndexMap<String, &'static str> = IndexMap::new();
    let mut distribution: IndexMap<&'static str, i64> = IndexMap::new();
    for p in pages {
        let url = p.get("url").as_str().unwrap_or_default();
        let ptype = classify_type(url, str_len(p.get("text_content")), list_len(p.get("internal_links")));
        predictions.insert(url.to_string(), ptype);
        *distribution.entry(ptype).or_insert(0) += 1;
    }

    // Python: zip(pages, predictions.values()), so pages pair with the unique predictions
    let mut stats: IndexMap<&'static str, IndexMap<&'static str, Vec<i64>>> = IndexMap::new();
    for (p, ptype) in pages.iter().zip(predictions.values()) {
        for (name, value) in features(p) {
            stats.entry(ptype).or_default().entry(name).or_default().push(value);
        }
    }
    let mut averages = Map::new();
    for (ptype, feats) in &stats {
        let mut per_type = Map::new();
        for (name, values) in feats {
            per_type.insert((*name).to_string(), json!(mean_of(values)));
        }
        averages.insert((*ptype).to_string(), Value::Object(per_type));
    }

    let mut dist = Map::new();
    for (k, v) in &distribution {
        dist.insert((*k).to_string(), json!(v));
    }
    let mut preds = Map::new();
    for (url, ptype) in &predictions {
        preds.insert(url.clone(), json!(ptype));
    }
    json!({
        "total_classified": predictions.len(),
        "type_distribution": dist,
        "predictions": preds,
        "feature_averages": averages,
    })
}

/// `AdvancedAnalytics.analyze`: the analysis object, with the same keys Python writes.
///
/// Python bug, fixed here: `_extract_features` reads `page.images`, which the `PageContent`
/// dataclass does not have, so Python raises `AttributeError` for any non-empty page list.
/// The Rust port has no image data to count, so `image_count` is 0 (see `features`).
pub fn analyze(pages: &[PageContent], records: &[Record]) -> Result<Value> {
    let mut out = Map::new();
    if let Some(v) = discovery_timeline(records) {
        out.insert("discovery_timeline".into(), v);
    }
    if let Some(v) = crawl_timeline(records) {
        out.insert("crawl_timeline".into(), v);
    }
    out.insert("page_classification".into(), classify_pages(pages));
    Ok(Value::Object(out))
}

/// Writes `advanced_analytics.json` (indent 2, no trailing newline, as Python's `json.dump`).
pub fn run(pages: &[PageContent], records: &[Record], out_dir: &Path) -> Result<Value> {
    let analysis = analyze(pages, records)?;
    std::fs::create_dir_all(out_dir)?;
    std::fs::write(out_dir.join("advanced_analytics.json"), dumps_indent(&analysis, 2))?;
    Ok(analysis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_empty_pages_no_longer_raise_on_images() {
        // Regression: Python raised AttributeError('images') for any page; the port now analyses it.
        let page = PageContent::from_value(json!({
            "url": "https://example.edu/a/b", "final_url": "https://example.edu/a/b",
            "status_code": 200, "response_time_ms": 5, "redirect_chain": [],
            "title": "T", "text_content": "hello"
        }))
        .unwrap();
        let out = analyze(&[page], &[]).expect("analysis must not fail on a non-empty page list");
        let averages = &out["page_classification"]["feature_averages"];
        let first = averages.as_object().unwrap().values().next().unwrap();
        assert_eq!(first["image_count"], json!(0.0));
    }

    #[test]
    fn numpy_sum_matches_pairwise_order() {
        // [1, 2, ..., 9] is 45; the order only matters for inexact values
        let a: Vec<f64> = (1..=9).map(f64::from).collect();
        assert_eq!(np_sum(&a), 45.0);
    }

    #[test]
    fn trend_signs() {
        assert_eq!(trend(&[1, 2, 3, 4]), "increasing");
        assert_eq!(trend(&[4, 3, 2, 1]), "decreasing");
        assert_eq!(trend(&[1]), "insufficient data");
    }

    #[test]
    fn classify_heuristics() {
        assert_eq!(classify_type("https://x.com/category/a", 0, 0), "category_page");
        assert_eq!(classify_type("https://x.com/", 0, 0), "homepage_or_root");
        assert_eq!(classify_type("https://x.com/a/b/c", 6000, 0), "article");
        assert_eq!(classify_type("https://x.com/a/b/c", 10, 25), "hub_page");
        assert_eq!(classify_type("https://x.com/a/b/c", 10, 1), "content_page");
    }
}
