# What a checkpoint costs in a workspace of up to a million files

## The run of 24 and 25 December 2026

Run once on each machine with the build of `main` at 6e5dfecd8b61baa0c1b00f76d5b08d3b182e1bed.

**Every change ended as the plan allows, in all 8 sessions on Linux and in the 7 that ran on the Mac. Several times are over their bounds.** The causes are below, each with its fix, and then the tables of both machines with the fixes. **In a second run on the Mac, a rewind did not take back the 100,000 files written at once,** since macOS dropped reports of them. That has a fix too, which no counted run is known to have tried.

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

100,000 files written at once were all removed by the rewind on both machines, and no report was dropped. After the whole session the store takes 1.4 MiB, 146 MiB, 191 MiB and 1.4 GiB on Linux, and 1.4 MiB, 141 MiB, 188 MiB and 1.4 GiB on the Mac. After the early one it takes 1.4 MiB, 40 MiB, 47 MiB and 420 MiB on Linux, and 1.4 MiB, 27 MiB and 27 MiB on the Mac.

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
- **The slowest waits after a call on the Mac.** At 1,000,000 files five calls waited 5.2 to 9.0 s. Four of them are the first call or two after a start of Halter, and one changed a link. Those are the calls after which the look reads every folder, `.git` with its 1,000,000 objects included. After a start it did so twice, since it began to listen for changes only with the second look. It now does so once. What is left of it is in the Mac's table with the fixes below.
- **The first command after a resume.** At 1,000,000 files the copy read its list of all files read before, 84 MB, before it could begin, and the command waited for that. The copy now begins without that list.
- **The first copy on Linux.** For each file that Git takes into a snapshot, it goes through all folders beside the file's own, and the workspace has 10,000 of them in one folder. And each step of the copy costs about 0.1 s before it copies anything, while a step was meant to take 0.06 s. Git now goes through that list three times for each folder, and a step is meant to take 0.25 s.
- **The wait before a call at 1,000,000 files.** 0.059 s against 0.029 s. The copy that goes on during the later calls makes up the difference: git reads the notes of the snapshots before each one. Halter now sees what it needs without them.

### Linux with the fixes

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

### The Mac with the fixes

Run once more on the same Mac on 25 December 2026, with the same build of `main` at 3c1aea1d9df24b0ec9e8f9d32ce739ab4b02b569. The sha256 of the binary is 8381c8e1e4bc73fa18a5e58f000799a5a4e75f9ed87d5479366161dc444016ee. All 8 sessions ran to their end this time, in 1 hour 46 minutes. Every change of the table ended as the plan allows, with the same outcomes as in the first run. The 100,000 files written at once were not taken back, as told below. Other programs again used 2 to 3 of the 18 processors.

| | Bound | 1,000 files | 100,000 files | 150,000 files | 1,000,000 files |
|---|---|---|---|---|---|
| First command | 1 (early) | 0.24 / 0.67 | 0.24 / 0.64 | 0.31 / 0.62 | 0.37 / **1.51** |
| Longest first command after a resume | 1 (early) | 0.48 / 0.49 | 0.71 / 0.77 | 0.73 / 0.78 | 0.71 / 0.83 |
| Wait before a call, median | 0.3 (whole) | 0.119 / 0.120 | 0.119 / 0.125 | 0.120 / 0.120 | 0.155 / 0.143 |
| Wait before a call, 95th percentile | 0.9 (whole) | 0.163 / 0.161 | 0.169 / 0.166 | 0.166 / 0.147 | 0.202 / 0.173 |
| Wait after a call, median | 0.3 (whole) | 0.235 / 0.236 | **0.473** / 0.493 | **0.475** / 0.476 | **0.466** / 0.468 |
| Wait after a call, 95th percentile | 0.9 (whole) | 0.265 / 0.283 | 0.537 / 0.569 | 0.552 / 0.545 | **4.670** / 4.548 |
| First copy | 900 at 1,000,000 | 0.7 | 18.6 | 17.5 | 252.1 |
| Rewind | none | 1.52 / 1.58 | 3.05 / 3.18 | 3.04 / 2.87 | 7.72 / 5.82 |

