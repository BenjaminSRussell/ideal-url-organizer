//! Data-quality analyzer on the sample fixture; byte-level parity with the Python original is in
//! tests/parity/run_analyzer_parity.py.
use std::path::Path;
use url_organizer::{analyzers, parser::UrlParser, records};

#[test]
fn data_quality_on_sample_fixture() {
    let f = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/sample_urls.jsonl");
    let recs = records::load(&f).unwrap();
    let a = analyzers::analyze_data_quality(&recs, &UrlParser::new(&[])).unwrap();
    assert_eq!(a["overview"]["total_records"], 5);
    let keys: Vec<&str> = a.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "overview",
            "completeness",
            "url_quality",
            "relationships",
            "temporal_analysis",
            "strengths",
            "weaknesses",
            "recommendations"
        ]
    );
    let d = tempfile::tempdir().unwrap();
    analyzers::save_data_quality(&a, d.path()).unwrap();
    assert!(d.path().join("data_quality_report.json").exists());
    assert!(d.path().join("data_quality_report.md").exists());
}

#[test]
fn empty_input_uses_python_int_zero_for_rates() {
    let a = analyzers::analyze_data_quality(&[], &UrlParser::new(&[])).unwrap();
    assert_eq!(a["temporal_analysis"]["crawl_rate"], 0);
    assert_eq!(a["overview"]["depth_range"]["avg"], 0);
    assert_eq!(a["completeness"]["url"]["percentage"], 0);
}
