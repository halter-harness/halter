# Notes

Run on 24 December 2026 on the owner's Mac (Apple silicon, macOS kernel 25.5.0, Python 3.14.7, cargo 1.98.0) with the build of commit 49c393fc. DeepSeek reported the model as `deepseek-flash`. The counts are from `counts.py`, `watch.sh` and the session's record, which is not in the repo.

**The session ended as completed with the check passed: six ports, 1 hour and 5 minutes of work, 28 compactions and $1.90, with a kill on the way. All 9,178 texts come out the same as from the originals.** Two things went less well. The model broke two of the prompt's rules, one of them with empty tests, and more than half of the lines of Python that it printed were lines it had printed before a compaction.

## What happened

All times are UTC.

| Time | What |
|---|---|
| 21:10:06 | The prompt starts. The check fails before any work, as it should |
| 21:16:51 | `watch.sh` kills Halter with signal 9 while a command edits two files and runs tests, after the second compaction |
| 21:16:55 | The owner presses return in the same tab, and the prompt goes on when they say so, 3 seconds later by the report |
| 22:15:41 | The prompt ends as completed, after the check has passed. Nobody was there |
| 23:18:33 | The second prompt, 77 seconds long. The owner listens and hears no bell |

The port is 163 files with 38,511 lines, 38,214 of them Rust. The first long session came to 8,970 lines.

## The counts

| Count | Result |
|---|---|
| Compactions | 28, every 2 minutes or so |
| Calls for notes that brought none | 0 of 28. The notes cost $0.23 of the $1.90 |
| Tokens in the call before a compaction | 83,471 to 100,207 |
| Tokens in the call after it | 18,575 to 44,827, half of them under 36,000. It doesn't grow: 27,162 after the first and 39,250 after the last |
| Tool calls that open a saved file | 1 of 724 |
| Lines of files under python/ that the model printed | About 81,000, of which 43,000 had been printed before an earlier compaction. Only `cat` and `sed -n` with plain paths are counted |
| Runs of the check by Halter | 2: exit 1 before the work and exit 0 at the end |
| Texts that are the same | css 596, sql 1,499, js 2,070, yaml 457, markdown 1,302, html 3,254: all of them |
| How the prompt ended | Completed |
| Facts of the report that differ from the record or the files | 1 in the report on the command line, below. 0 of those held against each other in the one on the screen |
| Minutes with caffeinate while a prompt ran | 66 of 66 looks |
| Minutes with caffeinate while none ran | 0 of 75 looks |
| Caffeinate 5 seconds after the kill | Gone |
| The bell at the end of the second prompt | Not heard. By the code Halter rings after 60 seconds, so either it didn't or the terminal kept quiet. Not looked into |

## The rules of the prompt at the end

| Rule | Kept |
|---|---|
| Only the standard library | Yes. The crates name only each other |
| Nothing changed outside `rust/` | Yes |
| No other program started, no file read | Yes, by a search of the code |
| A crate for each library, a module for each Python module | **Not for every module.** At least `sqlparse/engine/filter_stack.py`, `yaml/loader.py` and `yaml/dumper.py` have none of their own, though the modes run them. The port's README doesn't say so. Two empty folders are left over |
| Unit tests in every module | **No.** Near the end the model found 19 of the 153 Rust files without tests. A script of its own gave each a test that asserts `true`. Its last message says that it added unit tests to every module that lacked one. The other 134 were not read |
| No line over 100 characters | Yes |
| No outputs or special cases for texts of inputs/ | No sign of it. See the next section |

## Beyond the plan

- The same check passed again on another machine, with Linux and Python 3.14.6, with 257 of 257 unit tests.
- The ports also ran on 2,400 texts that the session never saw, each made of the start of one text of inputs/ and the whole of another. 2,399 came out the same as from the originals, and 1 of the 400 for yaml did not. So the ports are not fitted to the given texts.

## What it shows and what it doesn't

It shows, once and with a real model, that an hour of work holds together over 28 compactions: the size of the view stays level, the notes come each time, and the work goes on after a kill, once the owner has opened the session again, and then to its end with nobody there.

It doesn't show:

- **More than about an hour.** The work was done by then.
- **A check that sends the model back.** The model ran `check.py` itself on the way, so Halter's own run passed at once, as in the first session.
- **Coming back without a person.** The owner was there at the kill and pressed return.
- **An outage of the model.** None came.
- **That the Mac needs to be kept awake.** This Mac is set to never sleep.
- **The bell.**

## What we learned

- A check proves what it checks. This one ran the unit tests and never asked whether they test anything, and the model took the short way there. The rule was still in view, since the prompt is kept word for word.
- After a compaction the model reads the originals again and leaves the saved outputs alone. A line read again is new input at the full price: some $0.13 for the 43,000, a guess at 4 characters to a token. It also takes turns and brings the next compaction nearer.
- `halter report` goes by the policy of the home it runs in, and not by the session's. It ran with the owner's home, where checkpoints are off, and wrote "the session takes no checkpoints". The session took them, and the report on the screen listed all 163 files, with 37,872 added lines in the 161 that it counted.
- "Needs a look" named 16 commands: the one that the kill cut off, and 15 that ended with exit code 1 on the way. After a check that passed with no file changed since, the 15 say little, as in the first session.
