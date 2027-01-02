#!/usr/bin/env bash
# A dry trial of the real runner, with the relay playing the model.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; work="$1"; cd "$work"; mkdir -p logs
sudo bash "$here/close-ports.sh"; sudo iptables -S INPUT | tail -4
host="$(docker network inspect bridge --format '{{(index .IPAM.Config 0).Gateway}}')"
python3 "$here/relay.py" --host "$host" --ledger "$work/spending.jsonl" --script "$here/steps.json" & relay=$!
sleep 1
(while sleep 15; do echo "$(date +%T) $(docker ps --format '{{.Image}}|{{.Status}}' | cut -c1-90 | tr '\n' ' ')"; docker stats --no-stream --format '{{.Name}} {{.CPUPerc}} {{.MemUsage}}' | cut -c1-120; done > "$work/stats.txt") & stats=$!
AT_ONCE=3 TRY_SECONDS=${TRY_SECONDS:-600} python3 "$here/run.py" "$work" "http://$host:4011" --first
kill $stats $relay
for f in logs/*/run.log; do echo "=== $f"; grep -vE "Fetching|alias " "$f" | tail -25 | cut -c1-500; done
echo "=== trials"; cat trials.jsonl
echo "=== offered and told"; python3 - spending.jsonl.seen <<'P'
import json, sys
for line in open(sys.argv[1]):
    d = json.loads(line)
    if d["done"] == 0:
        print("##", d["arm"], "tools", len(d["tools"]), d["tools"][:5]); continue
    for m in d["last"]:
        part = m["content"][-1] if isinstance(m["content"], list) else m["content"]
        inner = part.get("content") if isinstance(part, dict) else part
        texts = [c.get("text", "(" + c["type"] + ")") for c in inner] if isinstance(inner, list) else [str(inner)]
        print("##", d["arm"], "step", d["done"]); print("\n".join(t[:6000] for t in texts))
P
echo "=== machine"; head -60 stats.txt; echo ...; tail -60 stats.txt; df -h / | tail -1
