//! Port of `server/app.py` (the FastAPI sidecar) to axum 0.8. Same routes, status codes and
//! `{"detail": ...}` error bodies as the Python app. Listens on 127.0.0.1 by default.
//!
//! Known differences (logged in DECISIONS_FOR_REVIEW pending entries):
//! - Request-body validation errors return 422 with a single `detail` string, not FastAPI's
//!   list-of-errors structure.
//! - Unknown routes return FastAPI's `{"detail": "Not Found"}`; wrong methods return axum's empty 405.
//! - The import step runs `python scripts/import_rust_sitemapper.py` (FastAPI uses sys.executable).
//! - Job status is computed with the Rust liveness probe (see jobs.rs).
pub mod aggregator;
pub mod config;
pub mod jobs;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use jobs::Procs;
use serde_json::{Map, Value, json};
use std::{
    path::{Path as FsPath, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
};

/// Python exceptions the handlers distinguish: FileNotFoundError versus everything else.
#[derive(Debug)]
pub enum SidecarError {
    FileNotFound(String),
    Other(String),
}

impl std::fmt::Display for SidecarError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SidecarError::FileNotFound(m) | SidecarError::Other(m) => f.write_str(m),
        }
    }
}

impl From<std::io::Error> for SidecarError {
    fn from(e: std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::NotFound {
            SidecarError::FileNotFound(e.to_string())
        } else {
            SidecarError::Other(e.to_string())
        }
    }
}

/// Shared state. `liveness` is injectable so tests never probe real processes.
#[derive(Clone)]
pub struct AppState {
    pub results_dir: PathBuf,
    pub jobs_dir: PathBuf,
    pub config_path: PathBuf,
    pub repo_root: PathBuf,
    pub procs: Arc<Procs>,
    pub liveness: Arc<dyn Fn(u32) -> bool + Send + Sync>,
}

impl AppState {
    pub fn new(results_dir: PathBuf, jobs_dir: PathBuf, config_path: PathBuf, repo_root: PathBuf) -> AppState {
        AppState {
            results_dir,
            jobs_dir,
            config_path,
            repo_root,
            procs: Arc::new(Mutex::new(Default::default())),
            liveness: Arc::new(jobs::is_pid_alive),
        }
    }
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/overview", get(overview))
        .route("/sites", get(sites))
        .route("/sites/{name}", get(site_detail))
        .route("/crawls", get(list_crawls).post(create_crawl))
        .route("/crawls/{job_id}", get(crawl_status))
        .route("/crawls/{job_id}/import", post(import_crawl))
        .layer(middleware::from_fn(refuse_cross_origin_writes))
        .fallback(not_found)
        .with_state(state)
}

fn detail(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "detail": msg.into() }))).into_response()
}

/// Starlette's plain 500 for unhandled exceptions.
fn internal() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

/// `get_config` dependency: FileNotFoundError goes through the app's JSON handler (500 + detail).
fn load_cfg(st: &AppState) -> Result<config::ServerConfig, Response> {
    match config::load_config(&st.config_path) {
        Ok(c) => Ok(c),
        Err(SidecarError::FileNotFound(m)) => Err(detail(StatusCode::INTERNAL_SERVER_ERROR, m)),
        Err(SidecarError::Other(_)) => Err(internal()),
    }
}

async fn not_found() -> Response {
    detail(StatusCode::NOT_FOUND, "Not Found")
}

async fn health() -> Response {
    Json(json!({ "status": "ok" })).into_response()
}

async fn overview(State(st): State<AppState>) -> Response {
    match aggregator::aggregate_all(&st.results_dir) {
        Ok(v) => Json(v).into_response(),
        Err(_) => internal(),
    }
}

async fn sites(State(st): State<AppState>) -> Response {
    match aggregator::aggregate_all(&st.results_dir) {
        Ok(v) => Json(v["sites"].clone()).into_response(),
        Err(_) => internal(),
    }
}

async fn site_detail(State(st): State<AppState>, Path(name): Path<String>) -> Response {
    let site_dir = st.results_dir.join(&name);
    if !site_dir.exists() {
        return detail(StatusCode::NOT_FOUND, format!("No site named {name}"));
    }
    match aggregator::aggregate_site(&site_dir) {
        Ok(v) => Json(v).into_response(),
        Err(_) => internal(),
    }
}

