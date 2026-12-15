#!/usr/bin/env bash
# Run every check a change must pass. CI runs this same script, so a pass here is a pass there.
# Usage: scripts/check.sh
set -euo pipefail

cd "$(dirname "$0")/.."

step() {
  printf '\n== %s\n' "$1"
}

step "Rust: format"
cargo fmt --all --check

step "Rust: lint"
cargo clippy --workspace --all-targets --locked -- -D warnings

step "Rust: tests"
cargo test --workspace --locked

step "Rust: commit and dirty flag in the build"
scripts/check-build-info.sh

step "Python: format, lint, tests"
(
  cd python
  uv sync --locked --quiet
  uv run ruff format --check .
  uv run ruff check .
  uv run pytest -q
)

step "Experiments: plans and results"
uv run --project python --locked halter-check-experiments experiments

printf '\nAll checks passed.\n'
