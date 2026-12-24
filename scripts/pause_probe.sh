#!/bin/bash
# Compares the tests of how jobs end and pause on main and on this branch, in turn on one Mac.
set -u
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
say() { grep -E 'FAILED|panicked|test result|NotPaused|Elapsed'; }
git fetch -q --depth 1 origin main; git worktree add -q ../main FETCH_HEAD
make_it() { (cd $1; cargo test -p halter-harness --bins --test sandbox --all-features --no-run >&2; echo $PWD/$(find target/debug -name 'sandbox-*' -type f -perm +111 | xargs ls -t | head -1)); }
new=$(make_it .); old=$(make_it ../main); echo "$new $old"
one() { echo "ROUNDS $1"; (cd $2/crates/halter; "$3" ${4:-job::background} job::pause 2>&1 | say); }
for r in $(seq 45); do one main ../main "$old"; one branch . "$new"; one pauses . "$new" job::pause; done
