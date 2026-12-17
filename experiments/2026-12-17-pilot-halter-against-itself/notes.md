# Pilot, Halter against itself: notes

The same Halter build ran as both arms, one try each, on the first 6 development tasks of each benchmark: 24 trials on 17 Dec 2026, from 17:47 to 19:54 UTC. It ran in one batch with the reference pilot, on one rented server with 32 vCPUs and 128 GB of memory, on Harbor's Docker backend, at DeepSeek's off-peak price.

## Result

`not-proven`, decided by no rule, as expected when both arms are the same build.

| Benchmark | Baseline solved | Candidate solved |
|---|---|---|
| Terminal-Bench 2.1 | 5 of 6 | 6 of 6 |
| DeepSWE v1.1 | 5 of 6 | 5 of 6 |

The arms split on three tasks: `terminal-bench/bn-fit-modify` and `datacurve/quill-shared-toolbar-focus` went to the candidate, and `datacurve/pwntools-tube-multiplexing` went to the baseline, after the candidate's grader timed out (below). Three one-try flips in 12 tasks between two identical builds is the noise the larger runs are planned against.

## Cost and time

| Benchmark | Halter trials | Model cost, off-peak | Per trial | Mean minutes |
|---|---|---|---|---|
| Terminal-Bench 2.1 | 12 | $0.13 | $0.011 | 7.6 |
| DeepSWE v1.1 | 12 | $0.80 | $0.067 | 11.3 |

Halter's own cost meter and `result.json` both price tokens at DeepSeek's peak price, so they show twice what this off-peak run cost. The longest trial was `terminal-bench/caffe-cifar-10` at 52 minutes, most of it training.

## Hiccups

- The first start failed: Phoenix 23 in Docker wants a login by default, so the Phoenix plugin's dataset upload got a 401 and every job failed before any model call. The batch script now starts Phoenix with logins off and probes its API.
- `datacurve/pwntools-tube-multiplexing` ran its grader into the 30-minute limit on the candidate's work, and again when the resume ran it. On the task checks this grader finished in under 30 seconds on the reference solution, and it graded the baseline's work in normal time, so the agent's code hangs the tests. A grader timeout now counts as a failed try, not a lost one, and is not run again. Before that change `halter-result` called this run void.

## What we learned

- The batch command carries a comparison from plan to result on a fresh server, uploads every job and deletes the server.
- Both arms of a task ran side by side under their own names, the sealed DeepSWE trials reached the model, and all 24 traces pass Harbor's trajectory check.
- The relabelling check kept 12.95% of its random deals of the two arms, against about 5% for a sound keep rule. With 12 tasks and three flips, most relabelled differences are 0 and the paired-t interval swings with each deal, so this says little about the rule at full size. The baseline run of Halter against itself, at full size and three tries, is the check that counts: it passes when 3% to 7% of the deals are kept.
- Terminal-Bench 2.1's development tasks are close to solved for this model: 11 of 12 here. The larger runs will find most of their signal on DeepSWE.
