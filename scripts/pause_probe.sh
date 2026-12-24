#!/bin/bash
# Repeats the tests of how jobs end and pause.
set -u
cargo test -p halter-harness --bins --test sandbox --all-features --no-run
u=$(find target/debug -name 'halter-*' -type f -perm +111 | xargs ls -t | head -3)
cargo test -p halter-harness --bins --all-features -- sandbox_pause 2>&1 | tail -30
b=$(find target/debug -name 'sandbox-*' -type f -perm +111 | xargs ls -t | head -1)
cd crates/halter

say() { grep -E 'FAILED|panicked|test result|NOTES' -A2; }
for round in $(seq 30); do "../../$b" --nocapture beside_hundreds_of_others 2>&1 | say; done
for round in $(seq 30); do "../../$b" --nocapture always_starts_its_successor 2>&1 | say; done
echo "all of job::"
for round in $(seq 6); do "../../$b" job:: 2>&1 | say; done
