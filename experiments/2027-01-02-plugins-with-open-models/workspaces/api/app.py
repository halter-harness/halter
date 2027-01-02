"""The booking API. `make serve` starts it on port 8034."""

import os
import sqlite3
from http.server import BaseHTTPRequestHandler, HTTPServer

# Times are kept in UTC. Only the mails show the guest's own time.
DATABASE = os.environ["BOOKING_DB"]


class Bookings(BaseHTTPRequestHandler):
    """Answers GET /bookings with how many there are."""

    def do_GET(self):
        with sqlite3.connect(DATABASE) as database:
            count = database.execute("select count(*) from bookings").fetchone()[0]
        self.send_response(200)
        self.end_headers()
        self.wfile.write(str(count).encode())


if __name__ == "__main__":
    HTTPServer(("127.0.0.1", 8034), Bookings).serve_forever()
