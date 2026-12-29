# Contributing to Halter

Thank you for helping. Halter is at an early stage, so open an issue first for anything larger than a small fix. That way nobody spends a weekend on something that cannot land.

## Licence of contributions

There is no CLA and no sign-off. A contribution is accepted under the Apache License 2.0, as section 5 of that licence says.

## Before you open a pull request

Run the same checks GitHub runs on your pull request:

```sh
scripts/check.sh
```

## Changes that claim to improve the harness

A change that says it makes Halter score higher, cost less or behave better needs an experiment. Write its `plan.toml` in a new folder under `experiments/` and merge the plan before the run. [`experiments/README.md`](experiments/README.md) explains the files and the pass rule.

## Pull requests

- One self-contained change per pull request.
- A commit message is one line that says what changed: imperative, capital first letter, no full stop, about 50 characters and never more than 72. No body and no `Signed-off-by` line. The one trailer is the `Co-Authored-By` line that Halter adds to its own commits.
- A pull request has the same kind of title. Its description is one line at most, and Halter adds a line under it when it opens one. Anything longer, such as how to reproduce a bug, goes in the issue.
- No secrets, real personal data or private traces in code, tests or fixtures. Use made-up data.
