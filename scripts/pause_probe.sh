#!/bin/bash
# Runs the pause tests once in the open, and then side by side.
set -u
cargo test -q -p halter-core --lib --all-features -- process_lists pause jobs || exit 1
cargo test -p halter-harness --bins --test sandbox --all-features -- pause
echo "first: exit $?"
b=$(find target/debug -name 'sandbox-*' -type f -perm +111 | xargs ls -t | head -1)
cd crates/halter
for round in 1 2 3 4; do
  for k in 1 2 3 4; do ("../../$b" pause > /tmp/run$k.txt 2>&1; echo "exit $?" >> /tmp/run$k.txt) & done; wait
  grep -h -E 'FAILED|panicked|^exit|NotPaused|finished in' -A1 /tmp/run?.txt | grep -v '^--' | sort | uniq -c | sort -rn | head -30
done
true
