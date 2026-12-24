#!/bin/bash
# Repeats the test of a job that ends without a list.
set -u
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
cargo test -p halter-harness --bins --test sandbox --all-features --no-run
b=$(find target/debug -name 'sandbox-*' -type f -perm +111 | xargs ls -t | head -1)
cd crates/halter
one() { "../../$b" --nocapture ends_when_no_list_comes 2>&1 | grep -E 'FAILED|panicked|test result|inside the sandbox|denied'; }
echo "ROUNDS alone"; for r in $(seq 120); do one; done
echo "ROUNDS four"; for r in $(seq 80); do for n in 1 2 3 4; do one & done; wait; done
echo "ROUNDS left $(pgrep -f setsid | wc -l)"
