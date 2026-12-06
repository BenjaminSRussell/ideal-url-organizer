//! Port of `src/eval/harness.py` (`--evaluate`): label accuracy of methods 01, 07 and 08 against a golden
//! JSONL file, written to SQLite (`eval_metrics`, `eval_disagreements`), an HTML explorer and optional JSON.
use crate::organizers::{Ctx, LabelGroups, find_method, label_groups};
use crate::pyfmt::py_str;
use crate::pyjson::{dumps_indent, float_repr};
use crate::records::Record;
use anyhow::{Context, Result, bail};
use indexmap::IndexMap;
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub const PRIMARY_METHOD: &str = "method_01_by_domain";
pub const PRIMARY_MIN_ACCURACY: f64 = 0.99;
/// `METHOD_CLASSES` in the harness, in its dict order.
pub const METHOD_IDS: [&str; 3] = ["method_01_by_domain", "method_07_by_tld", "method_08_by_protocol"];

#[derive(Debug)]
pub struct Disagreement {
    pub url: String,
    pub expected: String,
    pub predicted: String,
}

#[derive(Debug)]
pub struct Metrics {
    pub method: String,
    pub n: usize,
    pub correct: usize,
    pub accuracy: f64,
    pub disagreements: Vec<Disagreement>,
}

#[derive(Debug)]
pub struct Report {
    pub generated_at: String,
    pub golden: String,
    pub metrics: Vec<Metrics>,
    /// url -> (method -> predicted label), for every URL in the golden file.
    pub per_url: IndexMap<String, IndexMap<String, String>>,
    /// URLs whose predicted labels differ across methods.
    pub cross: Vec<(String, IndexMap<String, String>)>,
}

/// `load_golden`: one JSON object per non-blank line.
pub fn load_golden(path: &Path) -> Result<Vec<Value>> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let mut rows = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        rows.push(serde_json::from_str(line)?);
    }
    Ok(rows)
}

/// `_labels_for`: organize every URL with one method and invert to url -> label (last label wins).
fn labels_for(method: &str, urls: &[String]) -> Result<IndexMap<String, String>> {
    let Some(m) = find_method(method) else {
        bail!("unknown method: {method}");
    };
    let mut records = Vec::with_capacity(urls.len());
    for u in urls {
        let row = json!({
            "schema_version": 1, "url": u, "url_normalized": u, "depth": 0, "parent_url": "",
            "fragments": [], "discovered_at": 0, "queued_at": 0,
        });
        records.push(Record::from_value(row)?);
    }
    let tmp = std::env::temp_dir().join(format!("eval_{method}_{}", uuid::Uuid::new_v4().simple()));
    let ctx = Ctx { config: PathBuf::new() };
    let result = (|| -> Result<IndexMap<String, String>> {
        m.organize(&ctx, &records, &tmp)?;
        let groups: LabelGroups = label_groups(method, &records)?.unwrap_or_default();
        let mut inv = IndexMap::new();
        for (label, idx) in groups {
            for i in idx {
                inv.insert(records[i].url.clone(), label.clone());
            }
        }
        Ok(inv)
    })();
    let _ = fs::remove_dir_all(&tmp);
    result
}

