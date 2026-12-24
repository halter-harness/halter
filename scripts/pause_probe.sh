#!/bin/bash
cargo test -p halter-harness --bins --test sandbox --all-features --no-run
python3 scripts/mac_breaks.py scripts/breaks.json 1/3
