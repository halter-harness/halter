#!/bin/bash
sudo apt-get update -q >/dev/null; sudo apt-get install -y -q bubblewrap >/dev/null; sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
if [ "$1" -gt 4 ]; then git fetch -q --depth 1 origin 16c1ff2704778117294532047d92c5390eae6576; git checkout -q -f FETCH_HEAD; fi
git log -1 --format=%h
cargo test -p halter-harness --test sandbox --no-run 2>&1 | tail -1
for i in 1 2; do
  cargo test -p halter-harness --test sandbox > /tmp/out 2>&1; s=$?
  echo "round $i: $s $(grep 'finished in' /tmp/out | grep -o 'finished.*')"
  if [ $s != 0 ]; then grep -vE ' \.\.\. ok$' /tmp/out | tail -150 | cut -c1-500; fi
done
