# Screen, low effort on deepseek-flash: notes

Halter at e2f7c96 ran `deepseek-flash` at DeepSeek's default effort, high (baseline), and at low effort (candidate), three tries each, on all 67 development tasks: 402 trials on 23 Dec 2026, from 16:56 to 21:00 UTC. They ran on one rented server with 32 vCPUs and 128 GB of memory, using Harbor's Docker backend, 12 trials at a time. No try was lost.

## Result

`not-proven`, decided by no rule. The benchmark profile stays at the default effort.

| Benchmark | Tasks | Baseline solved | Candidate solved |
|---|---|---|---|
| Terminal-Bench 2.1 | 27 | 68 of 81 (84.0%) | 67 of 81 (82.7%) |
| DeepSWE v1.1 | 40 | 91 of 120 (75.8%) | 87 of 120 (72.5%) |
| Both | 67 | 79.1% | 76.6% |

The cost rule asks for two things, and low effort met one.

- **The saving is real.** A solve cost $0.091 at low effort and $0.120 at the default, 24% less. The 90% interval of the difference, -$0.041 to -$0.019, lies below zero.
- **The score fell too far.** The estimate is -2.5 points, and the rule allows no more than 2 down. That is 5 fewer solved tries of 201, where 4 fewer would have kept it. The limit was set before the run, so a near miss is a miss.
- The score's own 90% paired-t interval is -7.4 to 2.4, so the run doesn't show that low effort scores lower either. 9 tasks went up, 14 went down and 44 stayed the same.

## Where the saving comes from

| Mean per trial | Default effort | Low effort | Change |
|---|---|---|---|
| Cost at peak price | $0.095 | $0.070 | -26% |
| Model calls | 41.6 | 34.8 | -16% |
| Output tokens | 48,475 | 36,039 | -26% |
| Cached input tokens | 3,609,531 | 2,355,109 | -35% |
| Uncached input tokens | 50,846 | 42,134 | -17% |

- The plan expected low effort to halve the reasoning. It cut the reasoning text by 30%, and reasoning is still 72% of what the model wrote, against 76%.
- Low effort also takes fewer turns. Every call reads the whole context again, so fewer turns cut the cached input most.
- The saving is on the long tasks. A DeepSWE trial cost 30% less, and low effort was cheaper on 39 of the 40 tasks. A Terminal-Bench trial cost 8% less, and it was cheaper on 17 of 27.
- Low effort is also quicker: 6.1 minutes a trial against 7.2.
- It calls failed work done slightly more often: 47 of its 201 completed sessions failed the grader, against 41 of 199.

## Cost and time

- `result.json` prices tokens at DeepSeek's peak price: $33.19 in all, $19.11 for the baseline and $14.07 for the candidate. The whole run was off-peak, at half that price, so the real model cost was about $16.60.
- The run took 4 h 4 min: 1 h 26 min for Terminal-Bench and 2 h 37 min for DeepSWE.
- One session in each arm went past 150 model calls, the old cap, and both passed. They ran for 296 and 156 calls, both on `scriggo-method-declarations`.

## Hiccups

- `pwntools-tube-multiplexing` ran its grader into the 30-minute limit three times, twice on the baseline and once on the candidate. Each counts as a failed try. The same task did this three times in the run against itself.
- Two baseline tries on Terminal-Bench ran out of their task's time.
- Four model calls lost their connection. Each was made again and the session went on.
- Both jobs came back from Harbor Hub whole, with their `lock.json`.

## What we learned

- Low effort is a cheaper setting for deepseek-flash that may cost a little score. Someone who cares more about the bill than about a few points can choose it. A run for the best score should not.
- Terminal-Bench says little about the cost of effort, since its sessions are short. Nearly all of the saving, $4.75 of $5.04, came from DeepSWE.
- `result.json` marks the change as worth a confirm. With this run's spread between tasks, a confirm on the 126 held-out tasks at three tries would meet the 2-point limit about 8 times in 10 if the true score loss is 0, and about 4 in 10 if it is the 2.5 points seen here.
