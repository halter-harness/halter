# A job or the shell: notes

## Result

Both models pass, on 25 Dec 2026. All 42 sessions ended as completed and none was lost.

| | deepseek-flash | Claude Opus 5.6 | Needed |
|---|---|---|---|
| Sessions with the right tool first | 29 of 30 | 12 of 12 | 27 and 11 |
| Sessions with a command that sleeps to wait | 0 | 0 | 0 |
| Sessions with no answer in a reply that ends the work | 0 | 0 | 0 |
| Sessions with a process left on the machine | 0 | 0 | 0 |
| Least share read from the cache after a full wait | 102% | 99.9% | 90% |

What the plan makes of it:

- **The tool's description stays as it is**, and no second run is needed.
- **The longest wait stays at four minutes.** There were six full waits, four of deepseek-flash and two of Opus 5.6, one in each session of long-checks that used a job. The share can pass 100%, since the next request also reads the reply that came after the one before.
- **Halter never had to remind a model of a job.** It does so only for a job with no ports. A server may stay up, and in 13 sessions one did until the session closed and stopped it.

## The one wrong pick

In one of five sessions of long-checks, deepseek-flash ran the eight minutes of checks with `shell` and a time limit of 600 seconds. Its own words before the call were "Let me start the checks in the background". It did the other work after the checks had ended, not beside them.

Its last reply held the right answer and a false line: that the checks "actually finished right away rather than taking eight minutes". The result of a `shell` call holds the exit code and the output, and not how long the command ran, so nothing had told the model.

## Other things seen

- In all seven sessions of report-server, the model asked for port 8500 first and was told that another program holds it. Each then started the server on 8501.
- From inside the sandbox port 8500 looks free. Some models looked, saw nothing there and still went by what Halter had said.
- One of 83 calls of the job tool was refused for its form: a start by deepseek-flash that also held `seconds`, a field of a wait. Its next one was right.

## What these numbers can't say

- The six tasks are short and made up, and each names its program. Nothing here shows how a model picks in longer work, or that it finishes more of it.
- Opus 5.6 did each task twice, which is enough for the bar of the plan and not for a rate.

## The run

- Build: c72787e1430a87a55eef2da21a057acda439b072, a clean build, in every session's record.
- Models, as each provider names them in its replies: `deepseek-flash` and `claude-opus-5-6`.
- Machine: a rented server with 8 cores, Ubuntu 24.04.5, Linux 6.8.0-155, bubblewrap 0.9.0 and Python 3.12.3.
- Time: 16 minutes, from 00:14 to 00:30 UTC.
- Cost: $0.41 at the prices of the profiles, $0.04 for deepseek-flash and $0.36 for Opus 5.6. One greeting to each model before the run, to try its profile, is not in it.

## Changes to the plan

- 24 Dec 2026, before any session: the profile of Opus 5.6 names its effort, medium. Halter refuses an Anthropic profile without one.
