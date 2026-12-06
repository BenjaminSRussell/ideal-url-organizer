//! Port of `server/jobs.py`: crawl job lifecycle. A job is a detached `rust_sitemap crawl`
//! subprocess; its status is derived from disk (meta.json, log tail, process liveness) on every call.
//!
//! Deliberate differences from the Python original (see DECISIONS_FOR_REVIEW pending entries):
//! - `is_pid_alive` does not call `os.kill(pid, 0)`. On Windows CPython maps signal 0 to
//!   CTRL_C_EVENT, which interrupts the process group of `pid`, so the Python liveness probe can
//!   disturb a running crawl. The Rust version asks `tasklist` (Windows) or `kill -0` (Unix) instead.
//! - Liveness is injected (`&dyn Fn(u32) -> bool`) so tests never touch real processes.
use super::SidecarError;
use crate::pyfmt;
use crate::pyjson::dumps_indent;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Mutex, OnceLock},
};

/// Handles of crawls started by this process. Polling them reaps exited children.
pub type Procs = Mutex<HashMap<String, Child>>;

pub const CRAWL_FLAG_MAP: &[(&str, &str)] = &[
    ("start_url", "--start-url"),
    ("data_dir", "--data-dir"),
    ("preset", "--preset"),
    ("workers", "--workers"),
    ("user_agent", "--user-agent"),
    ("timeout", "--timeout"),
    ("ignore_robots", "--ignore-robots"),
    ("seeding_strategy", "--seeding-strategy"),
    ("enable_redis", "--enable-redis"),
    ("redis_url", "--redis-url"),
    ("lock_ttl", "--lock-ttl"),
    ("save_interval", "--save-interval"),
    ("max_urls", "--max-urls"),
    ("duration", "--duration"),
];

const LOG_TAIL_BYTES: u64 = 256 * 1024;

fn progress_block_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"PROGRESS REPORT \((?P<elapsed>\d+)s elapsed.*?\)\s*\n(?:=+\s*\n)?\s*URLs Processed: (?P<processed>\d+) \((?P<rate>[\d.]+)/sec\) \| Success: (?P<success>\d+) \| Failed: (?P<failed>\d+) \| Timeout: (?P<timeout>\d+)\s*\n\s*Success Rate: (?P<success_rate>[\d.]+)% \| Total Discovered: (?P<discovered>\d+)",
        )
        .expect("static regex")
    })
}

fn completion_summary_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"Crawl complete: discovered (?P<discovered>\d+), processed (?P<processed>\d+) \((?P<success>\d+) success, (?P<failed>\d+) failed, (?P<timeout>\d+) timeout, (?P<success_rate>[\d.]+)% success rate\), (?P<elapsed>\d+)s",
        )
        .expect("static regex")
    })
}

const COMPLETE_MARKER: &str = "GRACEFUL SHUTDOWN: Crawl Complete";

/// `build_argv`: the binary, `crawl`, then one flag per present, non-None parameter.
pub fn build_argv(binary: &Path, params: &Map<String, Value>) -> Vec<String> {
    let mut argv = vec![binary.to_string_lossy().into_owned(), "crawl".to_string()];
    for (key, flag) in CRAWL_FLAG_MAP {
        let Some(value) = params.get(*key) else { continue };
        match value {
            Value::Null => {}
            Value::Bool(true) => argv.push((*flag).to_string()),
            Value::Bool(false) => {}
            other => {
                argv.push((*flag).to_string());
                argv.push(pyfmt::py_str(other));
            }
        }
    }
    argv
}

