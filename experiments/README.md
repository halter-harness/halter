# Experiments

Every change to Halter that claims to make it better is tested here, and every test is kept, the failures too. Together these folders tell the story of how the harness changed and why.

## One folder per experiment

Name the folder with the date the plan was written and a short name, for example `2027-01-10-shorter-system-prompt/`. It holds a plan, its result and notes, and the verdicts when a judge read the passing tries, and each file has one writer:

| File | Written by | When | Holds |
|---|---|---|---|
| `plan.toml` | A person | Merged by pull request before the run | The hypothesis, the one thing changed, whether it claims a better score or a lower cost, baseline and candidate, model, split file and split, tries per task, sandbox and cost caps |
| `result.json` | `halter-result`, never by hand | After the run | The plan's and split file's hashes, the Harbor jobs, each arm's manifest and card, the paired difference with both intervals, cost, lost tries, the decision and every try |
| `graded-twice.json` | `halter-graded-twice`, never by hand | After a run graded twice, in place of `result.json` | Each arm's pass rate at the first "done" and at the end, the gain with both intervals, the tries it fixed and broke, its extra cost, the decision and every try |
| `verdicts.json` | `halter-judge-passes`, never by hand | After the run, before the result | The judge's verdict on each passing try, earned, unearned, not judged or left out of its draw, with its reason |
| `notes.md` | A person | After the run | What happened, the hiccups and what we learned |

The plan merges before the run, so GitHub's merge time shows it came first. `result.json` stores the plan's sha256, and CI fails if `plan.toml` changes after a result exists. To change a plan after that, add a dated line to `notes.md` saying what changed and why.

## Schemas

`schema/plan.schema.json` and `schema/result.schema.json` describe the two machine-read files. Each file carries a `schema_version`. A plan is checked against the schema of its own version, so plans written at version 1 stay valid against `schema/plan-v1.schema.json`. A version 2 plan is a comparison of two arms, a set of task checks, a run graded twice or a measurement. A comparison has a `result.json` and a run graded twice a `graded-twice.json`. The other two have neither.

A measurement compares no two versions of Halter. It counts something over inputs it pins, such as the gate's verdicts on a set of commands. Its plan names each count, what it is counted over and the question it answers, each input with what fixes it, any stop rule and the cost cap. Its outcome goes in `notes.md`, with the counts.

When a measurement counts the tries of Halter itself, such as how many tasks each of three models solves, its plan also names the arms, each a build and a profile, and the one benchmark whose development tasks they work on. All arms run in one Harbor job. A try's arm is read from its profile, so no two arms may share one.

A run graded twice (`kind = "graded-twice"`) asks what an addition gains that works after the model first says it is done, such as a second look at the work. Each try saves its work at the first "done" and goes on. Both states of the same try are graded, so the luck between two tries drops out. For a DeepSWE task a state is the patch its grader takes, and for a Terminal-Bench task a copy of the whole container. The plan's `[addition]` is the build and profile with the addition. What it has to beat is either a second arm, `[alternative]`, or an earlier run graded twice, named in `alternative_result`.

`splits/` holds the split files, one per task pool, each described by `schema/split.schema.json`. A split file is written once and never edited: a comparison plan names one, its result stores the file's hash, and CI fails if the file changes after that. CI checks every experiment folder and split file:

```sh
cd python && uv run halter-check-experiments ../experiments
```

A comparison names one model, and both arms run it. When the change is the model or the host that serves it, a Halter candidate names its own in a `[candidate.model]` table, and its profile must name that id. The baseline always runs the plan's model, and its profile's prices price both arms, so a cost difference comes from the tokens and the cache alone. The notes give each arm's real bill.

## The two splits

A split file divides a task pool into a development split and a held-out split, drawn once with a recorded seed. The tasks of one project, or of one family of near-copies, always land in the same split, so a lesson learned on one can't reach a held-out twin. A task whose grader fails its own solution, or passes work left undone, is removed with its reason.

Changes are screened on the development split as often as needed. A held-out run is a confirm: it runs every held-out task, never a sample, and only a `keep` there lets a change merge. A plan may limit the tasks per benchmark only on the development split, for a pilot.

## The commands

