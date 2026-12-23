#!/usr/bin/env bash
# Run every check a change must pass. It runs on a change before it merges, and GitHub runs it again
# on main after the merge.
# Usage: scripts/check.sh
set -euo pipefail

cd "$(dirname "$0")/.."

step() {
  printf '\n== %s\n' "$1"
}

# Root passes checks that stop anyone else, so tests run by root can miss a hole in the sandbox. A
# cloud machine often works as root: there, Cargo hands each test to a user with no rights.
if [ "$(uname -s)" = Linux ] && [ "$(id -u)" = 0 ]; then
  mkdir -p target/tmp
  chmod 1777 target/tmp
  as_nobody="setpriv --reuid=65534 --regid=65534 --clear-groups"
  if ! $as_nobody test -w "$PWD/target/tmp"; then
    printf 'the tests run as a user with no rights, who cannot reach %s: clone Halter outside /root\n' "$PWD" >&2
    exit 1
  fi

  step "Rust: sandbox tests as root (the sandbox is set up another way for root)"
  cargo test -p halter-harness --locked --test sandbox

  machine="$(uname -m | tr '[:lower:]' '[:upper:]')"
  export "CARGO_TARGET_${machine}_UNKNOWN_LINUX_GNU_RUNNER=$as_nobody"
fi

step "Rust: format"
cargo fmt --all --check

step "Rust: lint"
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings

step "Rust: tests"
cargo test --workspace --locked

step "Rust: crash test (a session stopped at every line of its record, then resumed)"
cargo test -p halter-harness --features crash-points --locked --test command crash

step "Rust: commit and dirty flag in the build"
scripts/check-build-info.sh

step "Python: format, lint, tests"
(
  cd python
  uv sync --locked --quiet
  uv run ruff format --check .
  uv run ruff check .
  # Handing out one test at a time keeps the slow files, which come last, from landing on one worker.
  uv run pytest -q -n auto --maxschedchunk=1
)

step "Experiments: plans and results"
uv run --project python --locked halter-check-experiments experiments

printf '\nAll checks passed.\n'
