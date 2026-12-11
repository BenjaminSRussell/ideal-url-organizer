//! Port of `src/results/runner.py` (`main.py --run-db`): write a fixture JSONL from a URL list, run the
//! organizers over it and record every label assignment in the SQLite results DB.
use crate::organizers::{Ctx, RUNNER_METHODS, find_method, label_groups};
use crate::pyjson::{dumps, dumps_indent};
use crate::records::{Record, load, py_strip};
use crate::results_db::ResultsDb;
use anyhow::{Result, bail};
use serde_json::{Map, Value, json};
use std::{fs, path::Path};

/// `_load_urls`: stripped lines, skipping blanks and `#` comments.
pub fn load_urls(path: &Path) -> Result<Vec<String>> {
    let text = fs::read_to_string(path)?;
    Ok(text.lines().map(py_strip).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_string).collect())
}

/// `_write_fixture_jsonl`: one record per URL, `depth = i % 3`, `discovered_at = queued_at = i`.
pub fn write_fixture(urls: &[String], path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut text = String::new();
    for (i, u) in urls.iter().enumerate() {
        let row = json!({
            "schema_version": 1,
            "url": u,
            "url_normalized": u,
            "depth": i % 3,
            "parent_url": "",
            "fragments": [],
            "discovered_at": i,
            "queued_at": i,
        });
        text.push_str(&dumps(&row));
        text.push('\n');
    }
    fs::write(path, text)?;
    Ok(())
}

/// Python `KeyError(method_id)` message as `str(exc)` shows it (the repr of the key).
fn unknown_method(method_id: &str) -> anyhow::Error {
    anyhow::anyhow!("'{method_id}'")
}

/// `run_methods`: returns the summary dict that the Python runner prints as JSON.
/// `export_fs` keeps the per-method outputs under `<root>/data/results/methods`, otherwise under
/// `<root>/data/tmp/methods`. The fixture JSONL goes to the system temp dir and is removed afterwards.
pub fn run_methods(
    urls: &[String],
    method_ids: &[String],
    db_path: &Path,
    root: &Path,
    export_fs: bool,
) -> Result<Value> {
    let db = ResultsDb::open(db_path)?;
    let run_id = uuid::Uuid::new_v4().simple().to_string()[..12].to_string();
    db.start_run(&run_id, method_ids)?;

    let fixture = std::env::temp_dir().join(format!("run_{run_id}.jsonl"));
    write_fixture(urls, &fixture)?;
    let records: Vec<Record> = load(&fixture)?;
    let _ = fs::remove_file(&fixture);

    let ctx = Ctx { config: root.join("config").join("global.yaml") };
    let mut results: Map<String, Value> = Map::new();
    for mid in method_ids {
        match run_one(&db, &ctx, root, export_fs, mid, &records, &run_id) {
            Ok(()) => {
                results.insert(mid.clone(), json!("success"));
            }
            Err(e) => {
                results.insert(mid.clone(), json!(format!("error:{e}")));
                let payload = json!({"error": e.to_string()});
                for u in urls {
                    db.add_assignment(mid, u, Some("error"), Some(&payload), Some(&run_id), None)?;
                }
            }
        }
    }

    let all_ok = results.values().all(|v| v == "success");
    let status = if all_ok { "ok" } else { "partial" };
    db.finish_run(&run_id, status)?;
    let n = db.count_assignments()?;
    Ok(json!({
        "run_id": run_id,
        "results": results,
        "assignments": n,
        "db": db_path.to_string_lossy(),
    }))
}

/// One method: organize and save, then one assignment row per (label, record).
fn run_one(
    db: &ResultsDb,
    ctx: &Ctx,
    root: &Path,
    export_fs: bool,
    mid: &str,
    records: &[Record],
    run_id: &str,
) -> Result<()> {
    if !RUNNER_METHODS.contains(&mid) {
        return Err(unknown_method(mid));
    }
    let Some(method) = find_method(mid) else {
        return Err(unknown_method(mid));
    };
    let base = if export_fs { root.join("data").join("results") } else { root.join("data").join("tmp") };
    method.organize(ctx, records, &base.join("methods").join(mid))?;
    let Some(groups) = label_groups(mid, records)? else {
        bail!("no label groups for {mid}");
    };
    for (label, idx) in groups {
        let payload = json!({"label": &label});
        for i in idx {
            let rec = &records[i];
            let norm = rec.fields.get("url_normalized").and_then(Value::as_str);
            db.add_assignment(mid, &rec.url, Some(label.as_str()), Some(&payload), Some(run_id), norm)?;
        }
    }
    Ok(())
}

/// The `--run-db` CLI body. Returns the process exit code (0 if any method succeeded).
pub fn run_db_cli(
    urls_file: &Path,
    run_methods_arg: &str,
    results_db: &Path,
    limit_methods: usize,
    root: &Path,
    export_fs: bool,
) -> Result<i32> {
    let urls = load_urls(urls_file)?;
    if urls.is_empty() {
        eprintln!("no URLs");
        return Ok(1);
    }
    let mut method_ids: Vec<String> = if run_methods_arg.trim() == "all" {
        RUNNER_METHODS.iter().map(|m| m.to_string()).collect()
    } else {
        run_methods_arg.split(',').map(str::trim).filter(|m| !m.is_empty()).map(str::to_string).collect()
    };
    if limit_methods > 0 {
        method_ids.truncate(limit_methods);
    }
    let summary = run_methods(&urls, &method_ids, results_db, root, export_fs)?;
    println!("{}", dumps_indent(&summary, 2));
    let any_ok = summary["results"].as_object().is_some_and(|m| m.values().any(|v| v == "success"));
    Ok(if any_ok { 0 } else { 1 })
}
