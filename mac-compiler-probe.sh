#!/bin/bash
# Which way lets Apple's compilers work while the user's own temporary and cache folders stay closed.
# Usage: mac-compiler-probe.sh <folder for its work>
# It writes only to a new folder in the one it is given and to two new folders named halter-session-probe-<pid>,
# made with mkdir before anything asks for them and removed at the very end.
set -u
T=$(cd "$(/usr/bin/getconf DARWIN_USER_TEMP_DIR)" && pwd -P)
C=$(cd "$(/usr/bin/getconf DARWIN_USER_CACHE_DIR)" && pwd -P)
NAME="halter-session-probe-$$"
WORK=$(mktemp -d "$(cd "$1" && pwd -P)/halter-probe.XXXXXX") || exit 1
mkdir -m 700 "$T/$NAME" "$C/$NAME" "$WORK/tmp" "$WORK/home" || exit 1
TOOLS=$(dirname "$(xcrun --find clang)")
SDK=$(xcrun --show-sdk-path)
TAG="halterprobe$$"

echo "macOS $(sw_vers -productVersion) $(uname -m), $(csrutil status)"
echo "tools $TOOLS"
echo "sdk $SDK"
ls "$TOOLS" | grep -xE 'cc|c\+\+|clang|ld|ar|make|git|swiftc' | tr '\n' ' '; echo
for program in /usr/bin/cc /usr/bin/xcrun "$TOOLS/clang"; do
  codesign -dv "$program" 2>&1 | grep -E 'Identifier=|Platform|flags' | tr '\n' ' '; echo
done

cat > "$WORK/a.c" <<'S'
#include <stdio.h>
int main(void) { puts("ran"); return 0; }
S
cat > "$WORK/m.m" <<'S'
@import Foundation;
int main(void) { NSLog(@"ran"); return 0; }
S
echo 'import Foundation
print("ran")' > "$WORK/s.swift"

rules() { # $1: more rules
  echo "(version 1)(allow default)
(deny file-write* (with message \"$TAG\") (subpath \"$T\") (subpath \"$C\"))
(allow file-write* (subpath \"$T/$NAME\") (subpath \"$C/$NAME\"))
${1:-}"
}
# name, more rules, PATH, compile command, then variables
try() {
  local name=$1 more=$2 path=$3 command=$4; shift 4
  rm -f "$WORK/out"
  local said
  said=$(cd "$WORK" && sandbox-exec -p "$(rules "$more")" /usr/bin/env -i \
    PATH="$path" HOME="$WORK/home" TMPDIR="$WORK/tmp" "$@" /bin/bash -c "$command && ./out" 2>&1)
  echo "== $name: exit $?"
  printf '%s\n' "$said" | sed "s|$HOME|~|g" | head -6
}
PLAIN=/usr/bin:/bin:/usr/sbin:/sbin
DIRECT=$TOOLS:$PLAIN
SUFFIX="DIRHELPER_USER_DIR_SUFFIX=$NAME"
CACHES="CLANG_MODULE_CACHE_PATH=$WORK/home/modules"
COMPILE='cc a.c -o out'
MODULES='cc -fmodules m.m -o out'
SWIFT='swiftc s.swift -o out'
CLOSED="(deny file-read-metadata (literal \"$T\") (literal \"$C\"))"

for kind in "c|$COMPILE" "modules|$MODULES" "swift|$SWIFT"; do
  label=${kind%%|*}; command=${kind#*|}
  try "$label, shim, TMPDIR only" "" "$PLAIN" "$command" A=1
  try "$label, shim, suffix" "" "$PLAIN" "$command" "$SUFFIX"
  try "$label, shim, SDKROOT and no xcrun cache" "" "$PLAIN" "$command" xcrun_nocache=1 "SDKROOT=$SDK" "$CACHES"
  try "$label, shim, folders not to be looked at" "$CLOSED" "$PLAIN" "$command" xcrun_nocache=1 "$CACHES"
  try "$label, direct, TMPDIR only" "" "$DIRECT" "$command" A=1
  try "$label, direct, SDKROOT" "" "$DIRECT" "$command" "SDKROOT=$SDK" "$CACHES"
  try "$label, direct, SDKROOT and suffix" "" "$DIRECT" "$command" "SDKROOT=$SDK" "$SUFFIX"
  try "$label, direct, SDKROOT, folders not to be looked at" "$CLOSED" "$DIRECT" "$command" "SDKROOT=$SDK" "$CACHES"
done

echo "== does the variable get through the shim"
cat > "$WORK/e.c" <<'S'
int x;
S
(cd "$WORK" && env "$SUFFIX" xcrun /usr/bin/env | grep -c DIRHELPER)
(cd "$WORK" && env "$SUFFIX" xcrun /bin/bash -c 'env | grep -c DIRHELPER')

echo "== what was refused"
sleep 2
log show --last 5m --style compact --predicate "eventMessage CONTAINS \"$TAG\"" 2>/dev/null |
  grep -oE '[A-Za-z_-]+\([0-9]+\) deny\([0-9]+\) [a-z*-]+ .*' | sed -E 's/\([0-9]+\)//g; s|/private/var/folders/[^/]+/[^/]+|FOLDERS|' | sort | uniq -c | sort -rn | head -40

echo "== left in the two folders"
(cd "$T/$NAME" && find . | head -20); (cd "$C/$NAME" && find . | head -20)
rm -rf "$T/$NAME" "$C/$NAME" "$WORK"
ls -d "$T/$NAME" "$C/$NAME" "$WORK" 2>/dev/null
echo done
