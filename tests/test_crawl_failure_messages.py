"""Pins the Python crawler's error text and final_url encoding (run-and-use pass, 2026-12-08).

The Rust crawler matches both (crates/url-organizer/tests/crawl_messages.rs). A local server, no internet.
"""
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from src.core.web_crawler import WebCrawler


class _Handler(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_GET(self):
        code = 500 if self.path.startswith("/err") else 200
        body = b"<html><head><title>t</title></head><body>x</body></html>"
        self.send_response(code)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def _serve():
    server = ThreadingHTTPServer(("127.0.0.1", 0), _Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def test_exhausted_500_reads_as_requests_text(capsys):
    server = _serve()
    try:
        port = server.server_address[1]
        crawler = WebCrawler(timeout=3, max_retries=0, delay_between_requests=0, use_cache=False)
        assert crawler.fetch(f"http://127.0.0.1:{port}/err") is None
    finally:
        server.shutdown()
    out = capsys.readouterr().out
    assert f"HTTPConnectionPool(host='127.0.0.1', port={port}): Max retries exceeded with url: /err " in out
    assert "(Caused by ResponseError('too many 500 error responses'))" in out


def test_invalid_percent_escape_is_encoded_in_final_url():
    server = _serve()
    try:
        port = server.server_address[1]
        crawler = WebCrawler(timeout=3, max_retries=0, delay_between_requests=0, use_cache=False)
        page = crawler.fetch(f"http://127.0.0.1:{port}/%zz")
    finally:
        server.shutdown()
    assert page is not None and page.final_url.endswith("/%25zz")
