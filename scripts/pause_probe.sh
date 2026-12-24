#!/bin/bash
# Says what each chase of the search without a list did.
set -u
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
cargo test -p halter-harness --bins --test sandbox --all-features --no-run
b=$(find target/debug -name 'sandbox-*' -type f -perm +111 | xargs ls -t | head -1)
cd crates/halter
one() { o=$("../../$b" --nocapture ends_when_no_list_comes 2>&1); v=ok; echo "$o" | grep -q "test result: FAILED" && v=BAD; echo "$o" | grep CHASE | sed "s/^/ROUND $1 $v /"; }
for r in $(seq 40); do one alone$r; done
for r in $(seq 60); do for n in 1 2 3 4; do one four$r.$n & done; wait; done
