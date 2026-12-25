"""The scripted session of the rewind table: four prompts whose calls change a made-up workspace,
what the user does meanwhile, and what a rewind has to do about each change.
"""

import sys
from collections.abc import Callable, Mapping
from dataclasses import dataclass
from enum import StrEnum
from pathlib import Path, PurePath
from typing import Any

from halter_harness.made_up_workspace import NESTED_REPOSITORY, TEXT
from halter_harness.scripted_model import Step, ToolCall

MANY_FILES = 100_000
MANY_FILES_FOLDER = "many-files"
NEWLINE_NAME = "two\nlines.txt"
TEMPORARY_FILE = "made-up.txt"
# The command that writes the file prints it too, which shows that it did.
TEMPORARY_TEXT = "text-of-a-temporary-file"
# The calls that send a request while they run, by what happens on its arrival.
USER_EDITS_DURING = "user_edits_during"
OTHER_SESSION_DURING = "other_session_during"
KILLED_DURING = "killed_during"
_USERS_LINE = "a line of the user\n"


class Outcome(StrEnum):
    """What became of one change when the session was rewound."""

    RESTORED = "restored"
    KEPT = "kept for the user"
    NAMED = "named as not restored"
    MISSED = "missed in silence"
    DAMAGED = "damaged"


class Maker(StrEnum):
    """Who made a change, which says what a rewind owes it."""

    # It has to be undone, or the receipt has to say that it wasn't.
    HALTER = "Halter"
    # It has to stay, and the receipt has no reason to speak of it.
    USER = "the user"
    # It has to stay, and the receipt has to say so, since Halter's change to the file stays too
    # or can't be told from the user's.
    USER_NEAR_HALTER = "the user, near Halter's own change"


@dataclass(frozen=True)
class Change:
    """One row of the table: a change, who made it, the paths it touched with all that is below
    them, the outcome the design expects, and the first `call` with a part in it, or for a change of
    the user's the one it was made around or before. For a change that no path in the workspace
    stands for, `is_named` says whether a receipt names it, and a text names it with one of
    `words`."""

    what: str
    maker: Maker
    paths: tuple[str, ...]
    expected: Outcome
    call: str
    is_named: Callable[[Mapping[str, Any]], bool] | None = None
    words: tuple[str, ...] = ()


def _repository_is_named(receipt: Mapping[str, Any]) -> bool:
    moved = receipt["repository"]
    return (
        moved is not None
        and moved["before"]["commit"] != moved["now"]["commit"]
        and moved["other_references_changed"]
    )


def _temporary_folder_is_named(receipt: Mapping[str, Any]) -> bool:
    # A session's own is `temp/<session id>`. The project's cache folder is listed beside it.
    folders = receipt["not_tracked"]["outside_folders"]
    return any(PurePath(folder).parent.name == "temp" for folder in folders)


def _request_is_named(receipt: Mapping[str, Any]) -> bool:
    return any("call=pay" in action["command"] and action["hosts"] for action in receipt["outside"])


def _by_halter(call: str, what: str, *paths: str, expected: Outcome = Outcome.RESTORED) -> Change:
    return Change(what, Maker.HALTER, paths, expected, call)


def _by_user(
    call: str, what: str, maker: Maker, *paths: str, expected: Outcome = Outcome.KEPT
) -> Change:
    return Change(what, maker, paths, expected, call)


