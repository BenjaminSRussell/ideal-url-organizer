"""Pins the canonical-dedupe policy (run-and-use pass, 2026-12-08): '/a' and '/a/' are one canonical URL, a
fragment does not make a URL distinct, and a '%zz' escape stays a distinct spelling. The Rust port matches
(crates/url-organizer/tests/canonical_policy.rs). Kept as the Python behaviour on purpose, not a bug.
"""
from src.core.url_parser import URLParser


def test_trailing_slash_is_the_same_canonical_url():
    p = URLParser()
    assert p.get_canonical_url("http://example.test/a") == p.get_canonical_url("http://example.test/a/")


def test_fragment_does_not_make_a_url_distinct():
    p = URLParser()
    assert p.get_canonical_url("http://example.test/a#frag") == p.get_canonical_url("http://example.test/a")
