//! Page-level organizers (methods 22-25) on the PageContent fixture; byte-level parity against
//! the Python originals is in tests/parity/run_page_parity.py.
use serde_json::Value;
use std::path::{Path, PathBuf};
use url_organizer::page_organizers::PAGE_METHODS;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/pages_sample.jsonl")
}

#[test]
fn there_are_four_page_methods() {
    let ids: Vec<&str> = PAGE_METHODS.iter().map(|m| m.id).collect();
    assert_eq!(
        ids,
        [
            "method_22_by_http_status",
            "method_23_by_schema_org_type",
            "method_24_by_page_authority",
            "method_25_by_semantic_similarity"
        ]
    );
}

#[test]
fn every_page_method_writes_summary_and_groups() {
    for m in PAGE_METHODS {
        let d = tempfile::tempdir().unwrap();
        let s = m.run(&fixture(), d.path()).unwrap_or_else(|e| panic!("{}: {e:#}", m.id));
        assert!(s.is_object(), "{}", m.id);
        let on_disk: Value =
            serde_json::from_str(&std::fs::read_to_string(d.path().join("summary.json")).unwrap()).unwrap();
        assert_eq!(on_disk, s, "{}", m.id);
    }
}

#[test]
fn http_status_groups_and_health_rates() {
    let d = tempfile::tempdir().unwrap();
    let m = PAGE_METHODS.iter().find(|m| m.id == "method_22_by_http_status").unwrap();
    let s = m.run(&fixture(), d.path()).unwrap();
    let total: u64 = s["status_distribution"].as_object().unwrap().values().map(|v| v.as_u64().unwrap()).sum();
    assert_eq!(total, 14); // 12 pages + 2 duplicate-URL rows
    assert_eq!(
        s["health_metrics"]["link_rot"],
        s["status_distribution"]["4xx_client_error_404"].as_u64().unwrap()
            + s["status_distribution"].get("4xx_client_error_418").and_then(Value::as_u64).unwrap_or(0)
    );
    assert!(d.path().join("2xx_success_200.json").exists());
}

#[test]
fn schema_groups_use_sanitised_filenames() {
    let d = tempfile::tempdir().unwrap();
    let m = PAGE_METHODS.iter().find(|m| m.id == "method_23_by_schema_org_type").unwrap();
    m.run(&fixture(), d.path()).unwrap();
    assert!(d.path().join("Product_Offer.json").exists());
    assert!(d.path().join("Thingx.json").exists());
}

#[test]
fn page_authority_has_four_levels_summing_to_nodes() {
    let d = tempfile::tempdir().unwrap();
    let m = PAGE_METHODS.iter().find(|m| m.id == "method_24_by_page_authority").unwrap();
    let s = m.run(&fixture(), d.path()).unwrap();
    let dist = s["authority_distribution"].as_object().unwrap();
    assert_eq!(dist.len(), 4);
    let total: u64 = dist.values().map(|v| v.as_u64().unwrap()).sum();
    assert_eq!(total, 12); // 12 unique URLs (the 2 duplicate rows collapse onto their URL)
}

#[test]
fn empty_input_still_writes_all_four_levels() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("empty.jsonl");
    std::fs::write(&f, "").unwrap();
    let m = PAGE_METHODS.iter().find(|m| m.id == "method_24_by_page_authority").unwrap();
    m.run(&f, &d.path().join("out")).unwrap();
    for level in ["very_high", "high", "medium", "low"] {
        assert_eq!(std::fs::read_to_string(d.path().join("out").join(format!("{level}.json"))).unwrap(), "[]");
    }
}

#[test]
fn missing_required_page_field_is_rejected() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("bad.jsonl");
    std::fs::write(&f, "{\"url\":\"http://a.com\"}\n").unwrap();
    assert!(PAGE_METHODS[0].run(&f, &d.path().join("o")).is_err());
}