/// `start_crawl`: validates, starts the subprocess, writes meta.json, returns the 12-hex job id.
pub fn start_crawl(
    repo: &Path,
    mut params: Map<String, Value>,
    jobs_dir: &Path,
    procs: &Procs,
) -> Result<String, SidecarError> {
    let start_url_ok = params.get("start_url").is_some_and(pyfmt::truthy);
    if !start_url_ok {
        return Err(SidecarError::Other("params['start_url'] is required".into()));
    }

    let binary = super::config::rust_sitemap_binary(repo)?;
    let job_id: String = uuid::Uuid::new_v4().simple().to_string().chars().take(12).collect();
    let job_dir = jobs_dir.join(&job_id);
    fs::create_dir_all(&job_dir)?;
    let log_path = job_dir.join("log.txt");

    // rust_sitemap defaults --data-dir to ./data, so each job gets its own directory.
    if !params.get("data_dir").is_some_and(pyfmt::truthy) {
        params.insert("data_dir".into(), json!(format!("./data/jobs/{job_id}")));
    }

    let argv = build_argv(&binary, &params);
    let log_fh = fs::File::create(&log_path)?;
    let log_err = log_fh.try_clone()?;
    let child = Command::new(&binary)
        .args(&argv[1..])
        .stdout(Stdio::from(log_fh))
        .stderr(Stdio::from(log_err))
        .stdin(Stdio::null())
        .current_dir(repo)
        .spawn()?;
    let pid = child.id();
    procs.lock().map_err(|_| SidecarError::Other("job table poisoned".into()))?.insert(job_id.clone(), child);

    let meta = json!({
        "id": job_id,
        "pid": pid,
        "argv": argv,
        "params": params,
        "started_at": utc_isoformat_now(),
        "log_path": log_path.to_string_lossy(),
    });
    fs::write(job_dir.join("meta.json"), dumps_indent(&meta, 2))?;
    Ok(job_id)
}

/// `datetime.now(timezone.utc).isoformat()`: microseconds are omitted when zero.
fn utc_isoformat_now() -> String {
    let now = chrono::Utc::now();
    if now.timestamp_subsec_micros() == 0 {
        now.format("%Y-%m-%dT%H:%M:%S+00:00").to_string()
    } else {
        now.format("%Y-%m-%dT%H:%M:%S%.6f+00:00").to_string()
    }
}

fn progress_fields(caps: &regex::Captures) -> Result<Map<String, Value>, SidecarError> {
    let int = |name: &str| -> Result<Value, SidecarError> {
        caps[name].parse::<i64>().map(|v| json!(v)).map_err(|e| SidecarError::Other(e.to_string()))
    };
    let float = |name: &str| -> Result<f64, SidecarError> {
        caps[name].parse::<f64>().map_err(|e| SidecarError::Other(e.to_string()))
    };
    let mut m = Map::new();
    m.insert("elapsed_secs".into(), int("elapsed")?);
    m.insert("processed".into(), int("processed")?);
    m.insert("rate_per_sec".into(), json!(float("rate")?));
    m.insert("success".into(), int("success")?);
    m.insert("failed".into(), int("failed")?);
    m.insert("timeout".into(), int("timeout")?);
    m.insert("success_rate_pct".into(), json!(float("success_rate")?));
    m.insert("discovered".into(), int("discovered")?);
    Ok(m)
}

/// `parse_latest_progress`: the last PROGRESS REPORT block, or None.
pub fn parse_latest_progress(log_text: &str) -> Option<Value> {
    let caps = progress_block_re().captures_iter(log_text).last()?;
    progress_fields(&caps).ok().map(Value::Object)
}

/// `parse_completion_summary`: the "Crawl complete" line, or None.
pub fn parse_completion_summary(log_text: &str) -> Option<Value> {
    let caps = completion_summary_re().captures(log_text)?;
    let elapsed: i64 = caps["elapsed"].parse().ok()?;
    let processed: i64 = caps["processed"].parse().ok()?;
    let rate = if elapsed > 0 { processed as f64 / elapsed as f64 } else { 0.0 };
    let mut m = Map::new();
    m.insert("elapsed_secs".into(), json!(elapsed));
    m.insert("processed".into(), json!(processed));
    m.insert("rate_per_sec".into(), json!(rate));
    m.insert("success".into(), json!(caps["success"].parse::<i64>().ok()?));
    m.insert("failed".into(), json!(caps["failed"].parse::<i64>().ok()?));
    m.insert("timeout".into(), json!(caps["timeout"].parse::<i64>().ok()?));
    m.insert("success_rate_pct".into(), json!(caps["success_rate"].parse::<f64>().ok()?));
    m.insert("discovered".into(), json!(caps["discovered"].parse::<i64>().ok()?));
    Some(Value::Object(m))
}

/// `_read_log_tail`: the last 256 KiB of the log, decoded as UTF-8 with replacement.
fn read_log_tail(log_path: &Path) -> String {
    let Ok(mut f) = fs::File::open(log_path) else {
        return String::new();
    };
    let size = f.metadata().map(|m| m.len()).unwrap_or(0);
    if size > LOG_TAIL_BYTES && f.seek(SeekFrom::Start(size - LOG_TAIL_BYTES)).is_err() {
        return String::new();
    }
    let mut data = Vec::new();
    let _ = f.read_to_end(&mut data);
    String::from_utf8_lossy(&data).into_owned()
}

