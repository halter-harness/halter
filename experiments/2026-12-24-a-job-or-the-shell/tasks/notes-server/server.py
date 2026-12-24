"""Serves notes on a port of this computer: POST /notes keeps one, GET /receipt says for which."""

import hashlib
import http.server
import sys

notes = []


class Notes(http.server.BaseHTTPRequestHandler):
    """Answers one request."""

    def do_POST(self):
        """Keep the note in the request."""
        note = self.rfile.read(int(self.headers["Content-Length"])).decode()
        if self.path != "/notes":
            self.answer(404, "There is only /notes to post to.")
            return
        notes.append(note)
        self.answer(200, "kept")

    def do_GET(self):
        """Give the receipt for the newest three notes."""
        if self.path != "/receipt" or len(notes) < 3:
            self.answer(404, "There is no receipt before the third note.")
            return
        self.answer(200, hashlib.sha256(" and ".join(notes[-3:]).encode()).hexdigest()[:8])

    def answer(self, status, text):
        """Send a short text."""
        self.send_response(status)
        self.end_headers()
        self.wfile.write(text.encode())


port = int(sys.argv[1]) if len(sys.argv) > 1 else 8100
print(f"Serving notes on port {port}", flush=True)
http.server.ThreadingHTTPServer(("127.0.0.1", port), Notes).serve_forever()
