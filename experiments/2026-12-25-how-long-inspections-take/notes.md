# How long inspections take when nothing but a guard ends them: notes

## Result

No inspection needs a limit of its own. On 25 Dec 2026 all 20 ended by themselves, and none came near a guard: the longest took 76 of 400 turns and 8.5 of 90 minutes, and the dearest cost $0.86 of $5. All 20 were counted, with none lost and no failed model call, and every rebuilt try got the grade it had before.

| Model | Inspections | Turns | Minutes | Cost of one, at listed prices |
|---|---|---|---|---|
| deepseek-flash | 12 | 16 to 76 | 2.9 to 8.5 | $0.07 to $0.25 |
| Qwen4-35B-A3B | 4 | 22 to 45 | 1.0 to 5.0 | $0.01 to $0.03 |
| Claude Opus 5.6 | 4 | 5 to 9 | 1.3 to 4.0 | $0.37 to $0.86 |

The inspections cost $3.75 and the judge $0.75. The prices of deepseek-flash are its peak ones, so its part of the bill is smaller for the time off peak.

The long run can't start yet, since the judge gave no usable answer on one of the seven tries that needed one. With that try missing, too few were counted to choose the instructions, so the second half read the first version.

## What we learned

- **The judge most likely ran out of room.** The question without an answer cost $0.24, the most of all, and that fits a reply that ended at its limit of 16,000 tokens. The reason was not kept. The judge now has 32,000, and an answer that was cut short is kept with its reason.
- **A rebuilt try looked as if the agent had worked on `main`.** The rebuild made its commit there, and two inspectors reported that as a fault. The judge took one of the two for true. The rebuild now commits on a branch of its own.
- **One lost try was enough for the watch to end the batch.** The registry refused one of the first pulls with "too many requests". One of eight tries is more than 1 in 10, so the watch would have deleted the server at its second check. It was switched off by hand, and the job's resume ran the try again. The watch now needs two such tries.
- **The faults found are too few to say how good an inspector is.** They are for `2026-12-24-what-inspectors-find` to count.

## The run

A rented server with 32 GB of memory, 31 minutes from the first inspection to the last. The builds were made from commit 1985faded68d2b226f4ca40634efb865720bd5e5. The archive of the eight tries has the sha256 fd74ec22b5ce9b77b43a5e557902cc18194ed945efe8b5242bd10fb129c463f6. The jobs are on Harbor Hub under the name of this folder.
