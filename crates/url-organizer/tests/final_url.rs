//! Regression (run-and-use pass, 2026-12-08): final_url is the normalised URL, as requests' response.url is.
use url_organizer::crawl::canonical_final_url;

#[test]
fn scheme_is_lowercased_and_dot_segments_removed() {
    assert_eq!(canonical_final_url("HTTP://127.0.0.1:8765/A/B"), "http://127.0.0.1:8765/A/B");
    assert_eq!(canonical_final_url("http://127.0.0.1:8765/rel/../a"), "http://127.0.0.1:8765/a");
}

#[test]
fn non_ascii_and_space_are_percent_encoded() {
    assert_eq!(canonical_final_url("http://127.0.0.1:8765/caf\u{e9}/"), "http://127.0.0.1:8765/caf%C3%A9/");
    assert_eq!(canonical_final_url("http://127.0.0.1:8765/with space"), "http://127.0.0.1:8765/with%20space");
}

#[test]
fn control_characters_are_percent_encoded() {
    assert_eq!(canonical_final_url("http://127.0.0.1:8765/a\u{0}ctl"), "http://127.0.0.1:8765/a%00ctl");
}

#[test]
fn already_normal_urls_are_unchanged() {
    assert_eq!(canonical_final_url("http://127.0.0.1:8765/a?b=2&a=1"), "http://127.0.0.1:8765/a?b=2&a=1");
}