Files in the copy at the end of each run in the early session: 993, 29, 996, 996, 996 at 1,000 files; 6,295, 15,893, 2,297, 30,296, 4,696, 27,896 at 100,000; 7,095, 23,093, 5,497, 30,296, 4,696, 29,496 at 150,000; 16,695, 31,893, 2,297, 76,696, 25,496, 49,496 at 1,000,000. After the whole session the store takes 1.4 MiB, 125 MiB, 188 MiB and 1.3 GiB, and after the early one 1.4 MiB, 38 MiB, 38 MiB and 103 MiB.

- **The median wait after a call.** Before the first resume, with no copy going on, it was 0.33 s at 100,000 and 150,000 files and 0.38 s at 1,000,000, against 0.24 s at 1,000. That alone is over the bound, and why it grows with the size was not traced. While a copy went on after a resume it was 0.49 s. The copy leaves the store alone for a while after each snapshot, so that the next command does not wait for it, but that was 0.3 s. On the Mac a quick command with its two looks for planted Git settings takes a little longer. So the copy began its next step just before the snapshot after the command. The pause is now 1 s. A look also lists the mounted disks once instead of twice, which saves time in every wait. How much the two save on the Mac was not measured.
- **The 95th percentile at 1,000,000 files.** It is from 3 or 4 calls that waited 4.2 to 5.1 s, each the first one after a start. The look after it reads every folder, `.git` with the 1,000,000 files that hold the made-up workspace's Git objects included. It is one look now, where it was two.
- **The first command at 1,000,000 files, early.** 1.51 s against 0.67 s on Linux. It was not traced.
- **100,000 files written at once.** macOS dropped reports of them. The rewind named all 100,000 and removed none, and it missed none in silence. In the first run no report was dropped and all were removed. After dropped reports the copy looks at everything again, and the snapshot after the command was taken while it had only begun to. The plan asks that such a command can be taken back also then. A snapshot now waits until the copy is whole again, for a minute at most.

### Linux with the later fixes

Run once more on the same Linux machine on 25 December 2026 with the longer pause, the one list of the mounted disks, and the wait for the whole copy. The code is the one of `main` at 23ff965257144ee4c3ff8a1e0dcb16ef3fcc64b9. The sha256 of the binary is 5dbbdb201476048e87e0e6a08ae1db91a24a5db85224a2f35fd1547e563854de. Seven sessions ran in one go and then the disk was full. The last one, early at 1,000,000 files, ran once there was room again. Every change ended as the plan allows in all 8 sessions, and 100,000 files written at once were all removed again. The script could not tell whether reports were dropped, since a snapshot now waits until the copy is whole again. So this run says nothing about that wait. In a trial apart from it, with the kernel's queue of reports cut to 60 to make it drop some, a rewind took back all 100,000. The build before could take no snapshot after that command.

| | Bound | 1,000 files | 100,000 files | 150,000 files | 1,000,000 files |
|---|---|---|---|---|---|
| First command | 1 (early) | 0.06 / 0.52 | 0.05 / 0.54 | 0.05 / 0.53 | 0.06 / 0.55 |
| Longest first command after a resume | 1 (early) | 0.53 / 0.55 | 0.54 / 0.55 | 0.54 / 0.56 | 0.70 / 0.58 |
| Wait before a call, median | 0.1 (whole) | 0.032 / 0.031 | 0.034 / 0.032 | 0.031 / 0.036 | 0.051 / 0.043 |
| Wait before a call, 95th percentile | 0.3 (whole) | 0.054 / 0.059 | 0.052 / 0.057 | 0.047 / 0.059 | 0.070 / 0.058 |
| Wait after a call, median | 0.1 (whole) | 0.078 / 0.076 | 0.079 / 0.077 | 0.068 / 0.085 | **0.104** / 0.085 |
| Wait after a call, 95th percentile | 0.3 (whole) | 0.191 / 0.181 | 0.232 / 0.396 | 0.162 / 0.301 | **0.526** / 0.467 |
| First copy | 300 at 1,000,000 | 1.3 | 12.1 | 17.1 | 200.9 |
| Rewind | none | 1.07 / 0.67 | 2.67 / 1.82 | 3.08 / 2.02 | 16.68 / 7.44 |

