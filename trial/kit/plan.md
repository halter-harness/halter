# Test 1: which desktop tool suits DeepSeek

Written before any try with the model. The owner approved it on a card, 2 Jan 2027, 11:49Z: about $6 and at most $15, server included.

## Question
Should Halter give an open model the open desktop driver (cua-driver) as it comes, or put a small code tool of our own around it?

## What runs
The ten jobs of the public test CuaDriverBench, on Linux, with the desktop to the agent alone. Model: DeepSeek V4.1 Flash, effort high. Agent: the one of the public results (Claude Code), so only the tool differs.

| Name | Tool | Tries |
|---|---|---|
| code | cua-driver 0.87 behind one tool that runs the model's own short JavaScript | 100 |
| three | cua-driver 0.87 with its own three tools, up to 12 actions in a call | 100 |
| old | cua-driver 0.38, as the public Linux results ran it | 50 |

Each of the seven small jobs has five versions, tried twice by `code` and `three`. The tools take turns, round by round.

## What counts
- A try passes when the public test's own graders say so: the job is done, and nothing went around the screen.
- A try without a verdict of the graders is made once more. A try that ran out of time or calls counts as failed.
- **The code tool wins when it passes at least 15 tries more than `three` of 100.** Below that, Halter takes cua-driver as it comes.
- `old` only links our numbers to the public ones. It decides nothing.
- Also reported: cost, calls and minutes a try, and results by job.

## Limits
- The relay refuses every request once $10 of model cost is reached. The server costs about $0.43 an hour and deletes itself after 9 hours at the latest, so about $4 at most.
- The first try of each tool on one small and one long job checks the setup. They count. If one can't be tried at all, the test stops there.
- No new try starts after 6.5 hours.

## Known weak spots
- I built the code tool knowing which apps and kinds of control the test has (LibreOffice, hover, dragging, dialogs). I tried it only on apps and files I made up, and ran one small job of the test by script, without a model, to see that the setup works.
- The public rule check reads tool calls for commands. The code tool can't run any: its JavaScript has no files, no network and no programs. If the check objects to harmless code, both numbers are reported, with and without it.
- It says nothing about the Mac, about other models, or about Halter's own loop.
