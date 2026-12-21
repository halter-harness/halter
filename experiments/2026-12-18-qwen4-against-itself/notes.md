# Qwen4 35B-A3B against itself: notes

The same Halter build (787bad6) and profile ran as both arms, three tries each, on all 67 development tasks: 402 trials, from 21:30 UTC on 20 Dec 2026 to 03:37 UTC on 21 Dec. They ran on one rented server with 32 vCPUs and 128 GB of memory, using Harbor's Docker backend, 12 trials at a time. The model was `Qwen/Qwen4-35B-A3B` on DeepInfra. No try was lost.

## Result

`not-proven`, decided by no rule, as two copies of one build should be.

| Benchmark | Tasks | Baseline solved | Candidate solved |
|---|---|---|---|
| Terminal-Bench 2.1 | 27 | 54 of 81 (66.7%) | 54 of 81 (66.7%) |
| DeepSWE v1.1 | 40 | 45 of 120 (37.5%) | 57 of 120 (47.5%) |
| Both | 67 | 49.3% | 55.2% |

- The paired difference is 6.0 points. Its 90% paired-t interval is -0.3 to 12.2, and the bootstrap interval is 0.0 to 12.0. Both touch 0, so no rule fires, but only just.
- On DeepSWE alone the arms are 10 points apart, with a paired-t interval of 1.4 to 18.6 that clears 0. Both arms are one build, so this is chance. A per-benchmark interval on Qwen4 is not evidence on its own.
- The relabelling check kept 5.0% of its 2,000 random deals of the two arms, inside the planned 3% to 7%. So the rules work at this size on this model too.
- Qwen4 passes 52% of its tries, well under deepseek-flash's 77.4% on this pool and under the plan's 85% line. It has room for a change to show, so GLM-5.3-Flash is not needed.

## How much one build disagrees with itself

- With three tries each, the arms' solved counts differ on 12 of 27 Terminal-Bench tasks and 17 of 40 DeepSWE tasks. deepseek-flash's run differed on 5 and 17.
- A task was solved on every try 28% of the time for the baseline and 27% for the candidate. It was solved at least once 69% and 84% of the time.
- Nobody solved ten tasks: 8 on DeepSWE (`csstree-shorthand-expansion-compression`, `happy-dom-deterministic-intersectionobserver`, `oxvg-structural-selector-preservation`, `quill-shared-toolbar-focus`, `scriggo-method-declarations`, `termenv-preserve-ansi-resets`, `vulture-persistent-analysis-cache`, `wasmi-trap-coredumps`) and 2 on Terminal-Bench (`configure-git-webserver`, `raman-fitting`).
- Qwen4 is noisier than deepseek-flash: the same 6-point gap came within a hair of a keep. A Qwen4 screen needs its confirm before a keep is trusted.

## Cost and time

| Benchmark | Trials | Recorded cost | Mean minutes | Longest |
|---|---|---|---|---|
| Terminal-Bench 2.1 | 162 | $4.64 | 9.3 | `caffe-cifar-10`, 61 min |
| DeepSWE v1.1 | 240 | $12.38 | 10.8 | `boa-hierarchical-evaluation-cancellation`, 84 min |

- `result.json` prices tokens at the profile's DeepInfra prices: $17.02 in all, $0.042 a trial and $0.08 a solve. The plan expected $13 to $29. DeepInfra has no peak hours.
- From each session's third call on, 94.9% of input was read from the cache (1,574 M of 1,659 M tokens).
- The run took 6 h 7 min: 2 h 18 min for Terminal-Bench and 3 h 49 min for DeepSWE. That is about 1.4 times deepseek-flash's 4 h 16 min.

## Hiccups

- Five sessions, 3 on Terminal-Bench and 2 on DeepSWE, ended when DeepInfra refused the next request as `Invalid request`. Each came right after a command printed a NUL byte (a compiled binary, raw image bytes). In this run, all 5 tool results that held a NUL byte were followed by a refused request, and the 610 that held other control characters were not. Halter counts a refused request as its own fault and grades the try as it stood. All 5 failed, 4 on the baseline and 1 on the candidate, so they account for about 1.5 points of the 6-point gap.
- Harbor Hub took all 402 trials, but failed twice to build the DeepSWE job's archive (status 546, `WORKER_RESOURCE_LIMIT`). The fallback that uploads the job's own files then got status 409, so `halter-end-batch` kept the server. A second try an hour later hung. The job's four summary files were copied from the server, the trials were downloaded from Hub, and the server was deleted by hand. The Terminal-Bench job uploaded whole.

## What we learned

- Halter drives Qwen4 with no change: 3 malformed calls in 28,610.
- Qwen4's sessions often end with a claim of done that the grader fails: 137 of 402, 34%. That is what the finish check is for (see `experiments/2026-12-18-failure-mix/notes.md`).
- A command that prints a NUL byte ends a session on DeepInfra. The shell tool's output needs to carry NUL bytes in a form every host accepts.
