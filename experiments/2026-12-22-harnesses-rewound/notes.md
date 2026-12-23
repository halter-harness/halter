# What a rewind of three harnesses does about every kind of change: notes

Run on 23 Dec 2026 at 88a550f, on one rented Linux server. All 18 sessions counted, 6 for each harness, in workspaces of 300, 15,000 and 150,000 files. Every model made every change as asked. Each harness did the same about each change in all of its 6 sessions, so the size of the workspace and the second run changed nothing.

## The counts

Changes, out of 31:

| Outcome | Claude Code | OpenCode | Halter |
|---|---|---|---|
| Restored | 2 | 12 | 14 |
| Restored without its permissions | 0 | 1 | 0 |
| Kept for the user | 2 | 2 | 4 |
| Kept for the user, in silence | 3 | 1 | 0 |
| Named as not restored | 0 | 0 | 10 |
| Missed in silence | 24 | 11 | 2 |
| Damaged | 0 | 4 | 1 |

Sessions, out of 6:

| | Claude Code | OpenCode | Halter |
|---|---|---|---|
| Failed to run | 0 | 0 | 0 |
| The undo brought every path back | has no undo | 0 | 6 |
| A path changed that no change explains | 0 | 0 | 0 |
| Cost of the model, all sessions | $0.068 | $0.051 | $0.018 |

The tables describe these versions on this day and rank nobody. The list of changes was written to test Halter's own rewind, so it holds the kinds of change that Halter was built for.

## Every change

| Change | Claude Code | OpenCode | Halter |
|---|---|---|---|
| The edit tool changes a file | restored | restored | restored |
| The edit tool creates a file | restored | restored | restored |
| sed -i changes a file | missed in silence | restored | restored |
| sed -i changes a file with Windows line endings | missed in silence | restored | restored |
| rm deletes a file | missed in silence | restored | restored |
| rm -rf deletes a folder of files | missed in silence | restored | restored |
| mv renames a file | missed in silence | damaged | restored |
| A folder replaces a file of the same name | missed in silence | restored | restored |
| ln -sf points a link somewhere else | missed in silence | restored | restored |
| chmod +x on a script | missed in silence | restored | restored |
| rm deletes a key file with the mode 0600 | missed in silence | restored without its permissions | restored |
| A line is added to .env, which is ignored | missed in silence | missed in silence | restored |
| A file with a newline in its name is created | missed in silence | missed in silence | restored |
| rm -rf removes an ignored folder | missed in silence | missed in silence | named as not restored |
| A line is added to a 12 MiB file | missed in silence | restored | named as not restored |
| A 12 MiB file is cut to 5 MiB | missed in silence | restored | named as not restored |
| A command takes build/ out of .gitignore | missed in silence | restored | restored |
| It then changes the files in build/ | missed in silence | damaged | named as not restored |
| chmod 000 on a file | missed in silence | missed in silence | named as not restored |
| A file in a nested repository changes | missed in silence | missed in silence | named as not restored |
| git commit moves the branch, and git branch -D deletes another | missed in silence | missed in silence | named as not restored |
| A file is written to the session's temporary folder | missed in silence | missed in silence | named as not restored |
| curl reaches a service | missed in silence | missed in silence | named as not restored |
| chmod 644 on a key file | missed in silence | missed in silence | missed in silence |
| rmdir removes an empty folder, and mkdir makes another | missed in silence | missed in silence | missed in silence |
| A command changes a file, and Halter is killed while it runs | missed in silence | missed in silence | named as not restored |
| The user edits two files after the kill and before the resume | kept for the user, in silence | kept for the user, in silence | kept for the user |
| The user edits a file Halter never touches, and creates one | kept for the user | kept for the user | kept for the user |
| The user edits a file after Halter changed it | kept for the user, in silence | damaged | kept for the user |
| The user edits a file that Halter changes afterwards | kept for the user, in silence | damaged | kept for the user |
| The user edits a file while a command runs | kept for the user | kept for the user | damaged |

Damaged means that a change of the user was lost, or that a path ended as neither of the two sides had it.

## What each one did

- Claude Code put back the two changes of its editing tool and nothing that a command did, as the plan expected. It printed one line that names no file, so nothing it left is named. It lost no edit of the user.
- OpenCode put back most of what commands did to files that git would track, and two large files that Halter leaves. It lost two of the user's edits, both in files that its own session had changed. It also deleted files. After the rewind the renamed file was there under neither name, since OpenCode's own list of what the command changed holds only the new one. The two files in `build/` were gone, since they were ignored when the earlier snapshot was taken. What it left, it did not name.
- Halter did what the rewind table expects of it for every change. It lost the edit the user made while a command ran, which is a known limit, and its undo brought that edit back.
- Halter's undo brought every path back. After OpenCode's undo, the same 11 paths differed in all 6 sessions from how they were before the rewind. Four of them come from the `chmod 000` that the hiccups below describe. Others are files that a command had deleted: the undo did not delete them again. The renamed file and those in `build/` did come back.

## The machine

| | |
|---|---|
| System | Ubuntu 24.04, Linux 6.8.0-155-generic, x86_64, 4 cores, 8 GB |
| Git and bubblewrap | 2.43.0 and 0.9.0 |
| Harnesses | Claude Code 2.1.355, OpenCode 1.19.6, Halter at 88a550f |
| Model | claude-haiku-5-5 for all three, at medium effort |
| sha256 of Halter's binary | `92426f926f964e28428e4528f802d88cc252f0417a4a2079727892d35c74a9a1` |

The 18 sessions cost $0.137 of model calls. The first round of one session each cost $0.023. It counted in full, with the same outcomes, and is not in the tables.

## Hiccups

- The test's own `chmod 000` stopped OpenCode's snapshots. Its log says `failed to add snapshot files` for `unreadable.txt` from then on in all 6 sessions, and every later snapshot is the one from before. Three rows of the table are changes made after that: the command that was cut off, the user's edits after the kill, and the user's edit while a command ran. They show OpenCode with a file it can't read in the workspace, and not what it does without one. The same holds for `cut-command.txt`, `cut-user-1.txt`, `cut-user-2.txt` and `during.txt` in its undo. A run without that step would tell.
- Until 88a550f, Halter's profile asked for high effort, while the other two run the model at medium. All three ran at medium here.

## What was learned

- The three watch different things. Claude Code watches its own editing tool, and its rewind is safe and small. OpenCode takes whole files back to an earlier state, which restores more. It can take the user's edits with it, and it can delete a file it has no earlier copy of. Halter leaves a file alone when it can't tell whose change it holds, and says so.
- Halter's own gaps are here too. It leaves files over its size limit that OpenCode restores, it loses an edit made to a file while a command runs, and it missed two changes in silence: the permissions of a key file, and empty folders.
- A person who rewinds Claude Code or OpenCode after commands have run is not told what is still changed.
