# How sessions end and how tools fail: notes

## deepseek-flash

Counted on 18 Dec 2026 with `halter-failure-mix` at 5314d28, the first commit on main that holds it, over the two job folders of `experiments/2026-12-17-halter-against-itself`. Both lock files match the sha256 in that run's `result.json`: terminal-bench `54c5662c…d14a`, deepswe `bdc1227d…c5b9`. Every record was read, so the stop rule did not apply. The command and both folders cost nothing to count.

### The three guards

All 402 trials have a graded result: 162 on Terminal-Bench, 240 on DeepSWE. 91 sessions failed the grader.

| Pattern | Sessions | Share of 402 | Threshold | Built for deepseek-flash |
|---|---|---|---|---|
| Ended completed and failed the grader | 83 | 20.6% | 5% | Yes: the finish check |
| Failed with an empty last reply | 0 | 0% | 5% | No |
| Failed with the same call three or more times in a row | 0 | 0% | 5% | No |

The finish check is far past its threshold on both benchmarks: 19 of 162 on Terminal-Bench (11.7%) and 64 of 240 on DeepSWE (26.7%). The scratch count before the command found 1 empty last reply and 1 call made twice in a row. Neither is counted under the plan's definitions: that empty last reply ended a session that passed (adaptive-rejection-sampler), and a repeat counts at three calls in a row.

### Driving the tools

20,022 tool calls over 17,536 replies. 1 call was malformed, 20 were rejected because their input did not fit the tool, 27 shell commands ran out of time, and 1,125 ended with a non-zero exit (6.1% of 18,530 shell commands; a non-zero exit is often a test that fails, not a broken command). The model drives the tools.

### Writing files

| Route | Writes |
|---|---|
| Edit tool | 1,490 |
| Script (python, perl, node and so on) | 2,009 |
| Here-document | 1,570 |
| Redirect | 411 |
| In-place edit | 116 |
| Copy or move | 44 |
| Patch | 8 |
| Other | 1 |

The edit tool carries 1,490 of 5,649 writes, 26.4%. That is within one part in ten of the 25% threshold, so it is reported as close, as the plan asks. The second condition decides it: 35 of 1,490 edit calls failed, 2.3%, far under 1 in 10. So no second edit format is tested on deepseek-flash. The 35 failures by cause: 10 text not found, 1 text found more than once, 6 no such file, 17 input that did not fit the tool, 1 other.

1 of 4,159 shell writes stopped on a syntax error, 0.02%, against a threshold of 1 in 10. No whole-file tool is tested on deepseek-flash.

### Output

20.5 M output tokens. Of the characters the model wrote, 75.8% were reasoning (60.0 M of 79.2 M), and 16,490 of 17,536 replies carried some. That is the part a lower reasoning effort can cut.

## Qwen4 35B-A3B

Counted on 21 Dec 2026 with `halter-failure-mix` at 5314d28, over the two job folders of `experiments/2026-12-18-qwen4-against-itself`. Both lock files match the sha256 in that run's `result.json`: terminal-bench `9c6afa13…bfece`, deepswe `c19b2d3e…11516`. The DeepSWE folder is its 240 trials from Harbor Hub with the job's own files copied from the server, since Hub failed to build that job's archive. Every record was read, so the stop rule did not apply. The count at today's main gives the same numbers, plus zero guard messages.

### The three guards

All 402 trials have a graded result: 162 on Terminal-Bench, 240 on DeepSWE. 192 sessions failed the grader.

| Pattern | Sessions | Share of 402 | Threshold | Built for Qwen4 |
|---|---|---|---|---|
| Ended completed and failed the grader | 137 | 34.1% | 5% | Yes: the finish check |
| Failed with an empty last reply | 5 | 1.2% | 5% | No |
| Failed with the same call three or more times in a row | 0 | 0% | 5% | No |

The finish check is past its threshold on both benchmarks: 36 of 162 on Terminal-Bench (22.2%) and 101 of 240 on DeepSWE (42.1%). As expected, Qwen4 claims done on failed work far more often than deepseek-flash (20.6%).

### Driving the tools

28,610 tool calls over 26,454 replies. 3 calls were malformed, 7 were rejected because their input did not fit the tool, 42 shell commands ran out of time, and 1,541 ended with a non-zero exit (6.5% of 23,619 shell commands). The model drives the tools.

### Writing files

| Route | Writes |
|---|---|
| Edit tool | 4,990 |
| Here-document | 2,325 |
| Script (python, perl, node and so on) | 1,527 |
| In-place edit | 473 |
| Redirect | 435 |
| Copy or move | 86 |
| Patch | 8 |
| Other | 0 |

The edit tool carries 4,990 of 9,844 writes, 50.7%, past the 25% threshold. The second condition decides it: 193 of 4,990 edit calls failed, 3.9%, under 1 in 10. So no second edit format is tested on Qwen4. The 193 failures by cause: 103 text not found, 15 text found more than once, 69 no such file, 6 input that did not fit the tool, 0 other.

8 of 4,854 shell writes stopped on a syntax error, 0.16%, against a threshold of 1 in 10. No whole-file tool is tested on Qwen4.

### Output

19.8 M output tokens. Of the characters the model wrote, 65.4% were reasoning (44.7 M of 68.3 M), and 17,324 of 26,454 replies carried some.
