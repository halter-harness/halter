#!/bin/bash
# Why clang can't make its temporary file under the rules of a Halter session, though TMPDIR names a
# folder it may write. It writes only to a new folder inside the one given, removed at the end. It does not set
# DIRHELPER_USER_DIR_SUFFIX and makes nothing in the user's own two folders.
set -u
WORK=$(mktemp -d "$(cd "${1:?a folder to work in}" && pwd -P)/halter-probe.XXXXXX") || exit 1
mkdir "$WORK/tmp" "$WORK/home" "$WORK/home/modules"
export TMPDIR="$WORK/tmp" CLANG_MODULE_CACHE_PATH="$WORK/home/modules"
TOOLS=$(dirname "$(xcrun --find clang)")
SDK=$(xcrun --show-sdk-path)
echo "macOS $(sw_vers -productVersion) $(uname -m)"
"$TOOLS/clang" --version | head -1
codesign -dv "$TOOLS/clang" 2>&1 | grep -E 'flags|Platform'

cat > "$WORK/a.c" <<'S'
#include <stdio.h>
int main(void) { puts("ran"); return 0; }
S
echo '@import Foundation;
int main(void) { NSLog(@"ran"); return 0; }' > "$WORK/m.m"
echo 'import Foundation
print("ran")' > "$WORK/s.swift"

# Says each file that a program was refused, by standing in front of the calls that open one.
cat > "$WORK/told.c" <<'S'
#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
static void told(const char *what, const char *path) {
  int kept = errno;
  if (kept == EPERM || kept == EACCES) dprintf(2, "REFUSED %s %s: %s\n", what, path, strerror(kept));
  errno = kept;
}
static int my_open(const char *path, int flags, ...) {
  va_list more; va_start(more, flags); int mode = va_arg(more, int); va_end(more);
  int fd = open(path, flags, mode);
  if (fd < 0) told("open", path);
  return fd;
}
static int my_openat(int at, const char *path, int flags, ...) {
  va_list more; va_start(more, flags); int mode = va_arg(more, int); va_end(more);
  int fd = openat(at, path, flags, mode);
  if (fd < 0) told("openat", path);
  return fd;
}
static int my_mkdir(const char *path, mode_t mode) {
  int done = mkdir(path, mode); if (done < 0) told("mkdir", path); return done;
}
static int my_rename(const char *from, const char *to) {
  int done = rename(from, to); if (done < 0) told("rename", to); return done;
}
static size_t my_confstr(int name, char *to, size_t size) {
  size_t length = confstr(name, to, size);
  dprintf(2, "ASKED confstr %d: %s\n", name, size && length ? to : "nothing");
  return length;
}
#define STAND_IN(mine, theirs) \
  __attribute__((used, section("__DATA,__interpose"))) static const void *const p_##theirs[] = {(const void *)mine, (const void *)theirs};
STAND_IN(my_open, open) STAND_IN(my_openat, openat) STAND_IN(my_mkdir, mkdir)
STAND_IN(my_rename, rename) STAND_IN(my_confstr, confstr)
S
xcrun clang -dynamiclib "$WORK/told.c" -o "$WORK/told.dylib" || echo "no stand-in library"
# A program of our own that makes a file in TMPDIR the plain way.
cat > "$WORK/plain.c" <<'S'
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>
int main(void) { char p[1024]; snprintf(p, sizeof p, "%s/a-XXXXXX", getenv("TMPDIR"));
  int fd = mkstemp(p); if (fd < 0) perror(p); else { puts("made a file"); unlink(p); } return fd < 0; }
S
xcrun clang "$WORK/plain.c" -o "$WORK/plain"

