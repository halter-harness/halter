#!/bin/bash
cat /etc/hosts; python3 --version; tail --version | head -1; bash --version | head -1; uname -r
sudo apt-get update -q >/dev/null; sudo apt-get install -y -q bubblewrap >/dev/null; sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
cargo test -p halter-harness --test sandbox --all-features --no-run 2>&1 | tail -3
for i in 1 2 3; do ( time python3 -c 'raise OSError(1)' ) 2>&1 | grep -E "real|Error"; ( time python3 -c 'raise OSError(1)' 2>&1 | tail -n 1 ) 2>&1 | grep -E "real|Error"; done
for i in 1 2 3; do cargo test -p halter-harness --test sandbox --all-features zz_ -- --nocapture --test-threads=1 2>&1 | grep -vE "LiveOutput|Compiling" | cut -c1-420; done
for i in $(seq 1 12); do cargo test -p halter-harness --test sandbox --all-features job_tool -- --skip zz_ 2>&1 | grep -E "FAILED|panicked|test result|another_job" -A2; done
