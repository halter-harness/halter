---
paths:
  - "python/**"
---

# Python code

- Python stays at the edges: evaluation tools and the experiment checker. The harness itself is Rust.
- Use `uv` for everything: `uv run`, `uv add`, `uv sync --locked`. Never `pip`.
- Every function has type annotations. `ruff` formats and lints; do not switch a rule off for a line without a comment that says why.
- Tests run with `uv run pytest -q`, use made-up data and never reach the network.
