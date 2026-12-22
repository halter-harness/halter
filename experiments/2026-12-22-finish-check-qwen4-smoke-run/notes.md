# Smoke run, the Qwen4 finish-check screen's arms at the 400-call cap: notes

Halter at e2f7c96 ran Qwen4 35B-A3B on DeepInfra without the finish check (baseline) and with it (candidate), one try each, on the first 2 development tasks of each benchmark: 8 trials on 22 Dec 2026, from 01:45 to 02:53 UTC, in one batch with the smoke run of the DeepSeek screens' profiles.

## Result

The smoke run passes, so the screen can go ahead.

- Every trial was counted, none was lost, and no trial raised an exception.
- Every record reads, and `halter-failure-mix` counts the run: 840 tool calls, none malformed or rejected.
- Each of the 4 candidate sessions ended as completed after a tool call and holds exactly one guard message. No baseline session holds one. No session reached a cap.
- After the guard message, 2 candidate sessions only read files and 2 changed files.

`not-proven`, decided by no rule, as for any 4-task run.

## Sessions

Cost is what each record priced at the profile's DeepInfra prices.

| Task | Arm | Reward | Minutes | Turns | Uncached input | Cached input | Output | Cost |
|---|---|---|---|---|---|---|---|---|
| bn-fit-modify | baseline | 0 | 2.7 | 24 | 55,027 | 192,384 | 10,122 | $0.008 |
| bn-fit-modify | candidate | 0 | 4.8 | 17 | 29,923 | 95,616 | 10,524 | $0.006 |
| tune-mjcf | baseline | 1 | 8.3 | 70 | 168,526 | 1,861,632 | 39,390 | $0.030 |
| tune-mjcf | candidate | 1 | 8.2 | 49 | 117,173 | 904,320 | 27,621 | $0.020 |
| pwntools-tube-multiplexing | baseline | 0 | 14.4 | 81 | 232,598 | 3,845,376 | 59,210 | $0.047 |
| pwntools-tube-multiplexing | candidate | 0 | 17.4 | 77 | 310,042 | 3,498,624 | 60,833 | $0.051 |
| valibot-recursive-schema-composition | baseline | 1 | 31.0 | 146 | 682,572 | 15,041,664 | 131,696 | $0.133 |
| valibot-recursive-schema-composition | candidate | 1 | 59.1 | 328 | 1,627,027 | 62,985,600 | 261,989 | $0.381 |

The run cost $0.68.

## What we learned

- The higher cap can turn a stopped session into a pass. The candidate on `valibot-recursive-schema-composition` took 313 turns to reach its first final answer, got the guard message, ended at turn 328 and passed. A cap of 150 would have stopped it.
- A long session costs more than its share of turns. That session took 2.2 times the baseline's turns and cost 2.9 times as much, since every call reads the whole context again.
- Both `bn-fit-modify` sessions gave a wrong graph and failed the grader's two structure tests. The same tests failed in Qwen4's run against itself, where 1 of 6 tries passed this task.
- In Qwen4's run against itself, these 4 tasks at one try per arm cost $0.36 on average. Scaling that run's $17.02 by this run's cost gives about $32 for the screen, inside its $35 cap.
