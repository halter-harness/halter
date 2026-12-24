#!/bin/bash
# Repeats the tests of how jobs end.
set -u
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
say() { grep -E 'FAILED|panicked|test result|NotPaused|Elapsed'; }
make_it() { cargo test -p halter-harness --bins --test sandbox --all-features --no-run; b=$PWD/$(find target/debug -name 'sandbox-*' -type f -perm +111 | xargs ls -t | head -1); }
alone() { echo "ROUNDS $1 alone"; for r in $(seq $3); do (cd crates/halter; "$b" $2 2>&1 | say); done; }
four() { echo "ROUNDS $1 four"; for r in $(seq $3); do for n in 1 2 3 4; do (cd crates/halter; "$b" $2 2>&1 | say) & done; wait; done; }
sed -i '' 's/GRACE_MS: u128 = 6000/GRACE_MS: u128 = 2000/' crates/halter/tests/sandbox/job/background/macos.rs; git diff --stat; make_it
alone real ends_when_no_list_comes 100; four real ends_when_no_list_comes 60
sed -i '' 's/GRACE_MS: u128 = 2000/GRACE_MS: u128 = 6000/; ' crates/halter/tests/sandbox/job/background/macos.rs
sed -i '' 's|let Ok(all) = self.others(line, began + (end - began) / 2) else|let Ok(all) = self.others(line, began + (end - began) / 2).and_then(\|_\| Err::<Vec<Other>, _>(io::Error::from(ErrorKind::TimedOut))) else|' crates/halter/src/sandbox_pause/macos.rs; git diff --stat; make_it
alone nolist beside_hundreds_of_others 60; alone nolist its_successor_ends_with_its_job 60
