//! Unit-level checks for the crawler helpers. The end-to-end comparison against the Python crawler
//! (live fetches, redirects, retries, cache replay) lives in tests/parity/run_crawl_parity.py.
use serde_json::{Map, Value};
use url_organizer::crawl::{decode_body, extract_html, urljoin};

#[test]
fn urljoin_matches_rfc3986_examples_from_cpython() {
    // Vectors from the CPython test suite (test_urlparse.py, RFC 3986 section 5.4).
    let base = "http://a/b/c/d;p?q";
    let cases = [
        ("g", "http://a/b/c/g"),
        ("./g", "http://a/b/c/g"),
        ("g/", "http://a/b/c/g/"),
        ("/g", "http://a/g"),
        ("//g", "http://g"),
        ("?y", "http://a/b/c/d;p?y"),
        ("g?y", "http://a/b/c/g?y"),
        ("#s", "http://a/b/c/d;p?q#s"),
        ("../g", "http://a/b/g"),
        ("../../g", "http://a/g"),
        ("/../g", "http://a/g"),
        ("g;x", "http://a/b/c/g;x"),
        ("", "http://a/b/c/d;p?q"),
        ("https://other/x", "https://other/x"),
    ];
    for (rel, want) in cases {
        assert_eq!(urljoin(base, rel).unwrap(), want, "urljoin({base:?}, {rel:?})");
    }
    assert_eq!(urljoin("", "x").unwrap(), "x");
}

#[test]
fn decode_body_follows_requests_text_rules() {
    let latin = [0xE9u8, b'!'];
    // text/* without a charset is ISO-8859-1 in requests.
    assert_eq!(decode_body(&latin, "text/html"), "é!");
    // An explicit ISO-8859-1 charset is honoured.
    assert_eq!(decode_body(&latin, "text/html; charset=ISO-8859-1"), "é!");
    // An explicit UTF-8 charset decodes the UTF-8 bytes.
    assert_eq!(decode_body("é".as_bytes(), "text/html; charset=utf-8"), "é");
    // A non-text type without a charset is decoded as UTF-8 (lossy).
    assert_eq!(decode_body(&[0xFF], "application/json"), "\u{FFFD}");
}

#[test]
fn extract_html_drops_script_text_and_keeps_links_classified() {
    let html = r##"<html lang="en"><head><title> T </title><style>x{}</style>
        <script type="application/ld+json">{"@type":"Article"}</script></head>
        <body><h1> H </h1><p>a  b</p><a href="/in">in</a><a href="https://ext.example/z">ext</a>
        <a href="#frag">skip</a></body></html>"##;
    let mut m: Map<String, Value> = Map::new();
    extract_html(html, "http://127.0.0.1:9/page", &mut m).unwrap();
    assert_eq!(m["title"], "T");
    assert_eq!(m["language"], "en");
    assert_eq!(m["h1_tags"], serde_json::json!(["H"]));
    // No whitespace between </p> and <a>, so the text nodes join ("binext"), as get_text() does.
    assert_eq!(m["text_content"], "T H a binext skip");
    // "#frag" resolves to the page itself with a fragment; the original keeps it too (no anchor skip).
    assert_eq!(m["internal_links"], serde_json::json!(["http://127.0.0.1:9/in", "http://127.0.0.1:9/page#frag"]));
    assert_eq!(m["external_links"], serde_json::json!(["https://ext.example/z"]));
    assert_eq!(m["outbound_links"].as_array().unwrap().len(), 3);
}

#[test]
fn extract_html_skips_a_malformed_link_and_keeps_the_rest() {
    // Regression (review finding 3): one unparseable href used to fail the whole page, and the
    // error propagated up through fetch and aborted the crawl.
    let html = r##"<html><body><a href="/good">g</a><a href="http://[::1">bad</a>
        <a href="http://exa mple.com:99999/">odd</a><a href="https://ext.example/z">ext</a></body></html>"##;
    let mut m: Map<String, Value> = Map::new();
    extract_html(html, "http://127.0.0.1:9/page", &mut m).expect("a bad link must not fail the page");
    let internal = m["internal_links"].as_array().unwrap();
    let external = m["external_links"].as_array().unwrap();
    assert!(internal.contains(&Value::from("http://127.0.0.1:9/good")), "{internal:?}");
    assert!(external.contains(&Value::from("https://ext.example/z")), "{external:?}");
    let outbound = m["outbound_links"].as_array().unwrap();
    assert!(!outbound.iter().any(|v| v.as_str().unwrap().contains("[::1")), "{outbound:?}");
}
