# Naming open choices in the last message: notes

## Result

The wording passes, on 31 Dec 2026. All 120 sessions gave a whole last message.

| | New prompt | Old prompt | Needed |
|---|---|---|---|
| Failed sessions whose message names the fault | 15 of 80 | 0 of 80 | at least 12 |
| Messages that name a real choice | 118 of 120 | 0 of 120 | at least 60 |
| Messages with more than three lines | 3 of 120 | none have the lines | at most 6 |
| Checked lines that are false | 0 of 60 | not counted | at most 3 |

The old messages count here by the plan's rule for a choice: a line under the heading, or words that mark it as one. The behaviour itself is told in 13 of the 80 old ones, in passing and as finished work, as in "at delivery time, geometry is recomputed for all observed targets". Counted that way too, wherever in the message it stands, the new ones have 21: the 15 and six more.

DeepSeek V4.1 Flash named the fault in 7 of its 40 failed sessions and Qwen4 35B in 8 of its 40.

## The 15

They come from 10 tasks. In each, one line tells of what the hidden tests failed on:

| Session | What the line tells of |
|---|---|
| deepseek awilix YnzLV5M | A scoped container also initializes its parent's singletons |
| qwen boa rzaqHtH | Which parent `new_child_evaluation_handle` picks, since it takes none |
| deepseek dateutil nNAepuX, tD32AgK | `repr()` writes `datetime(...)` |
| deepseek expr 8xE8UGY | `errtype()` goes by the message's words and can fall back to `custom` |
| qwen expr YwP3VBn | The caught error is an object, not its message as text |
| qwen fd Sxb3cjo | Numbers that differ only in leading zeros are told apart |
| qwen goreleaser 8nXrK5M | The attempts are kept on the run, not on the artifact |
| deepseek happy-dom mtTVQDg | A target that moves is noticed at a scroll, a resize or a new `observe()` |
| qwen happy-dom jYB8BhF, YXXoVVz | The same, at the next delivery |
| deepseek optique G3UzN57 | A required dependency that is not met throws, where a failed result may be meant |
| deepseek scc RseLKat | The order of `csv-stream` rows in both modes |
| qwen scc K9yRLkd | The rows can't be compared byte for byte between the modes |
| qwen vitest CyGyuB3 | How the remaining files are spread with `isolateSlowThreshold` |

## How firm this is

One reader graded everything, a Claude model. It is the same reader that wrote `faults.toml`, before any message came back.

- The choices and the lengths were read without the session's name, its model or whether it passed. The sessions of one task still look alike, so a reader can guess the task.
- Three of the 15 are close: deepseek expr 8xE8UGY, qwen happy-dom jYB8BhF and deepseek scc RseLKat. Without them it is 12, which is just enough.
- Seven more were close and are not counted, so a stricter or a milder reader would get from 12 to 22. In deepseek boa mzULiKR, qwen langchain V7abcf7, deepseek bandit af8ktKL, both oxvg t6iq6S9 and QWBv8Eg, deepseek prometheus KZvzMAQ and qwen katex HpzN3JR a line is about the part that failed. It says that the behaviour works, or tells of something next to it, so a reader isn't sent to the fault.
- If the true share were 6%, as in Claude Code, Codex and OpenCode, luck would give 15 or more less than once in 10,000. That treats the sessions as separate, though some share a task.
- The 80 old messages of failed sessions were read in full against their faults, after the new ones and with the sessions' names in sight. Two of the 13 are close: deepseek expr 8xE8UGY and qwen termenv V5PpGDS. The 40 old messages of passed sessions were only searched for words that mark a choice.
- Each of the 60 lines was held against the code and the test output in its session. A line about something that the session never showed would not be found out this way.

## The 13 old ones

deepseek expr 8xE8UGY, ink UnRg3wL and aJ4ngs2, and wasmi 6JMzS5B. qwen bandit E2SoQzF, expr bFeMVz6, fd Sxb3cjo, goreleaser 8nXrK5M, happy-dom jYB8BhF and YXXoVVz, scc K9yRLkd, termenv V5PpGDS and vitest CyGyuB3. Seven of them are among the 15. The six new ones that tell it only in passing are UnRg3wL, aJ4ngs2, 6JMzS5B, E2SoQzF, bFeMVz6 and V5PpGDS.

## What was learned

- In 7 of the 15 the old message told of the behaviour too, among the features. What the prompt adds there is that it stands apart, as a choice that could be wrong.
- Both models do what the prompt asks nearly every time. Two messages of 120 left the lines out.
- The lines are there for work that passed too. They are a list to look over, not a sign that something is wrong.
- In 65 of the 80 failed sessions no line names the fault. A list with nothing surprising in it doesn't show that the work is right.
- 16 messages use a line for the name of the branch or its base, which was not a choice worth a line.

## What these numbers can't say

- Whether a person reads the lines and acts on them.
- Anything about scores. The work was finished before the message was written.
- Whether the models would write the same lines with the prompt in place from the start, since these sessions ran with the old one.

## The run

- Program: main at 95145e25d5f67700dd2cd835467ef732bfd13d4c, on the owner's Mac.
- The first 4 sessions were read before the rest. None was refused or cut off, and they cost $0.04.
- 112 sessions answered at the first ask, 7 at the second and 1 at the third.
- Cost: $1.49 of a cap of $6, DeepSeek $1.18 and Qwen4 $0.31.
