# First smoke run: notes

One arm, one try on each of 10 Terminal-Bench 4.1.0 tasks, on `deepseek-flash` through DeepSeek's own API, run in local Docker on 15 Dec 2026. The run checks that Halter works end to end under Harbor. It does not compare anything, so there is no `result.json`.

## Checking the tasks first

Before any model call, every task ran under Harbor's `nop` agent, which does nothing and must score 0, and its `oracle` agent, which runs the task's own solution and must score 1. A task that failed either was swapped for the next name `halter-draw-tasks` printed. Three of the first 10 failed, and so did the first replacement, distributed-dedup.

| Task | nop | oracle | Kept |
|---|---|---|---|
| interleaved-vigenere | 0 | 0, one of 6 tests hit a 60 second worker timeout | No |
| layout-config-recreation | 0 | Error, the oracle solution exited with code 1 | No |
| mvcc-lsm-compaction | Verifier timeout | Verifier timeout | No: a grader that cannot finish on unsolved work leaves failed trials unscored |
| distributed-dedup | No reward file | No reward file | No |
| production-planning | 0 | 1 | Yes |
| glycan-ms2-elucidation | 0 | 1 | Yes |
| bun-sourcemap-leak | 0 | 1 | Yes |

The other 7 of the first 10 passed both checks. `harbor/first-ten-tasks.yaml` lists the final 10.

## Results

Job `smoke-1`: 10 trials, 0 exceptions, mean reward 0.200, 1 hour 10 minutes with 2 trials at a time. Tokens and cost are the ones Harbor shows for each trial, which the adapter fills from Halter's record. The cost uses peak prices, so the $2 per task cap never under-counts.

| Task | Reward | Halter's end | Input tokens | Output tokens | Cost at peak prices |
|---|---|---|---|---|---|
| atrx-vep-crispr | 1 | completed | 4.18 M | 131 k | $0.200 |
| bun-sourcemap-leak | 0 | completed | 0.20 M | 30 k | $0.040 |
| glycan-ms2-elucidation | 0 | completed | 5.74 M | 157 k | $0.245 |
| gsea-proteomics | 0 | completed | 0.88 M | 33 k | $0.055 |
| ontology-kg-querying | 0 | completed | 5.74 M | 99 k | $0.186 |
| pretrain-shard-corruption | 0 | turn_cap | 37.10 M | 341 k | $0.678 |
| production-planning | 1 | completed | 1.51 M | 85 k | $0.129 |
| risk-scorer-replay | 0 | completed | 5.19 M | 109 k | $0.177 |
| vllm-deepseek-streaming | 0 | completed | 2.57 M | 22 k | $0.067 |
| wal-recovery-ordering | 0 | completed | 1.32 M | 57 k | $0.082 |

Totals: 64.4 M input tokens, 1.06 M output tokens, $1.86 at peak prices, about $0.19 a trial. DeepSeek's dashboard showed $0.93 actually spent, about half, since the run fell in off-peak hours.

The run passes the plan's rule: every trial ended with one of Halter's end reasons, every line of every record fits the record schema (each trial wrote exactly one record), and Harbor shows tokens and cost for every trial.

## What we learned

- Prompt caching carries the cost. Had every input token been a cache miss, the run would have cost $20.61 at peak prices instead of $1.86.
- 7 of the 10 trials ended `completed` with reward 0. The model decided it was done, and nothing checked its work against the task's tests before it stopped.
- pretrain-shard-corruption hit the 150 turn cap and used more than half of the run's input tokens. Each turn resends the whole context, so a long session costs far more per turn near its end.
- 2 of 10 solved is one try on 10 tasks. It says nothing about Halter's real pass rate.

## Gaps

- The record does not say which DeepSeek snapshot answered. `deepseek-flash` is an alias, so a later run may use another model under the same name.
- Run times per trial were not collected.
