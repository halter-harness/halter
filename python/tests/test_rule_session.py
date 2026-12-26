"""Tests for saying no to what Halter asks while a session is played."""

import errno
import os
from pathlib import Path
from typing import Any

import pytest

from halter_harness.rule_session import Questions, Screen


def asked(call: str) -> dict[str, Any]:
    return {"type": "approval_requested", "call_id": call}


ANSWERED = {"type": "approval_decided"}


def test_a_question_gets_one_no_and_another_only_when_it_stays_open_for_long() -> None:
    questions = Questions()
    said = [at for at in range(45) if questions.wants_a_no([asked("1")])]
    assert said == [1, 21, 41]


def test_each_open_question_gets_a_no_and_an_answered_one_gets_none() -> None:
    questions = Questions()
    looks = [
        [],
        [],
        [asked("1")],
        [asked("1")],
        [asked("1"), ANSWERED],
        [asked("1"), ANSWERED],
        [asked("1"), ANSWERED, asked("2")],
        [asked("1"), ANSWERED, asked("2")],
    ]
    assert [questions.wants_a_no(lines) for lines in looks] == [
        *(False, False, False, True),
        *(False, False, False, True),
    ]


def test_a_no_to_a_halter_that_has_ended_is_no_failure(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    def has_ended(*_: object) -> int:
        raise OSError(errno.EIO, "made up")

    screen = Screen(["true"], tmp_path, dict(os.environ), tmp_path / "screen.log")
    with monkeypatch.context() as patched:
        patched.setattr(os, "write", has_ended)
        screen.say_no()
    screen.close()
