# Token budget

What each part of a request may take, and what it measured. Bytes are exact. Tokens depend on
the model, so the measured column is filled in for each model a live check or a benchmark run
measured. The sizes of the fixed texts are in `CHANGELOG.md`.

| Part | Limit | Measured |
|---|---|---|
| System prompt and tool specs | 6 KiB: 2 KiB for the prompt and 4 KiB for the specs, checked by a test. In the `os` setting the prompt has 2.25 KiB | 1,923 bytes, not measured in tokens yet. With version 1 of the prompt, at 1,677 bytes, a first request with a 124 character prompt and no `AGENTS.md` took 915 tokens on `claude-opus-5-5` and 695 on `deepseek-flash` (16 Dec 2026). In the `os` setting 2,669 bytes on macOS and 2,612 on Linux, before the lines that only some sessions get |
| One tool result | 32 KiB when the session is compacted from 128,000 tokens or later, as with a window of 200,000, and 16 KiB otherwise or for a job, plus the line for what was left out | `deepseek-flash`, second smoke run: 23 of the run's results were cut at 16 KiB, all with their output file |
| Results kept after a clear | `keep_results` in the profile's `[context]` table, 10 by default: at most 320 KiB, about 80,000 tokens, and half of that where one result is at most 16 KiB | not measured: no benchmark run has cleared yet |
| Output of one reply | `max_output_tokens` in the profile, 64,000 tokens by default | `deepseek-flash`, second smoke run: largest reply 32,294 tokens |
| A whole request | the model's context window. Older turns are compacted from 80% of it, or where the longest reply still fits, and at most 400,000 tokens, or from `limit_tokens` in the `[compaction]` table. With a `[context]` table, old output is cleared from `clear_at_tokens`, 80% of the window by default | `deepseek-flash`, second smoke run: mean 144,463 tokens over 688 calls; per task, means 20,155 to 242,348 and largest 36,364 to 487,778, about half the window. The table per task is in `experiments/2026-12-16-second-smoke-run/notes.md` |
