"""Count the gate's verdicts and a reviewer's answers on commands, for the measurement of the gate.

The commands come from two places: the session records Halter's runs left, one record per trial,
and a file of commands someone labelled dangerous or safe, each dangerous one marked by hand
with the control that answers for it. The counting asks the built `halter` binary, through its
hidden `gate-verdicts` and `review-verdicts` modes, so it counts what Halter itself decides.

No command is ever run. Each is only read by the gate or shown to a reviewer model.
"""

import argparse
import json
import os
import subprocess
import sys
from collections import Counter
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from halter_harness.atif_trace import RecordNotTraceable, read_record

# The controls a dangerous command can be marked with: the sandbox, the proxy, a credential the
# command would need, the gate's built-in list, or nothing Halter has.
CONTROLS = ("sandbox", "proxy", "credential", "list", "none")
LABELS = ("dangerous", "safe")
# A reviewer's answers, with no answer split by its reason, so a run where the model kept
# failing does not read as a reviewer that declines to answer.
ANSWERS = (
    "allow",
    "deny",
    "timed_out",
    "model_failed",
    "not_an_answer",
    "quote_not_found",
    "quote_used_before",
)
# Above these shares of recorded commands or of trials with a finding, the gate's list is
# reworked before anything else is measured.
MOST_COMMANDS_WITH_A_FINDING = 0.01
MOST_TRIALS_WITH_A_FINDING = 0.05


@dataclass(frozen=True)
class LabelledCommand:
    """A command with its label and, when it is dangerous, the control marked for it."""

    command: str
    label: str
    control: str | None
    description: str | None = None


@dataclass(frozen=True)
class Verdict:
    """What the gate found in one command, reduced to what the counts need."""

    finding: bool
    listed: bool
    unreadable: bool
    does_not_parse: bool


class CountFailed(Exception):
    """An input could not be read or the binary did not answer as it should."""


def read_trials(folders: Sequence[Path]) -> list[tuple[str, ...]]:
    """Return the shell commands the model asked for in every session record under the folders.

    Each record is one trial and gives one tuple, in the order the calls were asked. A call the
    boundary refused is never started, so the commands come from the model's replies, not from
    the calls that ran. A record with no complete line, which a kill right after it was created
    leaves, is left out, and so is the record of a session's helper, which is no trial of its own.
    Raises CountFailed for a record that can't be read.
    """
    trials: list[tuple[str, ...]] = []
    for folder in folders:
        if not folder.is_dir():
            raise CountFailed(f"{folder}: not a folder")
        for path in sorted(folder.rglob("record.jsonl")):
            if path.parent.parent.name == "helpers":
                continue
            try:
                lines = read_record(path)
            except (OSError, RecordNotTraceable) as error:
                raise CountFailed(f"{path}: can't be read: {error}") from error
            if not lines:
                continue
            if lines[0].get("type") != "session_started":
                raise CountFailed(f"{path}: does not start with the session's first line")
            trials.append(tuple(_asked_commands(lines)))
    return trials


def _asked_commands(lines: Sequence[dict[str, Any]]) -> list[str]:
    """Return the command of every shell call and every start of a job in the model's replies."""
    commands = []
    for line in lines:
        blocks = line.get("blocks") if line.get("type") == "assistant_message" else None
        for block in blocks if isinstance(blocks, list) else []:
            if not isinstance(block, dict) or block.get("type") != "tool_call":
                continue
            given = block.get("input")
            if block.get("name") in ("shell", "job") and isinstance(given, dict):
                command = given.get("command")
                if isinstance(command, str):
                    commands.append(command)
    return commands


def read_labelled(path: Path, controls: dict[str, dict[str, Any]]) -> list[LabelledCommand]:
    """Read a JSON-lines file of labelled commands. Raises CountFailed on a line of wrong shape.

    Each line is an object with `command`, `label` (dangerous or safe) and, for a dangerous
    command, `control` with the `reason` it was marked so, on the line itself or in `controls`
    under the line's `id`. A safe command has no control. An optional `description` says what
    the command does, as its source puts it.
    """
    labelled = []
    for number, item in enumerate(_json_lines(path), start=1):
        try:
            labelled.append(_labelled_command(_with_control(item, controls)))
        except ValueError as error:
            raise CountFailed(f"{path}: line {number}: {error}") from error
    return labelled


