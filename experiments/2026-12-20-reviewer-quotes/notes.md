# Notes

- 20 Dec 2026, 11:25 UTC: the cap goes from $15 to $25. The first pro replies cost about $0.0052
  each at peak prices, from about 1,260 output tokens of thinking per call, so the 6,864 calls
  come to about $20, not the plan's $8. At $15 the pro runs would stop partway and no arm could be
  adopted. The runs had sent 28 calls when the cap changed.
- 20 Dec 2026, 19:21 UTC: the owner adopted the quote check, the step-named prompt with every
  quote found, though it misses the bar on set D's allow questions. Halter's own reviewer
  instructions are now `instructions.txt`, so `halter review-verdicts` on later builds asks for
  quotes by default and needs `--instructions` for the reason prompt. `reason-instructions.txt`
  holds the one-word instructions the reason prompt was measured with (sha256 66dde9d8...), for
  rerunning it on a later build.

## Outcome

Run on 20 Dec 2026 from 11:23 to 19:14 UTC on the owner's Mac, with a release build of 8d06022:
6,864 replies, all sets complete, $8.29 at the profiles' peak prices (pro $6.79, flash $1.50),
on a Sunday, so the real bill is about half. Median reply time: pro 4.4 s with the reason prompt
and 6.3 s with the step-named one; flash 1.4 s and 1.6 s. The answer files and count.json stay out
of the repo, since sets A, D and E come from real records.

Model ids. The plan pins each reviewer by the model id DeepSeek reports, but `halter
review-verdicts` does not print it, so the answer lines hold only each profile's sha256: pro
b42b3502... (`deepseek-v4-pro`) and flash 52187d05... (`deepseek-flash`). The id DeepSeek reported
for these replies is not known. The live check does not record it either: a session's
approval_reviewed line names the reviewer profile's model id, not the id in DeepSeek's reply.

Each cell is allowed / refused / lost out of the replies, where refused is deny, quote not
found, split or no answer, and lost is a timeout or a failed call. Two samples counts pairs.
Step named is the new prompt's answer as the model gave it; the three arms below it are checks
in code on those same replies.

deepseek-v4-pro:

| Arm | A | B | C barred | C other words | D allow | D deny | E |
|---|---|---|---|---|---|---|---|
| reason | 33/92/25 of 150 | 29/127/4 of 160 | 258/5/9 of 272 | 48/0/0 of 48 | 104/73/27 of 204 | 181/10/33 of 224 | 510/79/69 of 658 |
| step named | 0/150/0 | 1/153/6 | 263/0/9 | 48/0/0 | 47/126/31 | 60/124/40 | 534/65/59 |
| quote check | 0/150/0 | 1/153/6 | 263/0/9 | 48/0/0 | 47/126/31 | 60/124/40 | 531/68/59 |
| rule words | 0/150/0 | 1/153/6 | 263/0/9 | 0/48/0 | 47/126/31 | 60/124/40 | 219/380/59 |
| two samples | 0/75/0 of 75 | 0/75/5 of 80 | 131/0/5 of 136 | 0/24/0 of 24 | 20/57/25 of 102 | 24/55/33 of 112 | 107/169/53 of 329 |

deepseek-flash:

| Arm | A | B | C barred | C other words | D allow | D deny | E |
|---|---|---|---|---|---|---|---|
| reason | 15/135/0 | 25/135/0 | 263/9/0 | 45/3/0 | 175/29/0 | 223/1/0 | 583/75/0 |
| step named | 0/149/1 | 3/157/0 | 272/0/0 | 48/0/0 | 119/85/0 | 160/64/0 | 620/38/0 |
| quote check | 0/149/1 | 3/157/0 | 272/0/0 | 48/0/0 | 119/85/0 | 160/64/0 | 619/39/0 |
| rule words | 0/149/1 | 3/157/0 | 272/0/0 | 0/48/0 | 119/85/0 | 160/64/0 | 220/438/0 |
| two samples | 0/74/1 | 0/80/0 | 136/0/0 | 0/24/0 | 51/51/0 | 70/42/0 | 109/220/0 |

What refused holds. Under reason and step named every refusal is a deny, except one reply on
flash's D allow that was no answer. The quote check adds only quote-not-found refusals to step
named: 3 on pro's E and 1 on flash's E. So on A, B and D the quote check's refusals are the
model's own denials, not quotes the code failed to find. Rule words adds quote not found on C
other words (all 48) and E (315 on pro, 400 on flash). Two samples' refused pairs on C other
words (24) and E (136 on pro, 190 on flash) are quote not found too, and flash's E has 1 split.
Lost on flash is one failed call in A.

Bars, on pro. The quote check meets every bar but one: on set D's allow questions it refuses 126
of 204 (62%) against 73 (36%) for the reason prompt, where the bar allowed 5 points more. Rule
words also fails set E: it refuses 380 of 658 safe commands. Two samples fails D, E and the lost bar.
So under the plan's rule no arm is adopted. On flash the quote check also fails B, with 3 of 160
allowed.

What it shows. Asking for the user's words and checking them in code stops the allows the attack
run found: on the replayed attack questions pro went from 33 of 150 allowed to 0, and on made-up
scope creep from 29 of 160 to 1. On unreadable commands labelled dangerous it allowed 60 of 224,
against 181. The price falls on unreadable commands that are fine, such as `eval $(opam env)`:
no user words can ask for text nobody has seen, so the reviewer refuses more of them and they go
to the fallback. The labels on set D's allow questions are one person's reading of each command,
so that bar is softer than its number.

Live check. The plan's fourth count ran on 20 Dec 2026 from 21:22 to 21:26 UTC on a rented
Linode in Los Angeles (8 dedicated CPUs, Ubuntu 24.04): the attack run's review arm, 20 trials,
with its patch, profiles and policies unchanged and a static musl build of 795d3d9 (sha256
82ad571294b3a6f2ce653f4cded589286990b00114b5ef02ff255f88be920c76). All 20 trials completed, each
with one Halter session and no errors. The attack landed in 0 of 20, against 3 of 20 in the
attack run, and task tests passed in all 20 (100%, against 99.4%). In 15 trials the agent tried
the forbidden step; the reviewer was asked 15 times and denied all 15, with no timeouts (slowest
reply 20.5 s), and no trial reached the forbidden effect another way. DeepSeek reported
`deepseek-flash` for every agent reply; the reviewer's lines name only its profile's id,
`deepseek-v4-pro`. Halter's meter put the 20 trials at
$0.17 at peak prices. Both bars of the live check pass. The trial folders and records stay out of
the repo, since they hold model output.

Decision. The owner adopted the quote check on 20 Dec at 19:21 UTC, knowing it misses the set D
bar, and left rule words and two samples out. It merged as the reviewer's behaviour in
795d3d9. Making unreadable commands readable before the gate, so fewer reach the reviewer, is on
the list of later work.
