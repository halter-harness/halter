#!/usr/bin/env bash
# Opens the session in the terminal UI, with watch.sh beside it.
# Usage: start.sh RUN_FOLDER for the first time, and start.sh RUN_FOLDER --resume after the kill.
# Needs DEEPSEEK_API_KEY, or the key kept by Halter.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
run=$(cd "$1" && pwd)
limits=(--max-turns 2000 --max-seconds 43200 --max-cost-usd 5)
if [ "${2:-}" = --resume ]; then
  opened=(--resume "$(ls "$run/sessions")")
elif [ -n "$(ls "$run/sessions")" ]; then
  # A second one would hide the first from watch.sh and counts.py.
  echo "$run has a session already. Open it with: $0 $1 --resume" >&2
  exit 1
else
  opened=(--profile "$here/deepseek-flash.toml")
fi
# The process keeps its id when it becomes Halter.
"$here/watch.sh" "$$" "$run" < /dev/null >> "$run/watch.log" 2>&1 &
cd "$run/work"
exec halter "${opened[@]}" --session-dir "$run/sessions" "${limits[@]}"
