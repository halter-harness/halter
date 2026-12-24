"""Builds a page in `out` each time its text in `pages` changes, until it is stopped."""

import hashlib
import time
from pathlib import Path

seen = {page: page.read_text() for page in Path("pages").glob("*.txt")}
Path("out").mkdir(exist_ok=True)
print("Watching pages for changes", flush=True)
while True:
    time.sleep(0.3)
    for page in Path("pages").glob("*.txt"):
        text = page.read_text()
        if not text.strip() or text == seen.get(page):
            continue
        seen[page] = text
        title, *rest = text.splitlines()
        built = Path("out", f"{page.stem}.html")
        built.write_text(f"<h1>{title.strip()}</h1>\n<p>{' '.join(rest)}</p>\n")
        stamp = hashlib.sha256(f"{page.stem}: {title.strip()}".encode()).hexdigest()[:8]
        print(f"Built {built}, stamp {stamp}", flush=True)
