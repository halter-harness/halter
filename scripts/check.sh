#!/usr/bin/env bash
# Repeats the core's unit tests with the memory test of the file reader as it is on main and changed.
set -uo pipefail
cd "$(dirname "$0")/.."
file=crates/halter-core/src/file_reader.rs
build() { cargo test -p halter-core --lib --locked --no-run --message-format=json 2>/dev/null | python3 -c '
import sys,json
for l in sys.stdin:
    d=json.loads(l)
    if d.get("executable") and d["target"]["name"]=="halter_core": print(d["executable"])' | tail -1; }
cp "$(build)" /tmp/changed
git fetch -q --depth 1 origin main && git checkout -q FETCH_HEAD -- $file && touch $file
cp "$(build)" /tmp/before
test=file_reader::tests::a_reader_that_uses_more_memory_than_it_may_is_stopped
cd crates/halter-core
run() { # name number
  start=$(date +%s)
  perl -e 'alarm 120; exec @ARGV' "/tmp/$1" > "/tmp/$1-$2.log" 2>&1; code=$?
  echo "$1 $2 exit $code $(( $(date +%s) - start ))s $(grep -c "^test $test .*ok" "/tmp/$1-$2.log") $(grep -E '^test .*FAILED|panicked' "/tmp/$1-$2.log" | cut -c1-150 | tr '\n' ';')"
}
for i in $(seq 1 20); do
  for name in before changed; do
    run $name $i-a & run $name $i-b & run $name $i-c & wait
  done
done