/// `evaluate_methods`. `methods` of `None` means every harness method.
pub fn evaluate_methods(golden: &Path, methods: Option<&[String]>) -> Result<Report> {
    let rows = load_golden(golden)?;
    let urls: Vec<String> = rows
        .iter()
        .map(|r| r.get("url").and_then(Value::as_str).map(str::to_string).context("golden row without a url"))
        .collect::<Result<_>>()?;
    let methods: Vec<String> = match methods {
        Some(m) if !m.is_empty() => m.to_vec(),
        _ => METHOD_IDS.iter().map(|m| m.to_string()).collect(),
    };
    let mut metrics = Vec::new();
    let mut per_url: IndexMap<String, IndexMap<String, String>> =
        urls.iter().map(|u| (u.clone(), IndexMap::new())).collect();

    for method in &methods {
        if !METHOD_IDS.contains(&method.as_str()) {
            bail!("unknown method: {method}");
        }
        let predicted = labels_for(method, &urls)?;
        let mut correct = 0;
        let mut disagreements = Vec::new();
        let mut n = 0;
        for row in &rows {
            let url = row.get("url").and_then(Value::as_str).unwrap_or_default();
            let Some(expected) = row.get("expected").filter(|v| crate::pyfmt::truthy(v)).and_then(Value::as_object)
            else {
                continue;
            };
            let Some(exp_value) = expected.get(method) else {
                continue;
            };
            n += 1;
            let exp = py_str(exp_value);
            let pred = predicted.get(url).cloned().unwrap_or_default();
            per_url.entry(url.to_string()).or_default().insert(method.clone(), pred.clone());
            if pred == exp {
                correct += 1;
            } else {
                disagreements.push(Disagreement { url: url.to_string(), expected: exp, predicted: pred });
            }
        }
        let accuracy = if n > 0 { correct as f64 / n as f64 } else { 0.0 };
        metrics.push(Metrics { method: method.clone(), n, correct, accuracy, disagreements });
    }

    let cross = per_url
        .iter()
        .filter(|(_, labels)| {
            let mut distinct: Vec<&String> = labels.values().collect();
            distinct.sort();
            distinct.dedup();
            distinct.len() > 1
        })
        .map(|(u, labels)| (u.clone(), labels.clone()))
        .collect();

    Ok(Report { generated_at: generated_now(), golden: golden.to_string_lossy().into_owned(), metrics, per_url, cross })
}

/// `datetime.now(timezone.utc).isoformat()`.
fn generated_now() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.6f+00:00").to_string()
}

/// Python text-mode write: CRLF on Windows.
fn write_text(path: &Path, text: &str) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let out = if cfg!(windows) { text.replace('\n', "\r\n") } else { text.to_string() };
    fs::write(path, out)?;
    Ok(())
}

/// `write_sqlite`: both tables are appended to, as the Python version does.
pub fn write_sqlite(report: &Report, db_path: &Path) -> Result<()> {
    if let Some(parent) = db_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let conn = Connection::open(db_path)?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS eval_metrics (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            generated_at TEXT,
            method TEXT,
            n INTEGER,
            correct INTEGER,
            accuracy REAL
        );
        CREATE TABLE IF NOT EXISTS eval_disagreements (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            generated_at TEXT,
            method TEXT,
            url TEXT,
            expected TEXT,
            predicted TEXT
        );",
    )?;
    let ts = &report.generated_at;
    for m in &report.metrics {
        conn.execute(
            "INSERT INTO eval_metrics (generated_at, method, n, correct, accuracy) VALUES (?1,?2,?3,?4,?5)",
            params![ts, m.method, m.n as i64, m.correct as i64, m.accuracy],
        )?;
        for d in &m.disagreements {
            conn.execute(
                "INSERT INTO eval_disagreements (generated_at, method, url, expected, predicted) VALUES (?1,?2,?3,?4,?5)",
                params![ts, m.method, d.url, d.expected, d.predicted],
            )?;
        }
    }
    Ok(())
}

