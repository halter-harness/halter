# A sheet of what was asked and what shows it

**2 January 2027, the plan changed after a first try.** The plan merged in #605 had one judged reviewer, deepseek-flash with its thinking on and 16,000 output tokens, and deepseek-v4-pro beside it. Its first six sessions, four of them failed, cost $0.77 and the full run did not start:

- 6 of 34 answers were lost, 3 from each reviewer. Each had thought up to the limit three times and held no verdict. The full run would have cost $8.23, over its cap of $5.
- deepseek-flash sent back every change it read without the sheet, 11 reviews in all, those of the work that passed too. Nothing can be stopped that is never merged, so the first mark could not be met. With the sheet it merged 4 of 10, and three of those were failed work.

So the plan now judges a quick reviewer, which answers without thinking first, and keeps the one that thinks as a guard with room for 64,000 tokens. It also tests the gaps alone beside the whole sheet, since a long list of proven points may be what talked the reviewer into merging. plan.toml names the published work behind these choices. deepseek-v4-pro is gone: one review cost about $0.09. The sessions, the prompt for the sheet and the first three marks are the same. The fourth mark with what follows from it, the start rule about merged wrong work and the cap of $16 are new. The answers of the first try count for nothing, and the program refuses a folder that holds them. Its money is not counted in the $16, and no quick review had been asked when this was written.
