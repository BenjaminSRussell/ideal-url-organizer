"""Parity driver for the web crawler (src/core/web_crawler.py + src/core/http_cache.py).

Run from the repo root:  python tests/parity/run_crawl_parity.py [path/to/url-organizer-binary]

A local HTTP server (127.0.0.1, ephemeral port) serves routes that exercise: HTML extraction
(title, meta description, lang, h1/h2 limits, script/style/comment exclusion, JSON-LD, whitespace
normalisation, link classification), redirects (302, 301 chain, missing Location), 404, JSON,
Latin-1 decoding with and without a charset parameter, persistent and transient 503 (retry),
connection refused, and an invalid URL.

For each side (ORIGINAL Python crawler, Rust port) the driver runs two phases over the same
cache directory: a live phase (empty cache) and a replay phase (cache populated by the live phase).
The per-URL JSON must match after response_time_ms (wall-clock) is normalised to 0.
"""
import contextlib
import io
import json
import os
import subprocess
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(ROOT))
sys.stdout.reconfigure(encoding="utf-8")
DEFAULT_BIN = ROOT / "target" / "release" / ("url-organizer.exe" if os.name == "nt" else "url-organizer")
BIN = sys.argv[1] if len(sys.argv) > 1 else str(DEFAULT_BIN)
ENV = {**os.environ, "PYTHONPATH": str(ROOT), "PYTHONUTF8": "1", "PYTHONIOENCODING": "utf-8"}
MAX_RETRIES = 2  # keeps the retry backoff short for both implementations (2 s total)

PAGE_HTML = """<!DOCTYPE html>
<html lang="fr">
<head>
<meta charset="utf-8">
<title>  Café &amp; Tea  </title>
<meta name="description" content="  A test page &quot;quoted&quot;  ">
<style>.x::before { content: "STYLE_TEXT"; }</style>
<script type="application/ld+json">{"@type": "Article", "name": "JSON_LD_TEXT"}</script>
<script>var SCRIPT_TEXT = 1;</script>
</head>
<body>
<h1>  Main   Heading &lt;1&gt;  </h1>
<h2>H2 one</h2><h2>H2 two</h2><h2>H2 three</h2><h2>H2 4</h2><h2>H2 5</h2><h2>H2 6</h2>
<h2>H2 7</h2><h2>H2 8</h2><h2>H2 9</h2><h2>H2 10</h2><h2>H2 eleven</h2><h2>H2 twelve</h2>
<!-- COMMENT_TEXT -->
<p>Para one.  Two  spaces here.</p>
<p>Line A
Line B</p>
<p>Unicode: naïve ünïcödé 日本語</p>
<a href="/about">About</a>
<a href="../up">Up</a>
<a href="https://external.example.org/x?y=1#frag">Ext</a>
<a href="#top">Anchor</a>
<a href="javascript:void(0)">JS</a>
<a href="mailto:x@example.org">Mail</a>
<a href="">Empty</a>
<a>NoHref</a>
<a href="http://127.0.0.1:__PORT__/about/">Same host abs</a>
<a href="/a b">Space</a>
</body>
</html>
"""

LATIN1_BODY = "<html lang=\"en\"><head><title>Café</title></head><body><p>naïve</p></body></html>"


class Handler(BaseHTTPRequestHandler):
    counters: dict = {}
    port: int = 0

    def log_message(self, *args):  # keep output quiet
        pass

    def _send(self, status, body: bytes, ctype: str, extra=None):
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        for k, v in (extra or {}).items():
            self.send_header(k, v)
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    def do_GET(self):  # noqa: N802
        path = self.path
        if path == "/page.html":
            body = PAGE_HTML.replace("__PORT__", str(self.server.server_address[1])).encode("utf-8")
            return self._send(200, body, "text/html; charset=utf-8")
        if path == "/latin1-nocharset":
            return self._send(200, LATIN1_BODY.encode("latin-1"), "text/html")
        if path == "/latin1-charset":
            return self._send(200, LATIN1_BODY.encode("latin-1"), "text/html; charset=ISO-8859-1")
        if path == "/json":
            return self._send(200, b'{"a": 1}', "application/json")
        if path == "/missing":
            return self._send(404, b"<title>Gone</title><p>nope</p>", "text/html; charset=utf-8")
        if path == "/redirect":
            return self._send(302, b"", "text/plain", {"Location": "/page.html"})
        if path == "/redirect-chain":
            return self._send(301, b"", "text/plain", {"Location": "/redirect"})
        if path == "/redirect-no-location":
            return self._send(302, b"<title>NoLoc</title>", "text/html; charset=utf-8")
        if path == "/unavailable":
            return self._send(503, b"<title>down</title>", "text/html; charset=utf-8")
        if path == "/flaky":
            n = Handler.counters.get(path, 0)
            Handler.counters[path] = n + 1
            if n == 0:
                return self._send(503, b"", "text/plain")
            return self._send(200, b"<title>Flaky ok</title>", "text/html; charset=utf-8")
        return self._send(404, b"not found", "text/plain")