Files in the copy at the end of each run in the early session: 27, 993, 29, 996, 28, 996 at 1,000 files; 27, 2,293, 4,697, 18,296, 28, 34,296 at 100,000; 27, 2,293, 4,697, 24,696, 28, 38,296 at 150,000; 27, 2,293, 4,697, 234,296, 28, 62,296 at 1,000,000. After the whole session the store takes 1.4 MiB, 145 MiB, 188 MiB and 1.3 GiB, and after the early one 1.4 MiB, 43 MiB, 48 MiB and 302 MiB.

- **The wait after a call at 1,000,000 files** is still over its bound, 0.004 s in the median. The causes are the ones named for the run before.
- **The first command after a resume** took up to 1.00 s in the run before and takes 0.70 s at most now. The script resumes within a second after its last command, and the copy leaves the store alone for that second. So the command no longer waits for a group of files, and instead waits the whole 0.5 s that a first command gives the copy. At 1,000 files that is 0.53 s instead of 0.26 s. A session resumed later than that finds a copy at work and can still wait for a group, as in the run before. This run did not measure that.
- **At 1,000 files the first copy takes 1.3 s** instead of 0.6 s, since the file that locks a new store counts as a command that has just run. In the early session, whose commands follow one another without a break, 22 of the 32 changes were made before the copy was complete, where it was 1. 4 of them are named as not restored for that reason, the same 4 as at the larger sizes.

### The Mac with the later fixes

Run once more on the same Mac on 25 December 2026, with the build of `main` at 8beab368024306287d49a2acdd6221228e89d8b5 and without the 1,000,000 files, to see what the later fixes do there. The sha256 of the binary is 08f21d5c917ad1fd8a532e99f70168635f440de45e9cd6b4959ff10432ac8d5f. All 6 sessions ended as the plan allows, in 21 minutes, and 100,000 files written at once were all removed. macOS dropped no report of them: the store shows that the snapshot after the command began at once and that no copy started over. So the wait for the whole copy was not tried here either. The snapshot took 15.7 s to store the 100,000 files. All programs together used 4 of the 18 processors.

| | Bound | 1,000 files | 100,000 files | 150,000 files |
|---|---|---|---|---|
| First command | 1 (early) | 0.26 / 0.63 | 0.27 / 0.66 | 0.29 / 0.64 |
| Longest first command after a resume | 1 (early) | 0.62 / 0.62 | 0.63 / 0.69 | 0.64 / 0.69 |
| Wait before a call, median | 0.3 (whole) | 0.125 / 0.123 | 0.130 / 0.135 | 0.133 / 0.137 |
| Wait before a call, 95th percentile | 0.9 (whole) | 0.180 / 0.238 | 0.321 / 0.461 | 0.373 / 0.516 |
| Wait after a call, median | 0.3 (whole) | 0.251 / 0.248 | **0.342** / 0.345 | **0.347** / 0.347 |
| Wait after a call, 95th percentile | 0.9 (whole) | 0.307 / 0.334 | 0.607 / 0.573 | 0.597 / 0.563 |
| First copy | 900 at 1,000,000 | 1.4 | 21.5 | 32.8 |
| Rewind | none | 1.86 / 1.88 | 2.60 / 2.72 | 2.91 / 3.04 |

- **The median wait after a call** was 0.47 s and is 0.34 to 0.35 s, 0.04 to 0.05 s over its bound. It is now about what it was without a copy going on in the run before. Why it is 0.1 s longer than at 1,000 files was not traced.
- **The slowest waits.** The longest wait after a call fell from 1.2 s to 0.73 s in the whole sessions. The 95th percentiles rose and are within their bounds. The likely reason is the copy, which goes on after a second also while commands never stop, so that some of them meet one of its steps. It was not traced.
- **The copy gets less far in a short run,** since it leaves the store alone for longer. Files in it at the end of each run in the early session: 993, 29, 996, 28, 996 at 1,000 files; 2,295, 6,293, 29, 12,696, 28, 17,496 at 100,000; 2,295, 6,293, 29, 12,696, 28, 19,096 at 150,000. After the whole session the store takes 1.4 MiB, 142 MiB and 188 MiB, and after the early one 1.3 MiB, 22 MiB and 24 MiB.
- **The first copy at 150,000 files** took 32.8 s instead of 17.5 s. No command runs during it. It was not traced.
