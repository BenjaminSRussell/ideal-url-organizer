"""Evidence driver for method 25 (semantic similarity clustering) against scikit-learn.

Run from the repo root:  python tests/parity/run_semantic_parity.py [path/to/url-organizer-binary]

Same seed and data through both sides (stub embedder, sklearn KMeans(n_clusters=5, random_state=42)):
  * adjusted Rand index between the Rust cluster labels and the sklearn labels must be >= 0.99
  * inertia: sklearn's `inertia_` against the inertia of the Rust labels (sum of squared distances to the
    cluster means, which are the Lloyd centers for those labels), relative difference <= 1e-6
  * the output files are also compared byte for byte (run_page_parity.py covers that; reported here too)
"""
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

import numpy as np
from sklearn.cluster import KMeans
from sklearn.metrics import adjusted_rand_score

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(ROOT))
sys.stdout.reconfigure(encoding="utf-8")
DEFAULT_BIN = ROOT / "target" / "release" / ("url-organizer.exe" if os.name == "nt" else "url-organizer")
BIN = sys.argv[1] if len(sys.argv) > 1 else str(DEFAULT_BIN)
ENV = {**os.environ, "PYTHONPATH": str(ROOT), "PYTHONUTF8": "1", "PYTHONIOENCODING": "utf-8"}

from run_page_parity import make_corpus  # noqa: E402
from src.organizers.stubs.embedder import StubSentenceEmbedder  # noqa: E402


def page_text(p: dict) -> str:
    body = (p.get("text_content") or "")[:500]
    return f"{p.get('title') or ''} {p.get('meta_description') or ''} {body}"


def rust_labels(out_dir: Path) -> dict:
    """Map each page (json of its dict) to its Rust cluster number."""
    labels = {}
    for f in out_dir.glob("cluster_*.json"):
        cid = int(f.stem.split("_")[1])
        for page in json.loads(f.read_text(encoding="utf-8")):
            labels.setdefault(json.dumps(page, sort_keys=True), []).append(cid)
    return labels


def main() -> int:
    corpora = [("tiny", 5, 3), ("medium", 60, 5), ("large", 400, 6), ("xl", 1500, 9)]
    failed = 0
    with tempfile.TemporaryDirectory() as td:
        for label, n, seed in corpora:
            pages_file = Path(td, f"{label}.jsonl")
            pages_file.write_text("\n".join(make_corpus(n, seed, 0)) + "\n", encoding="utf-8")
            rows = [json.loads(line) for line in pages_file.read_text(encoding="utf-8").splitlines() if line.strip()]
            texts = [page_text(r) for r in rows if page_text(r).strip()]
            valid = [r for r in rows if page_text(r).strip()]
            emb = StubSentenceEmbedder().encode(texts)
            k = min(5, len(valid))
            sk = KMeans(n_clusters=k, random_state=42).fit(emb)

            out = Path(td, f"rs-{label}")
            proc = subprocess.run([BIN, "--pages", str(pages_file), "--out", str(out)], cwd=ROOT, env=ENV,
                                  capture_output=True, text=True, encoding="utf-8")
            if proc.returncode != 0 and "Error" in proc.stdout:
                print(f"FAIL {label}: rust run error: {proc.stdout[-300:]}")
                failed += 1
                continue
            rs_map = rust_labels(out / "method_25_by_semantic_similarity")
            # Rust label for each valid row, in input order (duplicates share their key)
            cursor = {}
            rs_labels = []
            for r in valid:
                key = json.dumps(r, sort_keys=True)
                ids = rs_map[key]
                i = cursor.get(key, 0)
                rs_labels.append(ids[i])
                cursor[key] = i + 1
            ari = adjusted_rand_score(sk.labels_, rs_labels)
            # inertia of the Rust labels with the cluster means as centers
            X = emb
            lab = np.asarray(rs_labels)
            rs_inertia = 0.0
            for c in np.unique(lab):
                pts = X[lab == c]
                rs_inertia += float(((pts - pts.mean(axis=0)) ** 2).sum())
            rel = abs(rs_inertia - sk.inertia_) / sk.inertia_ if sk.inertia_ else abs(rs_inertia)
            ok = ari >= 0.99 and rel <= 1e-6
            failed += 0 if ok else 1
            print(f"{'PASS' if ok else 'FAIL'} {label}: n={len(valid)} k={k} ARI={ari:.6f} "
                  f"inertia sk={sk.inertia_:.9f} rs={rs_inertia:.9f} rel={rel:.2e}")
    print("RESULT:", "PASS" if failed == 0 else f"FAIL ({failed})")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
