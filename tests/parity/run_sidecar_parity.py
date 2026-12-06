"""Parity driver for the sidecar's data layer (server/aggregator.py and server/jobs.py).

Run from the repo root:  python tests/parity/run_sidecar_parity.py [path/to/url-organizer-binary]

The FastAPI routes themselves are not exercised here: fastapi/uvicorn are not installed and
installing them is outside this slice. The HTTP layer is covered by cargo tests (tests/sidecar.rs).

Both sides read the same synthetic results_by_site/ and jobs/ trees:
- aggregate_all over several sites (complete, partial, falsy/invalid reports, zero denominators,
  case and unicode names, a stray file in the results root);
- list_jobs over completed, running, failed (with a 40-line stderr tail), and log-less jobs.

Process liveness is never probed for real: the Python side patches `server.jobs.is_pid_alive`
with a table, and the Rust side reads the same table via --sidecar-liveness. Calling the real
probe on Windows would run os.kill(pid, 0), which maps to CTRL_C_EVENT (see jobs.py notes).
"""
import contextlib
import io
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(ROOT))
sys.stdout.reconfigure(encoding="utf-8")
DEFAULT_BIN = ROOT / "target" / "release" / ("url-organizer.exe" if os.name == "nt" else "url-organizer")
BIN = sys.argv[1] if len(sys.argv) > 1 else str(DEFAULT_BIN)
ENV = {**os.environ, "PYTHONPATH": str(ROOT), "PYTHONUTF8": "1", "PYTHONIOENCODING": "utf-8"}

DQ = "analysis/data_quality_report.json"
INTEL = "reports/comprehensive_intelligence_report.json"
DEDUP = "methods/method_16_canonical_deduplication/summary.json"

PROGRESS = (
    "PROGRESS REPORT (120s elapsed, rate 4.2/sec)\n"
    "=====================\n"
    "  URLs Processed: 500 (4.2/sec) | Success: 450 | Failed: 30 | Timeout: 20\n"
    "  Success Rate: 90.0% | Total Discovered: 800\n"
)
PROGRESS_LATER = PROGRESS.replace("120s", "240s").replace("500 (4.2", "900 (3.8").replace("Success: 450", "Success: 810")
COMPLETE = (
    "Crawl complete: discovered 800, processed 500 (450 success, 30 failed, 20 timeout, 90.0% success rate), 120s\n"
    "GRACEFUL SHUTDOWN: Crawl Complete\n"
)


def write_json(p: Path, obj) -> None:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(obj, indent=2), encoding="utf-8")


def make_results(root: Path) -> None:
    full = root / "alpha"
    write_json(full / DQ, {
        "overview": {"total_records": 100, "unique_domains": 7},
        "temporal_analysis": {"crawl_rate": 91.5},
        "url_quality": {"url_length": {"avg": 42.25}},
    })
    write_json(full / INTEL, {"metadata": {"generated_date": "2026-12-01T10:00:00"}})
    write_json(full / DEDUP, {"total_duplicates": 5, "total_original_urls": 50})

    partial = root / "Beta"
    write_json(partial / DQ, {
        "overview": {"total_records": 3, "unique_domains": 1},
        "temporal_analysis": {"crawl_rate": 100},
        "url_quality": {"url_length": {"avg": 10}},
    })

    odd = root / "gamma"
    write_json(odd / DQ, {})  # falsy report: values become None, but not "missing"
    (odd / INTEL).parent.mkdir(parents=True, exist_ok=True)
    (odd / INTEL).write_text("{not json", encoding="utf-8")  # unparsable: counts as missing
    write_json(odd / DEDUP, {"total_duplicates": 2, "total_original_urls": 0})

    uni = root / "ümlaut"
    write_json(uni / DQ, {
        "overview": {"total_records": 2.5, "unique_domains": True},
        "temporal_analysis": {"crawl_rate": None},
        "url_quality": {"url_length": {"avg": 1e-05}},
    })
    (root / "README.txt").write_text("not a site", encoding="utf-8")


def make_jobs(root: Path, tmp: Path) -> dict:
    liveness = {"201": False, "202": True, "203": False, "204": False}

    def job(job_id, pid, log_text, params, log_present=True):
        d = root / job_id
        d.mkdir(parents=True, exist_ok=True)
        log = d / "log.txt"
        if log_present:
            log.write_text(log_text, encoding="utf-8")
        meta = {
            "id": job_id,
            "pid": pid,
            "argv": ["rust_sitemap", "crawl"],
            "params": params,
            "started_at": "2026-12-05T10:00:00.250000+00:00",
            "log_path": str(log if log_present else tmp / "missing.log"),
        }
        (d / "meta.json").write_text(json.dumps(meta, indent=2), encoding="utf-8")

    job("job_done", 201, PROGRESS + PROGRESS_LATER + COMPLETE,
        {"start_url": "https://a.example", "data_dir": "./data/jobs/job_done", "workers": 4, "ignore_robots": True})
    job("job_run", 202, PROGRESS + PROGRESS_LATER, {"start_url": "https://b.example"})
    dead_log = "\n".join(f"line {i}" for i in range(60)) + "\n" + PROGRESS
    job("job_dead", 203, dead_log, {"start_url": "https://c.example", "max_urls": 10})
    job("job_nolog", 204, "", {"start_url": "https://d.example"}, log_present=False)
    (root / "orphan").mkdir(parents=True, exist_ok=True)  # no meta.json: not listed
    return liveness


def python_dump(results: Path, jobs: Path, liveness: dict) -> str:
    from server import aggregator, jobs as jobs_mod

    table = {int(k): v for k, v in liveness.items()}
    with mock.patch.object(jobs_mod, "is_pid_alive", side_effect=lambda pid: table[pid]), \
            contextlib.redirect_stdout(io.StringIO()):
        out = {"aggregate": aggregator.aggregate_all(results), "jobs": jobs_mod.list_jobs(jobs)}
    return json.dumps(out, indent=2)


def rust_dump(results: Path, jobs: Path, liveness_file: Path) -> str:
    proc = subprocess.run(
        [BIN, "--sidecar-dump", "--results-dir", str(results), "--jobs-dir", str(jobs),
         "--sidecar-liveness", str(liveness_file)],
        cwd=ROOT, env=ENV, capture_output=True, text=True, encoding="utf-8",
    )
    if proc.returncode != 0:
        raise RuntimeError(f"rust sidecar dump exited {proc.returncode}: {proc.stderr}")
    return proc.stdout


def norm(s: str) -> str:
    return s.replace("\r\n", "\n").strip()


def main() -> int:
    with tempfile.TemporaryDirectory() as td_s:
        td = Path(td_s)
        results = td / "results_by_site"
        jobs = td / "jobs"
        make_results(results)
        liveness = make_jobs(jobs, td)
        liveness_file = td / "liveness.json"
        liveness_file.write_text(json.dumps(liveness), encoding="utf-8")

        py = norm(python_dump(results, jobs, liveness))
        rs = norm(rust_dump(results, jobs, liveness_file))
        if py == rs:
            print(f"aggregate + jobs: {len(py)} chars, identical")
            print("PASS: sidecar aggregator and job status match the Python original")
            return 0
        al, bl = py.split("\n"), rs.split("\n")
        for i, (x, y) in enumerate(zip(al, bl)):
            if x != y:
                print(f"FAIL: first diff at line {i + 1}:\n    py: {x!r}\n    rs: {y!r}")
                break
        else:
            print(f"FAIL: length differs ({len(al)} vs {len(bl)} lines)")
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
