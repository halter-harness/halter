# Review instructions

Claude writes Halter's code, and the owner reads little of it. A review here is the main check that a change does what it says. It finds real problems and proves them. It does not restyle the code.

## How to report

- Each finding names the file and line, says what goes wrong, and gives the input or the order of events that triggers it.
- A claim about behaviour needs a line you have read. A guess from a name is not a finding.
- If nothing is wrong, say so. Do not invent findings to have some.

## What Important means here

Important is for a finding that would do one of these:

- Give a wrong result, or report success for work that failed.
- Lose a line of the session record or an action, or do an action twice.
- Let a command, a file write or a network call go beyond what the session allows.
- Leave a process running that nothing owns.
- Hide a failure, or panic on bad input, a failed model call or a failed command.
- Leak a secret or real personal data into a log, an error, an event, the record or the repo.
- Break what a doc comment promises to callers, on the normal path or when the call fails, times out, is cancelled or is killed part way.
- Ship behaviour with no test, or with a test that still passes when the code is broken.

Style, naming and tidiness are a Nit at most.

## Check in this order

1. Does the code do what its doc comments and the pull request's title say, and what its design says where it has one? Walk the failure paths: a kill part way, a timeout, a cancel, a full disk, a torn last line.
2. Would each new test fail if the code were wrong? Is every new behaviour tested? Does any test wait on real time, reach the network or depend on the machine it runs on?
3. Is the code more than the task needs? Look for code built for a future need, a flag that switches behaviour, a trait with one implementation and a wrapper with one caller.
4. Do names, comments and messages follow `.claude/rules/`?

## Always check

- No secret, real message, real trace or personal data in code, tests or fixtures.
- No meta commentary and no words from planning in code, comments, commit messages or the pull request.
- Each commit message is one line with no body and no trailer. The pull request description is one line at most, and the line that credits Halter under it doesn't count.
- No type, error or field name from a provider's API outside that provider's adapter.
- Every `expect` outside a test states something that is really always true.
- No lint switched off, test skipped or check loosened to get a pass.
- A new dependency is needed and maintained.

## Do not report

- Anything `scripts/check.sh` already enforces: formatting, lints and failing tests.
- `Cargo.lock`, `uv.lock` and other generated files.

## Cap the nits

Report at most five Nits per review.
