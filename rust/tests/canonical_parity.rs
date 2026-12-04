//! Mirrors `tests/test_canonical_url.py` and adds cases for the rest of
//! `src/core/url_parser.py` (normalize, query handling, domain parts).

use url_organizer_core::{domain_parts, Canonicalizer, ParsedUrl};

const TRACKERS: &[&str] = &[
    "utm_source",
    "utm_medium",
    "utm_campaign",
    "utm_term",
    "utm_content",
    "fbclid",
];

fn canon() -> Canonicalizer {
    Canonicalizer::new(TRACKERS.iter().copied())
}

fn c(url: &str) -> String {
    canon().canonicalize(url).expect("valid test URL")
}

// --- mirrors tests/test_canonical_url.py -----------------------------------

#[test]
fn tracker_only_query_removed() {
    assert_eq!(c("https://a.edu/x?utm_source=fb"), "https://a.edu/x");
    assert_eq!(
        c("https://a.edu/x?utm_source=fb&fbclid=1#frag"),
        "https://a.edu/x"
    );
}

#[test]
fn encoded_slash_and_question_preserved() {
    assert_eq!(c("https://a.edu/a%2Fb"), "https://a.edu/a%2Fb");
    assert_ne!(c("https://a.edu/a%2Fb"), c("https://a.edu/a/b"));
    assert!(c("https://a.edu/p%3Fq=1").contains("%3F"));
}

#[test]
fn space_stays_percent20_tilde_decodes() {
    assert_eq!(
        c("https://a.edu/my%20file.pdf"),
        "https://a.edu/my%20file.pdf"
    );
    assert_eq!(c("https://a.edu/a%7Eb"), "https://a.edu/a~b");
}

#[test]
fn ipv6_brackets_roundtrip() {
    assert_eq!(c("http://[::1]:8080/x"), "http://[::1]:8080/x");
}

// --- additional parity cases ------------------------------------------------

#[test]
fn host_lowercased_www_stripped_default_port_dropped() {
    assert_eq!(
        c("HTTP://WWW.A.EDU:80/x/?b=2&a=1#f"),
        "http://a.edu/x?a=1&b=2"
    );
    assert_eq!(c("https://www.a.edu:443/"), "https://a.edu/");
}

#[test]
fn non_default_port_kept() {
    assert_eq!(c("http://a.edu:8080/x"), "http://a.edu:8080/x");
}

#[test]
fn query_keys_sorted_and_blank_values_kept() {
    assert_eq!(c("https://a.edu/x?flag&q="), "https://a.edu/x?flag=&q=");
    assert_eq!(
        c("https://a.edu/x?z=1&a=2&a=1"),
        "https://a.edu/x?a=2&a=1&z=1"
    );
}

#[test]
fn query_plus_and_percent_reencoded_like_quote_plus() {
    assert_eq!(c("https://a.edu/s?q=a+b%26c"), "https://a.edu/s?q=a+b%26c");
}

#[test]
fn trailing_slash_removed_but_root_kept() {
    assert_eq!(c("https://a.edu/x/"), "https://a.edu/x");
    assert_eq!(c("https://a.edu/"), "https://a.edu/");
}

#[test]
fn fragment_dropped() {
    assert_eq!(c("https://a.edu/x#section-2"), "https://a.edu/x");
}

#[test]
fn userinfo_dropped() {
    assert_eq!(c("https://user:pw@a.edu/x"), "https://a.edu/x");
}

#[test]
fn default_tracker_list_matches_config() {
    let default = Canonicalizer::with_default_trackers();
    assert_eq!(
        default
            .canonicalize("https://a.edu/x?utm_id=1&gclid=2&keep=3")
            .unwrap(),
        "https://a.edu/x?keep=3"
    );
}

#[test]
fn parse_exposes_components() {
    let parsed = ParsedUrl::parse("https://Sub.A.edu:8443/p/q?x=1&x=2#top").unwrap();
    assert_eq!(parsed.scheme, "https");
    assert_eq!(parsed.hostname, "sub.a.edu");
    assert_eq!(parsed.port, Some(8443));
    assert_eq!(parsed.path, "/p/q");
    assert_eq!(parsed.query["x"], vec!["1", "2"]);
    assert_eq!(parsed.fragment, "top");
}

#[test]
fn domain_parts_split_like_python() {
    let p = domain_parts("https://archives.hartford.edu/x").unwrap();
    assert_eq!(
        (p.subdomain.as_str(), p.domain.as_str(), p.tld.as_str()),
        ("archives", "hartford", "edu")
    );

    let p = domain_parts("https://hartford.edu").unwrap();
    assert_eq!(
        (p.subdomain.as_str(), p.domain.as_str(), p.tld.as_str()),
        ("", "hartford", "edu")
    );

    let p = domain_parts("http://localhost/").unwrap();
    assert_eq!(
        (p.subdomain.as_str(), p.domain.as_str(), p.tld.as_str()),
        ("", "localhost", "")
    );

    let p = domain_parts("https://a.b.c.example.co.uk").unwrap();
    assert_eq!(p.subdomain, "a.b.c.example");
    assert_eq!(p.domain, "co");
    assert_eq!(p.tld, "uk");
}

#[test]
fn relative_input_is_an_error() {
    assert!(canon().canonicalize("/relative/path").is_err());
}
