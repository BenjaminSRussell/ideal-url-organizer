"""Regression (run-and-use pass 3, 2026-12-09): method 3 writes one file per subdomain. An IPv6 host
('[::1]') put ':' into the file name, which Windows rejects (Errno 22). Names now use the shared sanitiser."""
from src.core.data_loader import URLRecord
from src.core.filenames import safe_filename
from src.organizers.method_03_by_subdomain import BySubdomainOrganizer


def test_sanitiser_removes_characters_windows_rejects():
    assert safe_filename("root.[::1]") == "root_[__1].jsonl"
    assert safe_filename("www.example.com") == "www_example_com.jsonl"
    assert safe_filename("con") == "_con.jsonl"


def test_ipv6_host_subdomain_writes_valid_files(tmp_path):
    org = BySubdomainOrganizer(tmp_path / "out")
    fields = {"schema_version": 1, "url_normalized": None, "depth": 0, "parent_url": "", "fragments": [],
              "discovered_at": 1, "queued_at": 1, "crawled_at": None, "status_code": None,
              "content_type": None, "content_length": None, "title": None, "link_count": None}
    recs = [URLRecord.from_dict({**fields, "url": u, "url_normalized": u}) for u in
            ("http://[::1]:8080/a", "http://www.example.com/b")]
    org.save(org.organize(recs))
    names = sorted(p.name for p in (tmp_path / "out").iterdir())
    assert all(":" not in n for n in names), names
    assert "www.jsonl" in names, names
