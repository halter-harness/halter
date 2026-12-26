# Twenty questions with an explorer: notes

## Result

The explorer does not pass, on 26 Dec 2026, and stays off by default. All 80 sessions ended as completed.

| | With the explorer | Without it | Needed |
|---|---|---|---|
| Sessions with the right answer | 39 of 40 | 38 of 40 | at least as many |
| Characters that tools gave the main conversation | 2,793,042 | 2,974,586 | less than half |
| Sessions that asked an explorer | 0 | not offered | none |
| Cost | $0.47 | $0.51 | none |
| Median time of a session | 22 s | 19 s | none |

**The model never asked an explorer.** It had the tool in all 40 sessions and read the files itself each time. So the two columns differ by chance, and the 6% less reading says nothing about explorers.

## What was learned

- With the tool's description as it is, deepseek-flash does not use an explorer for a question about code. The description tells it to when "the answer takes reading many files", and it read up to 197,000 characters in one session without doing so.
- deepseek-flash answers such questions well by itself: 77 of 80, for about 1.2 cents each.
- With no files at all it got 3 of 20 right: puma-01, celery-05 and celery-08. So it could not have known most answers by heart.

## The three wrong answers

- webpack-20 without the explorer, both times: `undefined` for `performance.hints`, where the plan's answer is `false`. `performance` itself is `false` there, so `undefined` can be defended. Counted as right, the result would be 39 against 40, and the explorer would fail on answers too.
- webpack-19 with the explorer, once: 5 seconds, which is the wait before the first save and not the one that was asked for.

## A wrong answer in the plan

26 Dec 2026, after the result: the answer to restic-11 is wrong. With no options `restic tag` ends before it takes a lock, so the right list has no `tag`. All four sessions named it and were counted as right. Corrected, it is 37 of 40 with the explorer and 36 of 40 without, and the explorer still doesn't pass. The table above keeps the plan's answers.

## What these numbers can't say

- Whether an explorer keeps answers right or the main conversation small. None ran.
- How another model picks, or this one with another description. That would need new questions.

## The run

- Build: 8b0fad31496d2c493ca77781ce126c4bb55b97d4, a clean build, in every session's record.
- Script: 78 sessions with the same commit, and both first tries of celery-05 with df5da3076a29fae1e0112fd83fa7239899c55c7c.
- Model, as the provider names it in its replies: `deepseek-flash`.
- Machine: the owner's Mac with Apple silicon, macOS 26.5.1.
- Cost: $1.39 at the prices of the profile. The 80 sessions cost $0.98, the questions with no files $0.32 and the lost sessions $0.09.

## Hiccups

- Four sessions were lost, all of them first tries of celery-05, two each way. The model tried to download a library's source, and Halter asked on its screen whether to allow the host. `--when-asked refuse` covers what the gate stops and not a host, and the time limit does not run while a question is open, so each waited until it was stopped. The script now answers no, and the last two sessions ran to their end that way.
- No other session met such a question, since each ended by itself.
