# Comments, docs and messages

These cover code comments, doc comments, commit messages, pull requests and files under the repo.

## Comments

- A comment says why, never what. The code already says what.
- No meta commentary. Nothing about how the code came to be: no mention of a conversation, a task, an earlier version, a review round or who asked for it. Write for a reader who has only the finished file.
- No words from planning. No stage, build or pull request numbers and no names from private notes, in code, comments, file names, commit messages or pull requests.
- When code changes, its comments change in the same commit. Reread each changed comment in the finished file, without the diff, before you commit.
- No commented-out code. Delete it: Git keeps the old version.
- A `TODO` says what is missing and what would make it worth doing.

## Doc comments

- Every file starts with a `//!` line that says what the file is for.
- Every public item has a `///` comment. Its first sentence fits on one line and says what the item is or does.
- The doc comment on a trait or a public function states what a caller can rely on, including what happens on failure and when the call is cancelled.

## Style

- Plain words, short sentences and concrete numbers. No em dashes.
- A commit message is one plain sentence on what changed, then a blank line and why.
