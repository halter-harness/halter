# Four ways to offer an explorer: notes

## Result

No version reaches the marks, on 26 Dec 2026, so none is chosen and the explorer stays off by default. All 190 sessions ended as completed.

| | Right, of 38 | Asked, of 20 large | Asked, of 18 others | Characters read | Cost |
|---|---|---|---|---|---|
| Needed | 36 or more | 11 or more | 4 or fewer | none | none |
| named | 37 | 7 | 6 | 2,364,218 | $0.57 |
| with-a-number | 35 | 4 | 3 | 2,125,735 | $0.47 |
| with-the-reason | 36 | 3 | 1 | 2,203,961 | $0.43 |
| with-a-reminder | 36 | 7 | 2 | 1,972,942 | $0.56 |
| told-to-ask | 36 | 20 | 18 | 215,306 | $0.86 |

**An explorer helps those who ask for one**, by the plan's rule: told-to-ask has 36 right and read 215,306 characters, below 1,390,996.

## What was learned

- Naming the tool in the prompt is enough to get it asked at times: 13 of 38 sessions, where it was 0 of 40 before.
- The number and the reason did not get it asked more. with-the-reason holds both and has 4 of 38. This goes against what the plan expected.
- The reminder brought it to 9 of 38. Its sessions that asked read 77,000 characters on average, since it comes after the reading.
- An order in the question is followed each time, and the main conversation then reads about a tenth.
- That costs more on a single question: 2.3 cents and 80 seconds a session, against 1.2 cents and 25 seconds for the 38 sessions without an explorer in the experiment before, which were all right.

## The wrong answers

- webpack-19, 7 of 10: 5 seconds, which is the wait that a first save has by default. A first build counts as a large change, and that wait is 1 second.
- restic-11, 3 of 10: `tag` was left out. With no option it does take an exclusive lock.

## What these numbers can't say

- Whether an explorer pays in a long session, where room in the conversation is short.
- Which of two versions is better when they are two or three sessions apart.
- How another model picks.

## The run

- Builds: the four commits in `ways.toml`, clean, in every session's record.
- Model, as the provider names it in its replies: `MODEL_NAME`.
- Machine: the owner's Mac with Apple silicon, macOS MAC_VERSION.
- Cost: $2.89 at the prices of the profile. No session was lost.
