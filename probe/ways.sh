#!/bin/bash
# Repeats the tests that hung on an Intel Mac, and looks at each reader that lives too long.
cargo test -q -p halter-harness --test sandbox --no-run || exit 1
T=$(ls -t target/debug/build/halter-harness/*/out/sandbox-* 2>/dev/null | grep -v '\.d$' | head -1)
[ -x "$T" ] || T=$(ls -t target/debug/deps/sandbox-* | grep -v '\.d$' | head -1)
echo "program $T"
mkdir -p /tmp/seen
watch() {
  while :; do
    ps -axo pid=,etime=,command= | awk '/edit-entry/ && $2 ~ /^00:0[2-9]/ {print $1}' | while read -r pid; do
      [ -e /tmp/seen/$pid ] && continue
      touch /tmp/seen/$pid
      { echo "== reader $pid"; ps -p $pid -o pid,ppid,pgid,etime,stat,command
        lsof -nP -p $pid | awk '$5=="PIPE" || NR==1'
        echo "-- who else holds its pipes"
        for p in $(lsof -nP -p $pid | awk '$5=="PIPE"{print $6; sub("->","",$NF); print $NF}' | sort -u); do lsof -nP | grep PIPE | grep -- "$p"; done
        sample $pid 1 2>/dev/null | sed -n 1,40p; } >> /tmp/seen/all 2>&1
    done
    sleep 0.3
  done
}
watch & W=$!
cd crates/halter
failed=0
end=$((SECONDS + 1500)); n=0
while [ $SECONDS -lt $end ]; do
  n=$((n+1))
  "../../$T" show:: side_by_side:: session_changes:: > /tmp/run.log 2>&1 || { failed=$((failed+1)); grep -A6 "panicked\|FAILED" /tmp/run.log | head -30; }
done
kill $W
echo "runs $n failed $failed"
cat /tmp/seen/all 2>/dev/null | head -400
