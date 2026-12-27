# What a model does with an inspector's reports on its finished work: notes

## Result

This was not run, and no model was called for it. On 27 Dec 2026 the owner stopped it, together with the inspector as a step that Halter takes by itself. What a model does with the reports is still not measured.

## Why it was stopped

- **The inspector had already failed the rule that was to decide on it.** The notes of `2026-12-26-settling-doubts-on-other-tasks` say how: 3 of 51 failures found, with an upper end of 13% where the plan asked for 25%.
- **The marks could be met while Halter solves fewer tasks.** The 124 tries are 68 failed and 56 good ones. In the runs they come from, Halter passed 231 of 320 DeepSWE tries. Breaking 4 of 56 good tries, which the marks allow, is about 15 of those 231 when 9 in 10 good tries get a report. That is more than the 12 fixes the marks ask for.
- **Most of what it could fix comes from the tasks that the instructions were written from.** Of the 23 failed tries with their failure among the reports, 19 are from that half. On the other half it is 4 of 38 failed tries.
- **Harm would not have ended the work.** When good work breaks, the plan changes the message or the rule for what goes back. When reported failures stay unfixed, it asks only for the reason. Only a second look without reports that did about as well would have taken the inspector's place.

## What we learned

- **A plan for something that acts on every session has to weigh its marks by how often work is good and how often it is bad.** Marks on a chosen set say little about the gain.
- **A stop rule has to be read again whenever a later run counts the same thing.** Here the count that met it was written down the day before anyone held it against the rule.