IFS= read -r -d '' BASE <<'RULES'
(version 1)
(deny default)
(allow process-fork)
(allow signal (target same-sandbox))
(deny process-info*)
(allow process-info* (target same-sandbox))
(allow file-write-data (require-all (path "/dev/null") (vnode-type CHARACTER-DEVICE)))
(allow file-write-data
  (literal "/dev/stdout")
  (literal "/dev/stderr")
  (regex #"^/dev/fd/[0-9]+$"))
(allow sysctl-read
  (sysctl-name-prefix "hw.")
  (sysctl-name "machdep.cpu.brand_string")
  (sysctl-name "kern.argmax")
  (sysctl-name "kern.hostname")
  (sysctl-name "kern.maxfilesperproc")
  (sysctl-name "kern.maxproc")
  (sysctl-name "kern.osproductversion")
  (sysctl-name "kern.osrelease")
  (sysctl-name "kern.ostype")
  (sysctl-name "kern.osvariant_status")
  (sysctl-name "kern.osversion")
  (sysctl-name "kern.secure_kernel")
  (sysctl-name "kern.sysv.semmns")
  (sysctl-name "kern.usrstack64")
  (sysctl-name "kern.version")
  (sysctl-name "sysctl.proc_cputype")
  (sysctl-name "vm.loadavg")
  (sysctl-name-prefix "kern.proc.pgrp.")
  (sysctl-name-prefix "kern.proc.pid."))
(allow sysctl-write (sysctl-name "kern.grade_cputype"))
(allow mach-lookup
  (global-name "com.apple.system.opendirectoryd.libinfo")
  (global-name "com.apple.bsd.dirhelper"))
(allow ipc-posix-sem)
RULES
PLAIN=/usr/bin:/bin:/usr/sbin:/sbin
try() { # name, more rules, command, variables
  local name=$1 more=$2 command=$3; shift 3
  rm -f "$WORK/out"
  local said status
  said=$(cd "$WORK" && sandbox-exec -p "$BASE
(allow process-exec)(allow file-read*)
(allow file-write* (subpath \"$WORK\"))
$more" /usr/bin/env -i PATH="$PLAIN" HOME="$WORK/home" TMPDIR="$WORK/tmp" "$@" /bin/bash -c "$command" 2>&1)
  status=$?
  echo "== $name: exit $status"
  printf '%s\n' "$said" | sed "s|$HOME|~|g; s|/var/folders/[^/]*/[^/]*|/var/folders/USER|g" | sort -u | head -${SHOW:-5}
}
S1="SDKROOT=$SDK"; S2="CLANG_MODULE_CACHE_PATH=$WORK/home/modules"
C="'$TOOLS/clang' a.c -o out && ./out"
try "plain mkstemp" "" ./plain
try "shim, TMPDIR" "" "cc a.c -o out && ./out"
try "direct, SDKROOT" "" "$C" "$S1"
try "direct, SDKROOT, module cache" "" "$C" "$S1" "$S2"
try "direct, compile only" "" "'$TOOLS/clang' -c a.c -o a.o" "$S1"
try "direct, link only" "" "'$TOOLS/clang' a.o -o out && ./out" "$S1"
SHOW=25 try "direct, with every refusal told" "" "DYLD_INSERT_LIBRARIES=$WORK/told.dylib $C" "$S1"
for more in 'sysctl-read' 'mach-lookup' 'process-info*' 'file-ioctl' 'system*' 'ipc*' 'user-preference*' 'iokit*' 'file*' 'mach*' 'process*' 'signal' 'job-creation' 'network*'; do
  SHOW=2 try "direct, also allowed $more" "(allow $more)" "$C" "$S1"
done
try "modules, direct, module cache" "" "'$TOOLS/clang' -fmodules m.m -o out && ./out" "$S1" "$S2"
try "swift, direct, module cache" "" "PATH='$TOOLS':\$PATH swiftc s.swift -o out && ./out" "$S1" "$S2"
SHOW=25 try "swift, direct, every refusal told" "" "DYLD_INSERT_LIBRARIES=$WORK/told.dylib '$TOOLS/swiftc' s.swift -o out && ./out" "$S1" "$S2"
rm -rf "$WORK"
echo done
