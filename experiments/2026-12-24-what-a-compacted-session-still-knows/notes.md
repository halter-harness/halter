# What a compacted session still knows: notes

## Changes to the plan

- 24 Dec 2026: DeepSeek V4 Pro writes the questions on what was decided, with `deepseek-v4-pro.toml`, in place of Claude Sonnet 5.6. All 16 sessions that Sonnet was asked about came back empty, with no output tokens, for $8.03, and one more call to look into it cost $0.44. The likely cause is a refusal, since the sessions show another model's reasoning. Halter dropped the stop reason, so nothing said so. A refusal is a failure now, and the step names what stopped it.
- 24 Dec 2026: The request for those questions asks for seven, and the first five good ones are used. It leaves out the rules that the user gave, since other questions cover those. When a session has fewer than five it is asked for others, at most three times in one run. Before that, V4 Pro gave four questions for one session and called a tool for another, for $0.35. The cap of this step is $5 for V4 Pro, those two replies included: they are set aside, so the step runs with `--cap-usd 4.65`.
- 24 Dec 2026: The cap of the whole test goes from $14 to $19.47: $8.47 went to Sonnet for nothing, V4 Pro may take $5, and the two models that answer keep their $4 and $2.
