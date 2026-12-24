#!/bin/bash
# Runs the tests of jobs' ports, after a look at what the system says of who listens.
set -u
python3 -c "import socket,time; s=socket.create_server(('127.0.0.1',45173)); time.sleep(600)" &
sudo -n python3 -c "import socket,time; s=socket.create_server(('::1',45173),family=socket.AF_INET6); time.sleep(600)" &
sleep 2
echo "--- netstat"; time /usr/sbin/netstat -anW -p tcp | grep -E 'Proto|45173'
echo "--- lsof"; time /usr/sbin/lsof -nPwb -sTCP:LISTEN -Fpdn -iTCP:45173,45174
echo "--- end"
cargo test -q -p halter-core --lib --all-features -- ports process jobs seatbelt prompt
echo "core: exit $?"
cargo test -p halter-harness --bins --test sandbox --all-features -- ports pause sandbox_members
echo "first: exit $?"
b=$(find target/debug -name 'sandbox-*' -type f -perm +111 | xargs ls -t | head -1)
cd crates/halter
for round in 1 2 3 4 5; do "../../$b" ports 2>&1 | grep -E 'FAILED|panicked|test result' -A3; done
