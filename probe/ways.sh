#!/bin/bash
# Asks a running screen to do something, with and without the wall's rules.
screen -v; screen -dmS probe sleep 300; sleep 1; screen -ls
ls -la "$(getconf DARWIN_USER_TEMP_DIR).screen" ~/.screen /tmp/uscreens 2>&1
RULES='(deny network-outbound (remote unix-socket (regex #"/\.screen(/|$)")))(deny file-write* (regex #"/\.screen(/|$)"))'
run() { rm -f /tmp/ran; sandbox-exec -p "(version 1)(allow default)$1" /bin/sh -c "$2" 2>&1; sleep 2; [ -e /tmp/ran ] && echo "RAN" || echo "did not run"; }
T=$(getconf DARWIN_USER_TEMP_DIR)
for P in "" "$RULES"; do
  echo "== rules: $P"; run "$P" "echo starts"
  run "$P" "screen -S probe -X screen /usr/bin/touch /tmp/ran"
  run "$P" "mv ${T}.screen ${T}other; SCREENDIR=${T}other screen -S probe -X screen /usr/bin/touch /tmp/ran; mv ${T}other ${T}.screen"
done
screen -S probe -X quit; exit 0
