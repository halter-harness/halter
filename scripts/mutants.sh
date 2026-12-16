#!/usr/bin/env bash
# Break the changed code in small ways, one at a time, and run the tests against each break.
# Rust goes through cargo-mutants and Python through Cosmic Ray. A break that no test notices is
# reported as missed: a test is absent or too weak there.
# Usage: scripts/mutants.sh [BASE]
# BASE is the branch the change will merge into. It defaults to origin/main.
# Exit status: the higher of the two halves' statuses. Each half gives 0 when every break was
# caught, 2 when one was missed and 3 when it could not run. Otherwise the Rust half passes on
# cargo-mutants' status, and the Python half gives 4 when the tests fail with nothing broken.
set -euo pipefail

cd "$(dirname "$0")/.."
repo="$(pwd)"
base="${1:-origin/main}"
merge_base="$(git merge-base "$base" HEAD)"

scratch="$(mktemp -d)"
cleanup() {
  if [ -d "$scratch/tree" ]; then
    git worktree remove --force "$scratch/tree"
  fi
  rm -rf "$scratch"
}
trap cleanup EXIT

# Lists the new files under the given patterns that git does not know yet. Both halves diff
# against BASE, and git leaves such files out of a diff.
refuse_untracked() {
  local untracked
  untracked="$(git ls-files --others --exclude-standard -- "$@")"
  if [ -n "$untracked" ]; then
    echo "These new files are not staged, so they would be left out. Run git add on them first:" >&2
    echo "$untracked" >&2
    return 3
  fi
}

rust_half() {
  refuse_untracked '*.rs' || return
  # Everything this branch changed since it left BASE, committed, staged or only edited.
  git diff "$merge_base" -- '*.rs' >"$scratch/rust.diff"
  if [ ! -s "$scratch/rust.diff" ]; then
    echo "No Rust code changed against $base, so there is nothing to break in Rust."
    return 0
  fi
  if ! cargo mutants --version >/dev/null 2>&1; then
    echo "cargo-mutants is not installed. Install it with: cargo install cargo-mutants --locked" >&2
    return 3
  fi
  # All features and the whole workspace's tests, so the command and crash tests run against a
  # break in the core too.
  cargo mutants --in-diff "$scratch/rust.diff" --no-shuffle --all-features --test-workspace=true
}

python_half() {
  refuse_untracked 'python/*.py' || return
  if git diff --quiet "$merge_base" -- 'python/src/*.py'; then
    echo "No Python code changed against $base, so there is nothing to break in Python."
    return 0
  fi

  # Cosmic Ray writes each break into the source file itself. It works in a copy, so a run that
  # is killed part way never leaves a broken file behind. The copy is HEAD plus every change
  # not yet committed, the way the Rust half sees the tree.
  git worktree add --quiet --detach "$scratch/tree" HEAD
  git diff --binary HEAD >"$scratch/uncommitted.diff"
  if [ -s "$scratch/uncommitted.diff" ]; then
    git -C "$scratch/tree" apply "$scratch/uncommitted.diff"
  fi

  # The git filter skips every break outside the lines changed since the merge base. The
  # merge base, not BASE, so that lines main changed since this branch left it are not counted.
  cat >"$scratch/cosmic-ray.toml" <<EOF
[cosmic-ray]
module-path = "src/halter_harness"
timeout = 30.0
excluded-modules = []
test-command = "python -m pytest -x -q -p no:cacheprovider"

[cosmic-ray.distributor]
name = "local"

[cosmic-ray.filters.git-filter]
branch = "$merge_base"
EOF

  (
    cd "$scratch/tree/python"
    uv sync --locked --quiet --group mutation
    session="$scratch/session.sqlite"
    uv run --no-sync cosmic-ray init "$scratch/cosmic-ray.toml" "$session"
    uv run --no-sync cr-filter-git --config "$scratch/cosmic-ray.toml" "$session"
    # With every test failing, every break would look caught.
    if ! uv run --no-sync cosmic-ray baseline "$scratch/cosmic-ray.toml"; then
      echo "The Python tests fail with nothing broken, so no break can be judged." >&2
      exit 4
    fi
    uv run --no-sync cosmic-ray exec "$scratch/cosmic-ray.toml" "$session"
    # Shows each missed break with its diff. Its totals also count the skipped breaks, so the
    # line after it gives the counts for the changed lines alone, and the status.
    uv run --no-sync cr-report --surviving-only --show-diff "$session"
    uv run --no-sync cosmic-ray dump "$session" |
      uv run --no-sync python "$repo/scripts/count_python_breaks.py"
  )
}

# Each half runs in a subshell of its own with -e on. Called from an `||` list, bash would switch
# -e off inside the half, and a failed step would go unnoticed.
set +e
(
  set -e
  rust_half
)
status=$?
(
  set -e
  python_half
)
python_status=$?
set -e
if [ "$python_status" -gt "$status" ]; then
  status=$python_status
fi
exit "$status"
