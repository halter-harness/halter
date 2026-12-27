# Shortening very long lines first: notes

## Result

Shortening does not pass, on 27 Dec 2026, and is not merged. All 192 sessions ended as completed, and all gave the right answer.

| Right answers | Today's build | Shortened | Difference | Needed |
|---|---|---|---|---|
| hidden | 32 of 32 | 32 of 32 | 0 | at least 10 more, in these two groups together |
| crowded-out | 32 of 32 | 32 of 32 | 0 | |
| shown-today | 32 of 32 | 32 of 32 | 0 | at most 3 fewer |

The plan named this outcome: when the model finds every value with both builds, there is no gain to show. There is no second try with other words.

## Why both builds got everything right

**The model never answered from a cut output that lacked a value.** The session records show it:

- The folders worked as planned. In 155 of the 192 sessions Halter cut an output. In 99 of them the model had seen only four of the five values by then: 46 with today's build and 53 with the shortened one.
- In all 99 it searched again and found the fifth value. It took one more call in 81 of them, two in 13 and three in 5.
- The call that found it was a `grep -o`, which prints only the match, in 56 of them, and a short script that read the whole file in 43.
- In the other 37 sessions no output was cut. The model looked at the size of the file or a small piece of it first, and then used a `grep -o` or a script.
- The note in a shortened line names `grep -o`. The model used it just as readily without the note: it found the fifth value in 28 of 46 sessions with today's build, and in 28 of 53 with the shortened one.

## What was learned

- For a question that asks for every value of a kind, deepseek-flash takes a cut output as a first look and goes on to search the whole file.
- Such questions are too easy to tell the two builds apart. With 64 of 64 right for today's build in the first two groups, no change could have passed. A later test of what Halter shows needs questions that today's build sometimes gets wrong, which a few sessions with that build alone would show before the rest is paid for.

## Cost

| | Today's build | Shortened |
|---|---|---|
| Cost of the 96 sessions | $0.33 | $0.21 |
| Tool calls | 380 | 417 |
| Bytes that tools gave the model | 1,591,361 | 553,860 |

The shortened build's sessions cost about a third less, since each cut output was smaller, and took a few more calls. The plan says that cost decides nothing. These files are almost all long lines, so the saving says nothing about real work.

## What these numbers can't say

- Whether shortening helps when the model does not know that something is missing, as in a search whose match lies in the part of a line that was cut out while it does other work. Every question here asked for a full list.
- Anything about other models or whole tasks.

## The run

- Today's build: 73f68e030b0d244ac93e39462e7b952ea359423a. The shortened one: fe89a7bcd4589b16a724fc1c389064587077d1b8, the head of pull request #516. Both are clean builds, in every session's record.
- Model, as the provider names it in its replies: `deepseek-flash`.
- Machine: the owner's Mac with Apple silicon, macOS 26.5.1.
- Cost: $0.54 at the prices of the profile, of a cap of $8. No session was lost.
- The change was three commits on top of today's build, where the plan says one: shortening itself, its state moved to the heap, and tests.
