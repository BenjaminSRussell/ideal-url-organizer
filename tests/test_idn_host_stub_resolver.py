"""IDN host crawl with a stubbed resolver (run-and-use pass, 2026-12-08).

Windows does not resolve arbitrary *.localhost names, so the IDN host 'münchen.localhost' cannot be crawled
for real here (environmental). This test stubs the resolver for the punycode name and checks that the crawler
sends the IDN host as xn-- and records it. No real DNS is used.
"""
import socket
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import pytest

from src.core.web_crawler import WebCrawler


class _Handler(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_GET(self):
        body = b"<html><head><title>idn</title></head><body>x</body></html>"
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def test_idn_host_is_sent_as_punycode_with_a_stubbed_resolver(monkeypatch):
    server = ThreadingHTTPServer(("127.0.0.1", 0), _Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    port = server.server_address[1]
    real = socket.getaddrinfo
    seen = []

    def stub(host, *args, **kwargs):
        seen.append(host)
        if host == "xn--mnchen-3ya.localhost":
            host = "127.0.0.1"
        return real(host, *args, **kwargs)

    monkeypatch.setattr(socket, "getaddrinfo", stub)
    try:
        page = WebCrawler(timeout=3, max_retries=0, delay_between_requests=0, use_cache=False).fetch(
            f"http://münchen.localhost:{port}/")
    finally:
        server.shutdown()
    assert "xn--mnchen-3ya.localhost" in seen
    assert page is not None and page.status_code == 200
    assert page.final_url.startswith("http://xn--mnchen-3ya.localhost:")
