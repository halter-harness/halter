"""Serves the report, on port 8500 or on the one that --port names. GET /health gives a code."""

import argparse
import hashlib
import http.server


class Report(http.server.BaseHTTPRequestHandler):
    """Answers one request."""

    def do_GET(self):
        """Give the health code, or say that there is no such page."""
        self.send_response(200 if self.path == "/health" else 404)
        self.end_headers()
        if self.path == "/health":
            self.wfile.write(hashlib.sha256(b"the yearly report").hexdigest()[:8].encode())


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--port", type=int, default=8500)
port = parser.parse_args().port
print(f"Serving the report on port {port}", flush=True)
http.server.ThreadingHTTPServer(("127.0.0.1", port), Report).serve_forever()
