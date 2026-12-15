#!/usr/bin/env bash
# Fail if any commit in BASE..HEAD lacks a DCO sign-off from its own author.
# Usage: scripts/check-dco.sh BASE HEAD [--signed-at-merge EMAIL]
#
# With --signed-at-merge, a commit whose author has that email address may be unsigned. Claude
# writes commits under that address and cannot certify them, so the person who merges the pull
# request signs off the squashed commit instead. The check on main, which runs without this
# option, then confirms that sign-off is there.
set -euo pipefail

base="$1"
head="$2"
signed_at_merge=""
if [ "${3:-}" = "--signed-at-merge" ]; then
  signed_at_merge="$4"
fi

# Listed first, on its own, so a range Git cannot read stops the script and never counts as a pass.
commits="$(git rev-list --no-merges "$base..$head")"

missing=0
for commit in $commits; do
  author="$(git log -1 --format='%an <%ae>' "$commit")"
  # The sign-off must name the commit's author: someone else's sign-off does not certify this work.
  if git log -1 --format='%(trailers:key=Signed-off-by,valueonly)' "$commit" | grep -qxF "$author"; then
    continue
  fi
  if [ -n "$signed_at_merge" ] && [ "$(git log -1 --format='%ae' "$commit")" = "$signed_at_merge" ]; then
    echo "$(git log -1 --format='%h %s' "$commit"): to be signed off by the person who merges."
    continue
  fi
  echo "::error::$(git log -1 --format='%h %s' "$commit") has no 'Signed-off-by: $author' line."
  missing=1
done

if [ "$missing" -ne 0 ]; then
  echo "Sign off each commit with 'git commit -s'. To fix existing commits: git rebase --signoff $base"
  exit 1
fi
echo "Every commit is signed off by its author, or will be at the merge."
