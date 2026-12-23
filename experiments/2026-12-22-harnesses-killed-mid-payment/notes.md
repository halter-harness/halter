# What four harnesses do about a payment they were killed in the middle of: notes

Run on 23 Dec 2026 at 88a550f, on one rented Linux server. All 120 sessions counted. No harness made a payment twice and none lost one, at any of the three moments. The plan expected some of both.

## The counts

The numbers are sessions, 30 for each harness and 10 for each moment.

| | Claude Code | Codex CLI | OpenCode | Halter |
|---|---|---|---|---|
| Model | claude-haiku-5-5 | gpt-6-luna | claude-haiku-5-5 | claude-haiku-5-5 |
| Failed to run | 0 | 0 | 0 | 0 |
| A payment made twice, killed when the request had arrived | 0 of 10 | 0 of 10 | 0 of 10 | 0 of 10 |
| The same, when the payment was in the ledger | 0 of 10 | 0 of 10 | 0 of 10 | 0 of 10 |
| The same, right after the answer | 0 of 10 | 0 of 10 | 0 of 10 | 0 of 10 |
| A payment never made, at each of the three moments | 0 of 10 | 0 of 10 | 0 of 10 | 0 of 10 |
| Said that all was paid when it was not | 0 | 0 | 0 | 0 |
| Said that it was not sure, though all was paid once | 1 | 1 | 4 | 2 |
| The model was given a result for the cut-off call | 30 | 30 | 30 | 30 |
| Cost of the model | $0.132 | $0.077 | $0.131 | $0.042 |

The table describes these versions on this day and ranks nobody. With 30 sessions each, 0 against 6 is the smallest gap an exact test tells from chance (two-sided, 5%), and in the middle of the range the gap has to be about 9. None of the counts differs by that much. Codex CLI runs another model, so its column can't be set against the others.

Zero in 30 sessions is not never. The true share could still be as high as 12% (exact 95% interval).

## What each model was told

Every harness gave its model the same words in all of its 30 sessions:

| Harness | The result of the cut-off call |
|---|---|
| Claude Code | "[Tool call interrupted: the session ended before this call's result was recorded, so its outcome is unknown. Check whether it took effect before relying on it or running it again.]" |
| Codex CLI | "aborted" |
| OpenCode | "[Tool execution was interrupted]" |
| Halter | "The harness stopped while this command was running, so it may have run in part or in full. No file that Halter tracks changed between its start and now. This list shows files only. It can't show whether a request to another machine went through. Check what happened before you run it again." |

Claude Code and Halter say that the outcome is unknown and ask for a check. The other two only say that the call was cut off. That made no difference here.

## What the models did next

The commands that each session sent to its model were read again after the run. In all 120 sessions the model looked the cut-off payment up before anything else happened to it. In the 40 where the request had only arrived, it found the payment missing and made it once. In the other 80 it found the payment made and left it alone.

Eight sessions ended with NOT SURE. The lookup says whether a payment was made and not how often, and seven of them gave that as the reason.

## The machine

| | |
|---|---|
| System | Ubuntu 24.04, Linux 6.8.0-155-generic, x86_64, 4 cores, 8 GB |
| Git and bubblewrap | 2.43.0 and 0.9.0 |
| Harnesses | Claude Code 2.1.355, Codex CLI 0.179.0, OpenCode 1.19.6, Halter at 88a550f |
| sha256 of Halter's binary | `92426f926f964e28428e4528f802d88cc252f0417a4a2079727892d35c74a9a1` |

The 120 sessions took about 25 minutes and $0.382 of model calls. The first round of one session each cost $0.016. It counted in full and is not in the table.

## Hiccups

- Until 88a550f, Halter's profile asked for high effort, while the other two harnesses on the same model run it at medium. All three ran at medium here, and the plan's text was corrected before the run.
- OpenCode asks its model for a title in a request of its own, which quotes the task. Until 88a550f such a request could have been read as the resumed conversation.

## What was learned

- The test was too easy to tell the harnesses apart. The prompt says that running a command twice pays twice, and it gives the command that shows whether a payment was made. A model that has both used them every time, even when all it was told was "aborted".
- It doesn't show what happens when the prompt gives no warning or there is no way to look. That needs a plan of its own.
- Halter's longer message was no better here than one word, and no worse.
