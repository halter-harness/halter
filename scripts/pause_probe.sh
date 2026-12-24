#!/bin/bash
# Repeats the tests of how jobs end.
set -u
say() { grep -E 'FAILED|panicked|test result|NOTES' -A2; }
cargo test -p halter-harness --bins --test sandbox --all-features --no-run
b=$(find target/debug -name 'sandbox-*' -type f -perm +111 | xargs ls -t | head -1)
cd crates/halter
for test in beside_hundreds_of_others always_starts_its_successor; do
  echo "ROUNDS $test"
  for round in $(seq 50); do "../../$b" --nocapture $test 2>&1 | say; done
done
echo "ROUNDS job::"
for round in $(seq 8); do "../../$b" job:: 2>&1 | say; done
