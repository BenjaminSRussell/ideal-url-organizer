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


def test_empty_authority_not_doubled_when_stdlib_keeps_it(monkeypatch):
    """CPython 3.11.18+ urlunparse already emits 'https:////path'; __str__ must not prepend another '//'."""
    import src.core.url_parser as mod

    def fixed_urlunparse(parts):
        scheme, netloc, path, params, query, fragment = parts
        out = f"{scheme}://{netloc}{path}"
        if params:
            out += f";{params}"
        if query:
            out += f"?{query}"
        if fragment:
            out += f"#{fragment}"
        return out

    monkeypatch.setattr(mod, "urlunparse", fixed_urlunparse)
    assert URLParser().get_canonical_url("https:////%2F.%C3%A9~") == "https:////%2F.%C3%A9~"
    assert URLParser().get_canonical_url("HTTP://///a;b#top") == "http://///a;b"


def test_schemeless_empty_authority_is_kept():
    assert URLParser().get_canonical_url("////9+?a=1") == "////9+?a=1"
