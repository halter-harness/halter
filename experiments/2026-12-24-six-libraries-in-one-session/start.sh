#!/usr/bin/env bash
# Opens the session in the terminal UI, and opens it again in the same tab after the planned kill.
# Usage: start.sh RUN_FOLDER, or start.sh RUN_FOLDER --resume for a session that has begun.
# Needs halter on the PATH and DEEPSEEK_API_KEY. A key that Halter keeps belongs to another home.
set -uo pipefail

here=$(cd "$(dirname "$0")" && pwd)
one_session="$here/../2026-12-24-one-long-session/start.sh"
run=$(cd "$1" && pwd) || exit
again=${2:-}
: "${DEEPSEEK_API_KEY:?is not set}"
# Not the owner's home, whose settings can differ: the plan's session has checkpoints on.
export HALTER_HOME="$run/home"
terminal=$(stty -g)
while :; do
  "$one_session" "$run" $again
  status=$?
  # 128 and the 9 of the signal.
  [ "$status" = 137 ] || exit "$status"
  # What Halter does on its way out and a killed one can't: the normal screen, the cursor, and no
  # reports of the mouse, of focus and of what is pasted.
  stty "$terminal"
  printf '\033[?1006l\033[?1015l\033[?1003l\033[?1002l\033[?1000l\033[?2004l\033[?1004l'
  printf '\033[<u\033[?1049l\033[?25h'
  printf '\a\nThis is the planned kill. It happens once, and nothing runs until you go on.\n'
  read -r -p "Press return to open the session again. " || exit
  again=--resume
done
