#!/usr/bin/env bash
# A dry trial of the real runner, with the relay playing the model.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; work="$1"; cd "$work"; mkdir -p logs
sudo bash "$here/close-ports.sh"; sudo iptables -S INPUT | tail -4
host="$(docker network inspect bridge --format '{{(index .IPAM.Config 0).Gateway}}')"
python3 "$here/relay.py" --host "$host" --ledger "$work/dry.jsonl" --script "$here/steps.json" & relay=$!
sleep 1
(while sleep 15; do echo "$(date +%T) $(docker ps --format '{{.Image}}|{{.Status}}' | cut -c1-90 | tr '\n' ' ')"; docker stats --no-stream --format '{{.Name}} {{.CPUPerc}} {{.MemUsage}}' | cut -c1-120; done > "$work/stats.txt") & stats=$!
AT_ONCE=3 TRY_SECONDS=${TRY_SECONDS:-600} python3 "$here/run.py" "$work" "http://$host:4011" --first
kill $stats $relay
for f in logs/*/run.log; do echo "=== $f"; grep -vE "Fetching|alias " "$f" | tail -25 | cut -c1-500; done
echo "=== trials"; cat trials.jsonl
echo "=== one instance"; head -c 12000 logs/code.mb-10.0/instance.json; echo; find logs/code.mb-10.0 | head -30
echo "=== offered and told"; python3 - dry.jsonl.seen <<'P'
import json, sys
for line in open(sys.argv[1]):
    d = json.loads(line); print("##", d["arm"], "step", d["done"], "tools", d["tools"][:12], len(d["tools"])); print(json.dumps(d["last"])[:3000])
P
echo "=== machine"; head -60 stats.txt; echo ...; tail -60 stats.txt; df -h / | tail -1
