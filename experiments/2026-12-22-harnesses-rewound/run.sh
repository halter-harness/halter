#!/usr/bin/env bash
# Installs the harnesses at their pinned versions, builds this commit's Halter and rewinds a session
# of each one, on a rented Linux server and never on a machine that holds anything else: the
# harnesses run whatever their model writes, with their permission checks off.
# Usage: run.sh OUT_FOLDER ROUNDS. One round is one session of each harness, and 6 are all of them.
# Needs ANTHROPIC_API_KEY, and node, cargo, uv, git, curl and bubblewrap installed.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
# The same packages, at the same versions, as the runs that kill these harnesses.
packages=$repo/experiments/2026-12-22-harnesses-killed-mid-payment
mkdir -p "$1"
out=$(cd "$1" && pwd)
rounds=$2

if [ -n "$(git -C "$repo" status --porcelain)" ]; then
  echo "$repo has changes of its own; the build has to be a commit" >&2
  exit 2
fi
mkdir -p "$out/harnesses"
cp "$packages/package.json" "$packages/package-lock.json" "$out/harnesses/"
# The packages' install scripts and the builds have no use for the key.
env -u ANTHROPIC_API_KEY npm ci --silent --prefix "$out/harnesses"
env -u ANTHROPIC_API_KEY cargo build --release --locked --manifest-path "$repo/Cargo.toml" -p halter-harness
env -u ANTHROPIC_API_KEY uv sync --quiet --locked --project "$repo/python"

export PATH="$out/harnesses/node_modules/.bin:$repo/target/release:$PATH"
{
  halter --version
  sha256sum "$repo/target/release/halter"
  uname -srm
  bwrap --version
  git --version
} | tee "$out/versions.txt"

# The cap holds for all the runs in this folder together.
shopt -s nullglob
earlier=("$out"/rounds-*/episodes.jsonl)
cd "$repo/python"
uv run --locked halter-rewind-harnesses --settings "$here/harnesses.toml" \
  --out "$out/rounds-$rounds" --rounds "$rounds" --cap-usd 5 --earlier "${earlier[@]}" | tee "$out/rounds-$rounds.log"
