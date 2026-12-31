#!/bin/bash
# Runs on a throwaway Mac: which ways lead past a wall round one folder, and how 20 everyday jobs end
# before and after the three modes.
set -u
[ "${CI:-}" = true ] || { echo "Only for a throwaway machine."; exit 1; }
echo "== wall"; bash scripts/mac-wall-probe.sh
cargo build -q -p halter-harness && cp target/debug/halter /tmp/halter-after
git fetch -q --depth 1 origin 3d246ca9ee28008fda2703e97347701af461b8aa
git worktree add -q /tmp/before 3d246ca9ee28008fda2703e97347701af461b8aa
(cd /tmp/before && CARGO_TARGET_DIR="$OLDPWD/target" cargo build -q -p halter-harness) && cp target/debug/halter /tmp/halter-before
for which in before after; do echo "== jobs $which"; python3 scripts/everyday_jobs.py /tmp/halter-$which; done
