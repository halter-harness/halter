#!/usr/bin/env bash
# Check that `halter --version` names the commit it was built from, and that an edit in another
# crate marks the next build dirty. A build script that watched only its own crate would ship an
# old commit with a clean flag, and an experiment would be credited to the wrong code.
# Usage: scripts/check-build-info.sh
set -euo pipefail

cd "$(dirname "$0")/.."
root="$(pwd)"

# Copy the source as it is now, edits included, into a repository of its own with one commit.
# That copy is clean by construction, so the check works on uncommitted changes too.
tree="$(mktemp -d)"
trap 'rm -rf "$tree"' EXIT
git ls-files -z --cached --others --exclude-standard |
  while IFS= read -r -d '' path; do
    # A file deleted but not yet committed is still listed. It is not part of the source now.
    if [ -e "$path" ]; then printf '%s\0' "$path"; fi
  done |
  tar --null -T - -cf - | tar -xmf - -C "$tree"
git -C "$tree" init --quiet
git -C "$tree" add --all
commit_copy() {
  git -C "$tree" -c user.name=check -c user.email=check@example.invalid -c commit.gpgsign=false \
    commit --quiet --all --message "$1"
  git -C "$tree" rev-parse HEAD
}
commit="$(commit_copy "Source under check")"

# A target folder of its own, kept between runs, so the copy's build never replaces the binary
# the tests use and dependencies are compiled only once. Cargo files the build of every copy
# under the same name, so the copy's files are given the time of the copy (tar -m above):
# with their old times kept, Cargo could take the last run's build of an older copy as current.
export CARGO_TARGET_DIR="$root/target/build-info-check"
# Nobody debugs this copy, and without debug information each of its builds is faster.
export CARGO_PROFILE_DEV_DEBUG=0

version_of_copy_build() {
  (cd "$tree" && cargo build --quiet --locked --package halter-harness)
  "$CARGO_TARGET_DIR/debug/halter" --version
}

expect_version() {
  local got="$1" want="$2"
  if [ "$got" != "$want" ]; then
    printf 'build info is wrong\n  got:  %s\n  want: %s\n' "$got" "$want" >&2
    exit 1
  fi
}

version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)"

# Each build runs on its own line, so a failed build stops the script here under `set -e`
# instead of letting an old binary answer.
got="$(version_of_copy_build)"
expect_version "$got" "halter $version (commit $commit)"

echo "// an uncommitted edit" >>"$tree/crates/halter-core/src/lib.rs"
got="$(version_of_copy_build)"
expect_version "$got" "halter $version (commit $commit, dirty)"

# Committing the edit changes no source file, so only the watch on git's own files can notice.
commit="$(commit_copy "Commit the edit")"
got="$(version_of_copy_build)"
expect_version "$got" "halter $version (commit $commit)"

echo "build info: right commit when clean, dirty after an edit in halter-core, clean after its commit"
