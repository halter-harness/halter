# Halter

Halter is an open-source agent harness: the program that sits between a language model and your terminal, and turns the model's replies into commands, file edits and answers.

**It is being built. Nothing works yet.** This repository holds the skeleton: the licence, the build setup, the checks and the place where experiments are recorded. The harness itself comes in stages after this.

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

## Contributing

There is no CLA and no sign-off. See [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

Apache License 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
