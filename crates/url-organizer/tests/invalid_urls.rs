//! Regression (run-and-use pass, 2026-12-08): one malformed URL used to abort every method that parses URLs
//! ("Invalid IPv6 URL", "Port out of range"). The loader now skips such a row with a warning.
use std::path::PathBuf;
use url_organizer::organizers::{Ctx, METHODS};
use url_organizer::records;

fn write(name: &str, body: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("uo-invalid-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, body).unwrap();
    path
}

fn row(url: &str) -> String {
    format!(
        "{{\"schema_version\":1,\"url\":{},\"url_normalized\":{},\"depth\":0,\"parent_url\":\"\",\"fragments\":[],\"discovered_at\":1,\"queued_at\":1}}\n",
        serde_json::json!(url),
        serde_json::json!(url)
    )
}

#[test]
fn malformed_urls_are_skipped_and_the_rest_load() {
    let body = format!(
        "{}{}{}{}",
        row("http://example.test/a"),
        row("http://[::1"),
        row("http://127.0.0.1:99999/"),
        row("http://example.test/b")
    );
    let path = write("mixed.jsonl", &body);
    let recs = records::load(&path).unwrap();
    let urls: Vec<&str> = recs.iter().map(|r| r.url.as_str()).collect();
    assert_eq!(urls, vec!["http://example.test/a", "http://example.test/b"]);
}

#[test]
fn a_method_completes_on_input_with_a_malformed_url() {
    let path = write("bad_row.jsonl", &format!("{}{}", row("http://[::1"), row("http://example.test/ok")));
    let out = std::env::temp_dir().join(format!("uo-invalid-out-{}", std::process::id()));
    let ctx = Ctx { config: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../config/global.yaml.example") };
    let method = METHODS.iter().find(|m| m.id == "method_01_by_domain").expect("method 1 registered");
    method.run(&ctx, &path, &out).expect("method 1 completes");
    let summary = std::fs::read_to_string(out.join("summary.json")).unwrap();
    assert!(summary.contains("example.test"), "{summary}");
}