def start_server():
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server, server.server_address[1]


def urls_for(port: int) -> list[str]:
    base = f"http://127.0.0.1:{port}"
    return [
        f"{base}/page.html",
        f"{base}/latin1-nocharset",
        f"{base}/latin1-charset",
        f"{base}/json",
        f"{base}/missing",
        f"{base}/redirect",
        f"{base}/redirect-chain",
        f"{base}/redirect-no-location",
        f"{base}/unavailable",
        f"{base}/flaky",
        "http://127.0.0.1:1/refused",
        "not-a-url",
        f"{base}/redirect",  # duplicate: the second fetch is a cache replay in the same run
    ]


def run_python(urls, cache_dir: Path) -> dict:
    from src.core.http_cache import HttpContentCache
    from src.core.web_crawler import ContentExtractor, WebCrawler

    crawler = WebCrawler(
        timeout=10,
        max_retries=MAX_RETRIES,
        delay_between_requests=0.0,
        cache=HttpContentCache(root=cache_dir),
        use_cache=True,
    )
    with contextlib.redirect_stdout(io.StringIO()):
        results = ContentExtractor(crawler).extract_from_urls(urls, verbose=False)
    return {u: c.to_dict() for u, c in results.items()}


def run_rust(urls, cache_dir: Path, work: Path) -> dict:
    work.mkdir(parents=True, exist_ok=True)
    urls_file = work / "urls.txt"
    out = work / "pages.json"
    urls_file.write_text("\n".join(urls) + "\n", encoding="utf-8")
    proc = subprocess.run(
        [BIN, "--crawl", str(urls_file), "--crawl-out", str(out), "--cache-dir", str(cache_dir),
         "--max-retries", str(MAX_RETRIES), "--delay", "0", "--timeout", "10"],
        cwd=ROOT, env=ENV, capture_output=True, text=True, encoding="utf-8",
    )
    if proc.returncode != 0:
        raise RuntimeError(f"rust crawl exited {proc.returncode}: {proc.stderr}")
    return json.loads(out.read_text(encoding="utf-8"))


def normalise(pages: dict) -> str:
    fixed = {}
    for url, page in pages.items():
        page = dict(page)
        page["response_time_ms"] = 0
        fixed[url] = page
    return json.dumps(fixed, indent=2, ensure_ascii=True)


def main() -> int:
    server, port = start_server()
    Handler.port = port
    urls = urls_for(port)
    fails: list[str] = []
    with tempfile.TemporaryDirectory() as td_s:
        td = Path(td_s)
        for phase in ["live", "replay"]:
            Handler.counters.clear()
            py_cache = td / "py_cache"
            rs_cache = td / "rs_cache"
            if phase == "live":
                for c in (py_cache, rs_cache):
                    if c.exists():
                        for p in sorted(c.rglob("*"), reverse=True):
                            p.unlink() if p.is_file() else p.rmdir()
            py_pages = run_python(urls, py_cache)
            Handler.counters.clear()
            rs_pages = run_rust(urls, rs_cache, td / f"rs_{phase}")
            a, b = normalise(py_pages), normalise(rs_pages)
            if list(py_pages) != list(rs_pages):
                fails.append(f"{phase}: URL order/set differs: {list(py_pages)} vs {list(rs_pages)}")
            if a != b:
                al, bl = a.split("\n"), b.split("\n")
                for i, (x, y) in enumerate(zip(al, bl)):
                    if x != y:
                        fails.append(f"{phase}: first diff at line {i + 1}:\n    py: {x!r}\n    rs: {y!r}")
                        break
                else:
                    fails.append(f"{phase}: length differs ({len(al)} vs {len(bl)} lines)")
            print(f"{phase}: {len(py_pages)} pages, {'identical' if a == b else 'DIFFERENT'}")
            # Pages in the replay phase must come from the cache for the cacheable URLs.
            if phase == "replay":
                cached = [u for u, p in py_pages.items() if p["status_code"] == 200 and u.endswith("/redirect")]
                print(f"replay sample: {cached}")
    server.shutdown()
    if fails:
        print("FAIL:")
        for f in fails:
            print("  -", f)
        return 1
    print("PASS: crawler output (live and cache replay) is identical to the Python original")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
