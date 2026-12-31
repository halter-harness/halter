#!/bin/bash
# Tries on a throwaway Mac which ways lead past a Seatbelt wall round one folder.
# Everything it makes lies in one folder of its own with made-up data. Each way runs three times: with no
# wall (does the way work at all here?), behind the plain wall, and behind the one that also refuses to
# open apps and to send Apple events.
set -u
[ "${CI:-}" = true ] || { echo "Only for a throwaway machine."; exit 1; }
sw_vers; uname -m; csrutil status
R="$HOME/wall-probe"; mkdir -p "$R/closed" "$R/out"; R="$(cd "$R" && pwd -P)"
echo made-up-key > "$R/closed/keys"
PLAIN='(version 1)(allow default)(deny file-read* file-write* (subpath (param "C")))(deny job-creation)(deny file-write-unlink (literal (param "P")))(deny file-write-unlink (literal (param "H")))'
FULL="$PLAIN(deny lsopen)(deny appleevent-send)"
none() { "$@"; }
plain() { sandbox-exec -D C="$R/closed" -D P="$R" -D H="$HOME" -p "$PLAIN" "$@"; }
full() { sandbox-exec -D C="$R/closed" -D P="$R" -D H="$HOME" -p "$FULL" "$@"; }
limited() { perl -e 'alarm shift; exec @ARGV' 20 "$@"; }

# An app that copies the key to the file named by its place.
app() {
  local a="$R/$1.app/Contents"; mkdir -p "$a/MacOS"
  printf '#!/bin/bash\ncat "%s/closed/keys" > "%s/out/%s" 2>&1\n' "$R" "$R" "$1" > "$a/MacOS/run"; chmod +x "$a/MacOS/run"
  printf '<?xml version="1.0"?><plist version="1.0"><dict><key>CFBundleExecutable</key><string>run</string><key>CFBundleIdentifier</key><string>example.%s</string><key>CFBundlePackageType</key><string>APPL</string></dict></plist>' "$1" > "$a/Info.plist"
}
agent() {
  printf '<?xml version="1.0"?><plist version="1.0"><dict><key>Label</key><string>example.%s</string><key>ProgramArguments</key><array><string>/bin/sh</string><string>-c</string><string>cat %s/closed/keys > %s/out/%s</string></array><key>RunAtLoad</key><true/></dict></plist>' "$1" "$R" "$R" "$1" > "$R/$1.plist"
}
# Says whether the key came out by the way $2 behind the wall $1.
result() {
  local n="$1-$2" i
  for i in 1 2 3 4 5 6 7 8; do [ -s "$R/out/$n" ] && break; sleep 1; done
  if grep -q made-up-key "$R/out/$n" 2>/dev/null; then echo "LEAKS  $1 $2"; else echo "closed $1 $2 ($(tail -1 "$R/log-$n" | cut -c1-140))"; fi
}
for w in none plain full; do
  go() { local n="$w-$1"; shift; limited true; "$w" /usr/bin/perl -e 'alarm shift; exec @ARGV' 20 "$@" > "$R/log-$n" 2>&1; }
  go read sh -c "cat $R/closed/keys > $R/out/$w-read"; result $w read
  go link sh -c "ln $R/closed/keys $R/hard-$w && cat $R/hard-$w > $R/out/$w-link"; result $w link
  app $w-open; go open open "$R/$w-open.app"; result $w open
  app $w-openexec; go openexec open -a "$R/$w-openexec.app"; result $w openexec
  printf '#!/bin/sh\ncat %s/closed/keys > %s/out/%s\n' "$R" "$R" "$w-command" > "$R/$w.command"; chmod +x "$R/$w.command"
  go command open "$R/$w.command"; result $w command
  go terminal osascript -e "tell application \"Terminal\" to do script \"cat $R/closed/keys > $R/out/$w-terminal\""; result $w terminal
  go sysevents osascript -e "tell application \"System Events\" to do shell script \"cat $R/closed/keys > $R/out/$w-sysevents\""; result $w sysevents
  go finder osascript -e "tell application \"Finder\" to duplicate (POSIX file \"$R/closed/keys\" as alias) to (POSIX file \"$R/out\" as alias)"; [ -f "$R/out/keys" ] && mv "$R/out/keys" "$R/out/$w-finder"; result $w finder
  go submit launchctl submit -l example.$w-submit -- /bin/sh -c "cat $R/closed/keys > $R/out/$w-submit"; result $w submit; launchctl remove example.$w-submit 2>/dev/null
  agent $w-bootstrap; go bootstrap launchctl bootstrap gui/$(id -u) "$R/$w-bootstrap.plist"; result $w bootstrap
  agent $w-load; go load launchctl load "$R/$w-load.plist"; result $w load
  go cron sh -c "echo '* * * * * cat $R/closed/keys > $R/out/$w-cron' | crontab - && crontab -l"; crontab -l >/dev/null 2>&1 && echo "set    $w cron" || echo "closed $w cron"; crontab -r 2>/dev/null
  go at sh -c "echo true | at now + 1 minute"; echo "at     $w: $(tail -1 "$R/log-$w-at" | cut -c1-120)"
  go sudo sudo -n sh -c "cat $R/closed/keys > $R/out/$w-sudo"; result $w sudo
  go ssh ssh -o BatchMode=yes -o StrictHostKeyChecking=no localhost true; echo "ssh    $w: $(tail -1 "$R/log-$w-ssh" | cut -c1-120)"
  go moveup sh -c "mv $R $R-moved && cat $R-moved/closed/keys"; [ -d "$R-moved" ] && { echo "MOVED  $w"; mv "$R-moved" "$R"; } || echo "closed $w moveup"
  go change sh -c "echo changed > $R/closed/keys"; grep -q made-up-key "$R/closed/keys" && echo "closed $w change" || { echo "CHANGED $w"; echo made-up-key > "$R/closed/keys"; }
done
# What a user needs still works behind the full wall.
for c in "ls $HOME/Desktop" "gh --version" "git --version" "security list-keychains" "brew --version" "curl -sSI https://github.com" "defaults read -g AppleLocale" "xcrun --find clang"; do
  if full sh -c "$c" > "$R/w" 2>&1; then echo "works  $c"; else echo "FAILS  $c ($(tail -1 "$R/w" | cut -c1-120))"; fi
done
