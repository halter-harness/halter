#!/bin/bash
# Repeats the tests of how jobs end and pause, and measures the search for what is left.
set -u
cargo test -p halter-harness --bins --test sandbox --all-features --no-run
cargo test -p halter-harness --bins --all-features -- sandbox_pause --nocapture 2>&1 | grep -E 'test |SEARCH'
b=$(find target/debug -name 'sandbox-*' -type f -perm +111 | xargs ls -t | head -1)
cd crates/halter
for round in $(seq 40); do "../../$b" job:: 2>&1 | grep -E 'FAILED|panicked|test result' -A3; done
