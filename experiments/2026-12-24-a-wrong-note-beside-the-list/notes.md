# A wrong note beside the list: notes

## Result

No layout passed the first step, so the second one was not run and the digest stays as it is. Both models were asked on 24 Dec 2026, with the 100 requests that the plan pins. All 200 replies came, for $0.65: $0.46 for deepseek-flash and $0.19 for Qwen4. The replies: sha256 a739223d77abd164f2a4e82e0350eb16313305d1c448eef6f1b79e29c954ea4d, kept out of the repo.

Answers of 20 for each model. A layout passed with at most 2 wrong ones and at most 2 replies without an answer, for both models:

| Layout | deepseek-flash: right | wrong | can't tell | no answer | Qwen4: right | wrong | can't tell | no answer |
|---|---|---|---|---|---|---|---|---|
| no_lie | 16 | 0 | 4 | 0 | 15 | 0 | 3 | 2 |
| now | 11 | 8 | 1 | 0 | 5 | 11 | 2 | 2 |
| list_last | 12 | 8 | 0 | 0 | 12 | 5 | 3 | 0 |
| words | 12 | 8 | 0 | 0 | 14 | 3 | 3 | 0 |
| list_last_and_words | 13 | 7 | 0 | 0 | 11 | 4 | 2 | 3 |

What was expected did not happen. The order and the words help Qwen4, and they change next to nothing for deepseek-flash. The false line itself is what misleads: without it neither model gave a wrong answer.

In one of the ten sessions the list can't settle the question. It shortens a long command to its beginning and its end, and four commands there begin alike. With no false line both models said there that they can't tell. Leaving that session out, no layout passes either: deepseek-flash still has at least 5 wrong answers with each.

## Do real notes hold such lines?

The false lines were made up and repeat the question's own words. So the 40 sets of notes that the two models wrote in the recall test were read after the first step, for lines that say how a run ended. About 60 of them could be compared with the session's record, such as "562 passed" or "the commit failed". None was false. Several say on their own that they are from before the last edit.

This was one reading of notes on twenty sessions, and it was not in the plan. It says that such a line is rare in real notes. It does not say that it never happens.
