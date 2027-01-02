#!/usr/bin/env bash
# A dry trial: every arm on one small job, with the relay playing the model.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; work="$1"; cd "$work"; docker info 2>/dev/null | grep -iE "server version|cgroup|CPUs|memory"
host="$(docker network inspect bridge --format '{{(index .IPAM.Config 0).Gateway}}')"
python3 "$here/relay.py" --ledger "$work/dry.jsonl" --script "$here/steps.json" & relay=$!
trap 'kill $relay' EXIT; sleep 1
one() { # arm, env, job, settings
  arm=$1 env=$2 job=$3; shift 3; s=$SECONDS; mkdir -p "$work/run-$arm"; cd "$work/run-$arm"
  LITELLM_BASE_URL="http://$host:4011/$arm" LITELLM_API_KEY=made-up timeout 1200 "$work/venv/bin/agent-env" run "$work/bundle" --task "$job" --model deepseek-flash "$@" > "$work/$arm-$job.log" 2>&1
  echo "=== $arm $job: exit $?, $((SECONDS - s)) s"; grep -vE "Fetching|alias " "$work/$arm-$job.log" | tail -25 | cut -c1-600; cd "$work"
}
(sleep 150; while sleep 20; do docker stats --no-stream --format '{{.Name}} {{.CPUPerc}} {{.MemUsage}}' | head -8; done > "$work/stats.txt") & stats=$!
one c desktop-benchlab mb-10-r1-foreground --set envs/desktop-benchlab.driver=code-tool --set envs/desktop-benchlab.tools=driver
one b desktop-benchlab mb-10-r1-foreground --set envs/desktop-benchlab.driver=cua-three --set envs/desktop-benchlab.tools=driver
one a desktop-benchlab mb-10-r1-foreground
kill $stats; echo "=== machine"; sort -k2 -t' ' -rn "$work/stats.txt" | head -12; free -g | head -2; df -h / | tail -1
echo "=== what the model was offered and told"; python3 - "$work/dry.jsonl.seen" <<'P'
import json, sys
for line in open(sys.argv[1]):
    d = json.loads(line); print("##", d["arm"], "step", d["done"], "tools", d["tools"]); print(json.dumps(d["last"])[:3500])
P
echo "=== files"; find "$work/run-c" -maxdepth 5 | head -60
