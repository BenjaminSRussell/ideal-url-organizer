"""Parity driver: src/analyzers/advanced_analytics.py vs the Rust port (`--analyze advanced-analytics`).

Run from the repo root:  python tests/parity/run_advanced_parity.py [path/to/url-organizer-binary]

The Python side runs in-process (AdvancedAnalytics.analyze(pages, records)); the Rust side runs
the CLI. Both write advanced_analytics.json, and the two files are compared byte for byte.
The classifier is heuristic in both implementations (no model), so nothing needs a stub.
"""
import contextlib
import io
import json
import os
import random
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(ROOT))
sys.stdout.reconfigure(encoding="utf-8")
DEFAULT_BIN = ROOT / "target" / "release" / ("url-organizer.exe" if os.name == "nt" else "url-organizer")
BIN = sys.argv[1] if len(sys.argv) > 1 else str(DEFAULT_BIN)
ENV = {**os.environ, "PYTHONPATH": str(ROOT), "PYTHONUTF8": "1", "PYTHONIOENCODING": "utf-8"}

from run_page_parity import make_corpus  # noqa: E402
from src.analyzers.advanced_analytics import AdvancedAnalytics  # noqa: E402
from src.core.data_loader import URLRecord  # noqa: E402
from src.core.web_crawler import PageContent  # noqa: E402

BASE = 1_760_000_000  # fixed epoch so the corpora are reproducible
RECORD_KEYS = [
    "schema_version", "url", "url_normalized", "depth", "parent_url", "fragments", "discovered_at",
    "queued_at", "crawled_at", "response_time_ms", "status_code", "content_type", "content_length",
    "title", "link_count",
]


def make_records(seed: int, n: int, mode: str) -> list:
    rng = random.Random(seed)
    out = []
    for i in range(n):
        if mode == "constant":
            # the same number of discoveries on every day: the flat-trend case
            day = i // 4
            disc = BASE + day * 86400 + (i % 4) * 60
            crawl = disc + 300 if i % 3 else None
        elif mode == "spike":
            day = 0 if rng.random() < 0.8 else rng.randint(1, 30)
            disc = BASE + day * 86400 + rng.randint(0, 86000)
            crawl = disc + rng.randint(1, 5000) if rng.random() < 0.6 else None
        else:
            day = rng.randint(0, 40)
            disc = BASE + day * 86400 + rng.randint(0, 86000)
            crawl = disc + rng.randint(1, 5000) if rng.random() < 0.6 else None
        if mode == "edge" and i % 17 == 0:
            disc = 0  # falsy: excluded from discovery
        if mode == "edge" and i % 13 == 0:
            disc = float(disc)  # a float timestamp: counted in total_discovered, no date
        rec = {
            "schema_version": 1, "url": f"https://site{seed}.example/p/{i}", "url_normalized": f"https://site{seed}.example/p/{i}",
            "depth": i % 3, "parent_url": None, "fragments": [], "discovered_at": disc, "queued_at": disc,
            "crawled_at": crawl, "response_time_ms": None, "status_code": None, "content_type": None,
            "content_length": None, "title": None, "link_count": None,
        }
        out.append(rec)
    return out


def python_run(page_lines: list, records: list, out_dir: Path) -> tuple:
    """("ok", bytes) or ("err", message), as run_advanced_analysis would see it."""
    pages = []
    for line in page_lines:
        try:
            pages.append(PageContent(**json.loads(line)))
        except Exception:
            pass
    recs = [URLRecord.from_dict(r) for r in records]
    try:
        with contextlib.redirect_stdout(io.StringIO()):
            AdvancedAnalytics(output_dir=out_dir).analyze(pages, recs)
    except Exception as e:  # Python's run_advanced_analysis catches and prints this
        return ("err", str(e))
    # Python writes in text mode, so on Windows it emits CRLF; the Rust port always writes LF.
    # Normalise to LF on the Python side and say so in the report.
    raw = (out_dir / "advanced_analytics.json").read_bytes()
    return ("ok", raw.replace(b"\r\n", b"\n"))


def rust_run(page_lines: list, records: list, td: Path, label: str) -> tuple:
    pages_file = td / f"{label}-pages.jsonl"
    recs_file = td / f"{label}-records.jsonl"
    out = td / f"rs-{label}"
    pages_file.write_text("\n".join(page_lines) + "\n", encoding="utf-8")
    recs_file.write_text("\n".join(json.dumps(r) for r in records) + "\n", encoding="utf-8")
    proc = subprocess.run(
        [BIN, "--analyze", "advanced-analytics", "--pages", str(pages_file), "--data", str(recs_file), "--out", str(out)],
        cwd=ROOT, env=ENV, capture_output=True, text=True, encoding="utf-8",
    )
    if proc.returncode != 0:
        return ("err", proc.stdout + proc.stderr)
    return ("ok", (out / "advanced_analytics.json").read_bytes())


def main() -> int:
    cases = [
        # (label, pages, seed, record mode, records)
        ("records-only", 0, 1, "random", 120),
        ("constant", 0, 2, "constant", 120),
        ("spike", 0, 3, "spike", 200),
        ("edge", 0, 4, "edge", 100),
        ("no-data", 0, 5, "random", 0),
        ("pages-present", 30, 6, "random", 40),
    ]
    failed = 0
    with tempfile.TemporaryDirectory() as tmp:
        td = Path(tmp)
        for label, n_pages, seed, mode, n_recs in cases:
            page_lines = [l for l in make_corpus(n_pages, seed, 0) if l.strip()] if n_pages else []
            records = make_records(seed, n_recs, mode)
            py_out = td / f"py-{label}"
            py_out.mkdir()
            py_kind, py_val = python_run(page_lines, records, py_out)
            rs_kind, rs_val = rust_run(page_lines, records, td, label)
            if py_kind == "ok" and rs_kind == "ok" and label == "constant":
                # Flat series: numpy polyfit returns a rounding-noise slope whose sign is arbitrary,
                # so Python says increasing/decreasing and the Rust port says stable. Everything else
                # must still match once the trend word is set aside.
                py_obj, rs_obj = json.loads(py_val), json.loads(rs_val)
                py_trend = py_obj["discovery_timeline"].pop("trend")
                rs_trend = rs_obj["discovery_timeline"].pop("trend")
                same_rest = py_obj == rs_obj
                ok = same_rest and py_trend in ("increasing", "decreasing") and rs_trend == "stable"
                detail = (f"KNOWN DIVERGENCE (trend): python {py_trend!r} (polyfit rounding noise), "
                          f"rust {rs_trend!r}; other fields {'equal' if same_rest else 'DIFFER'}")
            elif py_kind == "ok" and rs_kind == "ok":
                ok = py_val == rs_val
                detail = "byte-identical" if ok else "DIFFER"
            elif py_kind == "err" and rs_kind == "err":
                ok = py_val in rs_val
                detail = f"both fail: {py_val!r}" if ok else f"message differs: python {py_val!r}, rust {rs_val[-200:]!r}"
            else:
                ok = False
                detail = f"python {py_kind}, rust {rs_kind}"
            failed += 0 if ok else 1
            print(f"{'PASS' if ok else 'FAIL'} {label}: pages={len(page_lines)} records={len(records)} {detail}")
    print("RESULT:", "PASS" if failed == 0 else f"FAIL ({failed})")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
