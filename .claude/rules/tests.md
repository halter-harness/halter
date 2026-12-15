# Tests

## What gets tested

- Every behaviour a change adds has a test in the same pull request. A bug fix starts with a test that fails.
- A test must fail when the code is wrong. `scripts/mutants.sh` breaks the changed code in small ways and lists each break the tests missed.
- A test checks behaviour that matters to a caller. It does not repeat a constant, mirror the implementation line by line or only assert that a stand-in was called.
- Prefer a test through a crate's public surface, in its `tests/` folder, over one that reaches into private details.
- A test's name says what must be true, such as `torn_last_line_is_dropped_on_read`. No `test_` prefix.
- Tests use made-up data.

## Speed

Slow tests are what make merging slow, so these are firm.

- No test waits on real time. Use the clock that is passed in. No `sleep`.
- No test reaches the network or a real model. Use a scripted stand-in or a server on the local machine.
- A test that starts a real process finishes within 3 seconds and stops everything it started.
- The whole suite stays under one minute on CI. If a change would push it past that, say so in the report to the owner and do not add the time.

## Flaky tests

- A test that fails once with no code change has found a bug, in the code or in the test. Fix it or remove it the same day.
- Never retry, skip, ignore or loosen a test to get a pass.
