"""Whether the profile a session record carries is the profile file an experiment's plan names.

The binary hashes the profile from its own JSON form, which Python can't rebuild byte for byte
from the TOML file, so the two are compared field by field instead.
"""

from typing import Any

# The binary's defaults for what a profile file leaves out, as `Profile::from_toml` in
# `crates/halter-core/src/profile.rs` documents them.
DEFAULT_MAX_OUTPUT_TOKENS = 64_000
DEFAULT_CLEAR_AT_PERCENT = 80
DEFAULT_KEEP_RESULTS = 10
DEFAULT_CLEAR_AT_LEAST_PERCENT = 10
DEFAULT_COMPACTION_ON = True
DEFAULT_FINISH_CHECK = False


def profile_as_applied(profile_file: dict[str, Any]) -> dict[str, Any]:
    """Return the parsed profile file with the values the binary fills in when they are missing.

    A missing `max_output_tokens` becomes 64,000. A `[context]` table fills what it leaves out
    from the model's window, a `[compaction]` table is on unless it says otherwise, and a
    `[guards]` table leaves a guard it does not name off. The file itself is not changed.
    """
    applied = dict(profile_file)
    model = applied.get("model")
    if isinstance(model, dict):
        applied["model"] = {"max_output_tokens": DEFAULT_MAX_OUTPUT_TOKENS, **model}
    context = applied.get("context")
    window = applied["model"].get("window_tokens") if isinstance(model, dict) else None
    if isinstance(context, dict) and isinstance(window, int):
        applied["context"] = {
            "clear_at_tokens": window * DEFAULT_CLEAR_AT_PERCENT // 100,
            "keep_results": DEFAULT_KEEP_RESULTS,
            "clear_at_least_tokens": window * DEFAULT_CLEAR_AT_LEAST_PERCENT // 100,
            **context,
        }
    compaction = applied.get("compaction")
    if isinstance(compaction, dict):
        applied["compaction"] = {"on": DEFAULT_COMPACTION_ON, **compaction}
    guards = applied.get("guards")
    if isinstance(guards, dict):
        applied["guards"] = {"finish_check": DEFAULT_FINISH_CHECK, **guards}
    return applied


def profile_differences(recorded: dict[str, Any], profile_file: dict[str, Any]) -> list[str]:
    """List the dotted name of every field where a record's profile and the file's differ.

    A field set to null on one side and missing on the other is the same, since the binary writes
    a missing optional field as null. Numbers are compared by value, so 1 and 1.0 match.
    """
    return _differences(recorded, profile_as_applied(profile_file), "")


def _differences(recorded: Any, planned: Any, path: str) -> list[str]:
    """Walk both values together and name each place they differ."""
    if isinstance(recorded, dict) and isinstance(planned, dict):
        found = []
        for key in sorted(set(recorded) | set(planned)):
            found += _differences(recorded.get(key), planned.get(key), f"{path}{key}.")
        return found
    return [] if _same(recorded, planned) else [path.removesuffix(".")]


def _same(recorded: Any, planned: Any) -> bool:
    """Whether two plain values are equal, with true and false never equal to a number."""
    if isinstance(recorded, bool) or isinstance(planned, bool):
        return type(recorded) is type(planned) and recorded == planned
    if isinstance(recorded, int | float) and isinstance(planned, int | float):
        return recorded == planned
    return type(recorded) is type(planned) and recorded == planned