const HTML_TEMPLATE: &str = r#"<!DOCTYPE html>
<html><head><meta charset="utf-8"/><title>Method disagreement explorer</title>
<style>
body{font-family:system-ui,sans-serif;margin:1.5rem;background:#0b0f14;color:#e7ecf3}
table{border-collapse:collapse;width:100%;margin:1rem 0}
th,td{border:1px solid #2a3340;padding:.4rem .6rem;text-align:left;font-size:13px}
th{background:#151b24}
code{color:#9ecbff}
h1,h2{font-weight:600}
</style></head><body>
<h1>Method eval + disagreement explorer</h1>
<p>Generated @@GENERATED@@</p>
<h2>Metrics</h2>
<table><tr><th>method</th><th>correct</th><th>accuracy</th></tr>@@METRICS@@</table>
<h2>Per-URL labels</h2>
<table><tr><th>url</th>@@HEADER@@</tr>@@ROWS@@</table>
</body></html>"#;

/// `write_disagreement_html`: the explorer page for the three harness methods.
pub fn write_disagreement_html(report: &Report, out: &Path) -> Result<()> {
    let rows: String = report
        .per_url
        .iter()
        .map(|(url, labels)| {
            let cells: String = METHOD_IDS
                .iter()
                .map(|m| format!("<td><code>{}</code></td>", labels.get(*m).map(String::as_str).unwrap_or("")))
                .collect();
            format!("<tr><td><code>{url}</code></td>{cells}</tr>")
        })
        .collect();
    let header: String = METHOD_IDS.iter().map(|m| format!("<th>{m}</th>")).collect();
    let metrics_rows: String = report
        .metrics
        .iter()
        .map(|m| format!("<tr><td>{}</td><td>{}/{}</td><td>{:.3}</td></tr>", m.method, m.correct, m.n, m.accuracy))
        .collect();
    let html = HTML_TEMPLATE
        .replace("@@GENERATED@@", &report.generated_at)
        .replace("@@METRICS@@", &metrics_rows)
        .replace("@@HEADER@@", &header)
        .replace("@@ROWS@@", &rows);
    write_text(out, &html)
}

/// `report` as the Python dict, serialised by `json.dumps(report, indent=2)`.
pub fn report_json(report: &Report) -> Value {
    let metrics: Vec<Value> = report
        .metrics
        .iter()
        .map(|m| {
            let dis: Vec<Value> = m
                .disagreements
                .iter()
                .map(|d| json!({"url": d.url, "expected": d.expected, "predicted": d.predicted}))
                .collect();
            json!({"method": m.method, "n": m.n, "correct": m.correct, "accuracy": m.accuracy, "disagreements": dis})
        })
        .collect();
    let per_url: serde_json::Map<String, Value> = report
        .per_url
        .iter()
        .map(|(u, labels)| (u.clone(), Value::Object(labels.iter().map(|(k, v)| (k.clone(), json!(v))).collect())))
        .collect();
    let cross: Vec<Value> = report
        .cross
        .iter()
        .map(|(u, labels)| {
            json!({"url": u, "labels": Value::Object(labels.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<serde_json::Map<_, _>>())})
        })
        .collect();
    json!({
        "generated_at": report.generated_at,
        "golden": report.golden,
        "metrics": metrics,
        "per_url": per_url,
        "cross_method_disagreements": cross,
    })
}

/// `main(argv)` of the harness, after argument parsing. Returns the exit code.
pub struct EvalOptions<'a> {
    pub golden: &'a Path,
    /// Empty means all harness methods (`--method all` also selects them).
    pub methods: &'a [String],
    pub db: &'a Path,
    pub html: &'a Path,
    pub json_out: Option<&'a Path>,
    pub fail_under: f64,
}

pub fn run_eval(opts: &EvalOptions) -> Result<i32> {
    let methods: Option<Vec<String>> = if opts.methods.is_empty() || opts.methods.iter().any(|m| m == "all") {
        None
    } else {
        Some(opts.methods.to_vec())
    };
    if let Some(bad) = methods.iter().flatten().find(|m| !METHOD_IDS.contains(&m.as_str())) {
        eprintln!("unknown method: {bad}");
        return Ok(1);
    }
    let report = evaluate_methods(opts.golden, methods.as_deref())?;
    write_sqlite(&report, opts.db)?;
    write_disagreement_html(&report, opts.html)?;
    if let Some(out) = opts.json_out {
        write_text(out, &dumps_indent(&report_json(&report), 2))?;
    }
    println!("method\tcorrect\tn\taccuracy");
    for m in &report.metrics {
        println!("{}\t{}\t{}\t{:.4}", m.method, m.correct, m.n, m.accuracy);
    }
    println!("wrote {}", opts.db.display());
    println!("wrote {}", opts.html.display());
    let primary = report.metrics.iter().find(|m| m.method == PRIMARY_METHOD);
    if let Some(p) = primary.filter(|p| p.accuracy < opts.fail_under) {
        println!("PRIMARY REGRESSION: {PRIMARY_METHOD} accuracy {:.4} < {}", p.accuracy, float_repr(opts.fail_under));
        return Ok(1);
    }
    Ok(0)
}
