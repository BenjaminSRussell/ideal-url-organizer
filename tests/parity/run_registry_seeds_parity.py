"""Parity driver for the organizer registry (src/organizers/registry.py) and export-seeds
(src/export/seeds.py + scripts/export_seeds.py).

Run from the repo root:  python tests/parity/run_registry_seeds_parity.py [path/to/url-organizer-binary]

- Registry: the Python render_methods_md() / discover_methods() / --check exit code against the
  Rust --methods-md, --methods-json and --check-methods-md, on the real repo.
- Export seeds: the Python script and the Rust --export-seeds produce byte-identical JSONL for
  synthetic organized inputs (unicode, numeric and string pages, dict pages with final_url only,
  empty buckets, falsy values), and identical --schema output.
"""
import json
import os
import subprocess
import sys
import tempfile
from dataclasses import asdict
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(ROOT))
sys.stdout.reconfigure(encoding="utf-8")
DEFAULT_BIN = ROOT / "target" / "release" / ("url-organizer.exe" if os.name == "nt" else "url-organizer")
BIN = sys.argv[1] if len(sys.argv) > 1 else str(DEFAULT_BIN)
ENV = {**os.environ, "PYTHONPATH": str(ROOT), "PYTHONUTF8": "1", "PYTHONIOENCODING": "utf-8"}


def run(argv, cwd=ROOT):
    proc = subprocess.run(argv, cwd=cwd, env=ENV, capture_output=True, text=True, encoding="utf-8")
    return proc.returncode, proc.stdout.replace("\r\n", "\n"), proc.stderr


def norm(s: str) -> str:
    return s.replace("\r\n", "\n")


def check_registry(fails: list[str]) -> None:
    from src.organizers.registry import discover_methods, render_methods_md

    py_md = render_methods_md(discover_methods())
    rc, rs_md, _ = run([BIN, "--methods-md"])
    if rc != 0 or rs_md.rstrip("\n") != py_md.rstrip("\n"):
        fails.append("registry markdown differs from Python render_methods_md()")
    else:
        print(f"registry markdown: {len(py_md)} chars identical")

    py_json = json.dumps([asdict(m) for m in discover_methods()], indent=2)
    rc, rs_json, _ = run([BIN, "--methods-json"])
    if rc != 0 or rs_json.rstrip("\n") != py_json:
        fails.append("registry JSON differs from Python discover_methods()")
    else:
        print("registry JSON: identical")

    py_check, _, _ = run([sys.executable, "-m", "src.organizers.registry", "--check"])
    rs_check, _, _ = run([BIN, "--check-methods-md"])
    if py_check != rs_check:
        fails.append(f"--check exit codes differ: python={py_check} rust={rs_check}")
    else:
        print(f"registry --check exit code: {py_check} on both sides")


def organized_fixture() -> dict:
    return {
        "buckets": {
            "example.com": [
                {"url": "https://example.com/a", "final_url": "https://example.com/a"},
                {"url": "", "final_url": "https://example.com/fallback"},
                {"url": None, "final_url": None},
                "https://example.com/plain-string",
                "",
                42,
                None,
            ],
            "Ünï": [{"url": "https://ünï.example/ß?q=é"}, {"url": "https://x.example/日本"}],
            "empty": [],
            "zero": 0,
            "none": None,
            "stringy": "ab",
        }
    }


def check_seeds(fails: list[str], td: Path) -> None:
    src = td / "organized.json"
    src.write_text(json.dumps(organized_fixture(), ensure_ascii=False), encoding="utf-8")
    py_out = td / "py_seeds.jsonl"
    rs_out = td / "rs_seeds.jsonl"
    rc_py, py_stdout, _ = run([sys.executable, "scripts/export_seeds.py", "--method", "by_domain",
                               "--input", str(src), "--out", str(py_out)])
    rc_rs, rs_stdout, rs_err = run([BIN, "--export-seeds", "--seeds-method", "by_domain",
                                    "--seeds-input", str(src), "--seeds-out", str(rs_out)])
    if rc_py != 0 or rc_rs != 0:
        fails.append(f"export exit codes: python={rc_py} rust={rc_rs} {rs_err}")
        return
    a = norm(py_out.read_text(encoding="utf-8"))
    b = norm(rs_out.read_text(encoding="utf-8"))
    if a != b:
        al, bl = a.split("\n"), b.split("\n")
        for i, (x, y) in enumerate(zip(al, bl)):
            if x != y:
                fails.append(f"seeds line {i + 1}:\n    py: {x!r}\n    rs: {y!r}")
                break
        else:
            fails.append(f"seeds length differs ({len(al)} vs {len(bl)})")
    else:
        print(f"seeds JSONL: {a.count(chr(10))} rows identical")
    if py_stdout.split("to ")[0] != rs_stdout.split("to ")[0]:
        fails.append("seeds stdout prefix differs")

    rc_py, py_schema, _ = run([sys.executable, "scripts/export_seeds.py", "--method", "x", "--input", "x",
                               "--out", "x", "--schema"])
    rc_rs, rs_schema, _ = run([BIN, "--export-seeds", "--seeds-schema"])
    if py_schema != rs_schema:
        fails.append("--schema output differs from SEED_SCHEMA_DOC")
    else:
        print("seed schema text: identical")


def main() -> int:
    fails: list[str] = []
    check_registry(fails)
    with tempfile.TemporaryDirectory() as td_s:
        check_seeds(fails, Path(td_s))
    if fails:
        print("FAIL:")
        for f in fails:
            print("  -", f)
        return 1
    print("PASS: registry and export-seeds match the Python originals")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
