# mini-swe-agent against Halter: notes

mini-swe-agent 2.4.6 (baseline) and Halter (candidate) ran on the same model, two tries each, on all 67 development tasks: 268 trials on Sunday 20 Dec 2026, from 05:44 to 10:38 UTC. They ran on one rented server with 64 dedicated cores and 128 GB of memory, using Harbor's Docker backend. No try was lost.

## Result

`not-proven`, decided by no rule. On score the two harnesses tie. On cost Halter is clearly cheaper.

| Benchmark | Tasks | mini-swe-agent solved | Halter solved |
|---|---|---|---|
| Terminal-Bench 2.1 | 27 | 50 of 54 (92.6%) | 46 of 54 (85.2%) |
| DeepSWE v1.1 | 40 | 58 of 80 (72.5%) | 61 of 80 (76.3%) |
| Both | 67 | 80.6% | 79.9% |

- The paired difference is -0.7 points, with a 90% paired-t interval of -7.7 to 6.2. It spans 0, so the score rule does not fire, and neither does any other rule.
- Per benchmark, neither interval clears 0. Terminal-Bench gives -17.3 to 2.5, and DeepSWE gives -6.0 to 13.5.
- The hypothesis, that Halter solves more, is not shown. The pilot's 4 of 4 against 2 of 4 was luck at that size.
- The arms' solved counts differ on 7 of 27 Terminal-Bench tasks and 12 of 40 DeepSWE tasks. mini-swe-agent solved `mteb-retrieve` and `scriggo-method-declarations` on both tries, and Halter on neither.
- Nobody solved three tasks: `datacurve/bandit-structured-nosec-directives`, `datacurve/pwntools-tube-multiplexing` and `datacurve/termenv-preserve-ansi-resets`.

## Cost and time

| Arm | Model cost, off-peak | Per solve, off-peak | Tokens | Mean minutes |
|---|---|---|---|---|
| mini-swe-agent | $13.02 | $0.121 | 1,355 M cached input, 11.7 M uncached, 12.0 M output | 11.0 |
| Halter | $6.78 | $0.063 | 521 M cached input, 6.8 M uncached, 7.0 M output | 7.9 |

- Harbor sets mini-swe-agent's cost tracking to ignore errors, so it records no cost. `halter-result` prices both arms from their tokens at DeepSeek's peak price, so `result.json` shows twice these costs: $26.04 and $13.56.
- The whole run fell on a Sunday, outside DeepSeek's peak, so the real cost is half of `result.json`'s, about $20.
- Halter's cost per solve is lower by $0.09 to $0.14 at peak price, a 90% interval well clear of 0. It is about half of mini-swe-agent's on both benchmarks: $0.030 against $0.056 per solve on Terminal-Bench, and $0.088 against $0.176 on DeepSWE, off-peak.
- mini-swe-agent reads 2.6 times as many tokens as Halter. Neither clears old output in this run, since Halter's benchmark profile has no clearing. mini-swe-agent makes 1.6 times as many model calls, 72 a try against 44, and each call sends 1.6 times as much, 142 K tokens against 89 K.
- Halter ended 131 of its 134 tries itself and 3 at its cap of 150 turns: both tries of `scriggo-method-declarations` and one of `wasmi-trap-coredumps`. On all three the grader found none of the task's new tests passing. Of the 131 tries where it said it was done, 18.3% failed the grader.
- mini-swe-agent ran into the task time limit once, exited with an error once, and its grader timed out once, all counted as fails. Halter's grader timed out twice, both on `pwntools-tube-multiplexing`.

## Hiccups

- The first start failed because the saved DeepSeek key was refused. Every trial of both arms ended with an authentication error and no model call. The batch was stopped, a new key was made, and the batch restarted at 05:44 with a new jobs folder.
- At 06:33 the Phoenix plugin stopped the Terminal-Bench job (`HarborPluginError`, its recorded trace did not match one trial). About 11 trials still running ended with `RuntimeError`. Phoenix was removed, and those trials were run again.
- That rerun ran beside the DeepSWE job. With the crash's leftover containers, the two jobs used up Docker's default pool of about 30 networks, and 147 DeepSWE trials ended with `RuntimeError` before any model call. Docker was given a larger address pool, and the trials were run again, one job at a time.
- mini-swe-agent printed the DeepSeek key into one Terminal-Bench trial's log, so `halter-end-batch` refused the upload. The key was replaced with a placeholder in the job files, and the upload went ahead. The key has to be rotated.
- Harbor Hub took all 160 DeepSWE trials but failed to build the job's archive (status 546, `WORKER_RESOURCE_LIMIT`), as in the run of Halter against itself. Each trial was downloaded from Hub on its own, and the job's four summary files were copied from the server. The server was then deleted by hand. The Terminal-Bench job uploaded whole.

## What we learned

- On this model the two harnesses score the same, within about 7 points either way. Halter's edge is cost: it solves as much for about half the price.
- A reference agent that runs in the sandbox with the model key can print the key, so job files are scrubbed before upload.
- The Phoenix plugin is not safe in a batch, and two jobs must never run side by side on one Docker daemon. Batches now run without Phoenix, with a larger Docker address pool, and follow `scripts/batch-checklist.md`.
