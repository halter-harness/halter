# Smoke run, the finish-check screen's arms: notes

Halter at a917c6b ran `deepseek-flash` without the finish check (baseline) and with it (candidate), one try each, on the first 2 development tasks of each benchmark: 8 trials on 20 Dec 2026, from 20:10 to 20:51 UTC, in one batch after the Qwen4 smoke run. It was off-peak. Every reply names the same backend, `73542ed2c8053d571c85d712aa4ac397`.

## Result

The smoke run passes, so the finish-check screen can go ahead.

- Every trial was counted and none was lost. The one exception, `VerifierTimeoutError`, is in the eval tool's table and counts as a failed try.
- Every record reads, and `halter-failure-mix` counts the run.
- Each of the 4 candidate sessions ended as completed after a tool call and holds exactly one guard message. No baseline session holds one. No session reached a cap.

`not-proven`, decided by no rule, as for any 4-task run.

| Benchmark | Task | Baseline | Candidate |
|---|---|---|---|
| Terminal-Bench 2.1 | bn-fit-modify | 1 | 1 |
| Terminal-Bench 2.1 | tune-mjcf | 1 | 1 |
| DeepSWE v1.1 | pwntools-tube-multiplexing | 0, grader timed out | 0 (72 of 73 tests) |
| DeepSWE v1.1 | valibot-recursive-schema-composition | 1 | 1 |

## Sessions

Cost is what each record priced at the profile's prices. Calls after the guard message are the tool calls in each reply that followed it.

| Task | Arm | Minutes | Turns | Calls | Uncached input | Cached input | Output | Cost | Calls after the guard message |
|---|---|---|---|---|---|---|---|---|---|
| bn-fit-modify | baseline | 1.6 | 15 | 19 | 6,988 | 127,360 | 14,898 | $0.021 | |
| bn-fit-modify | candidate | 1.1 | 13 | 11 | 5,843 | 70,272 | 9,422 | $0.013 | 1, then none |
| tune-mjcf | baseline | 3.0 | 8 | 7 | 5,015 | 37,888 | 5,221 | $0.008 | |
| tune-mjcf | candidate | 5.4 | 16 | 14 | 8,351 | 137,472 | 8,579 | $0.014 | 1, then none |
| pwntools-tube-multiplexing | baseline | 3.8 | 27 | 35 | 28,286 | 1,260,160 | 55,902 | $0.083 | |
| pwntools-tube-multiplexing | candidate | 5.2 | 43 | 48 | 37,376 | 3,061,120 | 75,523 | $0.120 | 1, 1, then none |
| valibot-recursive-schema-composition | baseline | 12.2 | 64 | 80 | 79,230 | 6,043,008 | 84,731 | $0.162 | |
| valibot-recursive-schema-composition | candidate | 14.4 | 114 | 170 | 103,016 | 13,168,256 | 126,734 | $0.262 | 1, 3, 1, then none |

Totals: 300 replies, 384 tool calls, 0.38 M output tokens, $0.68. 98.9% of input from the third call on was read from the cache.

## What we learned

- The finish check works in a real run. After the guard message, 3 candidate sessions only read and ran checks, and 1 (valibot) changed files before it ended. It passed either way.
- On pwntools the candidate checked its work twice and still ended with 72 of 73 tests passing. The check made it look, but it did not find the last failure.
- The baseline's pwntools grader hung until its timeout, as in the pilot runs. It ran for 30 minutes after its own session ended, and held the job open about 20 minutes after the last session ended. The screen keeps the task, and the timeout counts as a fail.
