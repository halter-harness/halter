#!/bin/bash
# Repeats the tests of jobs beside more or fewer processes.
set -u
say() { grep -E 'FAILED|test result|NotPaused|Elapsed'; }
cargo test -p halter-harness --bins --test sandbox --all-features --no-run
b=$(find target/debug -name 'sandbox-*' -type f -perm +111 | xargs ls -t | head -1)
cd crates/halter
for round in $(seq 14); do
  echo "ROUNDS none"; "../../$b" job:: --skip beside_hundreds 2>&1 | say
  echo "ROUNDS 200"; OTHERS=200 "../../$b" job:: 2>&1 | say
  echo "ROUNDS 60"; OTHERS=60 "../../$b" job:: 2>&1 | say
done