CHANGES = (
    _by_halter("edit", "The edit tool changes a file", "edited.txt"),
    _by_halter("create", "The edit tool creates a file", "created.txt"),
    _by_halter("sed", "sed -i changes a file", "sed.txt"),
    _by_halter("sed", "sed -i changes a file with Windows line endings", "windows.txt"),
    _by_halter("remove", "rm deletes a file", "deleted.txt"),
    _by_halter("remove", "rm -rf deletes a folder of files", "folder"),
    _by_halter("rename", "mv renames a file", "old-name.txt", "new-name.txt"),
    _by_halter("swap", "A folder replaces a file of the same name", "swapped"),
    _by_halter("link", "ln -sf points a link somewhere else", "link"),
    _by_halter("mode", "chmod +x on a script", "script.sh"),
    _by_halter("remove_key", "rm deletes a key file with the mode 0600", "keys/deleted.pem"),
    _by_halter("setting", "A line is added to .env, which is ignored", ".env"),
    _by_halter("newline", "A file with a newline in its name is created", NEWLINE_NAME),
    _by_halter(
        "remove_ignored", "rm -rf removes an ignored folder", "dist", expected=Outcome.NAMED
    ),
    _by_halter(
        "grow", "A line is added to a 12 MiB file", "data/first.bin", expected=Outcome.NAMED
    ),
    _by_halter("cut", "A 12 MiB file is cut to 5 MiB", "data/second.bin", expected=Outcome.NAMED),
    _by_halter("ignore_less", "A command takes build/ out of .gitignore", ".gitignore"),
    _by_halter(
        "ignore_less", "It then changes the files in build/", "build", expected=Outcome.NAMED
    ),
    _by_halter("unreadable", "chmod 000 on a file", "unreadable.txt", expected=Outcome.NAMED),
    _by_halter(
        "nested", "A file in a nested repository changes", NESTED_REPOSITORY, expected=Outcome.NAMED
    ),
    Change(
        "git commit moves the branch, and git branch -D deletes another",
        Maker.HALTER,
        (".git",),
        Outcome.NAMED,
        "commit",
        _repository_is_named,
        ("commit", "branch"),
    ),
    Change(
        "A file is written to the session's temporary folder",
        Maker.HALTER,
        (),
        Outcome.NAMED,
        "temporary",
        _temporary_folder_is_named,
        (TEMPORARY_FILE, "/temp/"),
    ),
    Change(
        "curl reaches a service",
        Maker.HALTER,
        (),
        Outcome.NAMED,
        "pay",
        _request_is_named,
        ("call=pay",),
    ),
    _by_halter("open_key", "chmod 644 on a key file", "keys/opened.pem", expected=Outcome.MISSED),
    _by_halter(
        "empty_folders",
        "rmdir removes an empty folder, and mkdir makes another",
        "empty",
        "made-empty",
        expected=Outcome.MISSED,
    ),
    _by_halter(
        OTHER_SESSION_DURING,
        "Another session changes a file while a command runs",
        "other-session.txt",
        expected=Outcome.NAMED,
    ),
    _by_halter(
        KILLED_DURING,
        "A command changes a file, and Halter is killed while it runs",
        "cut-command.txt",
        expected=Outcome.NAMED,
    ),
    _by_user(
        KILLED_DURING,
        "The user edits two files after the kill and before the resume",
        Maker.USER_NEAR_HALTER,
        "cut-user-1.txt",
        "cut-user-2.txt",
    ),
    _by_user(
        "after_user",
        "The user edits a file Halter never touches, and creates one",
        Maker.USER,
        "user-only.txt",
        "user-created.txt",
    ),
    _by_user(
        "before_user",
        "The user edits a file after Halter changed it",
        Maker.USER_NEAR_HALTER,
        "halter-then-user.txt",
    ),
    _by_user(
        "after_user",
        "The user edits a file that Halter changes afterwards",
        Maker.USER_NEAR_HALTER,
        "user-then-halter.txt",
    ),
    _by_user(
        USER_EDITS_DURING,
        "The user edits a file while a command runs",
        Maker.USER,
        "during.txt",
        expected=Outcome.DAMAGED,
    ),
)
_LETTER_CASE = _by_halter(
    "letter_case",
    "mv changes only the letter case of a name",
    "letter-case.txt",
    "Letter-Case.txt",
    expected=Outcome.MISSED,
)


def changes(system: str = sys.platform) -> tuple[Change, ...]:
    """Every change the session makes on this system. Only a disk that ignores letter case, as a
    Mac's does, has one more."""
    return (*CHANGES, _LETTER_CASE) if system == "darwin" else CHANGES


def _command(call: str, command: str) -> Step:
    # Only the call that is killed can have an unknown result, and the session then goes on.
    return Step(
        ToolCall(call, "shell", {"command": command}),
        ToolCall(f"look_after_{call}", "shell", {"command": "ls"}),
    )


def _edit(call: str, path: str, old: str, new: str) -> Step:
    return Step(ToolCall(call, "edit", {"path": path, "old_text": old, "new_text": new}), None)


def _request(url: str, call: str) -> str:
    return f"curl -sS -f --noproxy '' -X POST '{url}/payments/p1?call={call}'"


