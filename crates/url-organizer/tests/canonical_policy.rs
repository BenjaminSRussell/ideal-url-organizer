//! Pins the canonical-dedupe policy shared with Python (tests/test_canonical_dedupe_policy.py).
use url_organizer::parser::UrlParser;

#[test]
fn trailing_slash_is_the_same_canonical_url() {
    let p = UrlParser::default();
    assert_eq!(
        p.get_canonical_url("http://example.test/a").unwrap(),
        p.get_canonical_url("http://example.test/a/").unwrap()
    );
}

#[test]
fn fragment_does_not_make_a_url_distinct() {
    let p = UrlParser::default();
    assert_eq!(
        p.get_canonical_url("http://example.test/a#frag").unwrap(),
        p.get_canonical_url("http://example.test/a").unwrap()
    );
}
