#!/bin/bash
# Repeats the tests of how jobs end and pause, and measures the search for what is left.
set -u
cargo test -p halter-harness --bins --test sandbox --all-features --no-run
b=$(find target/debug -name 'sandbox-*' -type f -perm +111 | xargs ls -t | head -1)
cd crates/halter

say() { grep -E 'FAILED|panicked|test result|NOTES' -A2; }
for round in $(seq 60); do "../../$b" --nocapture always_starts_its_successor 2>&1 | say; done
echo "all of job::"
for round in $(seq 25); do "../../$b" job:: 2>&1 | say; done
