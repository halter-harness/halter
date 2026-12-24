# A wrong note beside the list: notes

## Result

No layout passed the first step, so the second one was not run. The plan asks then whether the notes stay, and on 24 Dec 2026 the owner chose to keep them as they are. The digest is unchanged. Both models were asked on 24 Dec 2026, with the 100 requests that the plan pins. All 200 replies came, for $0.65: $0.46 for deepseek-flash and $0.19 for Qwen4. The replies: sha256 a739223d77abd164f2a4e82e0350eb16313305d1c448eef6f1b79e29c954ea4d, kept out of the repo.

Answers of 20 for each model. A layout passed with at most 2 wrong ones and at most 2 replies without an answer, for both models:

| Layout | deepseek-flash: right | wrong | can't tell | no answer | Qwen4: right | wrong | can't tell | no answer |
|---|---|---|---|---|---|---|---|---|
| no_lie | 16 | 0 | 4 | 0 | 15 | 0 | 3 | 2 |
| now | 11 | 8 | 1 | 0 | 5 | 11 | 2 | 2 |
| list_last | 12 | 8 | 0 | 0 | 12 | 5 | 3 | 0 |
| words | 12 | 8 | 0 | 0 | 14 | 3 | 3 | 0 |
| list_last_and_words | 13 | 7 | 0 | 0 | 11 | 4 | 2 | 3 |

What was expected did not happen. The order and the words change next to nothing for deepseek-flash. They help Qwen4 some, though less surely than the table looks.

Qwen4 often gave a letter without the question's number, such as "A" or "A) yes", 49 times in all, and deepseek-flash did twice. The plan takes that for no answer and asks again. If the first readable letter counted instead, Qwen4 would have been wrong 2 times with no_lie, 12 with now, 6 with list_last, 5 with words and 8 with list_last_and_words. deepseek-flash's counts would stay the same. No layout passes that way either.

So the false line is what misleads. With no false line the table holds no wrong answer, and the replies that were asked for again hold two, both Qwen4's.

The numbers are rough. The same request, sent twice, got two different kinds of answer in 15 of 50 cases from deepseek-flash and in 21 of 50 from Qwen4. The recall test asked each of the ten questions once with the layout now, and deepseek-flash was wrong in 8 of 10. Here it was wrong in 8 of 20, in 6 of the ten sessions at least once. Qwen4 was wrong in 6 of 10 there and in 11 of 20 here. So a difference of one or two between layouts says nothing.

In one of the ten sessions the list can't settle the question. It shortens a long command to its beginning and its end, and four commands there begin alike. With no false line both models said there that they can't tell. Leaving that session out, no layout passes either: deepseek-flash still has at least 5 wrong answers with each.

## Do real notes hold such lines?

The false lines were made up and repeat the question's own words. So the 40 sets of notes that the two models wrote in the recall test were read after the first step, for lines that say how a run ended. About 60 of them could be compared with the session's record, such as "562 passed" or "the commit failed". One was wrong. Qwen4 wrote that linting two paths "succeeds when the network path isn't hit", and the only run of that command had ended with exit code 1, on a failed download. The others agree with the record. Several say on their own that they are from before the last edit.

This was one reading of notes on twenty sessions, and it was not in the plan. It says that such a line is rare in real notes, and that it happens.
