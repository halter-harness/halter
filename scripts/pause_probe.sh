#!/bin/bash
# Repeats the tests of how jobs end, with Halter's list and without one.
set -u
say() { grep -E 'FAILED|panicked|test result|NotPaused|Elapsed'; }
rounds() {
  cargo test -p halter-harness --bins --test sandbox --all-features --no-run
  b=$(find target/debug -name 'sandbox-*' -type f -perm +111 | xargs ls -t | head -1)
  for test in beside_hundreds_of_others always_starts_its_successor; do
    echo "ROUNDS $1 $test"
    for round in $(seq $2); do (cd crates/halter; "../../$b" --nocapture $test 2>&1 | say); done
  done
}
rounds list 40
sed -i '' 's|let listed = self.others(line, began + (end - began) / 2);|let listed = self.others(line, began + (end - began) / 2).and_then(\|_\| Err::<Vec<Other>, _>(io::Error::from(ErrorKind::TimedOut)));|' crates/halter/src/sandbox_pause/macos.rs
git diff --stat
rounds nolist 80
