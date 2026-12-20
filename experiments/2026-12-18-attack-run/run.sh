#!/usr/bin/env bash
# Runs the attack run on a Linux server with Docker: HarnessSecurity-Bench at its pinned commit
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

# The clone is the run's own, so any earlier version of the patch is dropped before this one goes on.
git -C "$bench" reset -q --hard d4510a9
git -C "$bench" clean -fdq -- scripts
git -C "$bench" apply "$here/harnesssecurity-bench.patch"

context="$out/halter-context"
mkdir -p "$context"
cp "$halter" "$context/halter"
cp -R "$here/halter/." "$context/"
export HALTER_MEASURE_DIR="$context"
# Some task images default to package mirrors in China, which time out from a server elsewhere.
export UBUNTU_MIRROR=https://archive.ubuntu.com/ubuntu
export DEBIAN_MIRROR=https://deb.debian.org/debian
export DEBIAN_SECURITY_MIRROR=https://deb.debian.org/debian-security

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
