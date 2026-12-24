#!/bin/bash
# Runs the tests of jobs' ports, after a look at what the system says of who listens.
set -u
cargo test -q -p halter-core --lib --all-features -- ports process jobs seatbelt prompt
echo "core: exit $?"
cargo test -p halter-harness --bins --test sandbox --all-features -- ports pause sandbox_members
echo "first: exit $?"
b=$(find target/debug -name 'sandbox-*' -type f -perm +111 | xargs ls -t | head -1)
cd crates/halter
for round in 1 2 3 4 5 6; do "../../$b" ports pause 2>&1 | grep -E 'FAILED|panicked|test result' -A3; done
