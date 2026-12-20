# Smoke run, Qwen4 35B-A3B against itself: notes

Halter at 787bad6 ran Qwen4 35B-A3B on DeepInfra as both arms, one try each, on the first 2 development tasks of each benchmark: 8 trials on 20 Dec 2026, from 19:40 to 20:10 UTC, in one batch with the finish-check smoke run. Every reply in every record names the model `Qwen/Qwen4-35B-A3B`. DeepInfra reports no backend id.

## Result

The smoke run passes both checks, so the run of Qwen4 against itself can go ahead.

- The cache: from each session's third call on, 30.58 M of 33.17 M input tokens were read from the cache, 92.2%, above the 80% bar. Halter sends no prompt_cache_key, and DeepInfra cached well without one, so the adapter needs no change.
- Tool calls: every session made well-formed tool calls (11 to 139 each), and none of the 665 calls was malformed or rejected.

`not-proven`, decided by no rule, as for any 4-task run. The arms are the same build and profile, so the decision means nothing.

| Benchmark | Task | Baseline | Candidate |
|---|---|---|---|
| Terminal-Bench 2.1 | bn-fit-modify | 1 | 1 |
| Terminal-Bench 2.1 | tune-mjcf | 1, task time limit reached | 1 |
| DeepSWE v1.1 | pwntools-tube-multiplexing | 0 (72 of 73 tests) | 0 (68 of 73 tests) |
| DeepSWE v1.1 | valibot-recursive-schema-composition | 1 | 1 |

## Sessions

Cost is what each record priced at the profile's DeepInfra prices. Cache is the share of input read from the cache from the third call on.

| Task | Arm | Halter's end | Minutes | Turns | Calls | Uncached input | Cached input | Output | Cache | Cost |
|---|---|---|---|---|---|---|---|---|---|---|
| bn-fit-modify | baseline | completed | 4.3 | 36 | 36 | 75,922 | 329,472 | 12,796 | 81.7% | $0.010 |
| bn-fit-modify | candidate | completed | 0.7 | 12 | 11 | 15,434 | 29,952 | 4,907 | 69.4% | $0.003 |
| tune-mjcf | baseline | cancelled | 15.0 | 138 | 139 | 411,558 | 6,688,512 | 65,047 | 94.2% | $0.068 |
| tune-mjcf | candidate | completed | 9.9 | 78 | 77 | 280,532 | 2,596,608 | 51,134 | 90.3% | $0.043 |
| pwntools-tube-multiplexing | baseline | completed | 7.7 | 64 | 63 | 270,482 | 2,133,504 | 42,351 | 88.9% | $0.038 |
| pwntools-tube-multiplexing | candidate | completed | 9.1 | 86 | 98 | 313,213 | 4,000,896 | 56,869 | 92.8% | $0.051 |
| valibot-recursive-schema-composition | baseline | completed | 7.7 | 87 | 119 | 568,803 | 6,355,584 | 86,991 | 91.8% | $0.085 |
| valibot-recursive-schema-composition | candidate | completed | 11.6 | 102 | 122 | 672,119 | 8,446,464 | 102,099 | 92.6% | $0.102 |

Totals: 603 replies, 665 tool calls, 0.42 M output tokens, $0.40.

## What we learned

- Qwen4 on DeepInfra works through the Chat Completions adapter with no change to the code.
- The baseline's tune-mjcf session hit the task's time limit, and Harbor cancelled it. The work it had done by then passed the grader. The trial counts as graded.
- `halter-failure-mix` counts the run: 2 of 8 sessions completed and failed, 6 of 85 edit calls failed, and no shell write had a syntax error. 65% of the characters Qwen4 wrote were reasoning.
- The short bn-fit-modify sessions read the least from the cache, since their prompts were still small. The long sessions, where the money is, read 89% to 94%.
