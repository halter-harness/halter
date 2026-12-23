#!/bin/bash
# Times one rewind test on this branch and on main.
git fetch -q --depth 1 origin main && git worktree add -q ../main FETCH_HEAD
T=cut_off_rewind::a_rewind_puts_back
one() {
  B=$(cargo test --locked -p halter-harness --test sandbox --no-run 2>&1 | sed -n 's/.*(\(.*sandbox-[0-9a-f]*\)).*/\1/p')
  B=$PWD/$B; echo "#### $1 $B"
  cd crates/halter
  for i in $(seq 15); do "$B" "$T" | grep "test result"; done
  echo "#### $1 all"
  for i in 1 2 3; do "$B" 2>&1 | grep "FAILED\|test result\|3 seconds"; done
  cd ../..
}
one branch
cd ../main
export CARGO_TARGET_DIR=$PWD/target
one main
true
