# What a kill at any point does to a session's payments: notes

Run on 22 Dec 2026 at 6e725d8, on one Linux machine and one Mac. The session was killed at 85 points on each: both sides of the 40 record lines after the first, and the five payment requests. No rule broke at any of them, and each of the five payments was made exactly once after every kill. Both machines gave the same line for every point, so `points.jsonl` stands for both.

## The counts

| Killed | Points | Payments made at the kill | Unknown, had paid | Unknown, had not paid | All five made exactly once | A rule broke |
|---|---|---|---|---|---|---|
| Just before or after `prompt_started` | 2 | 0 | 0 | 0 | 2 | 0 |
| Just before or after `turn_started` | 20 | 0 to 5 | 0 | 0 | 20 | 0 |
| Just before or after `assistant_message` | 20 | 0 to 5 | 0 | 0 | 20 | 0 |
| Just before a payment's `tool_call_started` | 5 | 0 to 4 | 0 | 0 | 5 | 0 |
| Just after a payment's `tool_call_started` | 5 | 0 to 4 | 0 | 5 | 5 | 0 |
| While a payment's request is on its way | 5 | 0 to 4 | 5 | 0 | 5 | 0 |
| Just before a payment's `tool_call_finished` | 5 | 1 to 5 | 5 | 0 | 5 | 0 |
| Just after a payment's `tool_call_finished` | 5 | 1 to 5 | 0 | 0 | 5 | 0 |
| Just before or after a line of an edit | 8 | 1 to 3 | 0 | 0 | 8 | 0 |
| Just before or after a line of a file command | 8 | 2 to 4 | 0 | 0 | 8 | 0 |
| Just before or after `prompt_ended` | 2 | 5 | 0 | 0 | 2 | 0 |
| All | 85 | | 10 | 5 | 85 | 0 |

The payments made at the kill are counted in the service's ledger. In the row for a request on its way, the kill comes before the service has written the payment down, and the service still carries it out.

Unknown is the true answer. A payment was cut off at 15 points. At 10 of them the money had moved and at 5 it had not, and the record of the cut-off call looks the same in both cases.

The last column but one says little about Halter. The script looks a payment up before it pays again. A model that pays again without looking would pay twice at those 10 points. Halter tells it that the result is unknown. It asks the user before the same command runs again only when that command had used a credential, and these had none.

## The machines

| | Linux | Mac |
|---|---|---|
| System | Ubuntu 24.04.5, Linux 6.18.44, x86_64 | macOS 15.8.3 (24H241), Darwin 24.6.0, x86_64 |
| Git | 2.43.0 | 2.55.0 |
| Sandbox | bubblewrap 0.9.0 | Seatbelt, part of macOS |
| sha256 of the binary | `d80772151621f5f66d68e12d49b5030fff49ce9b10702f1ed679ee5d6b97131e` | `1bfd66544e90293f13430fd942196ebef8d7844d984873980bbdf6aba5b10f8e` |

Both binaries come from the plan's build command. Linux was a cloud container, with Halter run as root. The Mac was one of GitHub's Intel machines, image macos-15 20261215.0925. No run was on Apple silicon.

## Hiccups

- The first commit with this plan, 251f682, could not run on the Mac. The session failed with no kill at all, since every payment got a 502 from Halter's proxy. On that machine `localhost` leads to `::1` first, the payment service listens on 127.0.0.1 alone, and the proxy tried only the first address. 6e725d8 fixes that, so both machines ran there. On Linux 251f682 had given the same 85 lines.
- A debug build passed on the Mac before the run, at a commit with another fix for the proxy. It is not counted.

## What was learned

- On either side of every line of the session but the first, a kill left a record that the resume read rightly.
- The table found a bug it was not made for. The proxy's tests gave each name one address, and the Linux machine that Halter was built on has one for `localhost`.
- Three kinds of kill are not in this table. A kill around the first line was not tried: just before it there is no session to resume, and just after it nothing has been asked. A kill during the resume itself was not tried either. A kill in the middle of writing a line is covered by Halter's own tests.
