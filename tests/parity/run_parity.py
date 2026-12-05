"""Parity driver: original Python vs Rust port on the tricky-URL corpus.

Run from the repo root:  python tests/parity/run_parity.py [path/to/url-organizer-binary]
Exit code 0 only if (1) the per-URL probe is byte-identical, and (2) for the full
corpus and the parse-clean subset, every one of the 21 methods has the same
success/failure status and byte-identical output files (summary.json, *.jsonl, ...).
"""
import filecmp, json, os, subprocess, sys, tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
BIN = sys.argv[1] if len(sys.argv) > 1 else str(ROOT / "target" / "release" / ("url-organizer.exe" if os.name == "nt" else "url-organizer"))
ENV = {**os.environ, "PYTHONPATH": str(ROOT), "TZ": "UTC", "PYTHONUTF8": "1", "PYTHONIOENCODING": "utf-8"}
CONFIG = str(ROOT / "config" / "global.yaml.example")
fails = []
sys.stdout.reconfigure(encoding="utf-8")

def sh(*a, **kw):
    return subprocess.run(a, cwd=ROOT, env=kw.pop("env", ENV), check=True, capture_output=True, text=True, encoding="utf-8", **kw)

def norm(b):  # python text mode writes CRLF on Windows
    return b.replace(bytes([13, 10]), bytes([10]))

def diff_trees(a: Path, b: Path, label: str):
    files_a = {p.relative_to(a) for p in a.rglob("*") if p.is_file() and p.name != "_status.json"}
    files_b = {p.relative_to(b) for p in b.rglob("*") if p.is_file()}
    if files_a != files_b:
        fails.append(f"{label}: file sets differ: only-py={sorted(map(str, files_a - files_b))[:5]} only-rs={sorted(map(str, files_b - files_a))[:5]}")
    bad = [str(f) for f in files_a & files_b if norm((a / f).read_bytes()) != (b / f).read_bytes()]
    if bad:
        fails.append(f"{label}: {len(bad)} files differ, e.g. {bad[:5]}")
    return len(files_a), len(bad)

def rust_status(out: str):
    st, cur = {}, None
    names = [l.split(":")[0].strip() for l in sh(BIN, "--list").stdout.splitlines() if l.startswith("  method_")]
    i = -1
    for line in out.splitlines():
        if line.startswith("Completed successfully"):
            i += 1; st[names[i]] = "ok"
        elif line.startswith("Error:"):
            i += 1; st[names[i]] = "error"
    return st

def run_pair(name, data, tz="UTC"):
    env = {**ENV, "TZ": tz}
    if os.name == "nt":  # Windows ignores TZ in both runtimes: both just use the system zone
        env.pop("TZ")
    with tempfile.TemporaryDirectory() as td:
        py, rs = Path(td, "py"), Path(td, "rs")
        py.mkdir(); rs.mkdir()
        sh(sys.executable, "tests/parity/run_python.py", "run", str(data), str(py), CONFIG, env=env)
        out = sh(BIN, "--all", "--data", str(data), "--out", str(rs), "--config", CONFIG, env=env) if False else \
            subprocess.run([BIN, "--all", "--data", str(data), "--out", str(rs), "--config", CONFIG], cwd=ROOT, env=env, capture_output=True, text=True, encoding="utf-8")
        pst = json.loads(Path(py, "_status.json").read_text())
        rst = rust_status(out.stdout)
        if pst != rst:
            fails.append(f"{name}: status differs py={ {k: v for k, v in pst.items() if rst.get(k) != v} } rs={ {k: v for k, v in rst.items() if pst.get(k) != v} }")
        n, bad = diff_trees(py, rs, name)
        print(f"{name}: {sum(v == 'ok' for v in pst.values())}/21 methods ok in both; {n} output files compared, {bad} differ")

def main():
    sys.path.insert(0, str(HERE))
    import gen_corpus
    urls = gen_corpus.gen()
    recs = gen_corpus.records(urls)
    with tempfile.TemporaryDirectory() as td:
        full = Path(td, "full.jsonl")
        full.write_text("".join(json.dumps(r) + "\n" for r in recs), encoding="utf-8", newline="\n")
        # 1. per-URL probe (errors included)
        py_p, rs_p = Path(td, "py_probe.jsonl"), Path(td, "rs_probe.jsonl")
        sh(sys.executable, "tests/parity/run_python.py", "probe", str(full), str(py_p))
        rs_p.write_text(sh(BIN, "--probe", str(full)).stdout, encoding="utf-8", newline="\n")
        a, b = py_p.read_text(encoding="utf-8").splitlines(), rs_p.read_text(encoding="utf-8").splitlines()
        nerr = sum('"error": true' in l for l in a)
        d = [(x, y) for x, y in zip(a, b) if x != y]
        print(f"probe: {len(a)} URLs ({nerr} rejected by urllib), {len(d)} differ")
        if len(a) != len(b) or d:
            fails.append(f"probe: {len(d)} differing URLs, first: {d[:1]}")
        # 2. whole-pipeline: full corpus (several methods must fail identically), clean subset (all must run)
        run_pair("full-corpus", full)
        ok_urls = {json.loads(l)["url"] for l in a if '"error": true' not in l}
        clean = Path(td, "clean.jsonl")
        keep = [r for r in recs if r["url"] in ok_urls and (r["parent_url"] is None or r["parent_url"] in ok_urls)]
        clean.write_text("".join(json.dumps(r) + "\n" for r in keep), encoding="utf-8", newline="\n")
        run_pair("clean-corpus", clean)
        run_pair("clean-corpus-tz-NewYork", clean, tz="America/New_York")
    if fails:
        print("PARITY FAILED:\n  " + "\n  ".join(fails)); sys.exit(1)
    print("PARITY OK")

main()
