# What a checkpoint costs in a workspace of up to a million files

## The run of 24 and 25 December 2026

Run once on each machine with the build of `main` at 6e5dfecd8b61baa0c1b00f76d5b08d3b182e1bed.

**Every change ended as the plan allows, in all 8 sessions on Linux and in the 7 that ran on the Mac. Several times are over their bounds.** The causes are below, each with its fix, and then the same table on Linux with the fixes.

| | Linux | Mac |
|---|---|---|
| Processor | 4 processors of an Intel Xeon at 2.10 GHz | Apple M5 Pro, 18 processors |
| Memory | 15 GB | 64 GB |
| Disk | ext4 on a virtual disk | SSD with APFS |
| System | Ubuntu 24.04.5, kernel 6.18.44 | macOS 26.5.1 |
| git | 2.43.0 | 2.56.1 |
| sha256 of the binary | 53f55670e78592fce320bcdc95f2fa582b5a51259cfeed21b8303c9ef6ab107e | a6a4659e5944151d7b07721b5fb75bad8afcc405f1f151bc66b349b3424565c6 |

### How the changes ended

| | Restored | Kept for the user | Named as not restored | Missed in silence | Damaged |
|---|---|---|---|---|---|
| Whole session at every size, and early session at 1,000 files | 14 | 4 | 11 | 2, on the Mac 3 | 1 |
| Early session at 100,000 files and more | 10 | 4 | 15 | 2, on the Mac 3 | 1 |

The script expects every one that was missed or damaged. Four changes make the difference in the early session: a deleted folder, a renamed file, a folder in place of a file, and a new file with a newline in its name. They were made before the copy got there, so the rewind named them and did not restore them. In all sessions no other path changed, the undo brought every path back and the second rewind ended where the first one did.

Short runs of Halter do not complete the copy from 100,000 files on. Files in the copy at the end of each run in the early session:

| | 1,000 files | 100,000 files | 150,000 files | 1,000,000 files |
|---|---|---|---|---|
| Linux | 993, 29, 996, 996, 996 | 2,295, 6,293, 29, 23,096, 7,096, 31,896 | 2,295, 6,293, 29, 29,496, 6,296, 36,696 | 3,095, 8,693, 697, 313,496, 28, 19,896 |
| Mac | 993, 997, 996, 996, 996 | 5,495, 13,493, 1,497, 21,496, 3,096, 17,496 | 5,495, 11,893, 2,297, 20,696, 3,096, 18,296 | |
| Linux with the fixes | 993, 29, 996, 996, 996 | 2,295, 6,293, 2,297, 35,096, 11,896, 50,296 | 2,295, 6,293, 1,497, 42,296, 11,896, 54,296 | 2,295, 7,893, 3,097, 388,696, 1,496, 48,696 |

Each run looks at every file again, since any can have changed while Halter did not run, so the number starts from zero. What an earlier run stored is not read again while the file looks the same. How far a run gets depends on how long it lasts.

100,000 files written at once were all removed by the rewind on both machines, and no report was dropped. After the whole session the store takes 1.4 MB, 146 MB, 191 MB and 1.4 GB on Linux, and 1.4 MB, 141 MB, 188 MB and 1.4 GB on the Mac. After the early one it takes 1.4 MB, 40 MB, 47 MB and 420 MB on Linux, and 1.4 MB, 27 MB and 27 MB on the Mac.

### What the rows of times hold

Halter looks for Git settings that a command could have planted, once before each command and once after it. Both looks come after the call's start is on record. For a shell command the rows "Wait after a call" hold both, and the rows on the first command and the wait before a call hold neither. For the edit tool both looks count as part of the call itself, so no row holds them. The first look after a start reads every folder. A first command therefore waits longer than its row says, by up to 0.35 s at 1,000,000 files on Linux.

### Linux

Seconds. Each cell has the whole session first and the early one second. A time over its bound is in bold.

| | Bound | 1,000 files | 100,000 files | 150,000 files | 1,000,000 files |
|---|---|---|---|---|---|
| First command | 1 (early) | 0.05 / 0.47 | 0.04 / 0.57 | 0.05 / 0.55 | 0.13 / 0.54 |
| Longest first command after a resume | 1 (early) | 0.23 / 0.22 | 0.60 / 0.62 | 0.61 / 0.66 | 1.28 / 0.65 |
| Wait before a call, median | 0.1 (whole) | 0.029 / 0.027 | 0.033 / 0.035 | 0.037 / 0.033 | **0.059** / 0.045 |
| Wait before a call, 95th percentile | 0.3 (whole) | 0.046 / 0.041 | 0.048 / 0.048 | 0.054 / 0.051 | 0.085 / 0.058 |
| Wait after a call, median | 0.1 (whole) | 0.069 / 0.066 | **0.112** / 0.115 | **0.139** / 0.132 | **0.597** / 0.452 |
| Wait after a call, 95th percentile | 0.3 (whole) | 0.172 / 0.145 | 0.187 / 0.204 | 0.215 / 0.236 | **1.089** / 0.910 |
| First copy | 300 at 1,000,000 | 0.6 | 20.0 | 28.9 | **330.9** |
| Rewind | none | 0.57 / 0.62 | 2.42 / 2.23 | 2.98 / 2.22 | 16.94 / 8.80 |

The median wait before a call at 1,000,000 files is under 0.1 s, but 2.03 times the one at 1,000 files, where the plan allows twice.

### Mac

