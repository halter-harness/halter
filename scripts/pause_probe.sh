#!/bin/bash
sudo apt-get update -q >/dev/null; sudo apt-get install -y -q bubblewrap >/dev/null; sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
cargo test -p halter-harness --test sandbox --no-run 2>&1 | tail -1
shown=0
for i in $(seq 1 25); do
  cargo test -p halter-harness --test sandbox > /tmp/out 2>&1; s=$?
  echo "round $i: $s $(grep 'finished in' /tmp/out | grep -o 'finished.*')"
  if [ $s != 0 ]; then grep -vE ' \.\.\. ok$' /tmp/out | tail -60; fi
done
