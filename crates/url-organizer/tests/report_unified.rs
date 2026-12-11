//! Python-semantics helpers used by the unified report, plus a render smoke test. Byte parity with
//! the Python generator is in tests/parity/run_report_parity.py.
use serde_json::json;
use url_organizer::pyfmt::{capitalize, comma, round, title};
use url_organizer::report_unified::{b64, render_html};

#[test]
fn python_round_and_format() {
    assert_eq!(round(&json!(2.25), 1).unwrap(), json!(2.2)); // exact binary value is below .25 -> half-even
    assert_eq!(round(&json!(7), 1).unwrap(), json!(7)); // ints unchanged
    assert_eq!(comma(&json!(1234567)).unwrap(), "1,234,567");
    assert_eq!(comma(&json!(-1000)).unwrap(), "-1,000");
    assert_eq!(comma(&json!(999)).unwrap(), "999");
}

#[test]
fn python_str_methods() {
    assert_eq!(title("total_discovery_days"), "Total_Discovery_Days"); // Python str.title()
    assert_eq!(title("they're here"), "They'Re Here");
    assert_eq!(capitalize("iNCREASING"), "Increasing");
}

#[test]
fn base64_matches_rfc_vectors() {
    assert_eq!(b64(b""), "");
    assert_eq!(b64(b"f"), "Zg==");
    assert_eq!(b64(b"fo"), "Zm8=");
    assert_eq!(b64(b"foo"), "Zm9v");
    assert_eq!(b64(b"foobar"), "Zm9vYmFy");
}

#[test]
fn render_empty_data_gives_fallback_sections() {
    let data = serde_json::Map::new();
    let html = render_html("<h1>{{ report_title }}</h1>{{ content }}", &data, &[], "2026-01-01 00:00:00").unwrap();
    assert!(html.starts_with("<h1>Comprehensive Website Intelligence Report</h1>"));
    assert!(html.contains("No visualizations available"));
    assert!(html.contains("Maintain current SEO practices"));
}
