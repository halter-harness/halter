# What an inspector finds in finished work: notes

## Result

deepseek-flash passes the plan's test on failed work found. Whether it passes the one on good work blamed is open, since that was judged for the first half only. It keeps the instructions that have it try the points. Qwen4-35B-A3B is out. No inspector is built into a session on these numbers yet: deepseek-flash misses too much, and better instructions are to be tried first. On 25 and 26 Dec 2026, 466 of 483 inspections finished. 12 of Claude Opus 5.6 were refused at a spending limit, and the deadline cut off 5. Every try that was inspected got the grade it had before. The choice of deepseek-flash was taken back on 27 Dec, as the changes below say.

The first half was judged as planned:

| Instructions, with deepseek-flash | Failed work found | 90% range | Good work blamed | 90% range | Good work with a true finding | True findings |
|---|---|---|---|---|---|---|
| Tries the points (chosen) | 10 of 51 | 7% to 37% | 5 of 48 | 4% to 18% | 37 of 48 | 184 of 195 |
| Looks past the example | 11 of 51 | 12% to 33% | 7 of 48 | 6% to 25% | 40 of 48 | 219 of 233 |

The second half was not judged. Claude read each finding on failed work beside the hidden tests that failed, and counted the clear matches and then the possible ones too:

| Model | Counted, of planned | Failed work found | 90% range | Good work with any finding | Cost of one, at listed prices |
|---|---|---|---|---|---|
| deepseek-flash | 105 of 105 | 9 to 14 of 51 | 11% to 27%, or 18% to 41% | 38 of 54 | $0.08 |
| Qwen4-35B-A3B | 105 of 105 | 4 to 6 of 51 | 2% to 17%, or 4% to 24% | 8 of 54 | $0.04 |
| Claude Opus 5.6 | 58 of 75 | not counted | | 18 of 19 | $0.50 |

The upper end for Qwen4-35B-A3B stays below 25% on both counts. For deepseek-flash it stays above on both, so failed work found doesn't put it out. The plan's other test, on good work blamed, can't be answered: nobody checked whether the findings on its 38 good tries are true. In the first half the lower end was 4%, and the limit is 15%.

The inspections cost $65.40 and the judge $7.99.

## Changes to the plan

- 26 Dec 2026: the second half is decided on without its judge. Claude's reading replaces it. It is weaker: the reader knew which model made a finding, looked at the hidden tests' output in short form, and did not check whether findings on good work are true.
- 26 Dec 2026: the missing inspections of Claude Opus 5.6 are not run again. They decide only whether the docs name a stronger inspector, so the docs name none on the strength of this run.
- 27 Dec 2026: deepseek-flash is out after all, and no inspector is built into a session. A judge read the second half in `2026-12-26-settling-doubts-on-other-tasks`, on new inspections with the same instructions, build and model. It counted 3 of 51, with a 90% range of 2% to 13%, which is below the 25% of the plan. Leaving the judge out here to save its cost is what kept deepseek-flash in.

## What we learned

- **An inspector misses about four in five failures.** The failures it finds lie in few tasks. In the first half the judge said of 13 of the 51 that the task and the work alone don't show the fault. Of the other 38 the chosen instructions found 9.
- **Most misses are easy tries that worked.** Claude read the other 29 of those 38. In 20 the inspector tried the point in a plain way and never in the harder one that fails. In 4 it thought of the harder one, took it for fine and didn't run it. In 5 it saw the fault and didn't report it.
- **Nearly every finding is true, also on work that passed.** Three in four passing tries had a real fault that the hidden tests don't check. An inspector will send most work back for another round, so whether that pays has to be measured in whole sessions.
- **The check on findings throws little away.** No finding of deepseek-flash was dropped for good, and five of Qwen4-35B-A3B were.
- **The Claude workspace reached its spending limit.** 12 inspections of Claude Opus 5.6 ended on that refusal. A run's checklist has to look at the workspace's limit as well as the balance.
- **Ten hours were too few.** The deadline cut off five inspections. Hidden tests that hang take 30 minutes each to time out, and small jobs waited for their slowest try.
- **The reading tool refuses a job that the deadline cut.** One job had 7 of its 8 inspections, and it was read from a copy whose lock file no longer named the eighth.

## The run

A rented server, ten hours. The builds were made from commit 1985faded68d2b226f4ca40634efb865720bd5e5. The archive of the 204 tries has the sha256 604a664a6d4bb16471132a1c32f17f2bf48383ca4bdba8332d55d412f249d73e. The jobs are on Harbor Hub under the name of this folder.

The hosts named no dated release. Each reply came from the model that was asked for: `deepseek-flash`, which is an alias, with the backend id `73542ed2c8053d571c85d712aa4ac397` on all 8,904 replies, `Qwen/Qwen4-35B-A3B` and `claude-opus-5-6`. The releases weren't looked up on the day, so the plan's pin of the models isn't met for the two open ones.
