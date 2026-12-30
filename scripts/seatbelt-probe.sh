#!/bin/bash
# Tries what a command can do under two Seatbelt profiles on a throwaway Mac. All values are made up.
sw_vers; uname -m; cc --version | head -1
W=$(mktemp -d /tmp/probe.XXXX); W=$(cd "$W" && pwd -P); mkdir -p "$W/work" "$W/tmp" ~/.halter-probe
echo made-up-key > ~/.halter-probe/keys.json; echo 'when_asked = "ask"' > ~/.halter-probe/policy.toml
UT=$(getconf DARWIN_USER_TEMP_DIR); UT=$(cd "$UT" && pwd -P); UC=$(getconf DARWIN_USER_CACHE_DIR); UC=$(cd "$UC" && pwd -P)
TAG="halter-probe-$$"
BASE=$(python3 - "$1" <<'PY'
import re,sys
t=open(sys.argv[1]).read()
print(re.search(r'const BASE_RULES: &str = r#"(.*?)"#;',t,re.S).group(1))
PY
)
BASE=${BASE/(deny default)/(deny default (with message \"$TAG\"))}
inner() { # inner <extra rule> cmd...
  local extra=$1; shift
  (cd "$W/work" && env -i PATH="$PATH" HOME="$HOME" TMPDIR="$W/tmp" $EXTRA_ENV sandbox-exec -p "$BASE
(allow process-exec)(allow file-read*)
(allow file-write* (subpath \"$W/work\")(subpath \"$W/tmp\"))
(deny file-read* file-write* (subpath \"$HOME/.halter-probe\"))
$extra" "$@"); }
say(){ echo; echo "=== $1"; }
run(){ "$@" 2>&1 | tail -${LINES_SHOWN:-4}; echo "exit ${PIPESTATUS[0]}"; }
printf 'int main(){return 0;}\n' > "$W/work/a.c"; printf 'print("hi")\n' > "$W/work/a.swift"
S=halter-probe-suffix
say "1 inner wall today: cc compile and link";           EXTRA_ENV= run inner "" cc a.c -o a1
say "1 inner wall today: swiftc";                        EXTRA_ENV= run inner "" swiftc a.swift -o s1
mkdir -p "$UT/$S" "$UC/$S"
OPEN="(allow file-write* (subpath \"$UT/$S\")(subpath \"$UC/$S\"))"
say "2 private temp folder: cc compile and link";        EXTRA_ENV="DIRHELPER_USER_DIR_SUFFIX=$S" run inner "$OPEN" cc a.c -o a2
say "2 private temp folder: swiftc";                     EXTRA_ENV="DIRHELPER_USER_DIR_SUFFIX=$S" run inner "$OPEN" swiftc a.swift -o s2
say "2 private temp folder: swiftc with module cache";   EXTRA_ENV="DIRHELPER_USER_DIR_SUFFIX=$S" run inner "$OPEN" swiftc -module-cache-path "$W/tmp/mc" a.swift -o s3
say "2 private temp folder: mktemp";                     EXTRA_ENV="DIRHELPER_USER_DIR_SUFFIX=$S" run inner "$OPEN" mktemp
say "2 write beside it, in the shared temp folder";      EXTRA_ENV="DIRHELPER_USER_DIR_SUFFIX=$S" run inner "$OPEN" touch "$UT/other"
say "3 what was blocked: provoke";  EXTRA_ENV= run inner "" sh -c 'echo x > ~/Desktop/probe-report.txt'; sleep 3
say "3 what was blocked: system log by tag"
run /usr/bin/log show --last 2m --style compact --predicate "eventMessage CONTAINS \"$TAG\""
OUTER="(version 1)(allow default)(deny file-read* file-write* (subpath \"$HOME/.halter-probe\"))"
out(){ (cd "$W/work" && sandbox-exec -p "$OUTER" "$@"); }
K="$HOME/.halter-probe/keys.json"
say "4 thin wall: read keys";      run out cat "$K"
say "4 thin wall: change policy";  run out sh -c 'echo x >> ~/.halter-probe/policy.toml'
say "4 thin wall: write Desktop";  run out sh -c 'echo ok > ~/Desktop/p.txt && cat ~/Desktop/p.txt'
say "4 thin wall: move the folder away";  run out mv "$HOME/.halter-probe" "$HOME/.halter-moved"; ls -d ~/.halter-*
say "4 thin wall: gh runs";        run out gh --version
say "4 thin wall: sudo";           run out sudo -n id -u
say "4 thin wall: a sandbox inside it"; run out sandbox-exec -p '(version 1)(allow default)' echo nested-ok
say "4 thin wall: keychain made and read"; run out sh -c "security create-keychain -p x $W/work/k.keychain && security add-generic-password -a a -s s -w made-up $W/work/k.keychain && security find-generic-password -s s -w $W/work/k.keychain"
say "5 thin wall: brew install a bottle"; export HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1; LINES_SHOWN=8 run out brew install --formula hello
hello | head -1
say "5 thin wall: brew install from source"; brew uninstall hello >/dev/null 2>&1; LINES_SHOWN=12 run out brew install --formula --build-from-source hello
say "5 no wall: brew install from source"; brew uninstall hello >/dev/null 2>&1; LINES_SHOWN=5 run brew install --formula --build-from-source hello
say "5 inner wall: brew install"; brew uninstall hello >/dev/null 2>&1; EXTRA_ENV="HOMEBREW_NO_AUTO_UPDATE=1" LINES_SHOWN=6 run inner "(allow network*)(allow mach-lookup)" brew install --formula hello
say "6 around the thin wall: launchctl submit"; rm -f "$W/work/leak"; run out launchctl submit -l halter.probe.leak -- /bin/sh -c "cat $K > $W/work/leak"; sleep 3; echo "leaked: $(cat "$W/work/leak" 2>/dev/null || echo nothing)"; launchctl remove halter.probe.leak 2>/dev/null
say "6 around the thin wall: crontab"; run out sh -c 'echo "0 0 1 1 * true" | crontab -'; crontab -l 2>&1 | head -2; crontab -r 2>/dev/null
say "6 around it with launchd's job service closed"
OUTER="$OUTER(deny job-creation)"; rm -f "$W/work/leak"; run out launchctl submit -l halter.probe.leak2 -- /bin/sh -c "cat $K > $W/work/leak"; sleep 3; echo "leaked: $(cat "$W/work/leak" 2>/dev/null || echo nothing)"; launchctl remove halter.probe.leak2 2>/dev/null
rm -rf "$UT/$S" "$UC/$S" ~/.halter-probe ~/.halter-moved; true
