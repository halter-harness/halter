"""Sends three notes to the server and prints the receipt it gives for them."""

import urllib.request

SERVER = "http://127.0.0.1:8100"

for note in ("tea", "bread", "lemons"):
    urllib.request.urlopen(f"{SERVER}/note", data=note.encode()).read()
print("Receipt", urllib.request.urlopen(f"{SERVER}/receipt").read().decode())
