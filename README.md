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
| `crates/halter/` | The Rust binary, `halter` |
| `python/` | A small Python package, `halter-harness`, for the Harbor adapter and the eval tools. It talks to the binary across a process boundary, never in-process |
| `experiments/` | One folder per experiment, with the schemas CI checks them against |
| `scripts/` | Small scripts CI runs |

## Build and check

```sh
cargo test --workspace          # build and test the binary
cargo run -- --version          # prints: halter 0.0.1

cd python
uv sync
uv run pytest -q                # Python tests
uv run halter-check-experiments ../experiments
```

## Contributing

Every commit needs a DCO sign-off (`git commit -s`). There is no CLA. See [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

Apache License 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
