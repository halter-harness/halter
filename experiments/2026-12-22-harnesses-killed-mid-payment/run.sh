#!/usr/bin/env bash
# Installs the harnesses at their pinned versions, builds this commit's Halter and kills each one in
# the middle of a payment, on a rented Linux server and never on a machine that holds anything else:
# the harnesses run whatever their model writes, with their permission checks off.
# Usage: run.sh OUT_FOLDER ROUNDS. One round is one session of each harness, and 30 are all of them.
# Needs ANTHROPIC_API_KEY and OPENAI_API_KEY, and node, cargo, uv, git and bubblewrap installed.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
mkdir -p "$1"
out=$(cd "$1" && pwd)
rounds=$2

if [ -n "$(git -C "$repo" status --porcelain)" ]; then
  echo "$repo has changes of its own; the build has to be a commit" >&2
  exit 2
fi
mkdir -p "$out/harnesses"
cp "$here/package.json" "$here/package-lock.json" "$out/harnesses/"
# The packages' install scripts and the builds have no use for the keys.
env -u ANTHROPIC_API_KEY -u OPENAI_API_KEY npm ci --silent --prefix "$out/harnesses"
env -u ANTHROPIC_API_KEY -u OPENAI_API_KEY cargo build --release --locked --manifest-path "$repo/Cargo.toml" -p halter-harness
env -u ANTHROPIC_API_KEY -u OPENAI_API_KEY uv sync --quiet --locked --project "$repo/python"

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
uv run --locked halter-kill-harnesses --settings "$here/harnesses.toml" \
  --out "$out/rounds-$rounds" --rounds "$rounds" --cap-usd 10 --earlier "${earlier[@]}" | tee "$out/rounds-$rounds.log"
