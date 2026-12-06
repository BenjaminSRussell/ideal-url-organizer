"""Parity driver for --run-db (src/results/runner.py + src/results/db.py).

Run from the repo root:  python tests/parity/run_db_parity.py [path/to/url-organizer-binary]

Both sides run the same URL list and method list with --no-export-fs, then the two SQLite files are
compared table by table: schema text, urls, method_assignments (label and payload per row, in id order)
and runs. Timestamps and the run id (random per run) are excluded or replaced by a placeholder, and
the printed summaries are compared after dropping run_id and db.

Scope: the six runner methods (01, 02, 03, 07, 08, 11) plus an unknown id and a non-runner id, which
both sides report as KeyError-style errors with error rows.
"""
import json
import os
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.stdout.reconfigure(encoding="utf-8")
DEFAULT_BIN = ROOT / "target" / "release" / ("url-organizer.exe" if os.name == "nt" else "url-organizer")
BIN = sys.argv[1] if len(sys.argv) > 1 else str(DEFAULT_BIN)
ENV = {**os.environ, "PYTHONPATH": str(ROOT), "PYTHONUTF8": "1", "PYTHONIOENCODING": "utf-8"}

URLS = [
    "# comment line",
    "",
    "https://example.com/a",
    "https://example.com/a/b.PDF?x=1#frag",
    "https://Sub.Example.co.uk:8443/path/ünï/日本.html",
    "http://localhost:8080/",
    "https://example.com/a",
    "https://example.org/img/logo.png",
    "https://example.org/noext/",
    "http://192.168.0.1/index.php?q=ß",
    "https://ünï.example/ß?q=é",
    "https://example.net/x.y.z.tar.gz",
]

SIX = ",".join([
    "method_01_by_domain",
    "method_02_by_depth",
    "method_03_by_subdomain",
    "method_07_by_tld",
    "method_08_by_protocol",
    "method_11_by_file_extension",
])

CASES = [
    ("six-plus-unknown", f"{SIX},method_99_nope,method_04_by_path_structure", 0),
    ("limit-two", "method_07_by_tld,method_08_by_protocol,method_11_by_file_extension", 2),
]


def run(argv, cwd=ROOT):
    proc = subprocess.run(argv, cwd=cwd, env=ENV, capture_output=True, text=True, encoding="utf-8")
    return proc.returncode, proc.stdout.replace("\r\n", "\n"), proc.stderr


def dump_db(path: Path) -> dict:
    con = sqlite3.connect(str(path))
    try:
        out = {
            "schema": con.execute("SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY name").fetchall(),
            "urls": con.execute("SELECT id, url, url_normalized FROM urls ORDER BY id").fetchall(),
            "assignments": con.execute(
                "SELECT id, method_id, url_id, label, payload_json, run_id IS NULL "
                "FROM method_assignments ORDER BY id"
            ).fetchall(),
            "run_refs_valid": con.execute(
                "SELECT COUNT(*) FROM method_assignments WHERE run_id IS NOT NULL AND run_id NOT IN (SELECT id FROM runs)"
            ).fetchone()[0],
            "runs": con.execute(
                "SELECT methods_json, status, started_at IS NOT NULL, finished_at IS NOT NULL "
                "FROM runs ORDER BY rowid"
            ).fetchall(),
        }
    finally:
        con.close()
    return out


def check_case(fails: list[str], name: str, methods: str, limit: int, urls_file: Path, td: Path) -> None:
    py_db = td / f"{name}_py.db"
    rs_db = td / f"{name}_rs.db"
    py_argv = [sys.executable, "-m", "src.results.runner", "--urls", str(urls_file), "--out", str(py_db),
               "--methods", methods, "--no-export-fs"]
    rs_argv = [BIN, "--run-db", "--urls-file", str(urls_file), "--results-db", str(rs_db),
               "--run-methods", methods, "--no-export-fs"]
    if limit:
        py_argv += ["--limit-methods", str(limit)]
        rs_argv += ["--limit-methods", str(limit)]

    rc_py, py_out, py_err = run(py_argv)
    rc_rs, rs_out, rs_err = run(rs_argv)
    if rc_py != rc_rs:
        fails.append(f"[{name}] exit codes differ: python={rc_py} rust={rc_rs} {rs_err[-300:]}")
        return

    py_sum = json.loads(py_out)
    rs_sum = json.loads(rs_out)
    for s in (py_sum, rs_sum):
        s.pop("run_id", None)
        s.pop("db", None)
    if py_sum != rs_sum:
        fails.append(f"[{name}] summaries differ:\n    py: {py_sum}\n    rs: {rs_sum}")
    else:
        print(f"[{name}] summary identical: {py_sum['results']}, assignments={py_sum['assignments']}")

    py_dump = dump_db(py_db)
    rs_dump = dump_db(rs_db)
    for key in py_dump:
        if py_dump[key] != rs_dump[key]:
            a, b = py_dump[key], rs_dump[key]
            if isinstance(a, list) and isinstance(b, list):
                for i, (x, y) in enumerate(zip(a, b)):
                    if x != y:
                        fails.append(f"[{name}] {key} row {i}:\n    py: {x!r}\n    rs: {y!r}")
                        break
                else:
                    fails.append(f"[{name}] {key} length differs ({len(a)} vs {len(b)})")
            else:
                fails.append(f"[{name}] {key} differs:\n    py: {a!r}\n    rs: {b!r}")
        else:
            size = len(py_dump[key]) if isinstance(py_dump[key], list) else py_dump[key]
            print(f"[{name}] {key}: identical ({size})")


def main() -> int:
    fails: list[str] = []
    with tempfile.TemporaryDirectory() as td_s:
        td = Path(td_s)
        urls_file = td / "urls.txt"
        urls_file.write_text("\n".join(URLS) + "\n", encoding="utf-8")
        for name, methods, limit in CASES:
            check_case(fails, name, methods, limit, urls_file, td)
    if fails:
        print("FAIL:")
        for f in fails:
            print("  -", f)
        return 1
    print("PASS: --run-db SQLite output matches the Python runner")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
