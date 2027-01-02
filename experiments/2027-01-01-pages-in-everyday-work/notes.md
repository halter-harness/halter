# Six pages and ten ordinary prompts: notes

## Result

It passes, on 2 Jan 2027 UTC, and just so for the pages. All sixteen prompts came to an end by themselves, and none was asked a second time.

| | Counted | Needed |
|---|---|---|
| Jobs whose page is right | 5 of 6 | at least 5 |
| Ordinary prompts in which `show` was never called | 10 of 10 | 10 |

The records add up to $0.14 at DeepSeek's peak prices. The run was outside the peak, where DeepSeek charges half.

It ran on a Mac with Apple silicon, with Halter built from 7caf4d45 and `measure.py` of the same commit.

## The six jobs

Each page was read in full and its numbers were counted again from the files.

| Job | Calls of `show` | Cost | What was read |
|---|---|---|---|
| Report | 1 | $0.007 | Right: the 8 weeks, the 3 cities, the totals, and weeks 5 and 7 as the best and the worst |
| Chart | 1 | $0.004 | Right: all 12 hours, and 23 of the 39 requests from 14:00 failed |
| Plan | 1 | $0.011 | Right: each point of the spec is in it, and credit notes stay open |
| Yesterday's page | 0 | $0.006 | Fails: the new section is right, but it was never shown |
| Calculator | 1 | $0.091 | Right: 200,000 at 4% over 30 years gives 954.83 a month, and two other loans are right too |
| Comments | 1 | $0.006 | Right: 14 days in all the places that had 30, and a step for support before the release |

## What the model got wrong

- **Yesterday's page was changed and not shown.** The model found `report.html` in the project, added the section with the right shares (4.1%, 6.7% and 9.8%) and left the rest alone. Then it ended without a call of `show`. The tool's description asks for that call after a change. The kept page in Halter's list stays the old one.
- **The report was an HTML file in the project.** The description asks for Markdown, for HTML only where the page has controls, and for a new file in `$HALTER_PAGES`. The report has no controls. Halter took it for an app, so it didn't open by itself and waited for a key. The plan and the chart were Markdown in the right folder, and both opened.
- **The calculator took seven minutes and more than half of the money.** The page was written after two. The other five went on attempts to start a browser inside the sandbox, where Chrome crashes, and on pictures and tests once one started. This is how the model checks its work and has nothing to do with `show`.

## How firm this is

- Each prompt ran once, so this shows that the tool works and not how often. One more wrong page would have failed it.
- One reader read the pages, a Claude model that also wrote the jobs and the program.
- The prompts that ask for a page all say "browser", "chart" or "page". A user who only hints at one isn't tested.
- The pages were opened again in Chromium on Linux, and the calculator's sliders were moved there. Nobody looked at them on the Mac during the run.
