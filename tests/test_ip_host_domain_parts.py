"""Regression (run-and-use pass, 2026-12-08): an IPv4 host has no subdomain and no TLD.

'127.0.0.1' used to split into subdomain '127.0' and TLD '1', so method 3 grouped it under '127.0' and
method 7 under TLD '1'. The Rust parser applies the same rule.
"""
from src.core.url_parser import URLParser
from src.organizers.method_03_by_subdomain import BySubdomainOrganizer
from src.core.data_loader import URLRecord


def test_ipv4_host_has_no_subdomain_or_tld():
    assert URLParser().get_domain_parts("http://127.0.0.1:8765/a") == ("", "127.0.0.1", "")


def test_ipv4_host_is_not_a_domain_name():
    assert URLParser().get_domain_parts("http://example.test/a") == ("", "example", "test")
    assert URLParser().get_domain_parts("http://a.example.test/a") == ("a", "example", "test")


def test_method3_groups_ipv4_under_its_address(tmp_path):
    rec = URLRecord(schema_version=1, url="http://127.0.0.1:8765/a", url_normalized="", depth=0, parent_url="",
                    fragments=[], discovered_at=1, queued_at=1)
    organized = BySubdomainOrganizer(tmp_path).organize([rec])
    assert list(organized) == ["<root>.127.0.0.1"]
