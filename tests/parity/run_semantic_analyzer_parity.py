"""Parity driver: src/analyzers/semantic_analyzer.py vs the Rust port (`--analyze semantic`).

Run from the repo root:  python tests/parity/run_semantic_analyzer_parity.py [path/to/url-organizer-binary]

Both sides are put in the same configuration, because the real models cannot be used here
(no weight downloads):
  * the embedder is the stub (StubSentenceEmbedder, dim 32, model name "stub") on both sides;
  * spaCy NER, TextBlob sentiment and LDA topics are switched off on the Python side, which is
    what the Rust port does (those steps are not ported).
What is compared is the semantic_analysis.json the two write. Its values are integers and strings,
so the comparison is byte for byte (the Python side is normalised from CRLF, as on Windows).
"""
import contextlib
import io
import os
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(ROOT))
sys.stdout.reconfigure(encoding="utf-8")
DEFAULT_BIN = ROOT / "target" / "release" / ("url-organizer.exe" if os.name == "nt" else "url-organizer")
BIN = sys.argv[1] if len(sys.argv) > 1 else str(DEFAULT_BIN)
ENV = {**os.environ, "PYTHONPATH": str(ROOT), "PYTHONUTF8": "1", "PYTHONIOENCODING": "utf-8"}

from run_page_parity import make_corpus  # noqa: E402
import src.analyzers.semantic_analyzer as sa  # noqa: E402
from src.core.web_crawler import PageContent  # noqa: E402
from src.organizers.stubs.embedder import StubSentenceEmbedder  # noqa: E402


_ORIGINAL_TEXT_EMBEDDER = sa.TextEmbedder


class StubTextEmbedder:
    """TextEmbedder with the stub model. embed_pages is the original method."""

    def __init__(self, model_name: str = "stub"):
        self.model = StubSentenceEmbedder(dim=32)
        self.model_name = "stub"

    def embed_text(self, text: str):
        return self.model.encode([text])[0]

    def embed_pages(self, pages):
        return _ORIGINAL_TEXT_EMBEDDER.embed_pages(self, pages)


def configure_python() -> None:
    sa.TextEmbedder = StubTextEmbedder
    sa.EMBEDDINGS_AVAILABLE = True
    sa.NER_AVAILABLE = False
    sa.SENTIMENT_AVAILABLE = False
    sa.TOPIC_MODELING_AVAILABLE = False


def python_run(page_lines: list, out_dir: Path) -> tuple:
    pages = []
    for line in page_lines:
        try:
            import json

            pages.append(PageContent(**json.loads(line)))
        except Exception:
            pass
    try:
        with contextlib.redirect_stdout(io.StringIO()):
            sa.SemanticAnalyzer(output_dir=out_dir).analyze(pages)
    except Exception as e:
        return ("err", str(e))
    raw = (out_dir / "semantic_analysis.json").read_bytes()
    return ("ok", raw.replace(b"\r\n", b"\n"))


def rust_run(page_lines: list, td: Path, label: str) -> tuple:
    pages_file = td / f"{label}-pages.jsonl"
    out = td / f"rs-{label}"
    pages_file.write_text("\n".join(page_lines) + ("\n" if page_lines else ""), encoding="utf-8")
    proc = subprocess.run(
        [BIN, "--analyze", "semantic", "--pages", str(pages_file), "--out", str(out)],
        cwd=ROOT, env=ENV, capture_output=True, text=True, encoding="utf-8",
    )
    if proc.returncode != 0:
        return ("err", proc.stdout + proc.stderr)
    return ("ok", (out / "semantic_analysis.json").read_bytes())


def main() -> int:
    configure_python()
    cases = [
        ("empty", 0, 1),
        ("single", 1, 2),
        ("small", 12, 3),
        ("medium", 80, 4),
        ("large", 300, 5),
    ]
    failed = 0
    with tempfile.TemporaryDirectory() as tmp:
        td = Path(tmp)
        for label, n, seed in cases:
            page_lines = [l for l in make_corpus(n, seed, 0) if l.strip()] if n else []
            if label == "medium":
                # duplicate URLs: the embeddings dict keeps the first position
                page_lines = page_lines + page_lines[:10]
            py_out = td / f"py-{label}"
            py_out.mkdir()
            py_kind, py_val = python_run(page_lines, py_out)
            rs_kind, rs_val = rust_run(page_lines, td, label)
            if py_kind == "ok" and rs_kind == "ok":
                ok = py_val == rs_val
                detail = "byte-identical" if ok else "DIFFER"
            else:
                ok = False
                detail = f"python {py_kind} {py_val[:120]!r}; rust {rs_kind} {rs_val[-120:]!r}"
            failed += 0 if ok else 1
            print(f"{'PASS' if ok else 'FAIL'} {label}: pages={len(page_lines)} {detail}")
    print("RESULT:", "PASS" if failed == 0 else f"FAIL ({failed})")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
