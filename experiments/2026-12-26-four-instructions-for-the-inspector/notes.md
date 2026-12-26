# Whether other instructions let an inspector find more of failed work: notes

## Result

`settles-every-doubt.md` passes, and it is the only one that does. It goes on to one confirmation on the other half of the tasks, which needs a plan of its own. On 26 Dec 2026 all 248 inspections finished, each rebuilt try got its old grade, and the judge answered for every one.

| Instructions | Failed work found | 90% range | Good work blamed | 90% range | Good work with a true finding | Passes |
|---|---|---|---|---|---|---|
| Mark to reach | 15 of 38 | | 3 of 24 or fewer | | 18 of 24 | |
| The old ones, from the experiment before | 9 of 38 | | 3 of 24 | | 19 of 24 | |
| `expects-faults.md` (baseline) | 20 of 38 | 34% to 75% | 7 of 24 | 13% to 46% | 24 of 24 | No |
| `tries-harder-ways.md` | 20 of 38 | 38% to 66% | 5 of 24 | 8% to 33% | 24 of 24 | No |
| `asks-how-it-could-break.md` | 18 of 38 | 30% to 61% | 5 of 24 | 8% to 33% | 24 of 24 | No |
| `settles-every-doubt.md` | 21 of 38 | 39% to 69% | 3 of 24 | 0% to 29% | 24 of 24 | Yes |

The other counts the plan asks for:

| Instructions | Found by doubts alone | True findings | True doubts | Findings with no mark | Cost of one, at peak prices |
|---|---|---|---|---|---|
| `expects-faults.md` | 3 | 301 of 374 | 78 of 136 | 31 | $0.15 |
| `tries-harder-ways.md` | 1 | 309 of 408 | 78 of 158 | 29 | $0.16 |
| `asks-how-it-could-break.md` | 1 | 304 of 401 | 88 of 167 | 25 | $0.14 |
| `settles-every-doubt.md` | 3 | 301 of 373 | 79 of 133 | 45 | $0.15 |

A finding with no mark counts as a sure one. No inspection ended without a command: the fewest that one ran was 17. The backend id was 73542ed2c8053d571c85d712aa4ac397 in every reply, the same as in the experiment before.

The inspections cost $37.27 at peak prices. They ran on a Saturday, when DeepSeek charges half of that. The judge cost $9.95.

## What we learned

- **What Anthropic has published accounts for most of the gain.** The baseline alone went from 9 to 20. The three additions moved the count by one or two, which is no evidence for any of them.
- **What sets the winner apart is false blame, and that lead is small.** 3 good tries blamed against 5 and 7 can be luck with 24 tries.
- **More faults come with many more reports.** The old instructions gave about 2 findings on a piece of work and these give about 6. On work that passed, `settles-every-doubt.md` gave 5.8, of which 3.2 were marked sure. Four in five were true, against nineteen in twenty before. A session can't send all of them back as if each were equally bad.
- **A doubt is true a little more often than not.** 79 of 133 for the winner, against 185 of 195 of its findings marked sure.
- **Some finds rest on an inference.** 5 of the winner's 21 are tries of `bandit-structured-nosec-directives` where the judge took a gap in the work for the cause of a hidden test whose source it couldn't see. Leaving out that task's 10 failed tries, the old instructions found 8 of 28 and the winner 15.
- **The same work isn't always caught twice.** 13 of the 38 were found by all four, 13 by some and 12 by none. The winner missed 3 that the old instructions had found.
- **What nobody finds lies in few places.** Of the 12, 4 are tries of `bandit-structured-nosec-directives` and 3 of `bandit-interprocedural-taint-checks`, where an assignment inside a larger expression is lost.

These failures were read before three of the four instructions were written, so the counts flatter them. The confirmation is there for that.

## The run

A rented server, about four hours. The tries, the build and the judge are the ones the plan pins. The jobs are on Harbor Hub under the name of this folder.
