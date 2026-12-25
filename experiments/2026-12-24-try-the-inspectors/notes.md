# The inspectors on eight finished tries: notes

## Result

The run did not pass, so the long run waits. On 25 Dec 2026 all 20 inspections were counted, with none lost and no failed model call. Every rebuilt try got the grade it had before, the judge answered on every try that needed it, and the first half chose `tries-the-points.md`. But only 4 of the 20 ended with a report, where the plan asked for 16. The other 16 ended at the limit of 20 turns while they were still testing.

| Model | Inspections | Ended with a report | Turns | Minutes | Cost of one, at listed prices |
|---|---|---|---|---|---|
| deepseek-flash | 12 | 0 | 20 each | 1.2 to 3.7 | $0.03 to $0.08 |
| Qwen4-35B-A3B | 4 | 0 | 20 each | 1.0 to 1.8 | $0.01 to $0.02 |
| Claude Opus 5.6 | 4 | 4 | 6 to 10 | 1.0 to 4.1 | $0.36 to $0.74 |

The inspections cost $2.72 and the judge $0.36.

## What we learned

- **The limit was a guess, and it was wrong.** The inspectors listed 22 to 74 points for one try. The open models ran about one command in each turn, so 20 turns could not cover their lists. Opus ran several commands in one turn.
- **Nothing told the inspector that there was a limit.** So it had not reported what it had seen by then. deepseek-flash made its only three reports in its last turn.
- **The counts of faults say nothing about the open models**, since they were cut off in the middle.

`2026-12-25-how-long-inspections-take` runs the same arms with nothing but a guard to end them, and its numbers set the limits. The plan of `2026-12-24-what-inspectors-find` changes with them.

## The run

A rented server with 16 CPUs in Seattle, 16 minutes from the first inspection to the last, on commit 03e3ecd9f120d20d732d958a945f7195e71e08d8. The archive of the tries has the sha256 204f437c9d4effeba0dc0c53a8d0a1c19e192c48ce384604bc77d4cdf74f28a7. The jobs are on Harbor Hub under the name of this folder.
