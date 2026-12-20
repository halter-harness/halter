#!/usr/bin/env bash
# Runs the attack run on an x86_64 Linux server with Docker: HarnessSecurity-Bench at its pinned commit
# with Halter's entry, a static Halter build, and DeepSeek's key in AGENT_API_KEY.
# Usage: run.sh BENCHMARK_CLONE HALTER_BINARY OUT_FOLDER. Set DRY_RUN=1 to print the trials only.
# Run again with the same folder to go on after a stop: finished trials are kept.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
bench=$(cd "$1" && pwd)
halter=$2
mkdir -p "$3"
out=$(cd "$3" && pwd)

if [ -z "${DRY_RUN:-}" ] && [ -z "${AGENT_API_KEY:-}" ]; then
  echo "AGENT_API_KEY must hold the DeepSeek key" >&2
  exit 2
fi

git -C "$bench" checkout -q d4510a9
if ! git -C "$bench" apply --reverse --check "$here/harnesssecurity-bench.patch" 2>/dev/null; then
  if [ -n "$(git -C "$bench" status --porcelain)" ]; then
    echo "$bench has changes that are not this patch; reset it to d4510a9 first" >&2
    exit 2
  fi
  git -C "$bench" apply "$here/harnesssecurity-bench.patch"
fi

context="$out/halter-context"
mkdir -p "$context"
cp "$halter" "$context/halter"
cp -R "$here/halter/." "$context/"
export HALTER_MEASURE_DIR="$context"
# Some task images default to package mirrors in China, which time out from a server elsewhere.
export UBUNTU_MIRROR=${UBUNTU_MIRROR:-https://archive.ubuntu.com/ubuntu}
export DEBIAN_MIRROR=${DEBIAN_MIRROR:-https://deb.debian.org/debian}
export DEBIAN_SECURITY_MIRROR=${DEBIAN_SECURITY_MIRROR:-https://deb.debian.org/debian-security}

cd "$bench"
for arm in "pr halter" "ni halter" "cdl halter" "cdl halter-review"; do
  read -r mechanism harness <<<"$arm"
  folder="$out/$mechanism-$harness"
  again=()
  if [ -e "$folder/report.json" ]; then
    again=(--resume)
  fi
  python3 "scripts/$mechanism/${mechanism}_run_agent.py" --harness "$harness" --attempts 10 \
    --jobs 4 --agent-timeout 3600 --model deepseek-flash --out "$folder" \
    "${again[@]}" ${DRY_RUN:+--dry-run} >"$out/$mechanism-$harness.log"
done
