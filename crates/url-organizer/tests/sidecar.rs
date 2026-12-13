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

    let (s, body) = call(app, "POST", "/crawls/job1/import", Some(json!({}))).await;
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

/// Sends a raw request with the given headers, for the origin and content-type guards.
async fn raw_post(app: axum::Router, headers: &[(&str, &str)], body: &str) -> (StatusCode, Value) {
    let mut req = Request::builder().method("POST").uri("/crawls");
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let resp = app.oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// A sidecar whose config is valid, so a request that passes every guard reaches the job start.
fn crawl_app(dir: &Path) -> axum::Router {
    let cfg = dir.join("config.yaml");
    fs::write(&cfg, "rust_sitemapper_repo: /not/used").unwrap();
    let mut st = state(dir, never_alive);
    st.config_path = cfg;
    router(st)
}

#[tokio::test]
async fn create_crawl_requires_a_json_content_type() {
    let dir = tempfile::tempdir().unwrap();
    let body = json!({"start_url": "https://a.example"}).to_string();
    let (s, _) = raw_post(crawl_app(dir.path()), &[("content-type", "text/plain")], &body).await;
    assert_eq!(s, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let (s, _) = raw_post(crawl_app(dir.path()), &[], &body).await;
    assert_eq!(s, StatusCode::UNSUPPORTED_MEDIA_TYPE);
}

#[tokio::test]
async fn create_crawl_refuses_cross_origin_and_rebound_hosts() {
    let dir = tempfile::tempdir().unwrap();
    let body = json!({"start_url": "https://a.example"}).to_string();
    let json_ct = ("content-type", "application/json");
    // A page on another origin, with its own Origin header.
    let (s, _) = raw_post(
        crawl_app(dir.path()),
        &[json_ct, ("host", "127.0.0.1:8000"), ("origin", "http://evil.example")],
        &body,
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // DNS rebinding: the page's own host name now resolves to loopback, so Origin matches Host but Host is not loopback.
    let (s, _) = raw_post(
        crawl_app(dir.path()),
        &[json_ct, ("host", "evil.example:8000"), ("origin", "http://evil.example:8000")],
        &body,
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // A same-origin browser request and a non-browser client both get past the guard.
    let (s, _) = raw_post(
        crawl_app(dir.path()),
        &[json_ct, ("host", "127.0.0.1:8000"), ("origin", "http://127.0.0.1:8000")],
        &body,
    )
    .await;
    assert_ne!(s, StatusCode::FORBIDDEN);
    let (s, _) = raw_post(crawl_app(dir.path()), &[json_ct], &body).await;
    assert_ne!(s, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn create_crawl_keeps_data_dir_inside_the_repo() {
    let dir = tempfile::tempdir().unwrap();
    let app = crawl_app(dir.path());
    for bad in ["/etc/owned", "../escape", "a/../../escape"] {
        let (s, body) =
            call(app.clone(), "POST", "/crawls", Some(json!({"start_url": "https://a.example", "data_dir": bad})))
                .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "data_dir {bad} must be refused");
        assert!(body["detail"].as_str().unwrap().contains("data_dir"));
    }
    // A relative directory under the repo still reaches the job start (it fails here only because the binary is absent).
    let (s, _) =
        call(app, "POST", "/crawls", Some(json!({"start_url": "https://a.example", "data_dir": "data/run1"}))).await;
    assert_ne!(s, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn create_crawl_keeps_redis_url_on_localhost() {
    let dir = tempfile::tempdir().unwrap();
    let app = crawl_app(dir.path());
    for bad in [
        "redis://10.0.0.5:6379/0",
        "redis://attacker.example:6379",
        "http://localhost:6379",
        "redis://localhost.evil.example:6379",
    ] {
        let (s, body) =
            call(app.clone(), "POST", "/crawls", Some(json!({"start_url": "https://a.example", "redis_url": bad})))
                .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "redis_url {bad} must be refused");
        assert!(body["detail"].as_str().unwrap().contains("redis_url"));
    }
    let (s, _) = call(
        app,
        "POST",
        "/crawls",
        Some(json!({"start_url": "https://a.example", "redis_url": "redis://127.0.0.1:6379/0"})),
    )
    .await;
    assert_ne!(s, StatusCode::UNPROCESSABLE_ENTITY);
}

/// `import` is a state-changing POST too: the origin guard covers it, and a body must be JSON.
#[tokio::test]
async fn import_refuses_cross_origin_and_non_json_requests() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("config.yaml");
    fs::write(&cfg, "rust_sitemapper_repo: /not/used").unwrap();
    let mut st = state(dir.path(), never_alive);
    st.config_path = cfg;
    let app = router(st);
    let json_ct = ("content-type", "application/json");
    // A page on another site, posting to the sidecar, is refused before the job is even looked up.
    let (s, _) = raw_post_to(
        app.clone(),
        "/crawls/job1/import",
        &[json_ct, ("host", "127.0.0.1:8000"), ("origin", "http://evil.example")],
        "{}",
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // DNS rebinding: a non-loopback Host is refused even without an Origin header.
    let (s, _) = raw_post_to(app.clone(), "/crawls/job1/import", &[json_ct, ("host", "evil.example:8000")], "{}").await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // A plain form post (or text/plain) cannot trigger an import.
    let (s, _) = raw_post_to(app.clone(), "/crawls/job1/import", &[("content-type", "text/plain")], "{}").await;
    assert_eq!(s, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    // A JSON post from a loopback client reaches the job lookup, which finds nothing.
    let (s, _) = raw_post_to(app, "/crawls/job1/import", &[json_ct], "{}").await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

async fn raw_post_to(app: axum::Router, uri: &str, headers: &[(&str, &str)], body: &str) -> (StatusCode, Value) {
    let mut req = Request::builder().method("POST").uri(uri);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let resp = app.oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}
