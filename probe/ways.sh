#!/bin/bash
# Times the page test with nine files and with two, alone and beside its neighbours.
cargo test -q -p halter-harness --test sandbox --no-run || exit 1
T=$PWD/$(ls -t target/debug/build/halter-harness/*/out/sandbox-* | grep -v '\.d$' | head -1)
cd crates/halter
for t in limit_together_with_two "limit_together --skip with_two"; do
  for i in 1 2 3 4 5; do echo "alone: $t"; "$T" show::the_files_of_a_page_have_a_$t | grep "test result\|panicked\|nothing"; done
done
for i in 1 2 3 4 5 6 7 8; do
  echo "beside others $i"; "$T" show:: side_by_side:: session_changes:: 2>&1 | grep "FAILED\|test result\|panicked"
done
exit 0
