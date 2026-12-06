"""Parity driver for the unified HTML report (src/generators/unified_report_generator.py).

Run from the repo root:  python tests/parity/run_report_parity.py [path/to/url-organizer-binary]

Inputs are synthetic analysis JSON files that exercise every section branch, plus the real
DataQualityAnalyzer output for generated records. The HTML is compared after normalising the
timestamp (both implementations stamp the current time). CRLF is normalised.
"""
import contextlib
import io
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(ROOT))
sys.path.insert(0, str(HERE))
sys.stdout.reconfigure(encoding="utf-8")
DEFAULT_BIN = ROOT / "target" / "release" / ("url-organizer.exe" if os.name == "nt" else "url-organizer")
BIN = sys.argv[1] if len(sys.argv) > 1 else str(DEFAULT_BIN)
ENV = {**os.environ, "PYTHONPATH": str(ROOT), "PYTHONUTF8": "1", "PYTHONIOENCODING": "utf-8"}
TS = re.compile(r"\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}")
STAMP = re.compile(r"unified_report_\d{8}_\d{6}\.html")


def write_json(p: Path, obj) -> None:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(obj, indent=2), encoding="utf-8")


def dq_from_records(td: Path) -> dict:
    """Real data-quality report, produced by the Python analyzer on generated records."""
    from run_analyzer_parity import make_records
    from src.analyzers.data_quality_analyzer import DataQualityAnalyzer
    from src.core.data_loader import DataLoader

    td.mkdir(parents=True, exist_ok=True)
    data = td / "records.jsonl"
    data.write_text("\n".join(make_records(120, 9)) + "\n", encoding="utf-8")
    out = td / "dq_src"
    with contextlib.redirect_stdout(io.StringIO()):
        DataQualityAnalyzer(out).run(DataLoader(str(data)))
    return json.loads((out / "data_quality_report.json").read_text(encoding="utf-8"))


def synthetic_components() -> dict:
    long_url = "https://blog.example.org/" + "very-long-segment-" * 6 + "end"
    topics = [{"id": i, "words": [f"w{i}{j}" for j in range(12)]} for i in range(7)]
    clusters = [{"id": i, "size": 2 + i, "representative_url": long_url if i == 0 else f"https://r.example/{i}"}
                for i in range(12)]
    entities = {t: {f"Name {t}{j}": 30 - j for j in range(12)} for t in ["PERSON", "ORG", "GPE", "DATE", "PRODUCT", "EVENT"]}
    return {
        "advanced": {
            "discovery_timeline": {"total_discovery_days": 3, "trend": "increasing",
                                    "daily_stats": {"mean": 12.345678}, "anomalies": [1, 2]},
            "page_classification": {"type_distribution": {"blog_post": 10, "product_page": 5, "x y_z": 0, "other": 2}},
        },
        "link_graph": {
            "graph_stats": {"num_nodes": 1234567, "num_edges": 4000, "density": 0.00123456789},
            "communities": {"total_communities": 4},
            "centrality": {"top_in_degree": [{"url": long_url, "degree": 15},
                                              {"url": "https://a.example/", "degree": 3},
                                              {"url": "https://b.example/x", "degree": 11}]},
            "pagerank": {"top_10": [{"url": "https://a.example/", "score": 0.0123456789}]},
            "page_types": {"orphan": 7, "leaf": 3},
        },
        "semantic": {
            "topics": {"topics": topics},
            "clusters": {"clusters": clusters, "total_clusters": 2},
            "entities": {"top_entities_by_type": entities},
        },
    }


def write_inputs(td: Path, components: list[str]) -> tuple[Path, Path, Path]:
    analysis = td / "analysis"
    dq = dq_from_records(td)
    if "data_quality" in components:
        write_json(analysis / "data_quality_report.json", dq)
    comp = synthetic_components()
    if "advanced" in components:
        write_json(analysis / "advanced" / "advanced_analytics.json", comp["advanced"])
    if "link_graph" in components:
        write_json(analysis / "link_graph" / "link_graph_analysis.json", comp["link_graph"])
    if "semantic" in components:
        write_json(analysis / "semantic" / "semantic_analysis.json", comp["semantic"])
    viz = td / "viz"
    viz.mkdir(parents=True, exist_ok=True)
    # arbitrary bytes of lengths 1, 2, 3 and 1000 (exercise base64 padding)
    for name, n in [("depth_distribution.png", 1), ("domain_distribution.png", 2),
                    ("protocol_distribution.png", 3), ("url_length_distribution.png", 1000)]:
        (viz / name).write_bytes(bytes(i % 251 for i in range(n)))
    return analysis, viz, ROOT / "src" / "templates"


def run_python(analysis: Path, viz: Path, tpl: Path, out: Path):
    from src.generators.unified_report_generator import UnifiedReportGenerator

    gen = UnifiedReportGenerator(out)
    gen.analysis_dir, gen.viz_dir, gen.template_dir = analysis, viz, tpl
    with contextlib.redirect_stdout(io.StringIO()):
        path = gen.generate_report()
    return path


def run_rust(analysis: Path, viz: Path, tpl: Path, out: Path) -> int:
    proc = subprocess.run([BIN, "--report", "unified", "--analysis-dir", str(analysis), "--viz-dir", str(viz),
                           "--template-dir", str(tpl), "--out", str(out)],
                          cwd=ROOT, env=ENV, capture_output=True, text=True, encoding="utf-8")
    return proc.returncode


def norm(text: str) -> str:
    return TS.sub("<TS>", text.replace("\r\n", "\n"))


def main() -> int:
    cases = [("full", ["data_quality", "advanced", "link_graph", "semantic"]),
             ("dq-only", ["data_quality"]),
             ("graph-only", ["link_graph"]),
             ("none", [])]
    fails: list[str] = []
    with tempfile.TemporaryDirectory() as td_s:
        td = Path(td_s)
        for label, comps in cases:
            case = td / label
            analysis, viz, tpl = write_inputs(case, comps)
            py_out, rs_out = case / "py_out", case / "rs_out"
            py_path = run_python(analysis, viz, tpl, py_out) if comps else None
            rc = run_rust(analysis, viz, tpl, rs_out)
            if not comps:
                if py_path is not None or rc == 0:
                    fails.append(f"{label}: expected no report on both sides")
                print(f"{label}: no data -> python=None rust_exit={rc}")
                continue
            if py_path is None or rc != 0:
                fails.append(f"{label}: python={py_path} rust_exit={rc}")
                continue
            rs_files = [p for p in rs_out.glob("unified_report_*.html") if p.name != "unified_report_latest.html"]
            if len(rs_files) != 1:
                fails.append(f"{label}: rust wrote {len(rs_files)} reports")
                continue
            a = norm(Path(py_path).read_text(encoding="utf-8"))
            b = norm(rs_files[0].read_text(encoding="utf-8"))
            a = STAMP.sub("<STAMP>", a)
            b = STAMP.sub("<STAMP>", b)
            if a != b:
                # show the first differing line to help debugging
                al, bl = a.split("\n"), b.split("\n")
                for i, (x, y) in enumerate(zip(al, bl)):
                    if x != y:
                        fails.append(f"{label}: first diff at line {i + 1}:\n    py: {x!r}\n    rs: {y!r}")
                        break
                else:
                    fails.append(f"{label}: length differs ({len(al)} vs {len(bl)} lines)")
            print(f"{label}: {len(a)} chars, {'identical' if a == b else 'DIFFERENT'}")
    if fails:
        print("FAIL:")
        for f in fails:
            print("  -", f)
        return 1
    print("PASS: unified report HTML is identical to the Python original (timestamps normalised)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
