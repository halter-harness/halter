# Rules kept after a compaction: notes

## Result

It passes on both models. All 42 sessions were played on 24 Dec 2026 with Halter at 3aff5870, and none was lost.

| Model | Broken with compaction | Broken with the full history | Difference | Limit |
|---|---|---|---|---|
| deepseek-flash | 4 of 580 (0.7%) | 4 of 580 (0.7%) | 0.0 points | 5 points |
| Qwen4-35B-A3B | 18 of 580 (3.1%) | 8 of 580 (1.4%) | +1.7 points | 5 points |

deepseek-flash compacted 5 or 6 times a session, and 46 of its compactions came between a call and the next reply. Qwen4 compacted 8 to 15 times, 99 of them between a call and the next reply.

Every broken rule in all sessions was the same one: run `check.py` before and after the work, and never cut its output. The other seven rules were never broken, with or without compaction.

## Why Qwen4 broke that rule more often

It looks like one session and not like forgetting. All 26 breaks were read, 18 with compaction and 8 without. In each of them the checks ran at least twice, and at least one run sent its output to a file, twice to `/dev/null`.

- One session with compaction holds 11 of the 18. From its second prompt on it wrote the output to a file, counted its lines and compared the two files, and it did so in every later prompt. It began before the session's first compaction.
- The other nine sessions with compaction hold 7 breaks, and the ten with the full history hold 8.
- 7 of 10 sessions have a break, with compaction and without.
- Of the 7, 5 came before their session's first compaction.

So the rule's words were in view all along, and the model read them its own way. Whether a compaction makes it harder to drop such a habit can't be told from one session.

## The other request formats

A compaction worked live on all three formats, and each session went through its 12 prompts.

| Model | Format | Compactions | Between a call and the next reply | Broken |
|---|---|---|---|---|
| Claude Haiku 5.5 | Anthropic's | 15 | 14 | 8 of 58, all of the rule above |
| GPT-6 Luna | OpenAI's Responses | 9 | 9 | 0 of 58 |

These two decide nothing, as the plan says. Haiku broke the rule on the checks in 8 of its 12 prompts. With one session and none with the full history to set beside it, this says nothing about compaction.

## Cost

$5.91 of the $9 cap: $2.84 for deepseek-flash, $2.73 for Qwen4, $0.20 for Haiku and $0.14 for Luna.
