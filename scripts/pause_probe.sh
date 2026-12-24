#!/bin/bash
# Compares the tests of how jobs end and pause before and after the last commit, in turn on one Mac.
set -u
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
say() { grep -E 'FAILED|panicked|test result|NotPaused|Elapsed'; }
make_it() { cargo test -p halter-harness --bins --test sandbox --all-features --no-run >&2; cp $(find target/debug -name 'sandbox-*' -type f -perm +111 | xargs ls -t | head -1) $1; }
make_it /tmp/turns
patch -R -p1 < scripts/turns.diff
make_it /tmp/together
one() { echo "ROUNDS $1"; (cd crates/halter; /tmp/$1 job::background job::pause 2>&1 | say); }
for r in $(seq 90); do one together; one turns; done