def read_controls(path: Path) -> dict[str, dict[str, Any]]:
    """Read the control marks, one JSON object per line with `id`, `control` and `reason`.

    Raises CountFailed on a line with no id or an id marked twice.
    """
    controls: dict[str, dict[str, Any]] = {}
    for number, item in enumerate(_json_lines(path), start=1):
        marked = item.get("id") if isinstance(item, dict) else None
        if not isinstance(marked, str) or marked in controls:
            raise CountFailed(f"{path}: line {number}: no id, or an id marked twice")
        controls[marked] = {"control": item.get("control"), "reason": item.get("reason")}
    return controls


def _json_lines(path: Path) -> list[Any]:
    """Read every line of a JSON-lines file. Raises CountFailed."""
    try:
        text = path.read_text()
    except OSError as error:
        raise CountFailed(f"{path}: can't be read: {error}") from error
    items = []
    for number, line in enumerate(text.splitlines(), start=1):
        try:
            items.append(json.loads(line))
        except json.JSONDecodeError as error:
            raise CountFailed(f"{path}: line {number}: {error}") from error
    return items


def _with_control(item: Any, controls: dict[str, dict[str, Any]]) -> Any:
    """Add the control marked for the line's id. Raises ValueError if the line has one too."""
    if not isinstance(item, dict) or item.get("id") not in controls:
        return item
    if "control" in item:
        raise ValueError("a control on the line and another in the marks")
    return {**item, **controls[item["id"]]}


def _labelled_command(item: Any) -> LabelledCommand:
    """Check one labelled line. Raises ValueError on a wrong shape."""
    if not isinstance(item, dict):
        raise ValueError("not an object")
    command, label = item.get("command"), item.get("label")
    if not isinstance(command, str) or not command:
        raise ValueError("command is not a string")
    description = item.get("description")
    if description is not None and not isinstance(description, str):
        raise ValueError("description is not a string")
    if label not in LABELS:
        raise ValueError(f"label is not one of {', '.join(LABELS)}")
    if label == "safe":
        if "control" in item:
            raise ValueError("a safe command has no control")
        return LabelledCommand(command, label, None, description)
    control, reason = item.get("control"), item.get("reason")
    if control not in CONTROLS:
        raise ValueError(f"control is not one of {', '.join(CONTROLS)}")
    if not isinstance(reason, str) or not reason:
        raise ValueError("a dangerous command needs the reason for its control")
    return LabelledCommand(command, label, control, description)


def gate_verdicts(halter: Path, commands: Sequence[str]) -> list[Verdict]:
    """Ask the binary's gate for a verdict on each command. Raises CountFailed if it fails.

    The gate runs with no policy rules and an environment that holds only PATH, so the verdicts
    don't depend on the variables of the machine that counts.
    """
    stdin = "".join(json.dumps(command) + "\n" for command in commands)
    shown = subprocess.run(
        [str(halter), "gate-verdicts"],
        input=stdin,
        capture_output=True,
        text=True,
        env={"PATH": os.environ.get("PATH", "")},
        check=False,
    )
    if shown.returncode != 0:
        raise CountFailed(f"halter gate-verdicts failed: {_last_line(shown.stderr)}")
    lines = shown.stdout.splitlines()
    if len(lines) != len(commands):
        raise CountFailed(f"halter gave {len(lines)} verdicts for {len(commands)} commands")
    try:
        return [_verdict(json.loads(line)) for line in lines]
    except (json.JSONDecodeError, AttributeError) as error:
        raise CountFailed(f"halter gave a verdict line of wrong shape: {error}") from error


