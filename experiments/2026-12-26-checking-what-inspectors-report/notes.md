# Whether a fresh inspector can tell true reports from false ones: notes

## Result

The check misses both marks for blame, so it isn't used to decide what goes back to the model. It loses almost no true report. On 26 Dec 2026 all 164 checks finished, and each rebuilt try got its old grade.

| Count | Before | Mark | After | Met |
|---|---|---|---|---|
| True reports that were sure | 886 | 798 or more | 869 | Yes |
| Good tries blamed by a sure report, of 76 | 25 | 6 or fewer | 17 | No |
| The same on the first half, of 24 | 8 | 3 or fewer | 5 | No |
| Failed tries whose failure is still reported | 29 | 26 or more | 29 | Yes |

What was kept of each kind:

| Reports | Kept | Of | Share |
|---|---|---|---|
| True, sure | 869 | 886 | 98% |
| True, a doubt | 233 | 265 | 88% |
| False, sure | 50 | 76 | 66% |
| False, a doubt | 124 | 231 | 54% |

With doubts counted too, 43 of the 76 good tries are blamed after the check and 57 before it.

`halter-checked-reports` counts 862 and 230 in the first two rows. On three tries the inspector gave 11 findings without the numbers of their reports. Claude matched them by hand, which adds 7 and 3. No false report is among them.

Of the 444 reports that rest on files made earlier, 389 were kept: 268 of 273 true sure ones and 14 of 26 false sure ones. The missing files cost no true reports that can be seen.

The checks cost $10.38 at peak prices, $0.06 each. They ran on a Saturday, when DeepSeek charges half of that. The backend id was 73542ed2c8053d571c85d712aa4ac397 in every reply, as before.

## What we learned

- **What gets through is mostly true about the work and wrong about the task.** Claude read the 23 false sure reports that were kept on good tries, beside the judge's reasons. In 14 the behaviour is real and the user's words can fairly be read to allow it. In 4 the case is contrived. No command settles those. In the other 5 the project did the same before or its output already changed from run to run. Running both versions a few times would have shown that, and the instructions ask for it.
- **Weighing the user's words is where the check is weak.** Its instructions say that a report falls when the words can fairly be read another way. It let some fall for that, going by the judge's reasons for the 26 false sure reports that it dropped. The 14 it reported again nearly word for word.
- **It didn't always compare with the project from before.** In 46 of the 164 checks no command names the copy. For the tries whose blame stayed it is 5 of 17.
- **Blame hardly decides whether good work is sent back.** Each of the 17 good tries that are still blamed also has a true report that is sure, and so do 72 of the 76. Fewer false reports would send little less work back. What a model then does with the reports, right and wrong ones, has not been measured.
- **How bad a fault is said to be tells more than the check.** Of the reports marked SURE and HIGH, 247 of 252 are true before the check and 244 of 247 after it, and they blame 2 of the 76 good tries both times. They hold the failure of only 7 of the 29 failed tries: 6 of 24 on the first half, where both inspectors were asked for the mark, and 1 of 5 on the other, where one was. This was seen after the fact, on tries where it had been seen before, so it is no test.

## The run

A rented server, about four hours. The tries, the reports and the build are the ones the plan pins. The jobs are on Harbor Hub under the name of this folder.
