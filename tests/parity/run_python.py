"""Run the ORIGINAL Python implementation. Usage:
  run_python.py probe  <urls.jsonl> <out.jsonl>
  run_python.py run    <urls.jsonl> <outroot> <config.yaml>   (all 21 methods)
Must be run from the repo root with PYTHONPATH=. (the Python sources are the oracle).
"""
import json, sys, io, contextlib, os
from pathlib import Path

# Optional: parity against a specific CPython urllib/parse.py (e.g. the newest 3.11 patch) on an older local Python.
if os.environ.get("URLLIB_PARSE_OVERRIDE"):
    import importlib.util, urllib
    _spec = importlib.util.spec_from_file_location("urllib.parse", os.environ["URLLIB_PARSE_OVERRIDE"])
    _mod = importlib.util.module_from_spec(_spec)
    sys.modules["urllib.parse"] = _mod
    _spec.loader.exec_module(_mod)
    urllib.parse = _mod

def probe(src, dst):
    from src.core.url_parser import URLParser
    p = URLParser(["utm_source", "fbclid"])
    with open(src, encoding="utf-8") as f, open(dst, "w", encoding="utf-8", newline="\n") as o:
        for line in f:
            url = json.loads(line)["url"]
            r = {"url": url}
            try:
                pu = p.parse(url)
                r["parsed"] = [pu.scheme, pu.netloc, pu.hostname, pu.port, pu.path, pu.params, pu.query,
                               [[k, v] for k, v in pu.query_dict.items()], pu.fragment]
                r["canonical"] = p.get_canonical_url(url)
                c = p.extract_components(url)
                r["components"] = [c["path_segments"], c["path_depth"]]
                r["domain_parts"] = list(p.get_domain_parts(url))
            except Exception as e:  # noqa: BLE001 - parity only cares that it errors
                r["error"] = True
            o.write(json.dumps(r) + "\n")

def run(data, outroot, config):
    import src.core.config as cfg
    cfg._config = cfg.Config(config)
    from src.core.data_loader import DataLoader
    from src.main import URLOrganizerOrchestrator
    orch = URLOrganizerOrchestrator()
    orch.data_loader = DataLoader(data)
    results = {}
    for name, (cls, _desc) in orch.methods.items():
        try:
            with contextlib.redirect_stdout(io.StringIO()):
                cls(Path(outroot) / name).run(orch.data_loader)
            results[name] = "ok"
        except Exception:  # noqa: BLE001
            results[name] = "error"
    Path(outroot, "_status.json").write_text(json.dumps(results, indent=1))

if __name__ == "__main__":
    if sys.argv[1] == "probe":
        probe(*sys.argv[2:4])
    else:
        run(*sys.argv[2:5])