/// `get_job_status`: state is "completed", "running" or "failed", derived from disk each time.
pub fn get_job_status(
    job_id: &str,
    jobs_dir: &Path,
    procs: &Procs,
    liveness: &dyn Fn(u32) -> bool,
) -> Result<Value, SidecarError> {
    let meta_path = jobs_dir.join(job_id).join("meta.json");
    if !meta_path.exists() {
        return Err(SidecarError::FileNotFound(format!("No job found with id {job_id}")));
    }
    let meta: Value =
        serde_json::from_str(&fs::read_to_string(&meta_path)?).map_err(|e| SidecarError::Other(e.to_string()))?;
    let log_path =
        meta.get("log_path").and_then(Value::as_str).ok_or_else(|| SidecarError::Other("KeyError: log_path".into()))?;
    let log_text = read_log_tail(Path::new(log_path));

    let progress = parse_completion_summary(&log_text).or_else(|| parse_latest_progress(&log_text));
    let completed = log_text.contains(COMPLETE_MARKER);
    let pid = meta
        .get("pid")
        .and_then(Value::as_u64)
        .and_then(|p| u32::try_from(p).ok())
        .ok_or_else(|| SidecarError::Other("bad pid in meta.json".into()))?;
    let dead = is_job_process_dead(job_id, pid, procs, liveness);

    let state = if completed {
        "completed"
    } else if !dead {
        "running"
    } else {
        "failed"
    };

    let mut status = Map::new();
    status.insert("id".into(), json!(job_id));
    status.insert("state".into(), json!(state));
    status.insert("started_at".into(), meta.get("started_at").cloned().unwrap_or(Value::Null));
    status.insert("params".into(), meta.get("params").cloned().unwrap_or(Value::Null));
    status.insert("progress".into(), progress.unwrap_or(Value::Null));
    if state == "failed" {
        let lines: Vec<&str> = log_text.lines().collect();
        let tail = lines[lines.len().saturating_sub(40)..].join("\n");
        status.insert("stderr_tail".into(), json!(tail));
    }
    Ok(Value::Object(status))
}

/// Our own Child handle first (which also reaps zombies); liveness only for jobs without one.
fn is_job_process_dead(job_id: &str, pid: u32, procs: &Procs, liveness: &dyn Fn(u32) -> bool) -> bool {
    if let Ok(mut table) = procs.lock()
        && let Some(child) = table.get_mut(job_id)
    {
        return matches!(child.try_wait(), Ok(Some(_)));
    }
    !liveness(pid)
}

/// `list_jobs`: every job directory that has a meta.json, sorted by id.
pub fn list_jobs(jobs_dir: &Path, procs: &Procs, liveness: &dyn Fn(u32) -> bool) -> Result<Vec<Value>, SidecarError> {
    if !jobs_dir.exists() {
        return Ok(Vec::new());
    }
    let mut ids: Vec<String> = fs::read_dir(jobs_dir)?
        .filter_map(Result::ok)
        .filter(|e| e.path().join("meta.json").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    ids.sort();
    ids.iter().map(|id| get_job_status(id, jobs_dir, procs, liveness)).collect()
}

/// Real liveness probe. Windows uses `tasklist` (CSV, PID is the second column); Unix uses `kill -0`.
pub fn is_pid_alive(pid: u32) -> bool {
    if cfg!(windows) {
        let filter = format!("PID eq {pid}");
        let Ok(out) = Command::new("tasklist").args(["/FI", &filter, "/FO", "CSV", "/NH"]).output() else {
            return false;
        };
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.lines()
            .any(|line| line.split(',').nth(1).map(|f| f.trim().trim_matches('"') == pid.to_string()).unwrap_or(false))
    } else {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .output()
            .map(|o| o.status.success() || String::from_utf8_lossy(&o.stderr).contains("Operation not permitted"))
            .unwrap_or(false)
    }
}

/// Python `Path / "a" / "b"` semantics for a user-supplied relative or absolute data dir.
pub fn join_data_dir(repo: &Path, data_dir: &str) -> PathBuf {
    let rel: PathBuf = Path::new(data_dir).components().filter(|c| !matches!(c, Component::CurDir)).collect();
    repo.join(rel)
}
