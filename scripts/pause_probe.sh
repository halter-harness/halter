#!/bin/bash
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
cargo test -p halter-harness --bins --test sandbox --all-features --no-run
python3 scripts/mac_breaks.py scripts/breaks.json 1/3