/// `CrawlRequest` (pydantic): `start_url` is required; the other fields are optional and typed.
const CRAWL_FIELDS: &[(&str, FieldKind)] = &[
    ("start_url", FieldKind::Str),
    ("data_dir", FieldKind::Str),
    ("preset", FieldKind::Str),
    ("workers", FieldKind::Int),
    ("user_agent", FieldKind::Str),
    ("timeout", FieldKind::Int),
    ("ignore_robots", FieldKind::Bool),
    ("seeding_strategy", FieldKind::Str),
    ("enable_redis", FieldKind::Bool),
    ("redis_url", FieldKind::Str),
    ("lock_ttl", FieldKind::Int),
    ("save_interval", FieldKind::Int),
    ("max_urls", FieldKind::Int),
    ("duration", FieldKind::Int),
];

#[derive(Clone, Copy)]
enum FieldKind {
    Str,
    Int,
    Bool,
}

/// Validates a crawl request and returns `model_dump(exclude_none=True)` in field order.
pub fn parse_crawl_request(body: &Value) -> Result<Map<String, Value>, String> {
    let obj = body.as_object().ok_or("request body must be a JSON object")?;
    let mut out = Map::new();
    for (name, kind) in CRAWL_FIELDS {
        let v = match obj.get(*name) {
            None | Some(Value::Null) => {
                if *name == "start_url" {
                    return Err("start_url: field required".into());
                }
                continue;
            }
            Some(v) => v,
        };
        let ok = match kind {
            FieldKind::Str => v.is_string(),
            FieldKind::Int => v.as_i64().is_some() || v.as_u64().is_some(),
            FieldKind::Bool => v.is_boolean(),
        };
        if !ok {
            return Err(format!("{name}: invalid value"));
        }
        out.insert((*name).to_string(), v.clone());
    }
    Ok(out)
}

/// True when the host (with or without a port, `[::1]` included) is a loopback name.
fn host_is_loopback(host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    matches!(name.to_ascii_lowercase().as_str(), "localhost" | "127.0.0.1" | "::1")
}

/// Refuses cross-site and DNS-rebinding requests. A `Host` that is not a loopback name fails
/// (rebinding), and an `Origin` must name the same authority as `Host` (cross-origin). Requests
/// with neither header, as from a non-browser client, pass.
fn origin_is_allowed(headers: &HeaderMap) -> bool {
    let host = match headers.get(header::HOST) {
        Some(v) => match v.to_str() {
            Ok(h) => Some(h),
            Err(_) => return false,
        },
        None => None,
    };
    if let Some(h) = host
        && !host_is_loopback(h)
    {
        return false;
    }
    match headers.get(header::ORIGIN) {
        None => true,
        Some(origin) => {
            let Ok(origin) = origin.to_str() else { return false };
            let authority = origin.split("://").nth(1).unwrap_or("").trim_end_matches('/');
            matches!(host, Some(h) if h.eq_ignore_ascii_case(authority))
        }
    }
}

/// The request body must be declared JSON, so a plain form or `text/plain` post cannot start a crawl.
fn is_json_content_type(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("application/json"))
}

/// `data_dir` stays under the sitemapper repo: relative, with no `..`, root or drive prefix.
fn data_dir_is_confined(data_dir: &str) -> bool {
    FsPath::new(data_dir)
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir))
}

/// `redis_url` must point at a loopback Redis, so a crawl cannot reach an arbitrary host.
fn redis_url_is_loopback(url: &str) -> bool {
    let rest = url.strip_prefix("redis://").or_else(|| url.strip_prefix("rediss://"));
    match rest {
        Some(rest) => {
            let authority = rest.split('/').next().unwrap_or("");
            host_is_loopback(authority.rsplit('@').next().unwrap_or(""))
        }
        None => false,
    }
}

/// Every state-changing method (anything but GET, HEAD or OPTIONS) must pass the origin check,
/// whichever route it reaches, so a new write route cannot skip the guard.
async fn refuse_cross_origin_writes(req: Request, next: Next) -> Response {
    let safe = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if !safe && !origin_is_allowed(req.headers()) {
        return detail(StatusCode::FORBIDDEN, "cross-origin requests are refused");
    }
    next.run(req).await
}

