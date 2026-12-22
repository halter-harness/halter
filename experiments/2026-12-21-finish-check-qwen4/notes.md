# Screen, the finish check on Qwen4: notes

Halter at e2f7c96 ran Qwen4 35B-A3B on DeepInfra without the finish check (baseline) and with it (candidate), three tries each, on all 67 development tasks: 402 trials on 22 Dec 2026, from 03:47 to 10:12 UTC. They ran on one rented server with 32 vCPUs and 128 GB of memory, using Harbor's Docker backend, 12 trials at a time. No try was lost.

## Result

`not-proven`, decided by no rule. The finish check stays off for Qwen4.

| Benchmark | Tasks | Baseline solved | Candidate solved |
|---|---|---|---|
| Terminal-Bench 2.1 | 27 | 57 of 81 (70.4%) | 59 of 81 (72.8%) |
| DeepSWE v1.1 | 40 | 52 of 120 (43.3%) | 56 of 120 (46.7%) |
| Both | 67 | 54.2% | 57.2% |

- The paired difference is 3.0 points. Its 90% paired-t interval is -3.5 to 9.4, and the bootstrap interval is -3.1 to 9.1. Both hold 0.
- Qwen4's run against itself put 6.0 points between two copies of one build, so a gap of 3.0 is well inside this model's noise.
- 21 tasks went up, 16 went down and 30 stayed the same.
- A solve cost $0.116 with the check and $0.105 without. The 90% interval of that difference is -$0.007 to $0.030, so a change in cost isn't proven either.

## What the check did

- 195 of the 201 candidate sessions got the message, each once. The other 6 ended first: 5 at the task's time limit and 1 at the output limit. No baseline session got one.
- Every session that got the message made at least one more tool call. 50 only read and ran things, and 145 wrote a file. Many of those files are test scripts: 44 sessions used the edit tool on a file outside `/tmp`.
- Qwen4 still called failing work done almost as often. Of the sessions that ended as completed, 82 of 192 failed the grader with the check (42.7%) and 88 of 194 without it (45.4%).
- It does find real bugs. A `dateutil-rfc5545-timezone-interop` session found and fixed two after the message, and passed. A session on `optique-conditional-option-dependencies` found a rule of the task it had not followed and changed the code for it, and still failed 15 of the task's 36 new tests.
- A last reply that says all is well tells nothing about the grade. 61 of the 192 completed sessions wrote "everything holds", a phrase taken from the message itself: 31 of them passed and 30 failed. The model checks the work against its own reading of the task and its own tests, so a wrong reading passes its check.
- What came after the message took 8.4 turns and 1.4 minutes on average, and cost $1.45, 11% of what those sessions cost. That is counted inside each session, so the luck between sessions does not touch it.

## The higher turn cap

Both arms ran with a cap of 400 model calls, where the run against itself had 150.

- 35 sessions went past 150 calls, 16 on the baseline and 19 on the candidate, and 17 of them passed. In the run against itself the old cap ended 31 sessions and all failed.
- Two sessions reached 400, one in each arm, both on `scriggo-method-declarations`. Both passed.
- The 35 sessions cost $7.68, 31% of the run.

## Cost and time

- `result.json` prices tokens at the profile's DeepInfra prices: $24.86 in all, $11.50 for the baseline and $13.37 for the candidate. The cap was $35.
- From each session's third call on, 94.0% of input was read from the cache (2,386 M of 2,538 M tokens).
- The run took 6 h 25 min: 2 h 36 min for Terminal-Bench and 3 h 49 min for DeepSWE.

## Hiccups

- 12 Terminal-Bench tries, 6 in each arm, ran out of their task's time, and 2 candidate tries hit the output limit. All 14 were graded as they stood.
- No model call failed, and none of the 33,507 tool calls was malformed. The run against itself had 5 sessions ended by a NUL byte in a command's output.
- Both jobs came back from Harbor Hub whole, with their `lock.json`.

## What we learned

- Asking once is not enough to stop Qwen4 calling failed work done.
- A comparison of this size can't settle an effect this small. With this run's spread between tasks, a true gain of 3 points would be kept about 2 times in 10, and one of 8 points about 7 in 10. On the 126 held-out tasks at three tries, a true 3 points would be kept about 3 times in 10.
- `result.json` marks the change as worth a confirm because the estimate is not negative. With those odds, a confirm would most likely end `not-proven` too, at about twice this run's cost.
- A check that acts at the end of a session could be measured with far less noise by grading the same session twice, on its work before the message and at its end. Halter does not keep the earlier state today.
