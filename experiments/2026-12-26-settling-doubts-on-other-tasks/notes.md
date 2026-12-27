# Whether settling every doubt finds more on tasks that nobody read for it: notes

## Result

`settles-every-doubt.md` fails three of its four marks, so Halter keeps `tries-the-points.md`, and what changes next is how the inspector works. On 26 Dec 2026 all 210 inspections finished, each rebuilt try got its old grade, and the judge answered for every try that needed it.

| Count | Mark | `settles-every-doubt.md` | `tries-the-points.md` | Met |
|---|---|---|---|---|
| Failed work found, of what can be found | 40% or more | 4 of 17 | 3 of 17 | No |
| Lead in failed tries found | 8 or more | 1 | | No |
| Good work blamed | 8 of 54 or fewer | 16 of 54 | 3 of 54 | No |
| Good work with a true finding | 40 of 54 or more | 49 of 54 | 36 of 54 | Yes |

The other counts:

| Count | `settles-every-doubt.md` | `tries-the-points.md` |
|---|---|---|
| Failed work found, of all 51 | 4, 90% range 2% to 17% | 3, 90% range 2% to 13% |
| Good work blamed, 90% range | 17% to 43% | 2% to 11% |
| Failed work found by doubts alone | 0 | 0 |
| True findings, doubts included | 396 of 548 | 153 of 163 |
| True doubts | 108 of 227 | none given |
| Findings with no mark | 27 | does not ask for one |
| Findings on a piece of good work, and the sure ones | 5.0 and 3.0 | 1.5 and 1.5 |
| Commands in an inspection, median | 47 | 29 |
| Cost of one, at peak prices | $0.14 | $0.085 |

A finding with no mark counts as a sure one. The backend id was 73542ed2c8053d571c85d712aa4ac397 in every reply, as before.

The inspections cost $23.85 at peak prices. They ran on a Saturday, when DeepSeek charges half of that. The judge cost $9.41.

## What we learned

- **The gain of the experiment before did not carry over.** There these instructions found 21 of 38 and here 4 of 17. They had been written after reading how those 38 were missed.
- **By the rule of the long run, deepseek-flash is out.** The plan of `2026-12-24-what-inspectors-find` drops an inspector when the upper end of its 90% range for failed work found is below 25%, and builds none into a session when both open models are out. That run left out the judge for these tries, and Claude's reading by hand kept deepseek-flash in. The judge has now read the same tries, instructions, build and model: 3 of 51, with an upper end of 13%. `settles-every-doubt.md` ends at 17%. This was first said on 27 Dec 2026, after the check in `2026-12-26-checking-what-inspectors-report` had run. No inspector is built into a session.
- **The lead of 8 could hardly be reached.** The judge said that 17 of the 51 failures can be found here, against 38 of 51 in the other half. A plan should count what can be found before it sets a lead. The marks for the share found and for blame are missed without it.
- **Six failures are unknown, not impossible.** For 6 tries of `pwntools-tube-multiplexing` the hidden tests' report could not be read, and the judge then answers that the fault can't be found. Most of the other 28 rest on a detail that the task leaves open, such as what a width of 0 returns or whether a time is a whole number.
- **Misses are often faults that the inspector reasons about and doesn't run.** Claude looked through the commands and the thinking on the 12 failures that neither found. The thinking often lists a possible fault, calls it fine and goes on. Once it named the line at fault and set it aside. Another sentence in the instructions asking for a run has not changed that.
- **The new instructions do prove more real faults.** Of the findings they were sure of, 288 of 321 are true, against 153 of 163 with the old ones. They also give more false ones.
- **A finding marked both SURE and HIGH is nearly always true.** 107 of 108 are, and they blame 1 of 54 good tries. In the experiment before it was 70 of 73, with none of 24 blamed. They also find little of the failed work: 1 of 17 here and 5 of 38 there. This was noticed after both runs, so it needs a test of its own before a session relies on it.
- **Luck between two inspections is as large as what this set out to measure.** `2026-12-24-what-inspectors-find` ran `tries-the-points.md` on these same tries, with the same build and model. Claude read its findings by hand and counted 9 clear finds among the 51, and up to 14 with the possible ones, where the judge now counts 3. Held against the causes that the judge names, 6 of the 9 stand. 3 of those are the ones found again and 3 were missed this time. Of the other 3, 2 are real faults beside the one that the hidden tests hit, and 1 is a try whose test report can't be read. The 5 possible ones were not looked at again in this way.
- **Several inspections find more than one.** The two here found 5 of 17 together, and 7 with the 6 of the earlier run. In the experiment before, the four instructions together found 26 of 38, and the best alone 21.

## The run

A rented server, about four and a half hours. The tries, the build and the judge are the ones the plan pins. The jobs are on Harbor Hub under the name of this folder.
