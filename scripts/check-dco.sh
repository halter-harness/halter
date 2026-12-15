#!/usr/bin/env bash
# Fail if any commit in BASE..HEAD lacks a DCO sign-off from its own author.
# Usage: scripts/check-dco.sh BASE HEAD
set -euo pipefail

base="$1"
head="$2"
missing=0

for commit in $(git rev-list --no-merges "$base..$head"); do
  author="$(git log -1 --format='%an <%ae>' "$commit")"
  # The sign-off must name the commit's author: someone else's sign-off does not certify this work.
  if ! git log -1 --format='%(trailers:key=Signed-off-by,valueonly)' "$commit" | grep -qxF "$author"; then
    echo "::error::$(git log -1 --format='%h %s' "$commit") has no 'Signed-off-by: $author' line."
    missing=1
  fi
done

if [ "$missing" -ne 0 ]; then
  echo "Sign off each commit with 'git commit -s'. To fix existing commits: git rebase --signoff $base"
  exit 1
fi
echo "Every commit is signed off by its author."
