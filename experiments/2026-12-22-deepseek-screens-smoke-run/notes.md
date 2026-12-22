# Smoke run, the two deepseek-flash screens' candidate profiles: notes

Halter at e2f7c96 ran `deepseek-flash` at low effort (baseline) and with the finish check at the default effort (candidate), one try each, on the first 2 development tasks of each benchmark: 8 trials on 22 Dec 2026, from 02:53 to 03:20 UTC. That is inside DeepSeek's peak hours, so the recorded cost is the real one. Every reply names the same backend, `73542ed2c8053d571c85d712aa4ac397`.

## Result

The smoke run passes for both profiles.

- Every trial was counted, none was lost, and no trial raised an exception.
- Every record reads, and `halter-failure-mix` counts the run: 346 tool calls, none malformed or rejected.
- Each of the 4 finish-check sessions ended as completed after a tool call and holds exactly one guard message. No low-effort session holds one. No session reached a cap.
- After the guard message, 2 sessions only read files and 2 changed files.

`not-proven`, decided by no rule, as for any 4-task run. The arms differ in two settings, so their scores and costs say nothing about either setting.

## Sessions

Cost is what each record priced at the profile's prices.

| Task | Profile | Reward | Minutes | Turns | Uncached input | Cached input | Output | Cost |
|---|---|---|---|---|---|---|---|---|
| bn-fit-modify | low effort | 1 | 1.0 | 8 | 4,236 | 22,400 | 3,736 | $0.006 |
| bn-fit-modify | finish check | 1 | 2.0 | 17 | 8,696 | 170,368 | 16,381 | $0.023 |
| tune-mjcf | low effort | 1 | 4.3 | 14 | 6,416 | 92,416 | 9,039 | $0.013 |
| tune-mjcf | finish check | 1 | 6.4 | 25 | 9,369 | 384,128 | 21,154 | $0.031 |
| pwntools-tube-multiplexing | low effort | 1 | 8.3 | 45 | 26,116 | 2,564,352 | 67,055 | $0.104 |
| pwntools-tube-multiplexing | finish check | 1 | 6.5 | 28 | 24,247 | 1,526,656 | 71,893 | $0.103 |
| valibot-recursive-schema-composition | low effort | 1 | 10.6 | 70 | 60,981 | 5,423,744 | 72,254 | $0.138 |
| valibot-recursive-schema-composition | finish check | 1 | 19.4 | 98 | 96,519 | 9,508,352 | 94,771 | $0.200 |

The run cost $0.62.
