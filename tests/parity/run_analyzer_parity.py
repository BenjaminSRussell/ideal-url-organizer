"""Parity driver for analyzers (Python originals vs the Rust port).

Run from the repo root:  python tests/parity/run_analyzer_parity.py [path/to/url-organizer-binary]

Currently covers: data_quality_analyzer (data_quality_report.json + data_quality_report.md).
Each generated URL-record corpus must produce byte-identical report files (CRLF normalised).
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
sys.path.insert(0, str(ROOT))
sys.stdout.reconfigure(encoding="utf-8")
DEFAULT_BIN = ROOT / "target" / "release" / ("url-organizer.exe" if os.name == "nt" else "url-organizer")
BIN = sys.argv[1] if len(sys.argv) > 1 else str(DEFAULT_BIN)
ENV = {**os.environ, "PYTHONPATH": str(ROOT), "PYTHONUTF8": "1", "PYTHONIOENCODING": "utf-8"}


def make_records(n: int, seed: int) -> list[str]:
    """Deterministic URLRecord rows as JSON lines (all 15 dataclass fields)."""
    rnd = random.Random(seed)
    hosts = ["example.com", "Blog.Example.org", "shop.example.net:8080", "localhost:0", "a.b.c.example.io", "[::1]:9000"]
    paths = ["/", "/index.html", "/docs/readme.PDF", "/img/logo.png?v=2", "/x.tar.gz", "/v1/api",
             "/noext.", "/long.extensionname", "/café/中.txt", "/a.b1?q=.zip", "/p%20q.html#frag"]
    rows, urls = [], []
    for i in range(n):
        scheme = rnd.choice(["https", "https", "http"])
        url = f"{scheme}://{rnd.choice(hosts)}{rnd.choice(paths)}"
        if rnd.random() < 0.2 and urls:
            url = rnd.choice(urls)  # duplicates
        urls.append(url)
        parent = rnd.choice([None, "", None, rnd.choice(urls)])
        disc = rnd.choice([1700000000 + i, 1700000000.5 + i, 1700000000 + rnd.randint(0, 500)])
        crawled = rnd.choice([None, None, 1700001000 + i, 0])
        rows.append({
            "schema_version": 1, "url": url, "url_normalized": url.lower() if rnd.random() < 0.9 else url,
            "depth": rnd.randint(0, 5), "parent_url": parent, "fragments": [],
            "discovered_at": disc, "queued_at": 1700000000 + i, "crawled_at": crawled,
            "response_time_ms": rnd.choice([None, 120]), "status_code": rnd.choice([None, 200, 404]),
            "content_type": rnd.choice([None, None, None, "text/html"]),
            "content_length": rnd.choice([None, 512]), "title": rnd.choice([None, None, "", "Home"]),
            "link_count": rnd.choice([None, 3, []]),
        })
    return [json.dumps(r) for r in rows]


def run_python(data: Path, out: Path) -> str:
    from src.analyzers.data_quality_analyzer import DataQualityAnalyzer
    from src.core.data_loader import DataLoader

    try:
        with contextlib.redirect_stdout(io.StringIO()):
            DataQualityAnalyzer(out).run(DataLoader(str(data)))
        return "ok"
    except Exception:  # noqa: BLE001 - parity needs only the success/failure status
        return "error"


def run_rust(data: Path, out: Path) -> str:
    proc = subprocess.run([BIN, "--analyze", "data-quality", "--data", str(data), "--out", str(out)],
                          cwd=ROOT, env=ENV, capture_output=True, text=True, encoding="utf-8")
    return "ok" if proc.returncode == 0 else "error"


def main() -> int:
    corpora = [("empty", 0, 0), ("one", 1, 1), ("few", 4, 2), ("medium", 80, 3), ("large", 600, 4)]
    fails: list[str] = []
    with tempfile.TemporaryDirectory() as td:
        for label, n, seed in corpora:
            data = Path(td, f"{label}.jsonl")
            data.write_text("\n".join(make_records(n, seed)) + ("\n" if n else ""), encoding="utf-8")
            py, rs = Path(td, label, "py"), Path(td, label, "rs")
            ps, rstat = run_python(data, py), run_rust(data, rs)
            if ps != rstat:
                fails.append(f"{label}: status py={ps} rs={rstat}")
                continue
            if ps == "ok":
                for name in ["data_quality_report.json", "data_quality_report.md"]:
                    a = (py / name).read_bytes().replace(b"\r\n", b"\n")
                    b = (rs / name).read_bytes()
                    if a != b:
                        fails.append(f"{label}: {name} differs")
            print(f"{label}: {n} records; python={ps} rust={rstat}")
    if fails:
        print("FAIL:")
        for f in fails:
            print("  -", f)
        return 1
    print("PASS: data_quality_analyzer output is byte-identical to the Python original")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
