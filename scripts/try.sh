#!/bin/bash
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings || exit 1
cargo test --workspace --locked --no-fail-fast
code=$?
cd crates/halter
b=$(cargo test -p halter-harness --test sandbox --no-run --locked 2>&1 | grep -o "target/[^ )]*sandbox-[0-9a-f]*")
for i in 1 2; do echo "#### again"; "../../$b" || code=1; done
exit $code
