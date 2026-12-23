#!/bin/bash
export HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_CLEANUP=1
B=$(brew --prefix); echo "brew $B $(uname -m)"; sw_vers
brew install node python@3.13 >/tmp/brew.log 2>&1; tail -3 /tmp/brew.log
real(){ python3 -c 'import os,sys;print(os.path.realpath(sys.argv[1]))' "$1"; }
for p in $B/bin/node $B/bin/python3.13 $B/opt/python@3.13/bin/python3.13 $(ls /Library/Frameworks/Python.framework/Versions/*/bin/python3.?? 2>/dev/null); do
  echo "== $p -> $(real $p)"; otool -hv $(real $p) | tail -2; otool -L $(real $p) | head -40; otool -l $(real $p) | grep -A2 LC_RPATH | grep path; done
N=$(real $B/bin/node); ls -la $(dirname $N)/../lib | head; for l in $(dirname $N)/../lib/libnode*.dylib; do echo "-- $l"; otool -L $l; otool -l $l | grep -A2 LC_RPATH|grep path; done
echo "== prefixes"; for p in $B/bin/python3.13 $(ls /Library/Frameworks/Python.framework/Versions/*/bin/python3.?? 2>/dev/null); do $p -c 'import sys,ssl,os;print(sys.executable,sys.prefix,sys.base_prefix,os.__file__,ssl.get_default_verify_paths(),ssl.OPENSSL_VERSION)'; done
V=$($B/bin/python3.13 -c 'import sys;print(sys.base_prefix)'); ls -la $V $V/Resources $V/lib/python3.13 | head -60; ls -la $V/lib/python3.13/site-packages | head -5
du -sh $V $V/lib/python3.13; find $V/lib/python3.13 -name '*.pyc' | wc -l; find $V/lib/python3.13 | wc -l; find $V/lib/python3.13/ -type l | xargs ls -la | head -20
for l in $V/lib/python3.13/lib-dynload/*.so; do otool -L $l | grep -v "^/" | grep -v "/usr/lib\|/System"; done | sort | uniq -c
otool -L $V/Python; otool -L $V/Resources/Python.app/Contents/MacOS/Python; file $V/Resources/Python.app/Contents/MacOS/Python
echo "== openssl"; ls -la $B/etc/openssl@3 $B/etc/ca-certificates; $B/opt/openssl@3/bin/openssl version -d -e -m; otool -L $B/opt/openssl@3/lib/libssl.3.dylib $B/opt/icu4c*/lib/libicuuc.dylib; grep -v '^#' $B/etc/openssl@3/openssl.cnf | grep -v '^$' | head -20
uv python install 3.13; U=$(uv python find --managed-python 3.13 --no-project); echo "uv $U $(real $U)"; UR=$(dirname $(dirname $(real $U))); ls -la $UR $UR/lib | head -40; otool -L $(real $U); otool -l $(real $U) | grep -A2 LC_RPATH|grep path;  find $UR/lib/python3.13 -name '*.pyc' | wc -l; $U -c 'import json,ssl,asyncio;print(ssl.get_default_verify_paths())'; find $UR/lib/python3.13 -name '*.pyc' | wc -l; ls -la $UR/lib/python3.13/ | grep EXTERN
echo "== sandbox tries"
cat > /tmp/base.sb <<'S'
(version 1)
(allow default)
(deny file-read-data (subpath (param "ETC")))
S
sandbox-exec -DETC=$B/etc -f /tmp/base.sb $B/bin/node -e 'console.log("node ok", process.version)'; echo "node without etc: $?"
sandbox-exec -DETC=$B/etc -f /tmp/base.sb $B/bin/node -e 'require("https").get("https://registry.npmjs.org/left-pad",r=>console.log("https",r.statusCode)).on("error",e=>console.log("https failed",e.code))'; echo $?
sandbox-exec -DETC=$B/etc -f /tmp/base.sb $B/bin/python3.13 -c 'import ssl,urllib.request;print("python ok");print(urllib.request.urlopen("https://pypi.org/simple/six/").status)' 2>&1 | tail -2; echo $?
node -p 'process.config.variables' | grep -i "openssl\|ca_store"
