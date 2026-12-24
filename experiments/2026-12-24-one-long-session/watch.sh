#!/usr/bin/env bash
# Writes down each minute whether the program that keeps the Mac awake runs, and kills Halter once,
# while a command runs after the second compaction. Usage: watch.sh HALTER_PROCESS RUN_FOLDER
set -uo pipefail

halter=$1
run=$2
awake() { pgrep -f "caffeinate -i -w $halter" > /dev/null && echo yes || echo no; }
say() { echo "$(date -u +%Y-%m-%dT%H:%M:%SZ) $*"; }

seconds=0
seen=
while kill -0 "$halter" 2> /dev/null; do
  record=$(ls "$run"/sessions/*/record.jsonl 2> /dev/null | head -n 1)
  last=none
  if [ -n "$record" ]; then
    line=$(tail -n 1 "$record")
    last=$(sed -E 's/.*"type":"([a-z_]+)".*/\1/' <<< "$line" | cut -c 1-40)
    before=$seen
    seen=$line
    # A command that has run since the last look, and not an edit that is over in a moment.
    if [ ! -e "$run/killed" ] && [ "$last" = tool_call_started ] &&
      [[ $line == *'"name":"shell"'* ]] && [ "$line" = "$before" ] &&
      [ "$(grep -c '"type":"compacted"' "$record")" -ge 2 ]; then
      kill -9 "$halter"
      say "killed Halter" | tee "$run/killed"
      sleep 5
      say "5 seconds after the kill: awake=$(awake)"
      exit
    fi
  fi
  if [ $((seconds % 60)) = 0 ]; then
    say "awake=$(awake) last=$last"
  fi
  seconds=$((seconds + 1))
  sleep 1
done
say "Halter has ended: awake=$(awake)"
