//! Regression (run-and-use pass, 2026-12-08): match the Python crawler (requests) where the two differed.
//! - final_url percent-encodes a '%' that is not a valid escape ('%zz' -> '%25zz'), as requests does.
//! - a retryable status that runs out of retries reads as requests' MaxRetryError text.
use url_organizer::crawl::{canonical_final_url, retry_exhausted_message};

#[test]
fn invalid_percent_escape_is_encoded_as_requests_does() {
    assert_eq!(canonical_final_url("http://127.0.0.1:8765/%zz"), "http://127.0.0.1:8765/%25zz");
    assert_eq!(canonical_final_url("http://127.0.0.1:8765/a%2Fb"), "http://127.0.0.1:8765/a%2Fb");
}

#[test]
fn retry_exhausted_text_matches_requests() {
    assert_eq!(
        retry_exhausted_message("http://127.0.0.1:8765/err", 500),
        "HTTPConnectionPool(host='127.0.0.1', port=8765): Max retries exceeded with url: /err (Caused by ResponseError('too many 500 error responses'))"
    );
    assert_eq!(
        retry_exhausted_message("http://example.test/a?b=1", 503),
        "HTTPConnectionPool(host='example.test', port=80): Max retries exceeded with url: /a?b=1 (Caused by ResponseError('too many 503 error responses'))"
    );
}
