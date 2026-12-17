# Pilot, mini-swe-agent against Halter: notes

mini-swe-agent 2.4.6 (baseline) and Halter (candidate) ran on the same model, one try each, on the first 2 development tasks of each benchmark: 8 trials on 17 Dec 2026, from 19:54 to 21:20 UTC, in the same batch and on the same server as the pilot of Halter against itself.

## Result

`not-proven`, decided by no rule. Four tasks are far too few for any rule to fire.

| Benchmark | Task | mini-swe-agent | Halter |
|---|---|---|---|
| Terminal-Bench 2.1 | bn-fit-modify | 1 | 1 |
| Terminal-Bench 2.1 | tune-mjcf | 1 | 1 |
| DeepSWE v1.1 | pwntools-tube-multiplexing | 0, grader timed out | 1 |
| DeepSWE v1.1 | valibot-recursive-schema-composition | 0 | 1 |

## Cost and time

| Arm | Model cost, off-peak | Tokens | Mean minutes |
|---|---|---|---|
| mini-swe-agent | $0.39 | 45.8 M cached input, 0.26 M uncached, 0.35 M output | 20.6 |
| Halter | $0.13 | 6.9 M cached input, 0.11 M uncached, 0.15 M output | 4.7 |

Harbor sets mini-swe-agent's cost tracking to ignore errors, so it records no cost. `halter-result` prices both arms from their tokens, at DeepSeek's peak price, so `result.json` shows twice these costs. On `valibot-recursive-schema-composition` mini-swe-agent worked for 33 minutes and read 38.6 M cached tokens without solving it. Halter solved it in 10 minutes on 5.4 M.

## What we learned

- A reference agent runs through the same plan, job files and result as Halter, with its model given as `deepseek/deepseek-flash`.
- mini-swe-agent's grader timeout on pwntools is the same hang as in the pilot of Halter against itself, so the task is kept and the timeout counts as a fail.
