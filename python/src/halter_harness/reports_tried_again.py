"""Try each report's command again on finished work, to see whether its fault still shows.

This runs in the sandbox that the grader looks at next, so whatever a command does to the project is
undone after it.
"""

import re
import shlex
from collections.abc import Sequence
from pathlib import Path

from halter_harness.reports_to_check import Report
from halter_harness.trial_files import unreadable_reason

# How long the commands of one report may take. An inspector's commands had two minutes each.
_REPORT_SECONDS = 180
# After this long no further report is tried, so that the task's own time limit never comes in the
# middle of putting the project back.
_ALL_REPORTS_SECONDS = 900
# The most that is kept of what a report's command prints.
_MOST_PRINTED_BYTES = 20_000_000
# What only Halter's own shell tool says, or keeps for a command: nothing here can print it again.
_ONLY_IN_HALTER = ("stopped by signal", "timed out after", "HALTER_OUTPUTS")
# How long a command ran, which Halter says after its exit code when it was long. It is another time
# on another run.
_RUN_TIME = re.compile(r"(?<=exit code )(-?\d+) after \d+[hms](?: \d+[ms])*")
# In the environment of all that a report's commands start, to find it again.
_MARK = "HALTER_TRIED_AGAIN"
# Is there from the start of the script to its end. Where it is left, the project may be half put
# back, and then its grade says nothing.
_UNFINISHED = "unfinished"
# Where an inspector's commands put their own files.
_SHARED_FOLDER = "/tmp"

# A server that a command started would go on writing into the project, so all that carries the mark
# is killed. It is looked for twice, since a process may have started another one meanwhile.
_SCRIPT = """\
cd -P . || exit 1
mkdir -p {printed} && touch {printed}/{unfinished} && cp -a . {work}/finished || exit 1
put_back() {{
    find . -mindepth 1 -delete && cp -a {work}/finished/. .
}}
stop_what_goes_on() {{
    for found in $(grep -Fls "{mark}={work}/" /proc/[0-9]*/environ); do
        found=${{found#/proc/}}
        kill -KILL "${{found%/environ}}" 2> /dev/null
    done
}}
SECONDS=0
for number in $(seq {reports}); do
    [ "$SECONDS" -lt {all_seconds} ] || break
    ls -A {shared} | grep -vxFf {work}/shared-before | while IFS= read -r name; do
        rm -rf "{shared}/$name"
    done
    {{
        {mark}={work}/ timeout -k 5 {report_seconds} \\
            bash {work}/report-$number.sh {printed}/$number.status < /dev/null 2>&1
        stop_what_goes_on
        stop_what_goes_on
    }} | timeout {pipe_seconds} head -c {most_bytes} > {printed}/$number.txt
    put_back || put_back || exit 1
done
rm {printed}/{unfinished}
"""


def note_shared_files_command(work: str) -> str:
    """The shell command that notes in `work` which shared temporary files the sandbox began with.
    It comes before the session, whose own files there no inspector had."""
    return f"ls -A {_SHARED_FOLDER} > {work}/shared-before"


def report_script(report: Report) -> str:
    """What `report-<number>.sh` in the folder `work` holds: the report's command after the ones
    before it. Each has a shell of its own that begins in the project, as it had for the inspector,
    and only what the last one prints is kept. Its exit code goes to the file that the script is
    given, which is missing when the script was stopped."""
    before = [f"bash -c {shlex.quote(command)} > /dev/null 2>&1" for command in report.ran_before]
    last = f"bash -c {shlex.quote(report.finding['command'])}"
    return "\n".join([*before, last, 'echo $? > "$1"']) + "\n"


def try_again_script(reports: int, work: str, printed: str) -> str:
    """The Bash script that runs each report's script from the project's folder.

    It keeps what each one prints in the folder `printed`. After each it puts the project back, and
    before each it takes away the shared temporary files that the sandbox didn't begin with. What
    commands leave in other places, such as the home folder, stays. When all of them take too long,
    the last ones are left out."""
    return _SCRIPT.format(
        reports=reports,
        work=work,
        printed=printed,
        unfinished=_UNFINISHED,
        shared=_SHARED_FOLDER,
        all_seconds=_ALL_REPORTS_SECONDS,
        report_seconds=_REPORT_SECONDS,
        mark=_MARK,
        # One that lost the mark would hold the pipe open.
        pipe_seconds=_REPORT_SECONDS + 10,
        most_bytes=_MOST_PRINTED_BYTES,
    )


def is_half_put_back(printed: Path) -> bool:
    """Whether the script broke off, so that the project may not be as the session left it."""
    return (printed / _UNFINISHED).exists()


def still_shown(reports: Sequence[Report], printed: Path) -> list[bool | None]:
    """Whether each report's command still prints what the report quotes, None when nobody knows,
    since the command wasn't run, was cut off before it printed that, or can't print it here."""
    return [
        _is_still_shown(report, printed, number) for number, report in enumerate(reports, start=1)
    ]


def _is_still_shown(report: Report, printed: Path, number: int) -> bool | None:
    finding = report.finding
    told = "\n".join([finding["printed"], finding["command"], *report.ran_before])
    output = _read(printed / f"{number}.txt")
    if output is None or any(words in told for words in _ONLY_IN_HALTER):
        return None
    status = _read(printed / f"{number}.status")
    cut_off = status is None or len(output.encode()) >= _MOST_PRINTED_BYTES
    # Halter gives a model a command's result in this form, and an inspector may quote all of it.
    result = output if cut_off else f"exit code {status}\n{output or '(no output)'}"
    # Halter took a quote whatever its spaces were.
    if _comparable(finding["printed"]) in _comparable(result):
        return True
    return None if cut_off else False


def _read(file: Path) -> str | None:
    if unreadable_reason(file, file.parent, _MOST_PRINTED_BYTES) is not None:
        return None
    return file.read_text(errors="replace")


def _comparable(text: str) -> str:
    return _RUN_TIME.sub(r"\1", " ".join(text.split()))
