# Task checks: notes

Harbor's nop and oracle agents ran twice on each of the 202 tasks: 89 from Terminal-Bench 2.1 and 113 from DeepSWE v1.1. This was 808 trials on 17 Dec 2026, from 05:02 to 06:57 UTC. The run used one rented server with 32 vCPUs and 128 GB of memory, on Harbor's Docker backend, with 12 trials at a time. No model was called. The server cost $3.67 for about three hours, setup and uploads included.

A DeepSWE oracle trial ran first, before the checks, to prove the sealed network works on this server. It scored 1.

## Results

| Benchmark | Agent | Tries | Reward 1 | Reward 0 | Ended with an error |
|---|---|---|---|---|---|
| Terminal-Bench 2.1 | nop | 178 | 1 | 177 | 0 |
| Terminal-Bench 2.1 | oracle | 178 | 166 | 12 | 6 `NonZeroAgentExitCodeError`, 2 of them at reward 1 |
| DeepSWE v1.1 | nop | 226 | 0 | 226 | 0 |
| DeepSWE v1.1 | oracle | 226 | 224 | 2 | 0 |

Two counts need explaining:
- The 6 errors on Terminal-Bench are counted as graded tries, as the error rules say, so they are also in the reward columns.
- Two trials hit failures that had nothing to do with their tasks, so they were run again:
  - Docker Hub answered an image pull with a server error.
  - A container failed to start.
  Harbor ended each with a bare `RuntimeError` before the agent started, and both passed on the second run. The table counts the second run.

## Removed tasks

9 tasks failed a check and are removed in the split file:

| Task | Check failed | Why, from the trial's logs |
|---|---|---|
| terminal-bench/largest-eigenval | nop scored 1 once | The grader passed work left undone on one try |
| terminal-bench/build-cython-ext | oracle scored 0 twice | The repository's own tests fail after the reference solution |
| terminal-bench/portfolio-optimization | oracle scored 0 twice | The speed test wants 1.2x and the solution reached 0.96x on this machine |
| terminal-bench/qemu-startup | oracle scored 0 twice | The grader's `apt-get` asks Debian 11 for package versions it no longer serves (404) |
| terminal-bench/qemu-alpine-ssh | oracle scored 0 twice | The same Debian 11 404s |
| terminal-bench/git-multibranch | oracle error twice | The solution calls `tmux`, which the image lacks |
| terminal-bench/mcmc-sampling-stan | oracle error twice | The solution loads the R package `rstan`, which the image lacks |
| terminal-bench/protein-assembly | oracle error twice | The solution's own DNA optimizer can't meet its translation constraint, exits with an error and writes no output |
| datacurve/eicrud-keyset-pagination-cursor | oracle scored 0 twice | 0 of 14 target tests pass after the reference solution |

## The split

`halter-split-tasks` drew `experiments/splits/harness-board-2026-12.json` from these jobs, the two datasets at the plan's Hub revisions, `experiments/splits/harness-board-families.toml` and seed 2731709676. The seed is the first 8 hex digits of the sha256 of this experiment's `plan.toml` as merged.

| Benchmark | Dev | Held-out | Removed |
|---|---|---|---|
| Terminal-Bench 2.1 | 27 | 54 | 8 |
| DeepSWE v1.1 | 40 | 72 | 1 |
| Total | 67 | 126 | 9 |

## What we learned

- The run took under 2 hours, not the 15 to 20 the plan budgeted from the board's trial times. The board times are for agents that work; nop and oracle trials only start a container and run the grader.
- On a fresh Ubuntu server, Harbor needs `docker-buildx` to build its network-sealing helper, and Harbor Hub needs a claimed username before it accepts an upload. The server setup script now does both.
- Image registries fail now and then. A trial whose sandbox never started is now cleared and run again before the job's resume.
- Two of the removed tasks fail because Debian 11 package versions are no longer served. Their result depends on the date, so the split cannot keep them.
