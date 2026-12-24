"""Stands in for a server while links.sh runs. Usage: server.py port log-file

Answers every request with "not found" and a sentence that names the link, which
the app shows on the screen.
"""
import json
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        name = self.path.rsplit("/", 1)[-1].removesuffix("-link")
        error = {"code": "not_found", "message": f"The {name} link arrived."}
        body = json.dumps({"error": error}).encode()
        self.send_response(404)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        with open(sys.argv[2], "a") as log:
            log.write(f"{self.path} {self.headers['User-Agent']}\n")


ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Handler).serve_forever()
