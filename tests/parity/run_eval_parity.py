"""Parity driver for --evaluate (src/eval/harness.py).

Run from the repo root:  python tests/parity/run_eval_parity.py [path/to/url-organizer-binary]

Two golden files are used: the repo fixture tests/fixtures/urls.jsonl, and an extended copy with a
deliberately wrong expectation, a row without `expected`, and a URL that only appears in the extension.
For each, the Python harness and the Rust --evaluate run with the same arguments. Compared:
exit code, stdout (the "wrote" lines differ by file path and are skipped), the JSON report, the HTML
explorer (generated timestamp replaced) and the eval_metrics / eval_disagreements rows in SQLite.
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

EXTRA_ROWS = [
    {"url": "https://wrong.example.org/x", "expected": {"method_01_by_domain": "not-the-domain",
                                                        "method_07_by_tld": "org"}},
    {"url": "ftp://files.example.net/readme"},
    {"url": "http://extra.example.com:81/p?q=1", "expected": {"method_08_by_protocol": "http"}},
]

CASES = [
    ("fixture-all-default-threshold", None, ["all"], "0.99"),
    ("extended-all-threshold-1", "extended", ["all"], "1"),
    ("extended-primary-only-pass", "extended", ["method_01_by_domain"], "0"),
]


def run(argv, cwd=ROOT):
    proc = subprocess.run(argv, cwd=cwd, env=ENV, capture_output=True, text=True, encoding="utf-8")
    return proc.returncode, proc.stdout.replace("\r\n", "\n"), proc.stderr


def without_wrote(text: str) -> str:
    return "\n".join(line for line in text.split("\n") if not line.startswith("wrote "))


def normalise_json(obj: dict) -> dict:
    obj = dict(obj)
    obj.pop("generated_at", None)
    return obj


def normalise_html(text: str) -> str:
    return "\n".join(
        "<p>Generated <normalised></p>" if line.startswith("<p>Generated ") else line
        for line in text.replace("\r\n", "\n").split("\n")
    )


def db_rows(path: Path) -> dict:
    con = sqlite3.connect(str(path))
    try:
        return {
            "metrics": con.execute("SELECT method, n, correct, accuracy FROM eval_metrics ORDER BY id").fetchall(),
            "disagreements": con.execute(
                "SELECT method, url, expected, predicted FROM eval_disagreements ORDER BY id"
            ).fetchall(),
        }
    finally:
        con.close()


def check_case(fails: list[str], name: str, golden: Path, methods: list[str], fail_under: str, td: Path) -> None:
    py_db, rs_db = td / f"{name}_py.sqlite", td / f"{name}_rs.sqlite"
    py_html, rs_html = td / f"{name}_py.html", td / f"{name}_rs.html"
    py_json, rs_json = td / f"{name}_py.json", td / f"{name}_rs.json"

    py_argv = [sys.executable, "-m", "src.eval.harness", "--golden", str(golden)]
    for m in methods:
        py_argv += ["--method", m]
    py_argv += ["--db", str(py_db), "--html", str(py_html), "--json-out", str(py_json), "--fail-under", fail_under]
    rs_argv = [BIN, "--evaluate", "--eval-golden", str(golden)]
    for m in methods:
        rs_argv += ["--eval-method", m]
    rs_argv += ["--eval-db", str(rs_db), "--eval-html", str(rs_html), "--eval-json-out", str(rs_json),
                "--evaluate-fail-under", fail_under]

    rc_py, out_py, err_py = run(py_argv)
    rc_rs, out_rs, err_rs = run(rs_argv)
    if rc_py != rc_rs:
        fails.append(f"[{name}] exit codes differ: python={rc_py} rust={rc_rs}\n    {err_rs[-300:]}")
        return
    print(f"[{name}] exit code {rc_py} on both sides")

    if without_wrote(out_py) != without_wrote(out_rs):
        fails.append(f"[{name}] stdout differs:\n    py: {out_py!r}\n    rs: {out_rs!r}")
    else:
        print(f"[{name}] stdout identical ({len(without_wrote(out_py).splitlines())} lines)")

    j_py = normalise_json(json.loads(py_json.read_text(encoding="utf-8")))
    j_rs = normalise_json(json.loads(rs_json.read_text(encoding="utf-8")))
    if j_py != j_rs:
        fails.append(f"[{name}] JSON report differs")
    else:
        print(f"[{name}] JSON report identical (metrics={len(j_py['metrics'])}, cross={len(j_py['cross_method_disagreements'])})")

    h_py = normalise_html(py_html.read_text(encoding="utf-8"))
    h_rs = normalise_html(rs_html.read_text(encoding="utf-8"))
    if h_py != h_rs:
        fails.append(f"[{name}] HTML differs")
    else:
        print(f"[{name}] HTML identical ({len(h_py)} chars)")

    d_py, d_rs = db_rows(py_db), db_rows(rs_db)
    if d_py != d_rs:
        fails.append(f"[{name}] SQLite rows differ:\n    py: {d_py}\n    rs: {d_rs}")
    else:
        print(f"[{name}] SQLite identical (metrics={len(d_py['metrics'])}, disagreements={len(d_py['disagreements'])})")


def main() -> int:
    fails: list[str] = []
    with tempfile.TemporaryDirectory() as td_s:
        td = Path(td_s)
        fixture = ROOT / "tests" / "fixtures" / "urls.jsonl"
        base_rows = [line for line in fixture.read_text(encoding="utf-8").splitlines() if line.strip()]
        extended = td / "extended.jsonl"
        extended.write_text("\n".join(base_rows + [json.dumps(r) for r in EXTRA_ROWS]) + "\n", encoding="utf-8")
        for name, golden_kind, methods, fail_under in CASES:
            golden = extended if golden_kind == "extended" else fixture
            check_case(fails, name, golden, methods, fail_under, td)
    if fails:
        print("FAIL:")
        for f in fails:
            print("  -", f)
        return 1
    print("PASS: --evaluate matches the Python harness")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
