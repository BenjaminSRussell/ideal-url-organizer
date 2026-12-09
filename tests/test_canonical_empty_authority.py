"""Regression (run-and-use pass 3, 2026-12-09, differential fuzz): a URL with an empty authority and a path that
starts with '//' lost its '//' in the canonical form, so 'http:////*/a' became 'http://*/a' and the host '*' was
invented. The Rust port keeps the empty authority; Python now does too. Pinned so the two cannot drift again."""
import pytest

from src.core.url_parser import URLParser


@pytest.mark.parametrize("url, canonical", [
    ("HTTP:////*/a\x08/~u/\t/..#a#b", "http:////*/a%08/~u//.."),
    ("HTTP://///a;b#top", "http://///a;b"),
    ("ftp:////%zz/%00/%00/café/é%C3#top", "ftp:////%zz/%00/%00/caf%C3%A9/%C3%A9%C3"),
    ("https:////~/'q'?k=v&x%20y&a b=", "https:////~/'q'?a+b=&k=v&x+y="),
    ("mailto:////x", "mailto:////x"),
])
def test_empty_authority_is_kept(url, canonical):
    assert URLParser().get_canonical_url(url) == canonical


def test_ordinary_urls_unchanged():
    p = URLParser()
    assert p.get_canonical_url("http://host/a") == "http://host/a"
    assert p.get_canonical_url("https://www.Example.com:443/a/?b=2&a=1") == "https://example.com/a?a=1&b=2"
