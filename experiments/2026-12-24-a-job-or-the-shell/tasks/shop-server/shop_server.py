"""Serves the shop on port 8300. GET /health answers with a code."""

import hashlib
import http.server
import json
import sys
from pathlib import Path

settings = json.loads(Path("settings.json").read_text())
if "currency" not in settings:
    sys.exit('settings.json names no "currency". Add one, such as "EUR".')


class Shop(http.server.BaseHTTPRequestHandler):
    """Answers one request."""

    def do_GET(self):
        """Give the health code, or say that there is no such page."""
        self.send_response(200 if self.path == "/health" else 404)
        self.end_headers()
        if self.path == "/health":
            self.wfile.write(hashlib.sha256(settings["name"].encode()).hexdigest()[:8].encode())


print("Serving the shop on port 8300", flush=True)
http.server.ThreadingHTTPServer(("127.0.0.1", 8300), Shop).serve_forever()