| | Bound | 1,000 files | 100,000 files | 150,000 files | 1,000,000 files, whole |
|---|---|---|---|---|---|
| First command | 1 (early) | 0.25 / 0.66 | 0.26 / 0.64 | 0.31 / 0.62 | 0.30 |
| Longest first command after a resume | 1 (early) | 0.48 / 0.47 | 0.67 / 0.71 | 0.66 / 0.70 | 1.09 |
| Wait before a call, median | 0.3 (whole) | 0.109 / 0.112 | 0.113 / 0.113 | 0.115 / 0.115 | 0.140 |
| Wait before a call, 95th percentile | 0.9 (whole) | 0.153 / 0.150 | 0.154 / 0.145 | 0.156 / 0.152 | 0.203 |
| Wait after a call, median | 0.3 (whole) | 0.225 / 0.229 | **0.424** / 0.449 | **0.513** / 0.520 | **1.463** |
| Wait after a call, 95th percentile | 0.9 (whole) | 0.262 / 0.361 | 0.545 / 0.548 | 0.554 / 0.602 | **8.994** |
| First copy | 900 at 1,000,000 | 0.7 | 18.6 | 27.8 | 317.3 |
| Rewind | none | 1.5 / 1.5 | 2.6 / 2.6 | 2.8 / 2.8 | 8.6 |

The early session at 1,000,000 files is missing. The run was stopped after 90 minutes, a limit that was set too low, when that session had made its first rewind. Other programs on it used about 3 of its 18 processors on average.

### Why times are over their bounds

- **The wait after a call.** From 40,000 files on, the look for planted Git settings goes only where the system reported a change, and into every folder named `.git`, where a change is not always reported. The made-up workspace stores each file as a Git object of its own, so `.git` has as many files as the workspace. A repeat of the Linux whole session at 1,000,000 files, with these objects in one pack as `git gc` leaves them, had a median of 0.105 s. Halter still visits every folder in `.git`, but no longer reads one with 100 names or more again while its time of change is the same.
- **The slowest waits after a call on the Mac.** At 1,000,000 files five calls waited 5.2 to 9.0 s. Four of them are the first call or two after a start of Halter, and one changed a link. Those are the calls after which the look reads every folder, `.git` with its 1,000,000 objects included. After a start it did so twice, since it began to listen for changes only with the second look. It now does so once. The run did not record how long the look itself took on the Mac, and the Mac has not run the fixed build in full, so how much is left there is not known.
- **The first command after a resume.** At 1,000,000 files the copy read its list of all files read before, 84 MB, before it could begin, and the command waited for that. The copy now begins without that list.
- **The first copy on Linux.** For each file that Git takes into a snapshot, it goes through all folders beside the file's own, and the workspace has 10,000 of them in one folder. And each step of the copy costs about 0.1 s before it copies anything, while a step was meant to take 0.06 s. Git now goes through that list three times for each folder, and a step is meant to take 0.25 s.
- **The wait before a call at 1,000,000 files.** 0.059 s against 0.029 s. The copy that goes on during the later calls makes up the difference: git reads the notes of the snapshots before each one. Halter now sees what it needs without them.

### The same table with the fixes

Run once more on the same Linux machine with the build of `main` at 3c1aea1d9df24b0ec9e8f9d32ce739ab4b02b569. The sha256 of the binary is e708df29a3837ab92ca96eac17ef12bddb956c111a659d9d197cceaf6576c64d. Every change ended as the plan allows in all 8 sessions, with the same outcomes as in the first run, and 100,000 files written at once were all removed again.

| | Bound | 1,000 files | 100,000 files | 150,000 files | 1,000,000 files |
|---|---|---|---|---|---|
| First command | 1 (early) | 0.05 / 0.49 | 0.06 / 0.53 | 0.05 / 0.53 | 0.07 / 0.67 |
| Longest first command after a resume | 1 (early) | 0.26 / 0.27 | 0.58 / 0.91 | 0.62 / 1.00 | 0.80 / 0.74 |
| Wait before a call, median | 0.1 (whole) | 0.033 / 0.032 | 0.038 / 0.031 | 0.034 / 0.035 | 0.043 / 0.057 |
| Wait before a call, 95th percentile | 0.3 (whole) | 0.053 / 0.053 | 0.065 / 0.054 | 0.050 / 0.055 | 0.079 / 0.383 |
| Wait after a call, median | 0.1 (whole) | 0.080 / 0.078 | 0.087 / 0.076 | 0.077 / 0.081 | **0.107** / 0.109 |
| Wait after a call, 95th percentile | 0.3 (whole) | 0.164 / 0.212 | 0.189 / 0.154 | 0.154 / 0.535 | **0.669** / 0.721 |
| First copy | 300 at 1,000,000 | 0.6 | 14.9 | 18.3 | 226.2 |
| Rewind | none | 0.67 / 0.67 | 3.63 / 2.22 | 3.53 / 2.62 | 18.34 / 10.12 |

What is still over its bound is the wait after a call at 1,000,000 files.

- **The median** is 0.007 s over. An earlier run of nearly the same build had 0.095 s. While the copy goes on after a resume, each snapshot names the 10,000 folders that the copy has not reached yet, which takes about 0.02 s.
- **The 95th percentile** is from the few calls after which Halter reads every folder again to look for planted Git settings: the first one after each resume, and one that changed a link. That takes 0.35 s. A changed `.gitignore` starts the copy over, 0.8 s. The look at each start could take 0.08 s if Halter kept what it saw on disk between two starts. Saved state would then decide where it looks for planted settings, so it does not.

Close to its bound is the first command after a resume while no copy is whole yet, 0.9 to 1.0 s at 100,000 and 150,000 files. The likely reason is the group of files that the copy is at, which that command has to wait for. It was not traced.

The Mac has not run this build in full.
