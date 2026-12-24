"""Check one arm's trials against the plan's arm, and describe what the arm was.

A Halter arm is read from the session records its trials left. Another harness leaves none, so
its agent, version and model are read from Harbor's trial files instead.
"""

import math
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from typing import Any

from halter_harness.job_folder import Trial
from halter_harness.profile_match import profile_differences
from halter_harness.session_record import SessionRecord, read_record
from halter_harness.trial_files import MOST_RECORD_BYTES, unreadable_reason


@dataclass(frozen=True)
class ArmReading:
    """What an arm was, and the session record of each of its trials that left one."""

    manifest: dict[str, Any]
    records: Mapping[str, SessionRecord]
    recorded_usd: float | None


def read_halter_arm(
    trials: Sequence[Trial], planned: Mapping[str, Any], profile_file: Mapping[str, Any]
) -> ArmReading | list[str]:
    """Read the session record of each trial of a Halter arm and check it against the plan.

    A graded trial must have left exactly one record. A lost trial may have left none, since the
    sandbox may not have started. A record is refused when it names another commit than the
    plan's, a build with uncommitted changes, or a profile that differs from the plan's profile
    file. The arm is refused when its records carry more than one profile hash or version.
    """
    records: dict[str, SessionRecord] = {}
    problems: list[str] = []
    for trial in trials:
        read = trial_record(trial)
        if isinstance(read, str):
            problems.append(read)
        elif read is not None:
            problems += _record_problems(trial.trial_name, read, planned, profile_file)
            records[trial.trial_name] = read
    hashes = sorted({record.profile_sha256 for record in records.values()})
    versions = sorted({record.version for record in records.values()})
    if len(hashes) != 1:
        problems.append(f"the arm's records carry {len(hashes)} profile hashes, not one")
    if len(versions) != 1:
        problems.append(f"the arm's records name {len(versions)} Halter versions, not one")
    if problems:
        return problems
    manifest = {
        "kind": "halter",
        "version": versions[0],
        "commit": planned["commit"],
        "dirty": False,
        "profile_sha256": hashes[0],
        "models": sorted(set().union(*(record.models for record in records.values()))),
        "backend_ids": sorted(set().union(*(record.backend_ids for record in records.values()))),
    }
    recorded_usd = math.fsum(record.recorded_cost_usd for record in records.values())
    return ArmReading(manifest=manifest, records=records, recorded_usd=recorded_usd)


def read_reference_arm(
    trials: Sequence[Trial], planned: Mapping[str, Any]
) -> ArmReading | list[str]:
    """Check that each graded trial of another harness ran the plan's version and model.

    A lost trial may have stopped before the agent was set up, when Harbor has not yet read
    the agent's version, so only graded trials are checked.
    """
    problems = []
    for trial in trials:
        if trial.reward is None:
            continue
        if trial.agent_version != planned["version"]:
            problems.append(f"{trial.trial_name} ran version {trial.agent_version} of the agent")
        if trial.model_name != planned["model"]:
            problems.append(f"{trial.trial_name} ran model {trial.model_name}")
    if problems:
        return problems
    manifest = {key: planned[key] for key in ("kind", "agent", "version", "model")}
    return ArmReading(manifest=manifest, records={}, recorded_usd=None)


def trial_record(trial: Trial, through_seq: int | None = None) -> SessionRecord | str | None:
    """Read the one session record a trial left, None for a lost trial that left none.

    With `through_seq` only the lines up to the one with that number count.

    A lost trial killed right after Halter created its record leaves a file with no complete
    line, which counts as no record.
    """
    paths = sorted(trial.agent_dir.glob("halter/*/record.jsonl"))
    if len(paths) > 1:
        return f"{trial.trial_name} left {len(paths)} session records, not one"
    read = None
    if paths:
        reason = unreadable_reason(paths[0], trial.agent_dir, MOST_RECORD_BYTES)
        if reason is not None:
            return f"{trial.trial_name}: its session record {reason}"
        read = read_record(paths[0], through_seq)
    if read is None:
        if trial.lost_class is not None:
            return None
        return f"{trial.trial_name} was graded but left no session record"
    return read if isinstance(read, SessionRecord) else f"{trial.trial_name}: {read}"


def _record_problems(
    trial_name: str,
    record: SessionRecord,
    planned: Mapping[str, Any],
    profile_file: Mapping[str, Any],
) -> list[str]:
    """Name each way a record's build or profile differs from the plan's."""
    problems = []
    if record.commit != planned["commit"]:
        problems.append(f"{trial_name} ran commit {record.commit}, the plan {planned['commit']}")
    if record.dirty:
        problems.append(f"{trial_name} ran a build with uncommitted changes")
    differing = profile_differences(record.profile, dict(profile_file))
    if differing:
        fields = ", ".join(differing)
        problems.append(
            f"{trial_name} ran a profile that differs from {planned['profile']} in {fields}"
        )
    return problems