async fn create_crawl(State(st): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    if !is_json_content_type(&headers) {
        return detail(StatusCode::UNSUPPORTED_MEDIA_TYPE, "Content-Type must be application/json");
    }
    let cfg = match load_cfg(&st) {
        Ok(c) => c,
        Err(r) => return r,
    };
    let value: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => return detail(StatusCode::UNPROCESSABLE_ENTITY, e.to_string()),
    };
    let params = match parse_crawl_request(&value) {
        Ok(p) => p,
        Err(m) => return detail(StatusCode::UNPROCESSABLE_ENTITY, m),
    };
    if let Some(d) = params.get("data_dir").and_then(Value::as_str).filter(|d| !d.is_empty())
        && !data_dir_is_confined(d)
    {
        return detail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "data_dir: must be a relative path inside the sitemapper repo",
        );
    }
    if let Some(u) = params.get("redis_url").and_then(Value::as_str).filter(|u| !u.is_empty())
        && !redis_url_is_loopback(u)
    {
        return detail(StatusCode::UNPROCESSABLE_ENTITY, "redis_url: must be a redis:// URL on localhost");
    }
    match jobs::start_crawl(&cfg.rust_sitemapper_repo, params, &st.jobs_dir, &st.procs) {
        Ok(id) => Json(json!({ "id": id })).into_response(),
        Err(SidecarError::FileNotFound(m)) => detail(StatusCode::BAD_REQUEST, m),
        Err(SidecarError::Other(_)) => internal(),
    }
}

async fn list_crawls(State(st): State<AppState>) -> Response {
    match jobs::list_jobs(&st.jobs_dir, &st.procs, &*st.liveness) {
        Ok(v) => Json(v).into_response(),
        Err(_) => internal(),
    }
}

async fn crawl_status(State(st): State<AppState>, Path(job_id): Path<String>) -> Response {
    match jobs::get_job_status(&job_id, &st.jobs_dir, &st.procs, &*st.liveness) {
        Ok(v) => Json(v).into_response(),
        Err(SidecarError::FileNotFound(m)) => detail(StatusCode::NOT_FOUND, m),
        Err(SidecarError::Other(_)) => internal(),
    }
}

/// Python `s[-n:]` by characters.
fn last_chars(s: &str, n: usize) -> String {
    let count = s.chars().count();
    s.chars().skip(count.saturating_sub(n)).collect()
}

/// `Path(data_dir)` components with `.` dropped, so messages read the way pathlib prints them.
fn data_dir_path(repo: &FsPath, data_dir: &str) -> PathBuf {
    jobs::join_data_dir(repo, data_dir)
}

async fn import_crawl(State(st): State<AppState>, headers: HeaderMap, Path(job_id): Path<String>) -> Response {
    if !is_json_content_type(&headers) {
        return detail(StatusCode::UNSUPPORTED_MEDIA_TYPE, "Content-Type must be application/json");
    }
    let cfg = match load_cfg(&st) {
        Ok(c) => c,
        Err(r) => return r,
    };
    let status = match jobs::get_job_status(&job_id, &st.jobs_dir, &st.procs, &*st.liveness) {
        Ok(v) => v,
        Err(SidecarError::FileNotFound(m)) => return detail(StatusCode::NOT_FOUND, m),
        Err(SidecarError::Other(_)) => return internal(),
    };
    let state = status["state"].as_str().unwrap_or_default().to_string();
    if state != "completed" {
        return detail(StatusCode::CONFLICT, format!("Job {job_id} is not completed (state={state})"));
    }
    let data_dir_param = status["params"]
        .get("data_dir")
        .filter(|v| crate::pyfmt::truthy(v))
        .and_then(Value::as_str)
        .unwrap_or("./data")
        .to_string();
    let sitemap_path = data_dir_path(&cfg.rust_sitemapper_repo, &data_dir_param).join("sitemap.jsonl");
    if !sitemap_path.exists() {
        return detail(StatusCode::NOT_FOUND, format!("No sitemap.jsonl found at {}", sitemap_path.display()));
    }

    let output = Command::new("python")
        .arg("scripts/import_rust_sitemapper.py")
        .arg(&sitemap_path)
        .current_dir(&st.repo_root)
        .output();
    match output {
        Ok(out) if out.status.success() => Json(json!({
            "ok": true,
            "output": last_chars(&String::from_utf8_lossy(&out.stdout), 2000),
        }))
        .into_response(),
        Ok(out) => detail(StatusCode::INTERNAL_SERVER_ERROR, last_chars(&String::from_utf8_lossy(&out.stderr), 2000)),
        Err(e) => detail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}
