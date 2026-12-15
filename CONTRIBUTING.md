# Contributing to Halter

Thank you for helping. Halter is at an early stage, so open an issue first for anything larger than a small fix. That way nobody spends a weekend on something that cannot land.

## Sign off every commit (DCO)

Halter uses the [Developer Certificate of Origin](https://developercertificate.org/) (DCO) instead of a contributor licence agreement. By signing off a commit you state that you wrote it, or otherwise have the right to submit it under the project's licence.

Sign off by adding `-s` when you commit:

```sh
git commit -s -m "Explain what changed and why"
```

Git adds a line like this to the message, using your `user.name` and `user.email`:

```
Signed-off-by: Your Name <you@example.com>
```

The sign-off must match the commit's author. CI checks every commit in a pull request and fails if one is missing. To fix commits you have already made:

```sh
git rebase --signoff main
git push --force-with-lease
```

There is no CLA. Contributions are accepted under the Apache License 2.0, as section 5 of that licence says.

## Before you open a pull request

Run the same checks CI runs:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked
cargo test --workspace --locked

cd python
uv run ruff format --check .
uv run ruff check .
uv run pytest -q
uv run halter-check-experiments ../experiments
```

## Changes that claim to improve the harness

A change that says it makes Halter score higher, cost less or behave better needs an experiment. Write its `plan.toml` in a new folder under `experiments/` and merge the plan before the run. [`experiments/README.md`](experiments/README.md) explains the files and the pass rule.

## Pull requests

- One self-contained change per pull request.
- A commit message says what changed and why, in plain words.
- No secrets, real personal data or private traces in code, tests or fixtures. Use made-up data.
