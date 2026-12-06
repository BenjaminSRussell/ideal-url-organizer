"""Parity driver for the page-level organizers (methods 22-25, PageContent input).

Run from the repo root:  python tests/parity/run_page_parity.py [path/to/url-organizer-binary]

For a set of generated PageContent corpora (empty, tiny, dangling-heavy, duplicate-URL,
and larger ones) it runs the ORIGINAL Python organizers and the Rust port, then requires
(1) the same success/failure status per method and (2) byte-identical output files.

Method 25 (semantic similarity: sentence embeddings + KMeans) is not part of this driver yet.
"""
import contextlib
import io
import json
import os
import random
import subprocess
import sys
import tempfile
from dataclasses import asdict
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
DEFAULT_BIN = ROOT / "target" / "release" / ("url-organizer.exe" if os.name == "nt" else "url-organizer")
BIN = sys.argv[1] if len(sys.argv) > 1 else str(DEFAULT_BIN)
ENV = {**os.environ, "PYTHONPATH": str(ROOT), "PYTHONUTF8": "1", "PYTHONIOENCODING": "utf-8"}
PY_METHODS = [
    ("method_22_by_http_status", "src.organizers.method_22_by_http_status", "ByHTTPStatusOrganizer"),
    ("method_23_by_schema_org_type", "src.organizers.method_23_by_schema_org_type", "BySchemaOrgTypeOrganizer"),
    ("method_24_by_page_authority", "src.organizers.method_24_by_page_authority", "ByPageAuthorityOrganizer"),
    ("method_25_by_semantic_similarity", "src.organizers.method_25_by_semantic_similarity", "BySemanticSimilarityOrganizer"),
]
sys.stdout.reconfigure(encoding="utf-8")
sys.path.insert(0, str(ROOT))


def make_corpus(n: int, seed: int, dup_urls: int = 0) -> list[str]:
    """Deterministic PageContent rows (as asdict JSON lines) with messy link graphs."""
    from src.core.web_crawler import PageContent

    rnd = random.Random(seed)
    statuses = [200, 200, 200, 204, 301, 302, 404, 404, 410, 500, 503, 418, 199, 0, 999]
    types = ["Course", "Person", "Event", "Product/Offer", "Thing<x>", "Organization"]
    urls = [f"https://site{rnd.randint(0, 4)}.example/p/{i}" for i in range(n)]
    rows = []
    for i, u in enumerate(urls):
        links = []
        for _ in range(rnd.randint(0, 6)):
            r = rnd.random()
            if r < 0.7 and urls:
                links.append(rnd.choice(urls))
            elif r < 0.8:
                links.append(u)  # self link
            elif r < 0.9:
                links.append("https://external.example/x")  # not in the corpus
            else:
                links.append(rnd.choice(urls) if urls else u)  # duplicate edge candidates
        sch = [rnd.choice(types) for _ in range(rnd.choice([0, 0, 1, 1, 2, 3]))]
        rows.append(PageContent(
            url=u, final_url=u, status_code=rnd.choice(statuses), response_time_ms=rnd.randint(1, 900),
            redirect_chain=[], title=f"T{i}", internal_links=links, schema_org_types=sch,
        ))
    # duplicate URL rows: the later one wins in page_map, the node stays single
    for _ in range(dup_urls):
        if urls:
            src = rnd.choice(rows)
            rows.append(PageContent(
                url=src.url, final_url=src.url, status_code=rnd.choice(statuses), response_time_ms=3,
                redirect_chain=[], internal_links=[rnd.choice(urls)] if urls else [],
                schema_org_types=[rnd.choice(types)],
            ))
    return [json.dumps(asdict(r)) for r in rows]


def sh_norm(b: bytes) -> bytes:  # python text mode writes CRLF on Windows
    return b.replace(bytes([13, 10]), bytes([10]))


def run_python(pages_file: Path, outroot: Path) -> dict:
    sys.path.insert(0, str(ROOT))
    import importlib
    from src.core.web_crawler import PageContent

    pages = [PageContent(**json.loads(line)) for line in pages_file.read_text(encoding="utf-8").splitlines() if line.strip()]
    os.environ["IDEAL_URL_STUB_EMBEDDER"] = "1"  # method 25: stub embedder only (no model weights)
    status = {}
    for name, mod, cls_name in PY_METHODS:
        cls = getattr(importlib.import_module(mod), cls_name)
        try:
            with contextlib.redirect_stdout(io.StringIO()):
                cls(outroot / name).run(pages)
            status[name] = "ok"
        except Exception:  # noqa: BLE001 - parity only needs the success/failure status
            status[name] = "error"
    return status


def run_rust(pages_file: Path, outroot: Path) -> dict:
    proc = subprocess.run([BIN, "--pages", str(pages_file), "--out", str(outroot)], cwd=ROOT, env=ENV,
                          capture_output=True, text=True, encoding="utf-8")
    names = [name for name, _, _ in PY_METHODS]
    status, i = {}, -1
    for line in proc.stdout.splitlines():
        if line.startswith("Completed successfully"):
            i += 1
            status[names[i]] = "ok"
        elif line.startswith("Error:"):
            i += 1
            status[names[i]] = "error"
    return status


def diff_trees(a: Path, b: Path, label: str, fails: list) -> int:
    files_a = {p.relative_to(a) for p in a.rglob("*") if p.is_file()}
    files_b = {p.relative_to(b) for p in b.rglob("*") if p.is_file()}
    if files_a != files_b:
        fails.append(f"{label}: file sets differ: only-py={sorted(map(str, files_a - files_b))[:5]} "
                     f"only-rs={sorted(map(str, files_b - files_a))[:5]}")
    bad = [str(f) for f in files_a & files_b if sh_norm((a / f).read_bytes()) != (b / f).read_bytes()]
    if bad:
        fails.append(f"{label}: {len(bad)} files differ, e.g. {bad[:5]}")
    return len(files_a)


def main() -> int:
    corpora = [
        ("empty", 0, 0, 0),
        ("one", 1, 1, 0),
        ("two", 2, 2, 0),
        ("tiny", 5, 3, 0),
        ("dup-urls", 12, 4, 5),
        ("medium", 60, 5, 8),
        ("large", 400, 6, 0),
    ]
    fails: list[str] = []
    with tempfile.TemporaryDirectory() as td:
        for label, n, seed, dups in corpora:
            pages_file = Path(td, f"{label}.jsonl")
            pages_file.write_text("\n".join(make_corpus(n, seed, dups)) + ("\n" if n else ""), encoding="utf-8")
            py, rs = Path(td, label, "py"), Path(td, label, "rs")
            py.mkdir(parents=True)
            rs.mkdir(parents=True)
            pst = run_python(pages_file, py)
            rst = run_rust(pages_file, rs)
            if pst != rst:
                fails.append(f"{label}: status differs py={pst} rs={rst}")
            nfiles = diff_trees(py, rs, label, fails)
            ok = sum(v == "ok" for v in pst.values())
            print(f"{label}: {n} pages (+{dups} dup rows): {ok}/{len(PY_METHODS)} methods ok in both; "
                  f"{nfiles} output files compared")
    if fails:
        print("FAIL:")
        for f in fails:
            print("  -", f)
        return 1
    print("PASS: page-level methods 22-24 are byte-identical to the Python originals")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
