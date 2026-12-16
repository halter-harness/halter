# Prompt changelog

The system prompt, the tool specs and the line that stands in for the middle of a long output,
with their sizes and hashes, newest entry first. A change to any of them changes what the model
does, so each change gets a new entry that says what changed and why. Old entries are never
edited: they record what earlier sessions sent. A test checks that the top entry matches the
texts in the code, so a changed text fails the check until the changelog has its row.

The wording of tool results, such as the exit code headline and the edit tool's errors, is not
listed here yet.

Bytes and hashes are exact. Tokens depend on the model, so they are filled in for each model a
live check measured.

## 2026-12-15, system prompt version 1

The first texts: the system prompt, the shell and edit tool specs, and the line that stands in
for the middle of a long output.

| Text | Bytes | Tokens | SHA-256 |
|---|---|---|---|
| System prompt | 623 | not measured yet | f4eff810824edba12c7ba2f71271d4a729e39f9e495afc1d863bfde400b7255c |
| Tool specs | 1054 | not measured yet | a132cf28c8015a87db46571ca2356d04f73c453fb16ebb940dd2c2a36d9a855c |
| Line for output left out | 24 | not measured yet | 1449353ffd4044831f56f5d21693681d1127d1214091062e46f65709d14fe213 |
