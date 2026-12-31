# Halter

An open-source agent harness: a Rust core in one binary, with Python at the edges for evaluation. It runs commands that a model writes, so correct behaviour and tight limits come before everything else.

## How work is done here

- Claude writes the code, tests, config and docs. The owner reads a short report with the evidence, and very little of the code.
- So a change has to prove itself. It is done when `scripts/check.sh` passes, its tests fail when the code is broken, and a fresh review has run with each finding fixed or answered.
- Build what the task asks for and nothing for a future need.

## Commands

- Every check a change must pass: `scripts/check.sh`
- One Rust test: `cargo test -p <crate> <test_name>`
- One Python test file: `cd python && uv run pytest tests/<file>.py`
- Fix formatting: `cargo fmt --all`, and `cd python && uv run ruff format .`
- Show breaks the tests would miss: `scripts/mutants.sh`. It breaks changed Rust with cargo-mutants and changed Python with Cosmic Ray, which uv installs itself. If `cargo mutants` is missing, `cargo install cargo-mutants --locked` takes about a minute.

## Layout

- `crates/`: the Rust workspace. Each crate is a folder directly under it.
- `python/`: the `halter-harness` Python package, for evaluation and the experiment checker.
- `experiments/`: one folder per experiment, holding its plan and result. `experiments/README.md` has the rules.
- `scripts/`: the check command and other small repo scripts.
- `.claude/rules/`: the rules for Rust code, Python code, tests and writing. They load with this file.
- `AGENTS.md`: the only file of rules that Halter reads by itself. It holds the form of commits and pull requests.
- `REVIEW.md`: what a review looks for. It is included at the end of this file.

## Before you open a pull request

1. Run `scripts/check.sh`. Keep the last lines of its output. This run is what lets the change merge, since GitHub checks only pull requests from forks. So merge the latest `main` in first, report the commit that passed, and run it again when the code changes or `main` moves. Never run a fork's code here.
2. Run `scripts/mutants.sh`. For each missed break, add or sharpen a test, or write down why it cannot matter.
3. If the task came with a design, go through it line by line. Each requirement has code and a test, or the report says what was left out and why.
4. Run `/code-review high`, which reviews the change with fresh eyes. The review follows `REVIEW.md`. Fix each Important finding. Fix or answer the rest.
5. Run `/security-review` too when the change runs commands, writes files, talks to the network or handles keys.
6. Open the pull request with a one-line title and a description of one line at most, with the line that credits Halter under it when Halter did the work.
7. Report to the owner where the task came from, never in the pull request. The report has:
   - what the change does, in two or three sentences
   - the pasted last lines of `scripts/check.sh` and the result line of `scripts/mutants.sh`, with what was done about each missed break
   - each new test with one line on what it proves
   - each review finding with what was done about it
   - anything he has to decide or should know: a choice the task did not settle, a difference from the design, a new dependency, a risk

## Easy to get wrong

- Tests never wait on real time and never reach the network or a real model.
- No secret, real personal data or real trace goes into code, a test, a fixture or a pull request. Use made-up data.
- A commit message is one line with no body and no trailer, so it never credits Halter. A pull request description is one line at most, with the line that credits Halter under it when Halter did the work. `.claude/rules/writing.md` has the form.
- A change that claims to make Halter score higher, cost less or behave better needs an experiment whose plan merged first.
- Never switch off a lint, skip a test or loosen a check to get a pass. If a check seems wrong, say so in the report.
- `.github/workflows/ci.yml` runs on `main` after a merge and holds no pull request up. A failure there is fixed the same day. Nothing new goes into it or into `scripts/check.sh` without the owner's go-ahead.
- A change to how commands run, to the sandbox or to a test that uses processes, sockets or the terminal also passes `scripts/check.sh` on the owner's Mac, which has Apple silicon, before it merges. When that Mac can't be reached, the button in `macos-branch.yml` with `macos-latest` stands in for it.
- A sandbox change also gets a `macos-15-intel` run of that button, started before the merge. The merge doesn't wait for it. Whoever built the change reads the result, tells the owner, and fixes a failure the same day. A run cut off by its time limit counts only when every Rust test had passed. Otherwise start it again.
- No other run on GitHub holds up a merge, except the check of a pull request from a fork.

## Review rules

@REVIEW.md