| Command | Reads | Writes |
|---|---|---|
| `halter-split-tasks` | The task checks' job folders, the datasets and the family map | A new split file in `splits/`, never over an old one |
| `halter-plan-jobs` | A merged plan and its split file | Harbor job files in `job-files/`, which git ignores, and the commands that run them |
| `halter-second-grades` | A finished job of a run graded twice and the tasks folder | Two more jobs, `<job>-end` and `<job>-first`, with the grades at the end and at the first "done" |
| `halter-result` | The experiment's folder and its finished job folders | The experiment's `result.json`, never over an old one |
| `halter-graded-twice` | The experiment's folder and its finished job folders, each with its second grades beside it | The experiment's `graded-twice.json`, never over an old one |
| `halter-inspected-tries` | Finished job folders | `inspected-tries/`, which git ignores: the failed tries and as many passed ones of the same tasks, for a measurement of inspectors |
| `halter-inspector-results` | The experiment's folder, `inspected-tries/` and the finished jobs of one half of its tasks | The judge's answers and the counts beside the tries and, after the first half, the instructions that the second half reads |
| `halter-checked-reports` | The experiment's folder, `inspected-tries/` with the reports beside each try, and the finished jobs of the inspector that checked them | Nothing. It prints how many true and false reports were kept |
| `halter-carried-on` | The same as `halter-checked-reports`, with the finished jobs in which the tries' sessions were carried on | Nothing. It prints, for each arm, which tries were fixed and which were broken, and how many reports no longer show |

`halter-result` refuses to count until every check passes. The plan, its split file and its profiles must be the copies on `origin/main`, so fetch first. Every trial must be a planned task with the split file's digest, run by one of the two arms, with the planned number of tries. A Halter trial's session record must name the plan's commit, a clean build and the plan's profile. A run is void when more than 1 in 20 of an arm's planned tries were lost, and then nothing is written. A grader that runs out of time counts as a failed try, not a lost one, and is not run again: on the task checks no grader came near its limit on the reference solution, so a timeout means the agent's code hangs.

A run on the held-out split is counted only with a `verdicts.json` in the experiment's folder; a run on the development split uses one when it is there. The file must name exactly the run's passing tries. A pass the judge found unearned counts as a failed try and keeps the judge's reason, so a person can read the trace and disagree in `notes.md`. A try the judge gave no answer on keeps its pass, and when more than 1 in 10 of an arm's passing tries have no answer, `halter-result` warns that a keep stands only once someone has read why. When the judge could not pay for every passing try, it judged the tasks where the arms differ and a draw of the rest; the tries its draw left out keep their pass and are counted on the card. A drawn try found unearned means the draw can't stand for the rest, so `halter-result` refuses the file until every passing try is judged.

## The decision rules

Each task gives one number per arm: its solved tries over its graded tries. A task with no graded try in an arm leaves both arms. The estimate is the mean over tasks of the candidate's rate minus the baseline's, in percentage points, with every task weighing the same.

The rules run in this order, and the result names the one that decided:

1. `vetoed` when the candidate's share of lost tries is at least 2 points above the baseline's and the 90% paired interval of the per-task difference in lost share lies above zero.
2. For a plan that claims a better score, `keep` when the lower edges of both the 90% paired t interval and the 90% bootstrap interval over projects are above zero.
3. For a plan that claims a lower cost, `keep-for-cost` when the 90% bootstrap interval of the difference in cost per solve lies below zero and the score estimate is no more than 2 points down.
4. `not-proven` otherwise.

On the development split the result also says whether the change is worth a confirm: yes unless it was vetoed or its estimate points the wrong way.

A run graded twice has rules of its own, on the pass rate at the end minus the rate at the first "done" of the same tries. The end state is graded twice as well: when more than 1 in 50 of those pairs differ, the grader can't tell the two states apart and nothing is written. A copy of a container holds its disk and no running processes, so a task that needs a live server can fail from both copies. Such tries are listed under `copies_unlike_live` and named when the run is counted, and what happened to them is read from the grades of the run itself. A run where an arm lost more than 1 in 20 of its planned tries is void too.

- On the development split the addition `goes-on` when it gains 1 point or more and more than the alternative. Otherwise it `stops`.
- On the held-out split it is a `keep` when the lower edges of both 90% intervals are above zero, the gain is 2 points or more, and it is more than the alternative's. The alternative's gain may come from an earlier run on the development split, so the held-out run need not pay for it again. Otherwise it is `not-kept`. A pass the judge found unearned counts as failed at both points. The judge reads only tries that passed at their end, so `halter-graded-twice` names each one that passed at the first "done" and then failed, for a person to read.

Every random draw comes from a seed taken from the plan's hash, so it was fixed before the run. CI works every number of a result out again from its task rows and fails when any differs by more than one part in a billion.
