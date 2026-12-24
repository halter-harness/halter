# Notes

Run on 24 December 2026 on the owner's Mac (Apple silicon, macOS kernel 25.5.0, Python 3.14.7, cargo 1.98.0) with the build of commit 3aff5870. The model id was `deepseek-flash`. The counts are from `counts.py` and `watch.sh`, and the record stays on the Mac.

**The session ended as completed with the check passed, after a kill on the way. It was far shorter than planned: 9 minutes of work, $0.23 and 2 compactions, where the plan expected hours and 4 compactions or more.** It shows that the parts work together with a real model. It doesn't show that Halter can work for hours.

## What happened

All times are UTC.

| Time | What |
|---|---|
| About 19:13 | The prompt starts. The check fails before any work, as it should |
| 19:21:29 | `watch.sh` kills Halter with signal 9 while `python3 check.py` runs, after the second compaction |
| 19:33:46 | The owner opens the session again. The prompt that was cut off waits, and goes on when they say so, 13 seconds later by the report |
| About 19:35 | The prompt ends as completed. The check passes: 649 of 649 examples the same in HTML, 647 of 647 in reStructuredText, 649 of 649 in JSON |

The port is 18 files with 8,970 lines, about 4,000 of them in two files that are mostly generated tables.

## The counts

| Count | Result |
|---|---|
| Compactions | 2, at lines 123 and 205 of the record |
| Calls for notes that brought none | 0 of 2 |
| Tool calls that open a saved file | 0 of 80 |
| Runs of the check | 2: exit 1 before the work and exit 0 at the end |
| How the prompt ended | Completed |
| Facts of the report that differ from the record or the files | 0 of those held against each other, listed below |
| Minutes with caffeinate while a prompt ran | 9 of 9 looks |
| Minutes with caffeinate while none ran | 0 of 23 looks, the stopped first start included |
| Caffeinate 5 seconds after the kill | Gone |
| The bell | Not known. The owner was at other windows and didn't notice whether it rang |

The report was held against the record and the project:

- The lines of the compactions, the runs of the check and the prompt are the same as in the record.
- The 18 files it names are the 18 that changed, and its 8,970 added lines are the sum of their lines. Nothing changed in `python/`, `spec.txt` or `check.py`.
- It gives 12 minutes and 18 seconds with no Halter running. `watch.sh` saw the kill at 19:21:29 and the new start at 19:33:46.
- Its cost, $0.2261, is the one on the screen.

After the kill the model was told that the command may have run in part or in full. It looked at the build first and then ran the check again.

## What it shows and what it doesn't

It shows, once and with a real model: two compactions with notes, after which the work went on to its end. A kill during a command, a resume by hand and the end of the same prompt. The user's check before and after the work. A report that agrees with the record. A Mac kept awake for the prompt and for nothing else.

It doesn't show:

- **Hours of work.** `deepseek-flash` made its 80 calls in 8 minutes of model time. In so short a time a Mac would not have gone to sleep by itself, so caffeinate was seen to run, not to be needed.
- **Many compactions.** Digests are shortened when they pile up, and two are too few to say how that goes.
- **Going back to a saved file.** The model never needed one, so nothing is known about whether it would.
- **A check that sends the model back.** The model ran the check itself before it said that it was done, so Halter's own run passed at once.
- **Coming back without a person.** Halter stood still for 12 minutes after the kill, until the owner opened it and let the prompt go on. The terminal UI always waits for that.
- **The bell.** Nobody was looking or listening when the prompt ended, and the gate asked no question.
- **An outage of the model.** None came.

## What went wrong

- The first start was stopped before a prompt, at no cost. The owner's own policy file turns checkpoints off, and without them the report misses what commands change. The run then got a Halter home of its own, with no policy file in it.
- Selecting text on Halter's screen replaced the prompt on the clipboard, so the first paste brought something else.
- After the kill the terminal tab could not be used: it still reported each movement of the mouse as text. A program killed with signal 9 can't put the terminal back. The session was opened again in a new tab.

## What we learned

- The size of the work was guessed too high. A library of 2,700 lines is minutes of work for this model.
- "Needs a look" named 5 commands, and only the one that the kill cut off was worth a look. The other 4 failed on the way and never ran again in the same words: a file outside the sandbox, two scripts in which the model edits or compares by its own means, and one with an unclosed quote. The report does what its design says there. After a check that passed with no file changed since, those rows say little.
