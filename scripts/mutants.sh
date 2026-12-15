#!/usr/bin/env bash
# Break the changed Rust code in small ways, one at a time, and run the tests against each break.
# A break that no test notices is reported as missed: a test is absent or too weak there.
# Usage: scripts/mutants.sh [BASE]
# BASE is the branch the change will merge into. It defaults to origin/main.
# Exit status: 0 when every break was caught, 3 when the script could not run, and otherwise
# whatever cargo-mutants returns, which is 2 when a break was missed.
set -euo pipefail

cd "$(dirname "$0")/.."
base="${1:-origin/main}"

if ! cargo mutants --version >/dev/null 2>&1; then
  echo "cargo-mutants is not installed. Install it with: cargo install cargo-mutants --locked" >&2
  exit 3
fi

untracked="$(git ls-files --others --exclude-standard -- '*.rs')"
if [ -n "$untracked" ]; then
  echo "These new Rust files are not staged, so they would be left out. Run git add on them first:" >&2
  echo "$untracked" >&2
  exit 3
fi

changes="$(mktemp)"
trap 'rm -f "$changes"' EXIT
# Everything this branch changed since it left BASE, committed, staged or only edited.
git diff "$(git merge-base "$base" HEAD)" -- '*.rs' >"$changes"
if [ ! -s "$changes" ]; then
  echo "No Rust code changed against $base, so there is nothing to break."
  exit 0
fi

# All features and the whole workspace's tests, so the command and crash tests run against a
# break in the core too.
cargo mutants --in-diff "$changes" --no-shuffle --all-features --test-workspace=true
