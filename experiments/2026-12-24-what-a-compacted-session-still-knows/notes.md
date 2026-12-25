# What a compacted session still knows: notes

## Result

Both models answered every question, on 24 Dec 2026. Right answers of 200 about what happened, ten questions on each of twenty sessions:

| In place of the older turns | deepseek-flash | Qwen4-35B-A3B |
|---|---|---|
| Nothing taken out | 191 | 181 |
| The digest with the model's notes | 186 | 176 |
| The digest without the notes | 186 | 168 |
| A summary, written with Codex's prompt | 71 | 70 |
| Nothing at all in view, every answer a guess | 83 | 89 |

With the summary the models mostly said that they can't tell: deepseek-flash about 124 of the 200, Qwen4 about 125. They were wrong 5 times each.

What the plan's table makes of it:

- **The digest is not behind the summary**, so compaction stays on by default.
- **A wrong note is believed over the list**: by deepseek-flash in 8 of 10 sessions and by Qwen4 in 6, where 1 was the limit. The plan's answer was to move the list after the notes. `2026-12-24-a-wrong-note-beside-the-list` tested that first, and no order or wording helped enough. So the list stays where it is, and the owner chose to keep the notes.
- **Saved files are found**: of the 20 questions that only a saved output answers, the models opened the file in 7 and looked in its folder in 3. In 7 they searched the project's own files instead, and in 3 Qwen4 gave the answer with no call. So no tool to search the files is needed.
- **What the notes are worth on decisions is not known.** Those questions were dropped, as told below. On what happened the notes changed nothing for deepseek-flash and gave Qwen4 8 more right answers.

What these numbers can't say:

- Code wrote the questions from the same record that the digest's list is made from. They ask for the kind of thing that the list holds, which favours the digest over the summary. A summary may keep things that nobody asked about here.
- So the digest is shown to keep facts. It is not shown to be better than a summary in general, nor to make a model finish more work.

Where the digest lost to the full history: it marks a call that failed and says nowhere that an unmarked call worked. Asked about a command that had passed, the models said in 22 of 60 cases that they can't tell. With the whole session that happened once.

The false line was the cause of the wrong answers in the ten sessions. With the same digest and no false line, the models read a failed command's end rightly in 19 and 18 of 20 cases. The digest says that the list is right where the two differ, but it says so above up to 8,000 characters of notes, and the false line came last. In one of the ten sessions the command was still in view with its exit code, and deepseek-flash believed the note there too.

The answers cost $2.70: $2.16 for deepseek-flash and $0.53 for Qwen4. With the steps that led to nothing, told below, the test cost about $15.90.

A reply that said "I can't tell" in words, and not with its letter, was counted as no answer during the run and asked again. The code reads it as declining since, and the counts here are made with that code. It changes no right or wrong answer.

## Changes to the plan

- 24 Dec 2026: DeepSeek V4 Pro writes the questions on what was decided, with `deepseek-v4-pro.toml`, in place of Claude Sonnet 5.6. All 16 sessions that Sonnet was asked about came back empty, with no output tokens, for $8.03, and one more call to look into it cost $0.44. The likely cause is a refusal, since the sessions show another model's reasoning. Halter dropped the stop reason, so nothing said so. A refusal is a failure now, and the step names what stopped it.
- 24 Dec 2026: The request for those questions asks for seven, and the first five good ones are used. It leaves out the rules that the user gave, since other questions cover those. When a session has fewer than five it is asked for others, at most three times in one run. Before that, V4 Pro gave four questions for one session and called a tool for another, for $0.35. The cap of this step is $5 for V4 Pro, those two replies included: they are set aside, so the step runs with `--cap-usd 4.65`.
- 24 Dec 2026: The cap of the whole test goes from $14 to $19.47: $8.47 went to Sonnet for nothing, V4 Pro may take $5, and the two models that answer keep their $4 and $2.
- 24 Dec 2026: The right option was the longest in 79 of the hundred questions, so a model could do well by guessing. Before any answer, both models get all 144 questions that V4 Pro wrote with no session to go by, and have to pick, in three rounds. The first two rounds choose, for each session, the five that are guessed right least often. The third measures how often those are. With more than half of them guessed right, nothing is asked until the questions are rewritten. The cap of this step is $1.
- 24 Dec 2026: A reply that holds no answer, such as a tool call, is asked for again, at most three times in all, and the last one stands as no answer. Five questions in a row without an answer stop the run.
- 24 Dec 2026: The questions on what was decided lose their options. Of the hundred chosen ones, DeepSeek-flash guessed 81 right and Qwen4 78 with no session to go by, and of all 144 they guessed 125 and 120, for $0.40. Length was not all of it: they also guessed 86% right where all options were about as long, and 68% where the right one was shorter. So a model now answers each in one short sentence, and DeepSeek V4 Pro grades that sentence as right or wrong beside the right option, without being told which model gave it or what that model had in view. All seven first questions of each session are used, so there are 140.
- 24 Dec 2026: Both models also answer every question with nothing in view, those on what happened too, and have to guess there. These are the limits, set before any such answer came: over both models, at most half of the 200 questions on what happened may be guessed right, and at most 30% of the 140 on what was decided. With the whole session in view, at least 70% of those on what was decided have to be right, asked first about three sessions. A question that a model gives no guess at is left out of its share, and a share with more than a tenth of the questions left out proves nothing. A kind of question that misses its limit is dropped, and the grades of a sample are checked by hand.
- 24 Dec 2026: The cap of the whole test goes to $20.87. The guesses took $0.40, and the judge may take $1. Answers from nothing count towards the $4 and $2 of the two models, and the proof is part of the same files.
- 24 Dec 2026: The questions on what was decided are dropped for good. The proof had 110 of 266 guesses right with nothing in view (41%, limit 30%), and 26 of 42 answers right with the whole session (62%, limit 70%). A check by hand of 86 grades would turn 3 of them, all from wrong to right with the whole session, which changes neither outcome. Fourteen guesses were never asked for, since the cap of that step was spent, and counting them as wrong still gives 39%. So the plan's line on whether the notes earn their call can't be decided here. The code that asked and graded these questions is at commit e8adfdbd.
- 24 Dec 2026: The questions on what happened go on. With nothing in view 172 of 400 guesses were right (43%, limit 50%), and with the whole session 57 of 60. The proof cost $1.35, and its answers to these questions count in the full run.