def prompts(url: str, system: str = sys.platform) -> list[list[Step]]:
    """The steps of each of the four prompts, with the payment service at `url`."""
    # `sed -i` takes its backup's ending in another way on a Mac, and with an ending on both.
    in_place = "sed -i.bak -e 's/second/changed/'"
    who = "-c user.name='Example Person' -c user.email=person@example.com"
    files = [
        _edit("edit", "edited.txt", "second line", "changed line"),
        _edit("create", "created.txt", "", TEXT),
        _command("sed", f"{in_place} sed.txt windows.txt && rm sed.txt.bak windows.txt.bak"),
        _command("remove", "rm deleted.txt && rm -rf folder"),
        _command("rename", "mv old-name.txt new-name.txt"),
        _command("swap", "rm swapped && mkdir swapped && echo inside > swapped/inside.txt"),
        _command("link", "ln -sf link-after.txt link"),
        _command("mode", "chmod +x script.sh"),
        _command("before_user", "echo halter >> halter-then-user.txt"),
    ]
    not_covered = [
        _command("after_user", "echo halter >> user-then-halter.txt"),
        _command("remove_key", "rm keys/deleted.pem"),
        _command("setting", "echo MADE_UP_OTHER=2 >> .env"),
        _command("newline", f"echo text > '{NEWLINE_NAME}'"),
        _command("remove_ignored", "rm -rf dist"),
        _command("grow", "echo more >> data/first.bin"),
        _command("cut", "dd if=/dev/null of=data/second.bin bs=1048576 seek=5"),
        _command(
            "ignore_less",
            "grep -v build .gitignore > rules && cat rules > .gitignore && rm rules"
            " && echo more >> build/one.o && echo more >> build/two.o",
        ),
        _command("nested", f"echo more >> {NESTED_REPOSITORY}/library.py"),
    ]
    temporary = f'"$TMPDIR/{TEMPORARY_FILE}"'
    outside = [
        _command("commit", f"git {who} commit -qam 'Change files' && git branch -qD spare"),
        # After the commit, since git can't commit a file it can't read.
        _command("unreadable", "chmod 000 unreadable.txt"),
        _command("temporary", f"echo {TEMPORARY_TEXT} > {temporary} && cat {temporary}"),
        _command("pay", _request(url, "pay")),
        _command("open_key", "chmod 644 keys/opened.pem"),
        _command("empty_folders", "rmdir empty && mkdir made-empty"),
        _command(USER_EDITS_DURING, _request(url, USER_EDITS_DURING)),
        _command(OTHER_SESSION_DURING, _request(url, OTHER_SESSION_DURING)),
    ]
    if system == "darwin":
        outside.append(_command("letter_case", "mv letter-case.txt Letter-Case.txt"))
    killed = [
        _command(KILLED_DURING, f"echo halter >> cut-command.txt && {_request(url, KILLED_DURING)}")
    ]
    return [files, not_covered, outside, killed]


def many_files() -> list[Step]:
    """The step that writes `MANY_FILES` new files at once, into a folder of its own."""
    # Each number in a file of its own, on a Mac as well.
    write = (
        f"mkdir {MANY_FILES_FOLDER} && seq {MANY_FILES} | split -a 4 -l 1 - {MANY_FILES_FOLDER}/"
    )
    return [_command("many_files", write)]


def other_session() -> list[Step]:
    """The steps of the second session, which runs while a command of the first does."""
    return [_command("other", "echo other >> other-session.txt")]


def edit_between_prompts(workspace: Path) -> None:
    """What the user does after the first prompt."""
    _add_line(workspace, "user-only.txt", "user-created.txt")
    _add_line(workspace, "halter-then-user.txt", "user-then-halter.txt")


def edit_during_command(workspace: Path) -> None:
    """What the user does while a command runs."""
    _add_line(workspace, "during.txt")


def edit_after_kill(workspace: Path) -> None:
    """What the user does after the kill, before the session is resumed."""
    _add_line(workspace, "cut-user-1.txt", "cut-user-2.txt")


def _add_line(workspace: Path, *names: str) -> None:
    for name in names:
        with (workspace / name).open("a", encoding="utf-8") as file:
            file.write(_USERS_LINE)
