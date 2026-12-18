# Halter against itself: notes

The same Halter build ran as both arms, three tries each, on all 67 development tasks: 402 trials, from 23:00 UTC on 17 Dec 2026 to 03:16 UTC on 18 Dec. They ran on one rented server with 32 vCPUs and 128 GB of memory, using Harbor's Docker backend, 12 trials at a time. No try was lost.

## Result

`keep`, decided by the score rule. Both arms are the same build, so this is a false keep: the run is the one-in-twenty case the keep rule allows.

| Benchmark | Tasks | Baseline solved | Candidate solved |
|---|---|---|---|
| Terminal-Bench 2.1 | 27 | 69 of 81 (85.2%) | 72 of 81 (88.9%) |
| DeepSWE v1.1 | 40 | 81 of 120 (67.5%) | 89 of 120 (74.2%) |
| Both | 67 | 74.6% | 80.1% |

- The paired difference is 5.5 points, with a 90% paired-t interval of 0.5 to 10.4. The interval sits above 0, so the score rule keeps it.
- Per benchmark, neither interval clears 0. Terminal-Bench gives -0.9 to 8.3, and DeepSWE gives -1.2 to 14.5.
- The two arms differ only in their agent name. They are one commit and one profile file with the same hash. Their trials were mixed in time. On DeepSWE the candidate led in both the first and the second half of the job. On Terminal-Bench it led only in the first half.

The relabelling check is the part of this run that tests the rule. It kept 5.3% of its 2,000 random deals of the two arms, which is inside the planned 3% to 7%. So at this size the keep rule passes a change that does nothing about as often as it should, and this run landed on the wrong side of it. The result marks the keep as worth a confirm. That confirm run on the held-out tasks is the step that would catch it.

## How much one build disagrees with itself

- With three tries each, the arms' solved counts differ on 5 of 27 Terminal-Bench tasks and 17 of 40 DeepSWE tasks.
- A task was solved on every try 55% of the time for the baseline and 67% for the candidate. It was solved at least once 91% of the time for each.
- Nobody solved four tasks: `datacurve/awilix-async-container-initialization`, `datacurve/bandit-structured-nosec-directives`, `datacurve/termenv-preserve-ansi-resets` and `terminal-bench/configure-git-webserver`.
- Terminal-Bench is near its ceiling for this model, at 85% to 89%. Most of the room for a change to show is on DeepSWE.

## Cost and time

| Benchmark | Trials | Cost at peak price | Mean minutes | Longest |
|---|---|---|---|---|
| Terminal-Bench 2.1 | 162 | $7.43 | 5.0 | `caffe-cifar-10`, 42 min |
| DeepSWE v1.1 | 240 | $32.19 | 7.9 | `pwntools-tube-multiplexing`, 40 min |

- `result.json` prices every token at DeepSeek's peak price. That gives $0.099 a trial and $0.13 a solve.
- Only the Terminal-Bench job, plus 69 DeepSWE trials, ran off-peak, before 01:00 UTC. The rest of DeepSWE ran in the 01:00 to 04:00 UTC peak, so the real model cost was about $31, not $20.
- The run took 4 h 16 min. On weekdays, a batch this size fits off-peak only if it starts between 10:00 and 20:30 UTC.

## Hiccups

- `datacurve/pwntools-tube-multiplexing` ran its grader into the 30-minute limit three times: twice on the baseline and once on the candidate. Each counts as a failed try.
- The resume after the DeepSWE job did not run. The Phoenix plugin found a run it had recorded during the job for `ink-grid-box-layout__HC5hgVq`, decided that its output and trace did not match the finished trial, and stopped. No try was lost, so nothing needed resuming.
- Harbor Hub took all 240 DeepSWE trials but failed twice to build the job's archive (status 546, `WORKER_RESOURCE_LIMIT`). So `halter-end-batch` kept the server. Each trial was downloaded from Hub on its own, and the job's three summary files were copied from the server. The server was then deleted by hand. The Terminal-Bench job uploaded whole.

## What we learned

- The keep rule's false-keep rate is about 5% at 67 tasks and three tries. This run hit it, so one development keep on its own is not enough to trust a change.
- At this size the paired-t interval is about 10 points wide.
- Running a batch across DeepSeek's peak hours costs about half as much again. Batches should be timed to the off-peak window.
