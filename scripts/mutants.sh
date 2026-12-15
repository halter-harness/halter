#!/usr/bin/env bash
# Break the changed Rust code in small ways, one at a time, and run the tests against each break.
# A break that no test notices is reported as missed: a test is absent or too weak there.
# Usage: scripts/mutants.sh [BASE]
# BASE is the branch the change will merge into. It defaults to origin/main.
set -euo pipefail

cd "$(dirname "$0")/.."
base="${1:-origin/main}"

if ! cargo mutants --version >/dev/null 2>&1; then
  echo "cargo-mutants is not installed. Install it with: cargo install cargo-mutants --locked" >&2
  exit 2
fi

changes="$(mktemp)"
trap 'rm -f "$changes"' EXIT
# Everything this branch changed since it left BASE, committed or not.
git diff "$(git merge-base "$base" HEAD)" -- '*.rs' >"$changes"
if [ ! -s "$changes" ]; then
  echo "No Rust code changed against $base, so there is nothing to break."
  exit 0
fi

cargo mutants --in-diff "$changes" --no-shuffle
