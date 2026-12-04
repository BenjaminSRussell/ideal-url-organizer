//! Mirrors the grouping and summary logic of
//! `src/organizers/method_16_canonical_deduplication.py`.

use url_organizer_core::{Canonicalizer, DedupReport};

#[test]
fn groups_duplicates_and_counts_savings() {
    let urls = [
        "https://a.edu/x?utm_source=fb",
        "https://a.edu/x",
        "https://www.a.edu/x/",
        "https://a.edu/y",
    ];
    let report = DedupReport::build(&Canonicalizer::with_default_trackers(), urls);

    assert_eq!(report.canonical_map["https://a.edu/x"], vec![0, 1, 2]);
    assert_eq!(report.canonical_map["https://a.edu/y"], vec![3]);
    assert!(report.invalid.is_empty());

    let dups: Vec<_> = report.duplicates().collect();
    assert_eq!(dups, vec![("https://a.edu/x", &[0usize, 1, 2][..])]);

    let s = report.summary();
    assert_eq!(s.method, "canonical_deduplication");
    assert_eq!(s.total_original_urls, 4);
    assert_eq!(s.total_canonical_urls, 2);
    assert_eq!(s.unique_urls, 1);
    assert_eq!(s.duplicate_groups, 1);
    assert_eq!(s.total_duplicates, 3);
    assert_eq!(s.deduplication_savings, 2);
    assert_eq!(s.invalid_urls, 0);
}

#[test]
fn invalid_inputs_are_reported_not_fatal() {
    let urls = ["https://a.edu/x", "not a url", "https://a.edu/x/"];
    let report = DedupReport::build(&Canonicalizer::default(), urls);

    assert_eq!(report.invalid.len(), 1);
    assert_eq!(report.invalid[0].0, 1);

    let s = report.summary();
    assert_eq!(s.total_original_urls, 3);
    assert_eq!(s.invalid_urls, 1);
    assert_eq!(s.duplicate_groups, 1);
    assert_eq!(s.deduplication_savings, 1);
}

#[test]
fn summary_serializes_with_python_summary_keys() {
    let report = DedupReport::build(&Canonicalizer::default(), ["https://a.edu/"]);
    let value = serde_json::to_value(report.summary()).unwrap();
    for key in [
        "method",
        "total_original_urls",
        "total_canonical_urls",
        "unique_urls",
        "duplicate_groups",
        "total_duplicates",
        "deduplication_savings",
    ] {
        assert!(value.get(key).is_some(), "missing key {key}");
    }
    assert_eq!(value["method"], "canonical_deduplication");
}

#[test]
fn empty_input_gives_zero_summary() {
    let report = DedupReport::build(&Canonicalizer::default(), Vec::<String>::new());
    let s = report.summary();
    assert_eq!(s.total_original_urls, 0);
    assert_eq!(s.total_canonical_urls, 0);
    assert_eq!(s.deduplication_savings, 0);
}
