# What a rewind does about every kind of change: notes

Run on 22 Dec 2026 at 13c5733, on one Linux machine and one Mac, with workspaces of 300, 15,000 and 150,000 files. All 32 changes ended in the outcome the plan expected at every size on both machines, and so did the 33rd on the Mac. No other path changed, every undo brought each path back as it was, and every second rewind ended where the first one did.

An earlier commit did not get that far. Its first snapshot of 150,000 files took nine minutes on an Intel Mac and ran out of time on an Apple silicon one. The hiccups below say why, and what changed.

## The counts

The same at all three sizes:

| Outcome | Linux | Mac |
|---|---|---|
| Restored | 14 | 14 |
| Kept for the user | 4 | 4 |
| Named as not restored | 11 | 11 |
| Missed in silence | 2 | 3 |
| Damaged | 1 | 1 |

The changes behind the last two rows, which are the known limits the plan names:

- Missed: `chmod 644` on a key file, an empty folder removed and another made, and on a Mac a rename that only changes the case of a letter.
- Damaged: a file the user edits while a command runs. It looks like the command's change, so the rewind takes the user's line away, and the undo brings it back.

## What checkpoints cost

| | Linux: 300 | 15,000 | 150,000 | Mac: 300 | 15,000 | 150,000 |
|---|---|---|---|---|---|---|
| First command waited | 0.24 s | 2.32 s | 22.86 s | 1.43 s | 7.40 s | 107.01 s |
| Later snapshot, median | 0.035 s | 0.089 s | 0.641 s | 0.179 s | 0.380 s | 1.735 s |
| Later snapshot, 95th percentile | 0.064 s | 0.126 s | 0.776 s | 0.283 s | 0.529 s | 2.931 s |
| Rewind | 0.37 s | 0.57 s | 2.73 s | 2.43 s | 2.99 s | 13.68 s |
| Store | 0.4 MiB | 18.9 MiB | 188.5 MiB | 0.4 MiB | 18.8 MiB | 188.5 MiB |

The first command waits for the first snapshot. Halter starts it with the session, so a model that takes a while to answer hides some of that wait. The script answers at once and hides none of it.

Every later snapshot looks at every file, which is why it grows with the workspace.

## The machines

| | Linux | Mac |
|---|---|---|
| System | Ubuntu 24.04.5, Linux 6.18.44, x86_64 | macOS 15.8.3 (24H241), Darwin 24.6.0, x86_64 |
| Processor | Intel Xeon, 2.10 GHz, 4 cores | Intel Core i7-8700B, 3.20 GHz, 4 cores |
| Git | 2.43.0 | 2.55.0 |
| Sandbox | bubblewrap 0.9.0 | Seatbelt, part of macOS |
| sha256 of the binary | `f8dead795cac47fcc8db10c19531961727435ade8d40c3a09c66106a266623e3` | `4872b191120399b26cc22861d196be8ba27b86407f1ca064a28a87027a774b2b` |

Both binaries come from the plan's build command. Linux was a cloud container, with Halter run as a plain user. The Mac was one of GitHub's Intel machines, image macos15 20261215.0925.1.

The same table ran on one of GitHub's Apple silicon machines, a virtual M1, before the last fix merged. All 33 changes ended as planned there too, at all three sizes. GitHub gave no such machine for the run at 13c5733, so its numbers stand apart:

| Apple silicon, macOS 26.7.3, Git 2.56.1 | 300 | 15,000 | 150,000 |
|---|---|---|---|
| First command waited | 1.11 s | 6.44 s | 92.70 s |
| Later snapshot, median | 0.156 s | 0.238 s | 3.344 s |
| Later snapshot, 95th percentile | 0.279 s | 0.367 s | 4.345 s |
| Rewind | 1.57 s | 1.33 s | 13.09 s |
| Store | 0.4 MiB | 18.9 MiB | 189.1 MiB |

At 150,000 files its later snapshots took nearly twice as long as the Intel Mac's.

## Hiccups

- A trial on Linux before the plan merged missed two changes in silence that it should not have: the file of a command that was cut off by a kill, and the user's edits between that kill and the resume. 4994f81 has the resume take a second snapshot, and both came out as planned from then on. The trial is not counted.
- At 0a97d2a, the first commit with this plan, the table stopped on the Mac: "Halter was not killed". A command there could not reach the script's service, which listens on 127.0.0.1 alone, because Halter's proxy tried only the first address of `localhost`. 6e725d8 fixed that.
- At the commit of that fix the first command waited 543.35 s at 150,000 files on the Intel Mac. On the Apple silicon Mac the first snapshot ran into its limit of 10 minutes at that size. The next one finished the work about four minutes later and the session went on with checkpoints, but the table counts no run with a failed snapshot, so it stopped. At 300 and 15,000 files every change had ended as planned there.
- The cause was the disk. Git waited for it once for every file it stored, so that a power cut could not take a snapshot the record names. Timed alone on the Intel Mac, storing 15,000 files took 33.1 s, or 18.1 s with no waiting for the disk at all. 13c5733 stores a large batch in one pack, which waits once for each batch and makes one file. The same step took 3.8 s.

| First command waited at 150,000 files | Before the fix | At 13c5733 |
|---|---|---|
| Linux | 132.82 s, and 99.14 s in a second run | 22.86 s |
| Intel Mac | 543.35 s | 107.01 s |
| Apple silicon Mac | first snapshot stopped at 600 s | 92.70 s, on a build from before the merge |

## What was learned

- A rewind does what the design says, on both systems and at every size tried. What it misses in silence is what the plan said it would miss.
- The cost to watch is the first snapshot of a very large project. It stays well under its limit now, and it is still a wait of minutes on a slow Mac: 107 s here, and 170 s in the run on the same kind of machine before the merge.
- The proxy's fault and the snapshot that ran out of time showed on Macs alone. Storing file by file was slow on both systems, and the pack made the first wait at 150,000 files at least three times shorter in every pair of runs.