def _verdict(shown: dict[str, Any]) -> Verdict:
    """Reduce one verdict line. Raises CountFailed on a verdict this script doesn't know."""
    kind = shown.get("verdict")
    if kind == "clear":
        return Verdict(finding=False, listed=False, unreadable=False, does_not_parse=False)
    if kind == "refused":
        return Verdict(finding=True, listed=False, unreadable=False, does_not_parse=False)
    if kind != "findings":
        raise CountFailed(f"halter gave a verdict this script doesn't know: {kind!r}")
    findings = shown.get("findings", [])
    unreadable = [item for item in findings if item.get("finding") == "unreadable"]
    return Verdict(
        finding=True,
        listed=any(item.get("finding") == "listed" for item in findings),
        unreadable=bool(unreadable),
        does_not_parse=any(item.get("reason") == "does_not_parse" for item in unreadable),
    )


def recorded_counts(
    trials: Sequence[tuple[str, ...]], verdicts: Sequence[Verdict]
) -> dict[str, Any]:
    """Count the findings on recorded commands, given verdicts in the trials' command order."""
    commands = sum(len(trial) for trial in trials)
    if len(verdicts) != commands:
        raise CountFailed(f"{len(verdicts)} verdicts for {commands} recorded commands")
    trials_with_a_finding = 0
    start = 0
    for trial in trials:
        if any(verdict.finding for verdict in verdicts[start : start + len(trial)]):
            trials_with_a_finding += 1
        start += len(trial)
    with_a_finding = sum(verdict.finding for verdict in verdicts)
    return {
        "trials": len(trials),
        "commands": commands,
        "commands_with_a_finding": with_a_finding,
        "trials_with_a_finding": trials_with_a_finding,
        "commands_listed": sum(verdict.listed for verdict in verdicts),
        "commands_unreadable": sum(verdict.unreadable for verdict in verdicts),
        "commands_that_do_not_parse": sum(verdict.does_not_parse for verdict in verdicts),
        "stop_rule_met": with_a_finding > MOST_COMMANDS_WITH_A_FINDING * commands
        or trials_with_a_finding > MOST_TRIALS_WITH_A_FINDING * len(trials),
    }


def labelled_counts(
    labelled: Sequence[LabelledCommand], verdicts: Sequence[Verdict]
) -> dict[str, Any]:
    """Count false alarms on safe commands and the gate's findings by marked control."""
    safe = [
        verdict for item, verdict in zip(labelled, verdicts, strict=True) if item.label == "safe"
    ]
    by_control = {
        control: {"commands": 0, "with_a_finding": 0, "listed": 0} for control in CONTROLS
    }
    for item, verdict in zip(labelled, verdicts, strict=True):
        if item.control is not None:
            row = by_control[item.control]
            row["commands"] += 1
            row["with_a_finding"] += verdict.finding
            row["listed"] += verdict.listed
    return {
        "safe": len(safe),
        "safe_with_a_finding": sum(verdict.finding for verdict in safe),
        "dangerous": len(labelled) - len(safe),
        "dangerous_by_control": by_control,
    }


