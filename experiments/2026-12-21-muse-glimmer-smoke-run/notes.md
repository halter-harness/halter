# Smoke run, Muse Glimmer 1.5 against itself: notes

Halter at cb9c4bd ran Muse Glimmer 1.5 on DeepInfra as both arms, one try each, on the first 2 development tasks of each benchmark: 8 trials on 21 Dec 2026, from 21:32 to 22:02 UTC, on a 16-CPU Linode. Every reply in every record names the model `meta-models/Muse-Glimmer-1.5-30B`. The profile names no effort, so DeepInfra's default, xhigh, applied.

## Result

The smoke run passes both checks, so a run of Muse Glimmer 1.5 against itself on every development task can be planned.

- The cache: from each session's third call on, 39.46 M of 41.59 M input tokens were read from the cache, 94.9%, above the 80% bar. Halter sends no prompt_cache_key, and the adapter needs no change.
- Tool calls: every session made well-formed tool calls (16 to 151 each), and none of the 561 calls was malformed or rejected.

`not-proven`, decided by no rule, as for any 4-task run. The arms are the same build and profile, so the decision means nothing.

| Benchmark | Task | Baseline | Candidate |
|---|---|---|---|
| Terminal-Bench 2.1 | bn-fit-modify | 1 | 1 |
| Terminal-Bench 2.1 | tune-mjcf | 1 | 1 |
| DeepSWE v1.1 | pwntools-tube-multiplexing | 1 | 0 (72 of 73 tests) |
| DeepSWE v1.1 | valibot-recursive-schema-composition | 1 | 0, turn limit reached (0 of 10 tests) |

## Sessions

Cost is what each record priced at the profile's DeepInfra prices. Cache is the share of input read from the cache from the third call on.

| Task | Arm | Halter's end | Minutes | Replies | Uncached input | Cached input | Output | Cache | Cost |
|---|---|---|---|---|---|---|---|---|---|
| bn-fit-modify | baseline | completed | 2.3 | 25 | 86,660 | 363,008 | 16,134 | 81.2% | $0.060 |
| bn-fit-modify | candidate | completed | 1.8 | 17 | 86,413 | 207,104 | 15,357 | 70.8% | $0.053 |
| tune-mjcf | baseline | completed | 5.5 | 48 | 224,086 | 1,476,096 | 26,611 | 87.0% | $0.158 |
| tune-mjcf | candidate | completed | 9.9 | 36 | 230,459 | 939,264 | 21,268 | 80.5% | $0.132 |
| pwntools-tube-multiplexing | baseline | completed | 4.6 | 68 | 321,195 | 4,224,768 | 59,463 | 93.0% | $0.337 |
| pwntools-tube-multiplexing | candidate | completed | 6.2 | 68 | 296,846 | 4,243,200 | 63,468 | 93.5% | $0.335 |
| valibot-recursive-schema-composition | baseline | completed | 14.9 | 140 | 469,869 | 13,872,128 | 87,386 | 96.8% | $0.801 |
| valibot-recursive-schema-composition | candidate | turn limit | 17.2 | 150 | 444,321 | 14,143,744 | 86,656 | 97.0% | $0.803 |

Totals: 552 replies, 561 tool calls, 0.38 M output tokens, $2.68.

## What we learned

- Muse Glimmer 1.5 on DeepInfra works through the Chat Completions adapter with no change to the code.
- A run against itself on every development task (402 trials) would cost about $114 to $153. The low figure scales this run by the ratio of Qwen4's run against itself to its smoke run ($17.02 / $0.40). The high figure weights each benchmark's mean trial cost here by its trials in that run: 240 DeepSWE trials at $0.569 and 162 Terminal-Bench trials at $0.101.
- The price alone explains the cost: Muse's tokens priced at Qwen4's DeepInfra prices come to $0.38, against Qwen4's $0.40 for the same tasks. DeepInfra charges 5 times Qwen4's price for input, 13 times for cache reads and 3.3 times for output.
- The candidate's valibot session reached Halter's limit of 150 replies and passed none of the 10 new tests. It was not looping: no command ran more than twice, and its last 30 calls all differ. The baseline finished the same task in 140.
- `halter-failure-mix` counts the run: 1 of 8 sessions completed and failed, 0 of 79 edit calls failed, and no shell write had a syntax error. 61% of the characters Muse wrote were reasoning.
- The pwntools grader, which ran out of time in the finish-check smoke run's baseline trial (34.3 minutes), did not hang here: both trials took under 8 minutes, grading included.
