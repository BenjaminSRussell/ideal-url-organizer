"""Regression (run-and-use pass, 2026-12-08): a malformed URL is skipped with a warning, not fatal.

Before the fix, one row such as 'http://[::1' or 'http://127.0.0.1:99999/' aborted every organizer that parses
URLs. The Rust loader (records::load) applies the same rule.
"""
import json

from src.core.data_loader import DataLoader


def _row(url):
    return {"schema_version": 1, "url": url, "url_normalized": url, "depth": 0, "parent_url": "",
            "fragments": [], "discovered_at": 1, "queued_at": 1}


def test_malformed_urls_are_skipped(tmp_path, capsys):
    path = tmp_path / "urls.jsonl"
    rows = [_row("http://example.test/a"), _row("http://[::1"), _row("http://127.0.0.1:99999/"),
            _row("http://example.test/b")]
    path.write_text("".join(json.dumps(r) + "\n" for r in rows), encoding="utf-8")
    loader = DataLoader(str(path))
    assert [r.url for r in loader.load()] == ["http://example.test/a", "http://example.test/b"]
    assert "skipping invalid URL" in capsys.readouterr().err


def test_iter_records_skips_malformed_urls(tmp_path):
    path = tmp_path / "urls.jsonl"
    path.write_text("".join(json.dumps(_row(u)) + "\n" for u in ["http://[::1", "http://example.test/ok"]), encoding="utf-8")
    assert [r.url for r in DataLoader(str(path)).iter_records()] == ["http://example.test/ok"]
