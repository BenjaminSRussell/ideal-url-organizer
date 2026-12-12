//! Regression (run-and-use pass, 2026-12-08): an IPv4 host has no subdomain and no TLD.
use url_organizer::parser::UrlParser;

#[test]
fn ipv4_host_has_no_subdomain_or_tld() {
    let p = UrlParser::default();
    assert_eq!(
        p.get_domain_parts("http://127.0.0.1:8765/a").unwrap(),
        (String::new(), "127.0.0.1".into(), String::new())
    );
    assert_eq!(p.get_domain_parts("http://example.test/a").unwrap(), (String::new(), "example".into(), "test".into()));
    assert_eq!(p.get_domain_parts("http://a.example.test/a").unwrap(), ("a".into(), "example".into(), "test".into()));
}
