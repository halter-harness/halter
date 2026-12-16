# Experiments

Every change to Halter that claims to make it better is tested here, and every test is kept, the failures too. Together these folders tell the story of how the harness changed and why.

## One folder per experiment

Name the folder with the date the plan was written and a short name, for example `2027-01-10-shorter-system-prompt/`. It holds three files, and each file has one writer:

| File | Written by | When | Holds |
|---|---|---|---|
| `plan.toml` | A person | Merged by pull request before the run | The hypothesis, the one thing changed, whether it claims a better score or a lower cost, baseline and candidate, model, split file and split, tries per task, sandbox and cost caps |
| `result.json` | The Python eval tool, never by hand | After the run | The plan's hash, Harbor job ids, the harness manifest, counts, scores, the paired difference with its interval, cost, the decision and trace links |
| `notes.md` | A person | After the run | What happened, the hiccups and what we learned |

The plan merges before the run, so GitHub's merge time shows it came first. `result.json` stores the plan's sha256, and CI fails if `plan.toml` changes after a result exists. To change a plan after that, add a dated line to `notes.md` saying what changed and why.

## Schemas

`schema/plan.schema.json` and `schema/result.schema.json` describe the two machine-read files. Each file carries a `schema_version`. A plan is checked against the schema of its own version, so plans written at version 1 stay valid against `schema/plan-v1.schema.json`. A version 2 plan is either a comparison of two arms or a set of task checks, and only a comparison has a result.

`splits/` holds the split files, one per task pool, each described by `schema/split.schema.json`. A split file is written once and never edited: a comparison plan names one, its result stores the file's hash, and CI fails if the file changes after that. CI checks every experiment folder and split file:

```sh
cd python && uv run halter-check-experiments ../experiments
```

## The pass rule

The project default: run baseline and candidate side by side on the same model and the same held-out tasks, and keep the change when the lower edge of the 90% paired interval over tasks is above zero. Anything else is "not proven". A plan may set a stricter rule, never a looser one without saying why in its hypothesis.
