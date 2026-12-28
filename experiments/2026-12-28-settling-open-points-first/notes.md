# Settling open points first: notes

## Result

The step does not pass, on 28 Dec 2026. It is not built, and no other wording is tried. All 384 conversations came back.

| | Two questions | Plain question | Needed |
|---|---|---|---|
| Gain over the models' own pass rates | 4.1 points | 1.3 points | at least 12 |
| Models with a gain | 2 of 4 | 3 of 4 | at least 3 |
| Answers that name the point | 157 of 192, 82% | 140 of 192, 73% | at least 60% |

The gain of each model, in points:

| | Two questions | Plain question |
|---|---|---|
| DeepSeek V4.1 Flash | 9.4 | 3.1 |
| Qwen4 35B | -1.5 | 4.6 |
| GLM-5.3-Flash | 10.0 | 7.4 |
| Mistral 5 Nano | -1.4 | -9.7 |

## The counts

Each cell is for 48 answers.

| Two questions | Right pick | Another pick or none | Point not named | No answer |
|---|---|---|---|---|
| DeepSeek V4.1 Flash | 33 | 11 | 4 | 0 |
| Qwen4 35B | 15 | 24 | 8 | 1 |
| GLM-5.3-Flash | 16 | 19 | 6 | 7 |
| Mistral 5 Nano | 22 | 17 | 9 | 0 |

| Plain question | Right pick | Another pick or none | Point not named | No answer |
|---|---|---|---|---|
| DeepSeek V4.1 Flash | 29 | 11 | 8 | 0 |
| Qwen4 35B | 17 | 21 | 8 | 2 |
| GLM-5.3-Flash | 12 | 16 | 12 | 8 |
| Mistral 5 Nano | 16 | 18 | 14 | 0 |

On the points that a model passes on its own at least 4 times in 5, the pick was not the right one in 19 of 48 answers to the two questions and in 13 of 48 to the plain question.

Right picks and points named, of 24 answers for each task:

| | Two questions, right | Named | Plain question, right | Named |
|---|---|---|---|---|
| awilix | 6 | 23 | 5 | 19 |
| bandit | 7 | 7 | 1 | 1 |
| happy-dom | 11 | 21 | 11 | 20 |
| oxvg | 12 | 23 | 7 | 24 |
| ink | 12 | 19 | 11 | 17 |
| dateutil | 11 | 20 | 16 | 21 |
| expr | 21 | 23 | 19 | 21 |
| optique | 6 | 21 | 4 | 17 |

## What was learned

- The models see the open point. They name it in about four of five answers when they are asked.
- Seeing it doesn't settle it. Of the 157 answers to the two questions that named the point, 86 picked the reading that the test accepts, which is 55%. On the same points the models pass 50% of the time on their own. For the plain question it is 74 of 140, or 53%, against 51%.
- The two questions got the point named more often than the plain one, in 157 answers against 140. Their first question also differs, so this doesn't show that going over the list a second time is what helped.

## How firm this is

One reader graded all the answers, a Claude model, without seeing the model, the wording or how the session ended. The grades were fixed before they were matched to the models.

- Some answers only gave a general rule that decides the point, such as sorting every error by its message. They count as naming it. Counted as not naming it, in the two tasks where this was common, dateutil and expr, the gain is 1.4 points and 69% name the point.
- With every named point without a pick, and every wrong pick on optique, the task that did worst, counted as not named, the gain is 9.8 points.
- With any one task left out, the gain lies between -2.0 and 10.1 points.
- Drawing the answers again at random within each task and model gives 12 points or more about 3 times in 10,000. That treats the answers as separate, though some come from the same session.
- The plan also scores a right pick 0 when its session had made the same pick and still failed. That was not applied. It can only lower the gain, so it can't change the outcome.

## What these numbers can't say

- Whether a whole task would pass more often. No code was written here.
- Anything about tasks without such a point. These eight were chosen because failed tries got the point wrong.
- Whether a person is helped by hearing about these points. The models name them often enough to make that possible.

## The run

- Program: main at 74872a8a91528602dbf51b5678e81824e578b5ab, on the owner's Mac.
- The first 8 answers were read before the rest. None was refused, cut off or a tool call, and they cost $0.063 as counted.
- DeepSeek was asked inside its peak hours, where the plan says outside them. The owner decided that, and the check in the program was switched off on that Mac. It changes the price and nothing else.
- Cost: $4.12 as counted, of a cap of $10: DeepSeek $1.65, GLM $1.12, Mistral $0.82 and Qwen4 $0.52. With all of DeepSeek at its peak price, which is twice as high, it is $5.77.
- 19 conversations ended in a tool call. One of them had an answer before it, which was read. The other 18 are the ones without an answer, and they score the model's own pass rate. Without them the gain is 4.8 points.
