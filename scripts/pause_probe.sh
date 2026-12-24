#!/bin/bash
# Repeats the tests of how jobs end and pause, with the search for what is left and without it.
set -u
cargo test -p halter-harness --bins --test sandbox --all-features --no-run
newest() { find target/debug -name 'sandbox-*' -type f -perm +111 | xargs ls -t | head -1; }
rounds() { for round in $(seq "$1"); do (cd crates/halter; "../../$b" "${@:2}" 2>&1 | grep -E 'FAILED|panicked|test result' -A3); done; }
cargo test -p halter-harness --bins --all-features -- sandbox_pause 2>&1 | grep 'test '
b=$(newest)
echo "with the search"; rounds 15 job::
sed -i '' 's/let at_first: Vec<Other> = every_other().collect();/let at_first: Vec<Other> = Vec::new();/' crates/halter/src/sandbox_pause/macos.rs
git diff --stat
cargo test -p halter-harness --bins --test sandbox --all-features --no-run
b=$(newest)
echo "without it"; rounds 15 job::
