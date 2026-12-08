"""Regression: JSONL input is read and written as UTF-8 regardless of the platform default encoding.

On Windows the default text encoding is cp1252, so a bare open() turned 'münchen' into mojibake and changed
the dedupe counts (found by a run-and-use pass, 2026-12-08). The test pins the encoding of the open calls.
"""
import builtins
import json

from src.core import data_loader as dl


def _row(url):
    return {"schema_version": 1, "url": url, "url_normalized": url, "depth": 0, "parent_url": "",
            "fragments": [], "discovered_at": 1, "queued_at": 1}


def test_loader_reads_utf8_jsonl(tmp_path):
    path = tmp_path / "urls.jsonl"
    url = "http://münchen.test/中文"
    path.write_text(json.dumps(_row(url), ensure_ascii=False) + "\n", encoding="utf-8")
    assert [r.url for r in dl.DataLoader(str(path)).load()] == [url]


def test_loader_passes_utf8_to_open(tmp_path, monkeypatch):
    path = tmp_path / "urls.jsonl"
    path.write_text(json.dumps(_row("http://a.test/")) + "\n", encoding="utf-8")
    seen = []

    def spy(*args, **kwargs):
        seen.append(kwargs.get("encoding"))
        return builtins.open(*args, **kwargs)

    monkeypatch.setattr(dl, "open", spy, raising=False)
    dl.DataLoader(str(path)).load()
    assert seen and all(enc == "utf-8" for enc in seen)
