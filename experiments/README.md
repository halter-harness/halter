# Experiments

Every change to Halter that claims to make it better is tested here, and every test is kept, the failures too. Together these folders tell the story of how the harness changed and why.

## One folder per experiment

Name the folder with the date the plan was written and a short name, for example `2027-01-10-shorter-system-prompt/`. It holds three files, and each file has one writer:

| File | Written by | When | Holds |
|---|---|---|---|
| `plan.toml` | A person | Merged by pull request before the run | The hypothesis, the one thing changed, baseline and candidate, model, task split, tries per task, the pass rule and a cost cap |
| `result.json` | The Python eval tool, never by hand | After the run | The plan's hash, Harbor job ids, the harness manifest, counts, scores, the paired difference with its interval, cost, the decision and trace links |
| `notes.md` | A person | After the run | What happened, the hiccups and what we learned |

The plan merges before the run, so GitHub's merge time shows it came first. `result.json` stores the plan's sha256, and CI fails if `plan.toml` changes after a result exists. To change a plan after that, add a dated line to `notes.md` saying what changed and why.

## Schemas

`schema/plan.schema.json` and `schema/result.schema.json` describe the two machine-read files. Each file carries a `schema_version`. CI checks every experiment folder against them:

```sh
cd python && uv run halter-check-experiments ../experiments
```

## The pass rule

The project default: run baseline and candidate side by side on the same model and the same held-out tasks, and keep the change when the lower edge of the 90% paired interval over tasks is above zero. Anything else is "not proven". A plan may set a stricter rule, never a looser one without saying why in its hypothesis.
