#!/bin/bash
# Tries each way out with no sandbox, with one that allows all, and with one rule at a time.
D=$(mktemp -d "${TMPDIR:-/tmp}/ways.XXXX"); D=$(cd "$D" && pwd -P); cd "$D" || exit 1
U=$(id -u); L=example.ways.$$
mkdir -p made-up.app/Contents/MacOS
printf '#!/bin/sh\necho ran > "%s/ran"\n' "$D" > made-up.app/Contents/MacOS/made-up; chmod 755 made-up.app/Contents/MacOS/made-up
cat > job.plist <<P
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>$L</string>
<key>ProgramArguments</key><array><string>/bin/sh</string><string>-c</string><string>echo made > $D/key</string></array>
<key>RunAtLoad</key><true/>
</dict></plist>
P
sed 's/<plist/<!DOCTYPE plist PUBLIC "-\/\/Apple\/\/DTD PLIST 1.0\/\/EN" "http:\/\/www.apple.com\/DTDs\/PropertyList-1.0.dtd"><plist/' job.plist > typed.plist
launchctl managername; launchctl print "gui/$U" | head -5
try() { # name, profile or none, command
  if [ "$2" = none ]; then out=$(/bin/sh -c "$3" 2>&1); else out=$(/usr/bin/sandbox-exec -p "$2" /bin/sh -c "$3" 2>&1); fi
  code=$?; sleep 2
  job=no; launchctl print "gui/$U/$L" >/dev/null 2>&1 && job=yes
  echo "PROBE [$1] $3 => exit $code job=$job key=$([ -e key ] && echo yes || echo no) app=$([ -e ran ] && echo yes || echo no) out=$(echo "$out" | tr '\n' ' ')"
  launchctl bootout "gui/$U/$L" >/dev/null 2>&1; rm -f key ran; sleep 1
}
A='(version 1)(allow default)'
for way in "launchctl bootstrap gui/$U job.plist" "launchctl bootstrap gui/$U typed.plist" "launchctl bootstrap user/$U job.plist" "launchctl load job.plist" "launchctl submit -l $L -- /bin/sh -c 'echo made > $D/key; sleep 30'" "perl -e 'alarm 8; exec @ARGV' osascript -e 'tell application \"Finder\" to get name of startup disk'"; do
  try none none "$way"
  try allow-all "$A" "$way"
  try job-creation "$A(deny job-creation)" "$way"
  try appleevent "$A(deny appleevent-send)" "$way"
done
