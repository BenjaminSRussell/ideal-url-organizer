"""Parity driver: link_graph_analyzer (Python + networkx) vs the Rust port (`--analyze link-graph`).

Run from the repo root:  python tests/parity/run_link_graph_parity.py [path/to/url-organizer-binary]

Compared per corpus (all generated, deterministic):
  * exact: num_nodes, num_edges, is_connected, page_types (counts), top_in_degree (url + degree), key layout
  * tolerance ABS_TOL = 1e-9 on floats: density, betweenness, closeness scores; ITER_TOL = 1e-6 on
    pagerank and hits scores (networkx's own convergence tolerance for pagerank is 1e-6; the two
    power-iteration implementations stop at slightly different iterates)
  * top-10 lists: scores compared pairwise within ABS_TOL; a URL may differ only where the two
    scores at that position are within ABS_TOL of each other (ties are ordered arbitrarily by
    networkx, which iterates sets for closeness across components).
Compared: `graph.gexf` byte for byte (lastmodifieddate normalised).
Not compared: `communities`. The Rust port does not emit it yet: networkx's greedy-modularity max-heap
picks a different merge when two candidate gains are equal in float arithmetic (see DECISIONS).
Both sides must fail on an empty page list (networkx raises on the null graph).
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
ABS_TOL = 1e-9
ITER_TOL = 1e-6
FULL: dict = {}  # full score maps of the current corpus (Python side), used for tie checks


def make_pages(n: int, seed: int, density: float) -> list[dict]:
    rnd = random.Random(seed)
    urls = [f"https://site{rnd.randint(0, 3)}.example/p{i}" for i in range(n)]
    finals = [u if rnd.random() < 0.8 else u.replace("https://", "https://www.") for u in urls]
    rows = []
    for i in range(n):
        links = []
        for _ in range(rnd.randint(0, max(1, int(n * density)))):
            r = rnd.random()
            if r < 0.6:
                links.append(rnd.choice(urls))
            elif r < 0.8:
                links.append(rnd.choice(finals))  # final-only targets become nodes
            elif r < 0.9:
                links.append(urls[i])  # self link
            else:
                links.append(f"https://outside.example/x{rnd.randint(0, 9)}")  # not in the dataset
        rows.append({
            "url": urls[i], "final_url": finals[i], "status_code": 200, "response_time_ms": 1,
            "redirect_chain": [], "title": f"t{i}", "meta_description": None, "h1_tags": [],
            "h2_tags": [], "text_content": None, "text_length": 0, "json_ld": [],
            "schema_org_types": [], "outbound_links": [], "internal_links": links,
            "external_links": [], "content_type": "text/html", "content_length": 0,
            "language": None,
        })
    return rows


def corpora() -> list[tuple[str, list[dict]]]:
    out = [("empty", [])]
    out.append(("untitled", [{**p, "title": None} for p in make_pages(6, 3, 0.3)]))  # Python gexf raises
    out.append(("single", make_pages(1, 1, 0.0)))
    out.append(("no-edges", make_pages(7, 2, 0.0)))
    for i, (n, dens) in enumerate([(5, 0.5), (12, 0.3), (40, 0.1), (60, 0.05), (30, 0.6), (80, 0.02)]):
        out.append((f"random-{n}-{i}", make_pages(n, 10 + i, dens)))
    # two disconnected pairs and an isolated node (closeness per component, singleton = 0)
    a, b = "https://x.example/a", "https://x.example/b"
    c, d = "https://y.example/c", "https://y.example/d"
    e = "https://z.example/e"
    pairs = [(a, [b]), (b, [a]), (c, [d]), (d, []), (e, [])]
    out.append(("components", [
        {**make_pages(1, 0, 0)[0], "url": u, "final_url": u, "internal_links": l} for u, l in pairs
    ]))
    return out


def run_python(pages: list[dict], out_dir: Path):
    """Returns (analysis without communities, hits_defined) where hits_defined is False when the
    adjacency matrix has no edges or a degenerate top singular value (networkx's vector is then arbitrary)."""
    import numpy as np
    from src.core.web_crawler import PageContent
    from src.analyzers.link_graph_analyzer import LinkGraphAnalyzer

    objs = [PageContent(**p) for p in pages]
    with contextlib.redirect_stdout(io.StringIO()):
        analyzer = LinkGraphAnalyzer(out_dir)
        analysis = analyzer.analyze(objs)
        graph = analyzer.build_graph(objs)
    import networkx as nx
    hubs, auths = analyzer.compute_hits(graph)
    full = {
        "top_10": analyzer.compute_pagerank(graph),
        "top_hubs": hubs,
        "top_authorities": auths,
        "top_in_degree": dict(graph.in_degree()),
    }
    if graph.number_of_nodes() > 1:
        cent = analyzer.find_central_pages(graph)
        full["top_betweenness"] = cent["betweenness"]
        full["top_closeness"] = cent["closeness"]
    FULL.clear()
    FULL.update(full)
    hits_defined = True
    if graph.number_of_edges() == 0:
        hits_defined = False
    else:
        import networkx as nx
        sv = np.linalg.svd(nx.to_numpy_array(graph), compute_uv=False)
        hits_defined = not (len(sv) > 1 and sv[0] - sv[1] <= 1e-6 * sv[0])
    return analysis, hits_defined


def close(a, b, tol=ABS_TOL) -> bool:
    if isinstance(a, bool) or isinstance(b, bool):
        return a == b
    if isinstance(a, (int, float)) and isinstance(b, (int, float)):
        return abs(a - b) <= tol
    return a == b


def tol_for(path: str) -> float:
    return ITER_TOL if (".pagerank" in path or ".hits" in path) else ABS_TOL


def compare_top(py: list[dict], rs: list[dict], key: str, tol: float, full_name: str) -> str | None:
    if len(py) != len(rs):
        return f"length {len(py)} != {len(rs)}"
    full = FULL[full_name]
    scores_py = {}
    for url, score in full.items():
        scores_py[url if isinstance(url, str) else url] = score
    for i, (p, r) in enumerate(zip(py, rs)):
        if not close(p[key], r[key], tol):
            return f"score at {i}: {p[key]} != {r[key]}"
        if p["url"] != r["url"]:
            other = scores_py.get(r["url"])
            if other is None or not close(other, p[key], tol):
                return f"url at {i}: {p['url']} != {r['url']} (not a tie)"
    return None


def compare(py, rs, path="") -> str | None:
    if isinstance(py, dict):
        if set(py) != set(rs):
            return f"{path}: keys {sorted(py)} != {sorted(rs)}"
        for k in py:
            msg = compare(py[k], rs[k], f"{path}.{k}")
            if msg:
                return msg
        return None
    if isinstance(py, list) and path.endswith(("top_10", "top_hubs", "top_authorities", "top_in_degree",
                                               "top_betweenness", "top_closeness")):
        key = "degree" if path.endswith("top_in_degree") else "score"
        leaf = path.rsplit(".", 1)[-1]
        return compare_top(py, rs, key, tol_for(path), leaf)
    if isinstance(py, list):
        if len(py) != len(rs):
            return f"{path}: length {len(py)} != {len(rs)}"
        for i, (p, r) in enumerate(zip(py, rs)):
            msg = compare(p, r, f"{path}[{i}]")
            if msg:
                return msg
        return None
    if not close(py, rs, tol_for(path)):
        return f"{path}: {py!r} != {rs!r}"
    return None


def compare_gexf(py_file: Path, rs_file: Path) -> str | None:
    """Byte-exact GEXF apart from the lastmodifieddate date (the day the file was written)."""
    import re
    norm = lambda s: re.sub(r'lastmodifieddate="[0-9-]+"', 'lastmodifieddate="DATE"', s)
    a = norm(py_file.read_text(encoding="utf-8"))
    b = norm(rs_file.read_text(encoding="utf-8"))
    if a != b:
        for i, (x, y) in enumerate(zip(a.splitlines(), b.splitlines())):
            if x != y:
                return f"graph.gexf line {i + 1}: {x!r} != {y!r}"
        return f"graph.gexf: line count {len(a.splitlines())} != {len(b.splitlines())}"
    return None


def main() -> int:
    failures = 0
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        for name, pages in corpora():
            pages_file = tmp / f"{name}.jsonl"
            pages_file.write_text("".join(json.dumps(p) + "\n" for p in pages), encoding="utf-8")
            py_out = tmp / f"{name}-py"
            rs_out = tmp / f"{name}-rs"
            try:
                py, hits_defined = run_python(pages, py_out)
                py_err = None
            except Exception as exc:  # networkx raises on the null graph
                py, py_err = None, exc
            proc = subprocess.run(
                [BIN, "--analyze", "link-graph", "--pages", str(pages_file), "--out", str(rs_out)],
                capture_output=True, text=True, env=ENV,
            )
            if py_err is not None:
                ok = proc.returncode != 0
                print(f"{'PASS' if ok else 'FAIL'} {name}: python raised {type(py_err).__name__}; rust exit {proc.returncode}")
                failures += 0 if ok else 1
                continue
            if proc.returncode != 0:
                print(f"FAIL {name}: rust exit {proc.returncode}: {proc.stderr.strip()}")
                failures += 1
                continue
            rs = json.loads((rs_out / "link_graph_analysis.json").read_text(encoding="utf-8"))
            if not hits_defined:
                # networkx's HITS vector is arbitrary here (no edges or a degenerate top singular value)
                py.pop("hits", None)
                rs.pop("hits", None)
                print(f"NOTE {name}: hits not compared (no edges or degenerate top singular value)")
            # communities: not emitted by the port yet (see DECISIONS: greedy-modularity heap ties)
            py.pop("communities", None)
            rs.pop("communities", None)
            msg = compare(py, rs)
            if msg is None:
                msg = compare_gexf(py_out / "graph.gexf", rs_out / "graph.gexf")
            print(f"{'FAIL' if msg else 'PASS'} {name}" + (f": {msg}" if msg else ""))
            failures += 1 if msg else 0
    print("RESULT:", "PASS" if failures == 0 else f"FAIL ({failures})")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
