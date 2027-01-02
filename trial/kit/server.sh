#!/usr/bin/env bash
# Runs on the server: sets it up, tries one job with every tool, runs the whole test, packs the results.
# status.txt always holds one line on where it is. It ends with a line that starts with DONE or ENDED.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; work=/root/work; mkdir -p "$work/logs"; cd "$work"
exec > >(tee -a /root/test.log) 2>&1
status() { echo "$1" > /root/status.new && mv /root/status.new /root/status.txt; echo "$(date -u +%H:%M:%S) $1"; }
pack() {
  cp "$work/spending.jsonl" "$work/trials.jsonl" "$work/times.txt" /root/test.log "$work/logs/" 2>/dev/null
  tar czf /root/results.tar.gz -C "$work" logs
}
finish() { trap - EXIT; pack; status "$1"; exit 0; }
trap 'finish "ENDED: the script on the server broke off. Its log is in the results."' EXIT

status "Setting up the server, about 5 minutes."
export DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=a
bash "$here/setup.sh" "$work" > logs/setup.log 2>&1 || { tail -5 logs/setup.log; finish "ENDED: the setup failed."; }
set -a; . /root/model.env; set +a; rm /root/model.env
bash "$here/close-ports.sh" || finish "ENDED: the ports could not be closed."
played=""; [ ! -f "$here/dry" ] || { played="--script $here/steps.json"; export ROUNDS=1 AT_ONCE=3; }
host="$(docker network inspect bridge --format '{{(index .IPAM.Config 0).Gateway}}')"
python3 "$here/relay.py" --host "$host" --ledger "$work/spending.jsonl" --cap 10 $played & relay=$!
unset DEEPSEEK_API_KEY; sleep 1

python3 "$here/run.py" "$work" "http://$host:4011" --first; first=$?
[ $first = 0 ] || finish "ENDED after the first job of each tool: $(tail -1 "$work/times.txt")"
python3 "$here/run.py" "$work" "http://$host:4011"
kill $relay
python3 "$here/count.py" "$work" | tee "$work/logs/count.txt"
finish "DONE: $(tail -1 "$work/times.txt")"
