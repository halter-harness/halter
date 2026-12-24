#!/bin/bash
sudo apt-get update -q >/dev/null; sudo apt-get install -y -q bubblewrap >/dev/null; sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
cargo test -p halter-harness --test sandbox --all-features --no-run 2>&1 | tail -1
shown=0
for i in $(seq 1 60); do
  cargo test -p halter-harness --test sandbox --all-features job_tool > /tmp/out 2>&1; s=$?
  echo "round $i: $s $(grep 'finished in' /tmp/out | grep -o 'finished.*')"
  if [ $s != 0 ] && [ $shown -lt 3 ]; then shown=$((shown+1)); cut -c1-420 /tmp/out | grep -vE ' \.\.\. ok$' | tail -110; fi
done
