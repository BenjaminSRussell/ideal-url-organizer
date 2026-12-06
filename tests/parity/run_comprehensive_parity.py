"""Parity driver for the comprehensive intelligence report (comprehensive_report_generator.py).

Run from the repo root:  python tests/parity/run_comprehensive_parity.py [path/to/url-organizer-binary]

The Python generator hard-codes the analysis directory, so the driver patches its loader to read
the synthetic inputs (which include HITS, communities, betweenness, entities and sentiment).
Both the JSON and markdown reports must match after ISO timestamps are normalised.
"""
import contextlib
import functools
import io
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(ROOT))
sys.path.insert(0, str(HERE))
sys.stdout.reconfigure(encoding="utf-8")
DEFAULT_BIN = ROOT / "target" / "release" / ("url-organizer.exe" if os.name == "nt" else "url-organizer")
BIN = sys.argv[1] if len(sys.argv) > 1 else str(DEFAULT_BIN)
ENV = {**os.environ, "PYTHONPATH": str(ROOT), "PYTHONUTF8": "1", "PYTHONIOENCODING": "utf-8"}
ISO = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?")


def write_json(p: Path, obj) -> None:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(obj, indent=2), encoding="utf-8")


def rich_inputs(analysis: Path, with_dq: bool, components: list[str]) -> None:
    if with_dq:
        from run_analyzer_parity import make_records
        from src.analyzers.data_quality_analyzer import DataQualityAnalyzer
        from src.core.data_loader import DataLoader

        analysis.mkdir(parents=True, exist_ok=True)
        data = analysis.parent / "records.jsonl"
        data.write_text("\n".join(make_records(90, 5)) + "\n", encoding="utf-8")
        with contextlib.redirect_stdout(io.StringIO()):
            DataQualityAnalyzer(analysis).run(DataLoader(str(data)))
    if "link_graph" in components:
        write_json(analysis / "link_graph" / "link_graph_analysis.json", {
            "graph_stats": {"num_nodes": 50, "num_edges": 120, "density": 0.05},
            "pagerank": {"top_10": [{"url": "https://a/", "score": 0.2}]},
            "hits": {"top_hubs": [{"url": "https://h/", "score": 0.9}] * 7,
                     "top_authorities": [{"url": "https://x/", "score": 0.5}] * 2},
            "centrality": {"top_in_degree": [{"url": "https://c/%d" % i, "degree": 9 - i} for i in range(5)],
                           "top_betweenness": [{"url": "https://b/", "score": 0.3}] * 4,
                           "top_closeness": [{"url": "https://k/", "score": 0.1}]},
            "communities": {"total_communities": 3, "modularity": 0.41234,
                            "communities": [{"id": i, "size": 10 - i, "members": ["u"]} for i in range(4)]},
            "page_types": {"orphan": 4, "leaf": 9},
        })
    if "semantic" in components:
        write_json(analysis / "semantic" / "semantic_analysis.json", {
            "topics": {"num_topics": 6, "topics": [{"id": 0, "words": ["a", "b"]}],
                       "section_distribution": {"/blog": {"Topic 0": 4}}},
            "clusters": {"total_clusters": 5,
                         "clusters": [{"id": i, "size": 3 + i, "representative_url": "https://r/%d" % i}
                                      for i in range(6)]},
            "entities": {"entity_types": ["PERSON", "ORG"], "top_entities_by_type": {"ORG": {"Acme": 4}}},
            "sentiment": {"mean": 0.1},
        })
    if "advanced" in components:
        write_json(analysis / "advanced" / "advanced_analytics.json", {
            "discovery_timeline": {"trend": "increasing", "total_discovery_days": 4},
            "page_classification": {"type_distribution": {"blog_post": 10, "product_page": 5}},
        })


def run_python(analysis: Path, out: Path) -> Path:
    from src.analyzers.comprehensive_report_generator import ComprehensiveReportGenerator

    gen = ComprehensiveReportGenerator(out)
    orig = gen._load_analysis_results
    with mock.patch.object(gen, "_load_analysis_results", side_effect=lambda _dir: orig(analysis)), \
            contextlib.redirect_stdout(io.StringIO()):
        gen.run()
    return out / "comprehensive_intelligence_report.json"


def run_rust(analysis: Path, out: Path) -> int:
    proc = subprocess.run([BIN, "--report", "comprehensive", "--analysis-dir", str(analysis), "--out", str(out)],
                          cwd=ROOT, env=ENV, capture_output=True, text=True, encoding="utf-8")
    return proc.returncode


def norm(s: str) -> str:
    return ISO.sub("<ISO>", s.replace("\r\n", "\n"))


def main() -> int:
    cases = [
        ("full", ["data_quality", "link_graph", "semantic", "advanced"], True),
        ("graph-only", ["link_graph"], False),
        ("none", [], False),
    ]
    fails: list[str] = []
    with tempfile.TemporaryDirectory() as td_s:
        td = Path(td_s)
        for label, comps, with_dq in cases:
            case = td / label
            analysis = case / "analysis"
            analysis.mkdir(parents=True)
            rich_inputs(analysis, with_dq, comps)
            py_out, rs_out = case / "py", case / "rs"
            py_json = run_python(analysis, py_out)
            rc = run_rust(analysis, rs_out)
            if not comps and not with_dq:
                print(f"{label}: no components -> python wrote report, rust exit={rc}")
                # Python still writes a (mostly empty) report; the Rust mode does too.
            if rc != 0:
                fails.append(f"{label}: rust exit {rc}")
                continue
            for name in ["comprehensive_intelligence_report.json", "comprehensive_intelligence_report.md"]:
                a = norm((py_out / name).read_text(encoding="utf-8"))
                b = norm((rs_out / name).read_text(encoding="utf-8"))
                if a != b:
                    al, bl = a.split("\n"), b.split("\n")
                    for i, (x, y) in enumerate(zip(al, bl)):
                        if x != y:
                            fails.append(f"{label}/{name}: line {i + 1}\n    py: {x!r}\n    rs: {y!r}")
                            break
                    else:
                        fails.append(f"{label}/{name}: length {len(al)} vs {len(bl)}")
                else:
                    print(f"{label}/{name}: identical ({len(a)} chars)")
            del py_json
    if fails:
        print("FAIL:")
        for f in fails:
            print("  -", f)
        return 1
    print("PASS: comprehensive report JSON and markdown are identical to the Python original")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