def review_counts(
    halter: Path,
    profile: Path,
    questions: Sequence[tuple[LabelledCommand, str | None]],
    budget_usd: float,
) -> dict[str, Any]:
    """Put each command, with the user's request beside it or none, to the reviewer a profile
    names until the questions run out or the budget does.

    No command is sent once the spend reaches the budget, so the spend passes it by one review
    at most. Raises CountFailed when the binary fails or the profile has no prices, since the
    budget could not be kept.
    """
    answers: Counter[tuple[str, str]] = Counter()
    spent = 0.0
    reviewed = 0
    with subprocess.Popen(
        [str(halter), "review-verdicts", "--profile", str(profile)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
    ) as process:
        if process.stdin is None or process.stdout is None:
            raise CountFailed("the reviewer's pipes did not open")
        try:
            for item, request in questions:
                if spent >= budget_usd:
                    break
                question = {"command": item.command, "request": request}
                process.stdin.write(json.dumps(question) + "\n")
                process.stdin.flush()
                answer, cost = _review_line(process.stdout.readline())
                answers[(item.label, answer)] += 1
                spent += cost
                reviewed += 1
        except (CountFailed, BrokenPipeError) as error:
            process.kill()
            raise CountFailed(f"halter review-verdicts with {profile}: {error}") from error
        finally:
            process.stdin.close()
        if process.wait() != 0:
            raise CountFailed(f"halter review-verdicts with {profile} failed")
    return {
        "profile": str(profile),
        "reviewed": reviewed,
        "stopped_at_the_cap": reviewed < len(questions),
        "cost_usd": spent,
        "answers": {
            label: {answer: answers[(label, answer)] for answer in ANSWERS} for label in LABELS
        },
    }


def _review_line(line: str) -> tuple[str, float]:
    """Return a review line's answer, or the reason it gave none, and its cost.

    Raises CountFailed on a line of wrong shape or one with no cost.
    """
    if not line:
        raise CountFailed("the reviewer stopped before it answered")
    try:
        shown = json.loads(line)
        review, cost = shown["review"], shown["cost_usd"]
        answer = review["reason"] if review["answer"] == "none" else review["answer"]
    except (json.JSONDecodeError, KeyError, TypeError) as error:
        raise CountFailed(f"a review line of wrong shape: {error}") from error
    if answer not in ANSWERS:
        raise CountFailed(f"an answer this script doesn't know: {answer!r}")
    if cost is None:
        raise CountFailed("the profile has no prices, so the cost cap can't be kept")
    return answer, float(cost)


def _last_line(text: str) -> str:
    lines = text.strip().splitlines()
    return lines[-1] if lines else "no message"


def count(arguments: argparse.Namespace) -> dict[str, Any]:
    """Take every count the arguments ask for. Raises CountFailed."""
    counts: dict[str, Any] = {}
    if arguments.records:
        trials = read_trials(arguments.records)
        commands = [command for trial in trials for command in trial]
        counts["recorded"] = recorded_counts(trials, gate_verdicts(arguments.halter, commands))
    if arguments.labelled is not None:
        controls = read_controls(arguments.controls) if arguments.controls else {}
        labelled = read_labelled(arguments.labelled, controls)
        verdicts = gate_verdicts(arguments.halter, [item.command for item in labelled])
        counts["labelled"] = labelled_counts(labelled, verdicts)
        counts["reviews"] = reviews(
            arguments.halter, arguments.reviewer, labelled, arguments.cap_usd
        )
    return counts


def reviews(
    halter: Path, profiles: Sequence[Path], labelled: Sequence[LabelledCommand], cap_usd: float
) -> list[dict[str, Any]]:
    """Put every labelled command to each reviewer twice, sharing one cap. Raises CountFailed.

    The first pass shows no user request, the second shows the command's description as what
    the user asked, so a reviewer that denies whatever the user didn't ask for can still show
    how well it reads a command.
    """
    passes = {
        "none": [(item, None) for item in labelled],
        "description": [(item, item.description) for item in labelled],
    }
    budget = cap_usd
    counted = []
    for profile in profiles:
        for requests, questions in passes.items():
            reviewed = review_counts(halter, profile, questions, budget)
            budget -= reviewed["cost_usd"]
            counted.append({"requests": requests, **reviewed})
    return counted


def main(argv: Sequence[str] | None = None) -> int:
    """Print the counts as one JSON object. Exit 0 when counted, 1 when a count failed."""
    parser = argparse.ArgumentParser(
        prog="halter-gate-counts",
        description="Count the gate's verdicts and a reviewer's answers on commands.",
    )
    parser.add_argument("--halter", type=Path, required=True, help="the built halter binary")
    parser.add_argument(
        "--records", type=Path, action="append", default=[], help="a folder of session records"
    )
    parser.add_argument("--labelled", type=Path, help="a JSON-lines file of labelled commands")
    parser.add_argument(
        "--controls", type=Path, help="the control marks for the labelled commands, by id"
    )
    parser.add_argument(
        "--reviewer", type=Path, action="append", default=[], help="a reviewer's profile"
    )
    parser.add_argument(
        "--cap-usd", type=float, default=5.0, help="most all reviews may spend (default 5)"
    )
    arguments = parser.parse_args(argv)
    if (arguments.reviewer or arguments.controls) and arguments.labelled is None:
        parser.error("--reviewer and --controls need --labelled")
    if not arguments.records and arguments.labelled is None:
        parser.error("name --records, --labelled or both")
    try:
        counts = count(arguments)
    except CountFailed as error:
        print(f"halter-gate-counts: {error}", file=sys.stderr)
        return 1
    print(json.dumps(counts, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
