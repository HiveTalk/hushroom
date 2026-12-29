#!/usr/bin/env python3
"""Tiny step/result server for the Hushroom UI driver.

The simulator shares the mac network stack, so the test bundle running
inside it reaches this server at 127.0.0.1. GET /steps.json returns the
current script; PUT /result.json stores the driver's result log. Editing
steps between runs needs no rebuild and no server restart.

Usage: python3 serve.py [webroot]     (default /tmp/uitest-www)
"""
import json
import os
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer

ROOT = sys.argv[1] if len(sys.argv) > 1 else "/tmp/uitest-www"

class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def _send(self, code, body=b"", ctype="application/json"):
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path == "/steps.json":
            try:
                with open(os.path.join(ROOT, "steps.json"), "rb") as f:
                    self._send(200, f.read())
            except FileNotFoundError:
                self._send(404, b"{}")
        elif self.path == "/ping":
            self._send(200, b'{"ok":true}')
        else:
            self._send(404)

    def do_PUT(self):
        if self.path == "/result.json":
            body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
            with open(os.path.join(ROOT, "result.json"), "wb") as f:
                f.write(body)
            self._send(200, b'{"ok":true}')
        else:
            self._send(404)

if __name__ == "__main__":
    os.makedirs(ROOT, exist_ok=True)
    print(f"serving {ROOT} on 127.0.0.1:8711")
    HTTPServer(("127.0.0.1", 8711), Handler).serve_forever()
