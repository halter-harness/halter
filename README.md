# Halter

Halter is an open-source agent harness: the program that sits between a language model and your terminal, and turns the model's replies into commands, file edits and answers.

**It is being built.** `halter run` and `halter resume` work from a terminal with nobody attending. The terminal UI, the sandbox and the rest come in later stages.

## What it aims to be

- A thin core, written in Rust and shipped as one binary called `halter`.
- Good with open-weight and local models, not only the largest hosted ones.
- Honest about cost: what each turn costs, shown as it happens.
- Changed only by evidence. Every change that claims to make Halter better is tested side by side against the version before it, and the result is kept here whether it passed or not. See [`experiments/`](experiments/).

These are aims, not claims. The experiment log will show how close it gets.

## Layout

| Path | What it is |
|---|---|
| `crates/halter-core/` | The loop, its events, the session record and the model interface. It names no provider and has no HTTP client |
| `crates/halter-models/` | The model adapters, one per provider API |
| `crates/halter/` | The `halter` binary, published as `halter-harness`: the command line and the one place that builds an adapter |
| `schemas/` | The JSON Schema of the session record, generated from the Rust types and checked in |
| `python/` | A small Python package, `halter-harness`, for the Harbor adapter and the eval tools. It talks to the binary across a process boundary, never in-process |
| `experiments/` | One folder per experiment, with the schemas CI checks them against |
| `scripts/` | Small scripts CI runs |
| `deny.toml` | The rules the weekly dependency check applies |

## Build and check

```sh
scripts/check.sh                # every check CI runs
cargo run -- --version          # prints: halter 0.0.1 (commit <the commit it was built from>)
```

## Run it

A profile names the model and the variable that holds its key:

```toml
schema_version = 1

[model]
provider = "openai-compatible"   # or "anthropic", which also needs effort = "high" or another level
id = "deepseek-flash"
base_url = "https://api.deepseek.com"
api_key_env = "DEEPSEEK_API_KEY"
```

For an OpenAI model, use `provider = "openai-responses"`, which leaves `base_url` out to reach OpenAI's own API. Other hosts of that format, such as DeepSeek, name theirs.

```sh
halter run "make the failing test pass" --profile profile.toml
halter run - --profile profile.toml --output json < task.txt   # JSON lines, one per event
```

Each session is a folder under `~/.halter/sessions`, or under `$HALTER_HOME/sessions` when that is set. Its `record.jsonl` holds every step, and with `--output json` standard output carries the same lines. Ctrl-C or SIGTERM cancels the prompt, and a second one exits at once. The exit status is 0 when the prompt completed, 1 when it stopped at a cap or the model stopped short, 2 when the command could not run, 3 when the model provider kept failing, 4 when the record could not be read or written, 5 when a command the gate stopped waits for a decision and 130 when it was cancelled. A run that exits with 5 names the call in its last line; `halter resume <session> --allow <call>` or `--refuse <call>` answers it and carries on.

With `--when-asked review`, a reviewer model answers the gate's questions in your place. Name its profile in `$HALTER_HOME/policy.toml`, outside the workspace:

```toml
[review]
profile = "~/.halter/reviewer.toml"
```

The reviewer sees your prompts, the command and what Halter found, never the agent's own words, and answers allow or deny. A question it doesn't answer goes to you, or waits in a headless run; `--when-asked review,refuse` refuses it instead. Pick a reviewer at least as strong as the model doing the work: Halter warns when the two are the same model.

`halter resume <session id>` carries on a session that was cut off, by a crash or a kill, from its record: a command that was running when Halter stopped is reported to the model as unknown, an interrupted edit is finished or reported by the file's hash, and nothing is run twice. `halter resume <session id> "<next prompt>"` gives a finished session its next prompt, with the whole history before it. A resume uses the model and endpoint the session began with, and takes new caps from its flags.

By default commands run in the workspace with your own permissions. With `--sandbox os`, each command runs in the operating system's sandbox: bubblewrap on Linux, Seatbelt on macOS.

A command in a sandbox can still write files that Git reads when you run it yourself in the workspace. Halter keeps it out of `.git/hooks` and `.git/config`, and runs no command while the workspace folder looks like a bare Git repository (it holds `HEAD` and `objects`). A command could make a folder inside the workspace look like one too, so set Git to use a bare repository only when you name it:

```sh
git config --global safe.bareRepository explicit
```

## Contributing

There is no CLA and no sign-off. See [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

Apache License 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
