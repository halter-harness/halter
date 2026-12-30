#!/bin/bash
# Builds a crate full of C files offline inside the inner profile, with and without the private temp folder.
W=$(cd "$(mktemp -d /tmp/crate.XXXX)" && pwd -P); mkdir -p "$W/work/src" "$W/tmp"; cd "$W/work" || exit 1
printf '[package]\nname="p"\nversion="0.1.0"\nedition="2021"\n[dependencies]\naws-lc-sys="0.32"\n[workspace]\n' > Cargo.toml; echo 'fn main(){}' > src/main.rs
export CARGO_HOME="$W/work/cargo"; cargo fetch 2>&1 | tail -1
BASE=$(python3 -c "import re,sys;print(re.search(r'const BASE_RULES: &str = r#\"(.*?)\"#;',open(sys.argv[1]).read(),re.S).group(1))" "$OLDPWD/$1")
UT=$(cd "$(getconf DARWIN_USER_TEMP_DIR)" && pwd -P); UC=$(cd "$(getconf DARWIN_USER_CACHE_DIR)" && pwd -P); S=halter-crate; mkdir -p "$UT/$S" "$UC/$S"
P="$BASE(allow process-exec)(allow file-read*)(allow file-write* (subpath \"$W\"))"
for way in today private; do
  rm -rf target; extra=; suffix=
  [ $way = private ] && extra="(allow file-write* (subpath \"$UT/$S\")(subpath \"$UC/$S\"))" && suffix="DIRHELPER_USER_DIR_SUFFIX=$S"
  echo "=== $way"; env TMPDIR="$W/tmp" $suffix sandbox-exec -p "$P$extra" cargo build --offline > log 2>&1; echo "exit $?"
  grep -c "unable to make temporary file" log; tail -3 log | cut -c1-300
done; rm -rf "$UT/$S" "$UC/$S"
