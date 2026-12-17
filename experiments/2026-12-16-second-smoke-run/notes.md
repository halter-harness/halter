# Second smoke run: notes

One arm, one try on each of the same 10 Terminal-Bench 4.1.0 tasks as the first smoke run, on `deepseek-flash` through DeepSeek's own API, run in local Docker on 16 Dec 2026 from about 21:30 to 23:03 UTC. Halter was main at 787bad6, from its static Linux builds. The profile names the 1,000,000 token window and has no `[context]` table, so nothing was cleared. Like the first run, it compares nothing, so there is no `result.json`.

On the day, DeepSeek's pricing page said `deepseek-flash` is served by DeepSeek-V4.1-Flash-1214. Every reply in every record names the same backend, `73542ed2c8053d571c85d712aa4ac397`.

## Results

Job `smoke-2`: 10 trials, 0 exceptions, mean reward 0.400, 1 hour 32 minutes with 2 trials at a time. Tokens and cost come from Halter's record through the adapter, and `halter meter` over each record gives the same totals. The cost uses peak prices, so the $2 per task cap never under-counts.

| Task | Reward | Halter's end | Minutes | Calls | Input tokens | Output tokens | Cold calls | Mean request | Largest request | Largest reply | Cost at peak prices |
|---|---|---|---|---|---|---|---|---|---|---|---|
| atrx-vep-crispr | 1 | completed | 11.4 | 61 | 5.17 M | 112,584 | 0 | 84,818 | 169,673 | 12,061 | $0.184 |
| bun-sourcemap-leak | 0 | completed | 3.6 | 13 | 0.26 M | 28,655 | 0 | 20,155 | 36,364 | 18,029 | $0.039 |
| glycan-ms2-elucidation | 0 | completed | 19.9 | 67 | 6.61 M | 194,432 | 0 | 98,723 | 232,061 | 14,245 | $0.286 |
| gsea-proteomics | 0 | completed | 13.8 | 42 | 1.66 M | 41,970 | 0 | 39,490 | 86,773 | 3,774 | $0.074 |
| ontology-kg-querying | 0 | completed | 9.4 | 50 | 5.35 M | 89,631 | 0 | 107,018 | 188,204 | 32,294 | $0.170 |
| pretrain-shard-corruption | 0 | turn_cap | 31.0 | 150 | 36.35 M | 350,488 | 0 | 242,348 | 487,778 | 10,665 | $0.683 |
| production-planning | 1 | completed | 11.1 | 30 | 2.80 M | 114,288 | 0 | 93,234 | 191,691 | 22,202 | $0.178 |
| risk-scorer-replay | 1 | completed | 21.6 | 103 | 13.10 M | 199,229 | 0 | 127,190 | 261,810 | 14,254 | $0.339 |
| vllm-deepseek-streaming | 0 | completed | 32.7 | 150 | 27.08 M | 221,633 | 0 | 180,557 | 370,916 | 15,590 | $0.478 |
| wal-recovery-ordering | 1 | completed | 27.8 | 22 | 1.00 M | 57,870 | 0 | 45,321 | 69,523 | 18,699 | $0.079 |

Totals: 688 model calls, 99.4 M input tokens, 1.41 M output tokens, $2.51 at peak prices. DeepSeek's balance went from $24.02 to $22.75, so $1.27 was actually spent, about half, since the run fell in off-peak hours.

The run passes the plan's rule:

- Every trial ended with one of Halter's end reasons: 9 `completed`, 1 `turn_cap`.
- Every line of every record fits `schemas/record.schema.json`. Each trial wrote exactly one record.
- 23 results were cut, in 6 trials, and each names an output file that exists in the trial's outputs folder. No cut result went without a file.
- Each trial's run time and `halter meter` totals (calls, input and output tokens, cold calls, cost) are in the table above.

## The meter's cold calls

`halter meter` marked none of the 688 calls cold. So the half rule flagged no healthy call. With nothing cleared, the only way to get a cold call was a pause long enough for the cache to expire, and no trial had one.

## What we learned

- 4 of 10 solved, against 2 of 10 in the first run, on the same tasks and model alias. With one try each, the difference says nothing: a single task flipping either way moves the mean by 0.1. risk-scorer-replay and wal-recovery-ordering were solved this time and not last time.
- The sessions ran longer. Input tokens rose from 64.4 M to 99.4 M, mostly from vllm-deepseek-streaming, which went from 2.6 M to 27.1 M and 150 calls, though it still ended `completed`.
- pretrain-shard-corruption hit the 150 turn cap again and again used more than a third of the run's input tokens. Its largest request reached 487,778 tokens, about half the window. A clear at 80% would not have started in any trial.
- Requests grow through a session. The largest request in a trial was 1.5 to 2.4 times its mean.
- The output files are used. 6 of 10 trials had output cut, and ontology-kg-querying and vllm-deepseek-streaming had 7 cut results each.
- The longest reply was 32,294 tokens, about half of the 64,000 token output limit.

## Gaps closed from the first run

- The record now names the backend that answered, and the snapshot named on the pricing page is written above.
- Run times per trial are in the table.
