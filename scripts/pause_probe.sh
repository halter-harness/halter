#!/bin/bash
# Repeats the tests of how jobs end.
set -u
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
say() { grep -E 'FAILED|panicked|test result|NotPaused|Elapsed'; }
make_it() { cargo test -p halter-harness --bins --test sandbox --all-features --no-run; b=$PWD/$(find target/debug -name 'sandbox-*' -type f -perm +111 | xargs ls -t | head -1); }
alone() { echo "ROUNDS $1 alone"; for r in $(seq $3); do (cd crates/halter; "$b" $2 2>&1 | say); done; }
four() { echo "ROUNDS $1 four"; for r in $(seq $3); do for n in 1 2 3 4; do (cd crates/halter; "$b" $2 2>&1 | say) & done; wait; done; }
make_it
alone test ends_when_no_list_comes 100; four test ends_when_no_list_comes 80
echo "ROUNDS jobs"; for r in $(seq 60); do (cd crates/halter; "$b" job::background job::pause 2>&1 | say); done
