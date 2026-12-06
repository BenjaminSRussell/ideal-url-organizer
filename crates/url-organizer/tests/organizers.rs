//! Ports of the method tests: every method runs on the fixture data, plus the
//! fixtures' `expected` grouping vectors (tests/fixtures/urls.jsonl).
use serde_json::Value;
use std::path::{Path, PathBuf};
use url_organizer::organizers::{Ctx, METHODS};
use url_organizer::records;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

fn ctx() -> Ctx {
    Ctx { config: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/global.yaml.example") }
}

#[test]
fn data_loading() {
    let r = records::load(&fixtures().join("sample_urls.jsonl")).unwrap();
    assert_eq!(r.len(), 5);
    assert!(r.iter().all(|x| !x.url.is_empty()));
    assert!(records::load(&fixtures().join("missing.jsonl")).is_err());
}

#[test]
fn there_are_21_methods() {
    assert_eq!(METHODS.len(), 21);
}

#[test]
fn every_method_runs_on_sample_fixture() {
    for f in ["sample_urls.jsonl"] {
        for m in METHODS {
            let d = tempfile::tempdir().unwrap();
            let s = m.run(&ctx(), &fixtures().join(f), d.path()).unwrap_or_else(|e| panic!("{} on {f}: {e:#}", m.id));
            assert!(s.is_object());
            assert!(d.path().join("summary.json").exists(), "{}", m.id);
        }
    }
}

#[test]
fn fixture_expectations_domain_tld_protocol() {
    let text = std::fs::read_to_string(fixtures().join("urls.jsonl")).unwrap();
    let rows: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let _ = rows;
    // the fixture rows only carry `url` + `expected`; run the 3 methods over a record-shaped copy
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("in.jsonl");
    let mut body = String::new();
    for (i, r) in text.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).enumerate() {
        body.push_str(&format!(
            "{{\"schema_version\":1,\"url\":{},\"url_normalized\":{},\"depth\":{i},\"parent_url\":null,\"fragments\":[],\"discovered_at\":0,\"queued_at\":0}}\n",
            r["url"], r["url"]
        ));
    }
    std::fs::write(&data, body).unwrap();
    for (id, key_of) in
        [("method_01_by_domain", "domains"), ("method_07_by_tld", "tlds"), ("method_08_by_protocol", "protocols")]
    {
        let m = METHODS.iter().find(|m| m.id == id).unwrap();
        let out = dir.path().join(id);
        let s = m.run(&ctx(), &data, &out).unwrap();
        for r in text.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()) {
            let want = r["expected"][id].as_str().unwrap();
            assert!(s[key_of].get(want).is_some(), "{id}: expected group {want} for {}", r["url"]);
        }
    }
}

#[test]
fn empty_input_behaviour_matches_python() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("empty.jsonl");
    std::fs::write(&f, "").unwrap();
    // method_02 raises on min() of an empty sequence; method_10 handles it
    let run = |id: &str| METHODS.iter().find(|m| m.id == id).unwrap().run(&ctx(), &f, &d.path().join(id));
    assert!(run("method_02_by_depth").is_err());
    assert!(run("method_10_by_path_depth").is_ok());
}

#[test]
fn bad_records_are_rejected() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("bad.jsonl");
    std::fs::write(&f, "{\"url\":\"http://a.com\"}\n").unwrap();
    assert!(records::load(&f).is_err());
    std::fs::write(&f, "not json\n").unwrap();
    assert!(records::load(&f).is_err());
}
