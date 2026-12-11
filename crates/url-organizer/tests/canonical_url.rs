//! Ports of tests/test_canonical_url.py and test_all_methods.py::test_url_parsing/test_url_cleaning.
use url_organizer::parser::UrlParser;

fn p() -> UrlParser {
    let t: Vec<String> =
        ["utm_source", "utm_medium", "utm_campaign", "utm_term", "utm_content", "fbclid"].map(String::from).to_vec();
    UrlParser::new(&t)
}

#[test]
fn tracker_only_query_removed() {
    assert_eq!(p().get_canonical_url("https://a.edu/x?utm_source=fb").unwrap(), "https://a.edu/x");
    assert_eq!(p().get_canonical_url("https://a.edu/x?utm_source=fb&fbclid=1#frag").unwrap(), "https://a.edu/x");
}

#[test]
fn encoded_slash_and_question_preserved() {
    let p = p();
    assert_eq!(p.get_canonical_url("https://a.edu/a%2Fb").unwrap(), "https://a.edu/a%2Fb");
    assert_ne!(p.get_canonical_url("https://a.edu/a%2Fb").unwrap(), p.get_canonical_url("https://a.edu/a/b").unwrap());
    assert!(p.get_canonical_url("https://a.edu/p%3Fq=1").unwrap().contains("%3F"));
}

#[test]
fn space_stays_percent20_tilde_decodes() {
    let p = p();
    assert_eq!(p.get_canonical_url("https://a.edu/my%20file.pdf").unwrap(), "https://a.edu/my%20file.pdf");
    assert_eq!(p.get_canonical_url("https://a.edu/a%7Eb").unwrap(), "https://a.edu/a~b");
}

#[test]
fn ipv6_brackets_roundtrip() {
    assert_eq!(p().get_canonical_url("http://[::1]:8080/x").unwrap(), "http://[::1]:8080/x");
}

#[test]
fn url_parsing_components() {
    let u = "http://catalog.hartford.edu/preview_program.php?catoid=20&poid=4445&returnto=1865";
    let parsed = p().parse(u).unwrap();
    assert_eq!(parsed.scheme, "http");
    assert_eq!(parsed.hostname, "catalog.hartford.edu");
    assert!(parsed.query_dict.contains_key("catoid") && parsed.query_dict.contains_key("poid"));
    assert_eq!(p().extract_components(u).unwrap().path_depth, 1);
}

#[test]
fn url_cleaning_removes_trackers_and_fragment() {
    let u = "http://catalog.hartford.edu/preview_program.php?catoid=20&poid=4445&utm_source=test&fbclid=123#section";
    let c = p().get_canonical_url(u).unwrap();
    assert!(!c.contains("utm_source") && !c.contains("fbclid") && !c.contains("#section"));
    assert!(c.contains("catoid=20") && c.contains("poid=4445"));
}

/// tests/test_production.py::test_url_parser_edge_cases / test_invalid_inputs
#[test]
fn edge_cases_never_panic() {
    let p = p();
    let long = format!("http://example.com/{}?param={}", "a".repeat(10000), "b".repeat(10000));
    assert!(p.parse(&long).is_ok());
    for u in ["not a url", "http://", "://example.com", "", "   ", "http://example.com/café/日本語?query=тест"]
    {
        assert!(p.parse(u).is_ok(), "{u}");
    }
    assert!(p.parse("http://[invalid").is_err());
    assert!(p.parse("http://example.com:abc").is_err());
    assert!(p.parse("http://example.com:65536").is_err());
    assert_eq!(p.parse("http://example.com:0").unwrap().port, Some(0));
}

/// Pinned urllib behaviours that differ from the WHATWG `url` crate (why the crate is not the canonicaliser).
#[test]
fn urllib_semantics_pinned_and_cross_checked_with_url_crate() {
    let p = p();
    // urllib keeps IDN hosts as-is; the url crate punycodes them
    assert_eq!(p.get_canonical_url("https://münchen.de/x").unwrap(), "https://münchen.de/x");
    assert_eq!(url::Url::parse("https://münchen.de/x").unwrap().host_str(), Some("xn--mnchen-3ya.de"));
    // both agree on plain ASCII URLs after canonicalisation
    for u in ["https://example.com/a/b?x=1", "http://a.org:8080/p?q=1&r=2"] {
        assert_eq!(p.get_canonical_url(u).unwrap(), url::Url::parse(u).unwrap().as_str());
    }
    // query order is sorted by key, duplicates keep value order
    assert_eq!(p.get_canonical_url("http://a.com/?b=2&a=2&a=1").unwrap(), "http://a.com/?a=2&a=1&b=2");
    // www. stripped, default port dropped, userinfo dropped, fragment dropped
    assert_eq!(p.get_canonical_url("HTTPS://u:p@WWW.Example.COM:443/A/#f").unwrap(), "https://example.com/A");
}
