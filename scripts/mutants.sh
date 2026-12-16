#!/usr/bin/env bash
# Break the changed code in small ways, one at a time, and run the tests against each break.
# Rust goes through cargo-mutants and Python through Cosmic Ray. A break that no test notices is
# reported as missed: a test is absent or too weak there. A break that makes the tests run past
# their time limit counts as caught, in both halves.
# Usage: scripts/mutants.sh [BASE]
# BASE is the branch the change will merge into. It defaults to origin/main.
# Exit status: 0 when every break was caught, 2 when a break was missed in either half, and 3
# when a half could not run, as when its tests fail with nothing broken. A missed break wins
# over a half that could not run, so it always shows.
set -euo pipefail

cd "$(dirname "$0")/.."
repo="$(pwd)"
base="${1:-origin/main}"
merge_base="$(git merge-base "$base" HEAD)"

# Both halves read file names and line numbers from `git diff`: cargo-mutants from a diff file,
# Cosmic Ray's filter from a call of its own. These settings change how names are printed, and
# a name neither tool can read makes every break look unchanged, so it is skipped.
export GIT_CONFIG_COUNT=5
export GIT_CONFIG_KEY_0=diff.noprefix GIT_CONFIG_VALUE_0=false
export GIT_CONFIG_KEY_1=diff.mnemonicPrefix GIT_CONFIG_VALUE_1=false
export GIT_CONFIG_KEY_2=diff.srcPrefix GIT_CONFIG_VALUE_2=a/
export GIT_CONFIG_KEY_3=diff.dstPrefix GIT_CONFIG_VALUE_3=b/
export GIT_CONFIG_KEY_4=color.diff GIT_CONFIG_VALUE_4=false

scratch="$(mktemp -d)"
cleanup() {
  if [ -d "$scratch/tree" ]; then
    git -C "$repo" worktree remove --force "$scratch/tree"
  fi
  rm -rf "$scratch"
}
trap cleanup EXIT

# Lists the new files under the given patterns that git does not know yet. Both halves diff
# against BASE, and git leaves such files out of a diff.
refuse_untracked() {
  local untracked
  untracked="$(git ls-files --others --exclude-standard -- "$@")" || return
  if [ -n "$untracked" ]; then
    echo "These new files are not staged, so they would be left out. Run git add on them first:" >&2
    echo "$untracked" >&2
    return 1
  fi
}

# Each half returns 0, 2 or 3, as in the exit status above. A half is called from an `||` list,
# where bash ignores -e, so every step that can fail says what its failure means.
rust_half() {
  refuse_untracked '*.rs' || return 3
  # Everything this branch changed since it left BASE, committed, staged or only edited.
  git diff "$merge_base" -- '*.rs' >"$scratch/rust.diff" || return 3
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
  local status=0
  cargo mutants --in-diff "$scratch/rust.diff" --no-shuffle --all-features --test-workspace=true ||
    status=$?
  # cargo-mutants gives 2 for a missed break, and 3 when breaks timed out and none was missed.
  # Anything else, such as 4 for tests that fail with nothing broken, means it judged nothing.
  case "$status" in
    0 | 3) return 0 ;;
    2) return 2 ;;
    *) return 3 ;;
  esac
}

python_half() {
  refuse_untracked 'python/*.py' || return 3
  if git diff --quiet "$merge_base" -- 'python/src/*.py'; then
    echo "No Python code changed against $base, so there is nothing to break in Python."
    return 0
  fi

  # Cosmic Ray writes each break into the source file itself. It works in a copy, so a run that
  # is killed part way never leaves a broken file behind. The copy is HEAD plus every change
  # not yet committed, the way the Rust half sees the tree. --index puts a new file in the
  # copy's index too, since the filter's diff leaves out a file git does not know.
  git worktree add --quiet --detach "$scratch/tree" HEAD || return 3
  git diff --binary HEAD >"$scratch/uncommitted.diff" || return 3
  if [ -s "$scratch/uncommitted.diff" ]; then
    git -C "$scratch/tree" apply --index "$scratch/uncommitted.diff" || return 3
  fi

  # The caller runs this half in a subshell, so the change of folder ends with it.
  cd "$scratch/tree/python" || return 3
  uv sync --locked --quiet --group mutation || return 3

  # With every test failing, every break would look caught. The same run times the suite: a
  # break whose tests run past the limit counts as caught, which is right for a break that loops
  # forever, so the limit sits well above a normal run on a busy machine.
  local started finished timeout
  started=$(date +%s)
  if ! uv run --no-sync python -m pytest -x -q -p no:cacheprovider >/dev/null; then
    echo "The Python tests fail with nothing broken, so no break can be judged." >&2
    return 3
  fi
  finished=$(date +%s)
  timeout=$(( (finished - started) * 4 ))
  if [ "$timeout" -lt 120 ]; then
    timeout=120
  fi

  # The git filter skips every break outside the lines changed since the merge base. The
  # merge base, not BASE, so that lines main changed since this branch left it are not counted.
  local config="$scratch/cosmic-ray.toml" session="$scratch/session.sqlite"
  printf '%s\n' \
    '[cosmic-ray]' \
    'module-path = "src/halter_harness"' \
    "timeout = $timeout.0" \
    'excluded-modules = []' \
    'test-command = "python -m pytest -x -q -p no:cacheprovider"' \
    '' \
    '[cosmic-ray.distributor]' \
    'name = "local"' \
    '' \
    '[cosmic-ray.filters.git-filter]' \
    "branch = \"$merge_base\"" >"$config" || return 3

  uv run --no-sync cosmic-ray init "$config" "$session" || return 3
  uv run --no-sync cr-filter-git --config "$config" "$session" || return 3
  uv run --no-sync cosmic-ray exec "$config" "$session" || return 3
  # Shows each missed break with its diff. Its totals also count the skipped breaks, so the
  # line after it gives the counts for the changed lines alone.
  uv run --no-sync cr-report --surviving-only --show-diff "$session" || return 3
  local status=0
  uv run --no-sync cosmic-ray dump "$session" |
    uv run --no-sync python "$repo/scripts/count_python_breaks.py" || status=$?
  case "$status" in
    0 | 2) return "$status" ;;
    *) return 3 ;;
  esac
}

rust_status=0
rust_half || rust_status=$?
python_status=0
(python_half) || python_status=$?
if [ "$rust_status" -eq 2 ] || [ "$python_status" -eq 2 ]; then
  exit 2
fi
if [ "$rust_status" -eq 3 ] || [ "$python_status" -eq 3 ]; then
  exit 3
fi
exit 0
