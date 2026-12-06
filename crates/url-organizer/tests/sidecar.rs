//! HTTP-level tests for the sidecar router (axum port of server/app.py), run in-process.
//! The data layer is compared with the Python original by tests/parity/run_sidecar_parity.py.
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use serde_json::{Value, json};
use std::{fs, path::Path, sync::Arc};
use tower::ServiceExt;
use url_organizer::sidecar::{AppState, router};

fn state(root: &Path, liveness: fn(u32) -> bool) -> AppState {
    let mut st = AppState::new(
        root.join("results_by_site"),
        root.join("jobs"),
        root.join("missing-config.yaml"),
        root.to_path_buf(),
    );
    st.liveness = Arc::new(liveness);
    st
}

async fn call(app: axum::Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(v) => {
            req = req.header("content-type", "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let resp = app.oneshot(req.body(body).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::String(String::from_utf8_lossy(&bytes).into()));
    (status, json)
}

fn never_alive(_: u32) -> bool {
    false
}

fn always_alive(_: u32) -> bool {
    true
}

#[tokio::test]
async fn health_and_empty_overview() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(state(dir.path(), never_alive));
    let (s, body) = call(app.clone(), "GET", "/health", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body, json!({"status": "ok"}));

    let (s, body) = call(app, "GET", "/overview", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        body,
        json!({"sites": [], "rollup": {"site_count": 0, "total_urls": 0,
            "unique_domains_total": 0, "aggregate_duplication_rate_pct": null}})
    );
}

#[tokio::test]
async fn unknown_site_and_job_are_404_with_detail() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(state(dir.path(), never_alive));
    let (s, body) = call(app.clone(), "GET", "/sites/nope", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert_eq!(body, json!({"detail": "No site named nope"}));

    let (s, body) = call(app.clone(), "GET", "/crawls/abc", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert_eq!(body, json!({"detail": "No job found with id abc"}));

    let (s, body) = call(app, "GET", "/no-such-route", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert_eq!(body, json!({"detail": "Not Found"}));
}

#[tokio::test]
async fn site_detail_reads_reports() {
    let dir = tempfile::tempdir().unwrap();
    let site = dir.path().join("results_by_site").join("alpha");
    fs::create_dir_all(site.join("analysis")).unwrap();
    fs::write(
        site.join("analysis/data_quality_report.json"),
        r#"{"overview":{"total_records":10,"unique_domains":2},"temporal_analysis":{"crawl_rate":50.0},"url_quality":{"url_length":{"avg":3.5}}}"#,
    )
    .unwrap();
    let app = router(state(dir.path(), never_alive));
    let (s, body) = call(app, "GET", "/sites/alpha", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["name"], "alpha");
    assert_eq!(body["total_urls"], 10);
    assert_eq!(body["partial"], true);
    assert_eq!(body["missing_files"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn create_crawl_without_config_is_500_with_detail() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(state(dir.path(), never_alive));
    let (s, body) = call(app, "POST", "/crawls", Some(json!({"start_url": "https://a.example"}))).await;
    assert_eq!(s, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(body["detail"].as_str().unwrap().contains("not found. Copy server/config.yaml.example"));
}

#[tokio::test]
async fn create_crawl_validates_body_before_starting_anything() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("config.yaml");
    fs::write(&cfg, "rust_sitemapper_repo: /not/used").unwrap();
    let mut st = state(dir.path(), never_alive);
    st.config_path = cfg;
    let app = router(st);
    let (s, _) = call(app.clone(), "POST", "/crawls", Some(json!({"workers": 2}))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, _) = call(app, "POST", "/crawls", Some(json!({"start_url": 5}))).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn import_of_unfinished_job_is_409() {
    let dir = tempfile::tempdir().unwrap();
    let job = dir.path().join("jobs").join("job1");
    fs::create_dir_all(&job).unwrap();
    fs::write(job.join("log.txt"), "still going\n").unwrap();
    let meta = json!({
        "id": "job1", "pid": 4242, "argv": [], "params": {"start_url": "https://a.example"},
        "started_at": "2026-12-05T10:00:00+00:00",
        "log_path": job.join("log.txt").to_string_lossy(),
    });
    fs::write(job.join("meta.json"), meta.to_string()).unwrap();
    let cfg = dir.path().join("config.yaml");
    fs::write(&cfg, "rust_sitemapper_repo: /tmp-not-used").unwrap();
    let mut st = state(dir.path(), always_alive);
    st.config_path = cfg;
    let app = router(st);

    let (s, body) = call(app.clone(), "GET", "/crawls/job1", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["state"], "running");

    let (s, body) = call(app, "POST", "/crawls/job1/import", None).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(body, json!({"detail": "Job job1 is not completed (state=running)"}));
}

#[tokio::test]
async fn parse_crawl_request_keeps_field_order_and_drops_nulls() {
    let body = json!({"timeout": 5, "start_url": "https://a.example", "preset": null, "ignore_robots": true});
    let params = url_organizer::sidecar::parse_crawl_request(&body).unwrap();
    let keys: Vec<&str> = params.keys().map(String::as_str).collect();
    assert_eq!(keys, ["start_url", "timeout", "ignore_robots"]);
    assert!(url_organizer::sidecar::parse_crawl_request(&json!({"timeout": 5})).is_err());
}
