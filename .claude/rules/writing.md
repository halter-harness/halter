# Comments, docs and messages

These cover code comments, doc comments, commit messages, pull requests, the text on Halter's screens and files in the repo.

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

## Commit messages and pull requests

- A commit message is one line: no body, no sign-off. A commit that Halter made has one trailer after an empty line, `Co-Authored-By: Halter <374920775+halter-harness[bot]@users.noreply.github.com>`. No other trailer is used.
- The line says what changed, in the imperative, as in "Add the torn-line check to the record reader". It starts with a capital, has no full stop, aims for 50 characters and never passes 72.
- A pull request title follows the same form in at most 64 characters, since the merge adds the pull request's number to it.
- A pull request description is one line at most. When Halter opened it, `Made with [Halter](https://github.com/halter-harness/halter)` follows after an empty line. Use the one line to say why the change was made, when the title does not already. Evidence goes to the owner where the task came from.

## Text on a screen

- Keep the technical term: token, input tokens, output tokens, cache hit, context window, tool call, checkpoint, diff, exit code, rate limit. Plain words explain a term. They never replace it.
- Write numbers in the short form developers know: `$0.30/M tokens`, a `128K` or `1M` context window, `42.1K` tokens, `+2 −1` lines, `10 MB`, `1m 20s`.
- A table cell, a heading and a key hint hold a term or a value. A full sentence is for an explanation, a question or a failure.
- A failure says what happened, why, and what Halter does next.
- No `·` or other mark between facts. Use a sentence, a column or empty space.
- Every column of a table has a heading, right above its first row, and three empty columns before the next one.
- One empty row goes under a page's title and under the heading of a group. Two go between groups.
- A page lists its keys at the foot, one to a row, each with what it does.
- Look at each page at 100x30, 80x24 and 40x12. No key and no way out may be cut off.

## Style

- Plain words, short sentences and concrete numbers. No em dashes.
