#!/bin/bash
# Run the sessions of the reviewer's tests many times on a busy Mac and tell which events are slow.
set -u
bin=$(cargo test --locked -p halter-harness --test sandbox --no-run 2>&1 | sed -n 's/.*(\(.*\))/\1/p' | tail -1)
case $bin in /*) ;; *) bin="$PWD/$bin";; esac
ls -l "$bin"; cd crates/halter; mkdir -p /tmp/o
export CARGO_MANIFEST_DIR=$PWD
# One lane keeps the machine as busy as the whole suite does.
( for i in 1 2 3; do "$bin" >/tmp/o/all.$i 2>&1; done ) &
for l in 1 2; do ( for i in $(seq 1 60); do "$bin" a_host_that_a_job_was_refused --nocapture --test-threads 2 > /tmp/o/$l.$i 2>&1; done ) & done
wait
grep -h "test result" /tmp/o/* | cut -c1-60 | sort | uniq -c
grep -h "FAILED" /tmp/o/* | sort | uniq -c
grep -h "^SLOW" /tmp/o/* | cut -c1-420 | head -30
f=$(grep -l HUNG /tmp/o/* | head -1); [ -n "$f" ] && cut -c1-400 "$f" | tail -40
true
