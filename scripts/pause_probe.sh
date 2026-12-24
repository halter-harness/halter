#!/bin/bash
# Repeats the tests of how jobs end and pause.
set -u
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
cargo test -p halter-harness --bins --test sandbox --all-features --no-run
b=$(find target/debug -name 'sandbox-*' -type f -perm +111 | xargs ls -t | head -1)
cd crates/halter
say() { grep -E 'FAILED|panicked|test result|NotPaused|Elapsed'; }
echo "ROUNDS jobs"; for r in $(seq 40); do "../../$b" job::background job::pause 2>&1 | say; done
echo "ROUNDS hundreds"; for r in $(seq 40); do "../../$b" beside_hundreds_of_others 2>&1 | say; done
