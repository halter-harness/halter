# Token budget

What each part of a request may take, and what it measured. Bytes are exact. Tokens depend on
the model, so the measured column is filled in for each model a live check or a benchmark run
measured. The sizes of the fixed texts are in `CHANGELOG.md`.

| Part | Limit | Measured |
|---|---|---|
| System prompt and tool specs | 6 KiB: 2 KiB for the prompt and 4 KiB for the specs, checked by a test | 1,677 bytes; tokens not measured yet |
| One tool result | 16 KiB, plus the line for what was left out | |
| Results kept after a clear | `keep_results` in the profile's `[context]` table, 10 by default: at most 160 KiB, about 40,000 tokens | |
| Output of one reply | `max_output_tokens` in the profile, 64,000 tokens by default | |
| A whole request | the model's context window; with a `[context]` table, old output is cleared from `clear_at_tokens`, 80% of the window by default | mean and largest per task not measured yet |
