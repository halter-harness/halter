# Smoke run, the Qwen4 finish-check screen's arms: notes

Halter at cb9c4bd ran Qwen4 35B-A3B on DeepInfra without the finish check (baseline) and with it (candidate), one try each, on the first 2 development tasks of each benchmark: 8 trials on 21 Dec 2026, from 21:54 to 22:44 UTC.

## Result

The smoke run passes.

- Every trial was counted, none was lost, and no trial raised an exception.
- Every record reads, and `halter-failure-mix` counts the run.
- Each of the 4 candidate sessions ended as completed after a tool call and holds exactly one guard message. No baseline session holds one. No session reached a cap.
- After the guard message, 2 candidate sessions only read files and 2 changed files.
- Both jobs came back from Harbor Hub whole, with their `lock.json`.

`not-proven`, decided by no rule, as for any 4-task run.

The screen did not run on this build. On 22 Dec the owner chose a cap of 400 model calls in place of 150 for the screen, so the screen moved to a build with that cap and got a smoke run of its own, `2026-12-22-finish-check-qwen4-smoke-run`.

## Sessions

Cost is what each record priced at the profile's DeepInfra prices.

| Task | Arm | Reward | Minutes | Turns | Uncached input | Cached input | Output | Cost |
|---|---|---|---|---|---|---|---|---|
| bn-fit-modify | baseline | 1 | 5.4 | 36 | 106,730 | 561,024 | 26,113 | $0.017 |
| bn-fit-modify | candidate | 1 | 3.1 | 26 | 69,182 | 226,944 | 15,097 | $0.010 |
| tune-mjcf | baseline | 1 | 14.8 | 77 | 308,383 | 2,385,792 | 43,674 | $0.041 |
| tune-mjcf | candidate | 1 | 10.3 | 27 | 99,246 | 321,408 | 24,092 | $0.016 |
| pwntools-tube-multiplexing | baseline | 0 | 32.0 | 72 | 655,710 | 2,697,984 | 56,728 | $0.068 |
| pwntools-tube-multiplexing | candidate | 0 | 34.2 | 87 | 644,799 | 3,809,664 | 69,213 | $0.075 |
| valibot-recursive-schema-composition | baseline | 1 | 20.8 | 104 | 439,977 | 10,591,488 | 119,839 | $0.101 |
| valibot-recursive-schema-composition | candidate | 1 | 19.6 | 78 | 354,826 | 6,064,128 | 97,042 | $0.074 |

The run cost $0.40.
