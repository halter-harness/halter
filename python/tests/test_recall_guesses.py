"""Tests for the guesses at the recall test's questions without a session."""

import json
import threading
from collections.abc import Iterator
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

import pytest

from halter_harness.recall_guesses import chosen, lead, main, standing

KEY = "made-up-key-1"


class Model(ThreadingHTTPServer):
    """A model that picks the longest option, or does what `says` tells it to."""

    def __init__(self) -> None:
        super().__init__(("127.0.0.1", 0), Answering)
        self.asked: list[str] = []
        self.keys: set[str] = set()
        self.status = 200
        self.says: str | None = None
        self.answer: dict[str, Any] = {}
        self.sends_to: str | None = None


class Answering(BaseHTTPRequestHandler):
    server: Model

    def log_message(self, format: str, *args: Any) -> None:
        pass

    def do_POST(self) -> None:
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        text = body["messages"][0]["content"]
        self.server.asked.append(text)
        self.server.keys.add(self.headers["authorization"])
        said = self.server.says if self.server.says is not None else longest(text)
        reply = {
            "choices": [{"message": {"content": said}}],
            "usage": {"prompt_tokens": 1000, "completion_tokens": 100},
            **self.server.answer,
        }
        self.send_response(self.server.status)
        if self.server.sends_to:
            self.send_header("location", self.server.sends_to)
        self.end_headers()
        self.wfile.write(json.dumps(reply).encode())


def longest(text: str) -> str:
    picked = []
    for number, question in enumerate(text.split("\n\n")[1:], start=1):
        options = question.strip().split("\n")[1:]
        picked.append(f"{number}: {max(options, key=len)[0]}")
    return "\n".join(picked)


@contextmanager
def answering() -> Iterator[Model]:
    server = Model()
    thread = threading.Thread(target=server.serve_forever, args=(0.01,))
    thread.start()
    yield server
    server.shutdown()
    thread.join()
    server.server_close()


@pytest.fixture
def model(monkeypatch: pytest.MonkeyPatch) -> Iterator[Model]:
    monkeypatch.setenv("MADE_UP_KEY", KEY)
    monkeypatch.setenv("NO_PROXY", "127.0.0.1")
    with answering() as server:
        yield server


def written(number: int, right: str) -> dict[str, Any]:
    return {"text": f"why {number}?", "options": [right, "beta", "gamma", "delta"], "right": 0}


# The right option is the longest in the first four questions of seven and the shortest in the rest.
SEVEN = [written(n, "the longest of all" if n < 4 else "a") for n in range(7)]


def run(
    tmp_path: Path, model: Model, cap_usd: float = 9.0, second: list[dict[str, Any]] = SEVEN
) -> int:
    profile = tmp_path / "profile.toml"
    profile.write_text(
        f'[model]\nid = "made-up"\napi_key_env = "MADE_UP_KEY"\n'
        f'base_url = "http://127.0.0.1:{model.server_port}/v1"\n'
        "[price_usd_per_million_tokens]\ninput = 10.0\noutput = 100.0\n"
    )
    lines = [
        {"session": "s0", "written": SEVEN[:3]},
        {"session": "s0", "written": SEVEN[3:]},
        {"session": "s1", "written": second},
    ]
    path = tmp_path / "written.jsonl"
    path.write_text("".join(json.dumps(line, ensure_ascii=False) + "\n" for line in lines))
    given = ["--written", path, "--profile", profile, "--guesses", tmp_path / "guesses.jsonl"]
    given += ["--chosen", tmp_path / "decisions.jsonl", "--cap-usd", cap_usd, "--seed", "made up"]
    return main([str(one) for one in given])


def test_the_questions_that_are_guessed_least_are_kept_and_the_last_round_counts_them(
    tmp_path: Path, model: Model, capsys: pytest.CaptureFixture[str]
) -> None:
    assert run(tmp_path, model) == 0
    assert json.loads(capsys.readouterr().out) == {
        "guessed_right": {
            "made-up": {"all": {"asked": 14, "right": 8.0}, "chosen": {"asked": 10, "right": 4.0}}
        },
        "right_option_is_longest": 4,
        "cost_usd": pytest.approx(12 * 0.02),
    }
    lines = [json.loads(line) for line in (tmp_path / "decisions.jsonl").read_text().splitlines()]
    assert [(line["session"], line["places"]) for line in lines] == [
        ("s0", [0, 1, 4, 5, 6]),
        ("s1", [0, 1, 4, 5, 6]),
    ]
    questions = lines[0]["questions"]
    assert [one["id"] for one in questions] == [f"decision-{n}" for n in range(1, 6)]
    assert {one["kind"] for one in questions} == {"decision"}
    assert [one["options"][one["right"]] for one in questions][1:3] == ["the longest of all", "a"]
    assert model.keys == {f"Bearer {KEY}"}
    assert len(set(model.asked)) == 12, "each round puts the options in another order"


def test_guesses_that_are_there_are_not_paid_for_again(tmp_path: Path, model: Model) -> None:
    assert run(tmp_path, model, cap_usd=0.01) == 1
    begun = len(model.asked)
    assert 1 <= begun <= 8
    assert not (tmp_path / "decisions.jsonl").exists()
    assert run(tmp_path, model) == 0
    assert len(model.asked) == 12


def test_a_failed_call_is_told_without_the_key_and_asked_again_later(
    tmp_path: Path, model: Model, capsys: pytest.CaptureFixture[str]
) -> None:
    model.status = 401
    assert run(tmp_path, model) == 1
    shown = capsys.readouterr()
    assert (
        "0 of 12 groups are guessed, 12 calls failed, the last one with made-up: status 401"
        in shown.out
    )
    assert KEY not in shown.out + shown.err
    model.status = 200
    assert run(tmp_path, model) == 0


@pytest.mark.parametrize("said", ["I can't see the session.", None])
def test_questions_that_nobody_guesses_at_are_not_taken_for_hard_ones(
    tmp_path: Path, model: Model, capsys: pytest.CaptureFixture[str], said: str | None
) -> None:
    model.answer = {"choices": [{"message": {"content": said}}]}
    assert run(tmp_path, model) == 1
    assert len(model.asked) == 36
    assert "14 questions have no guess to choose by" in capsys.readouterr().out
    assert not (tmp_path / "decisions.jsonl").exists()


def test_guesses_at_other_questions_are_not_used(
    tmp_path: Path, model: Model, capsys: pytest.CaptureFixture[str]
) -> None:
    assert run(tmp_path, model) == 0
    (tmp_path / "decisions.jsonl").unlink()
    assert run(tmp_path, model, second=[written(n, "other") for n in range(7)]) == 1
    assert "earlier guesses were at other questions" in capsys.readouterr().out
    assert len(model.asked) == 12


def test_a_file_that_is_there_is_not_written_over(tmp_path: Path, model: Model) -> None:
    (tmp_path / "decisions.jsonl").write_text("paid for")
    assert run(tmp_path, model) == 1
    assert (tmp_path / "decisions.jsonl").read_text() == "paid for"
    assert model.asked == []


def test_a_session_with_four_questions_is_refused(tmp_path: Path, model: Model) -> None:
    assert run(tmp_path, model, second=SEVEN[:4]) == 1
    assert model.asked == []


def test_a_question_with_another_line_end_in_it_is_read_whole(tmp_path: Path, model: Model) -> None:
    assert run(tmp_path, model, second=[*SEVEN[:6], written(6, "one\u2028two")]) == 0


@pytest.mark.parametrize("usage", [None, {}, {"prompt_tokens": 5}])
def test_a_reply_with_no_usage_ends_the_run(tmp_path: Path, model: Model, usage: Any) -> None:
    model.answer = {"usage": usage}
    assert run(tmp_path, model) == 1
    assert len(model.asked) <= 8, "only those that were under way"


def test_the_key_does_not_follow_a_redirect(
    tmp_path: Path, model: Model, capsys: pytest.CaptureFixture[str]
) -> None:
    with answering() as other:
        model.status, model.sends_to = 302, f"http://127.0.0.1:{other.server_port}/"
        assert run(tmp_path, model) == 1
        assert other.keys == set()
    assert "made-up: status 302" in capsys.readouterr().out


def test_one_reply_counts_for_each_group() -> None:
    def line(group: int, right: list[bool | None]) -> dict[str, Any]:
        return {"model": "m", "round": 0, "session": "s0", "group": group, "right": right}

    lines = [
        line(0, [True, None]),
        line(0, [False, True]),
        line(0, [True, True]),
        line(1, [None]),
        line(1, [None]),
        line(2, [None]),
        line(2, [True, None]),
        line(2, [False, None]),
    ]
    assert standing(lines) == {("m", 0, "s0", 0): lines[1], ("m", 0, "s0", 2): lines[7]}


def test_no_key_sends_nothing(
    tmp_path: Path,
    model: Model,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    monkeypatch.delenv("MADE_UP_KEY")
    assert run(tmp_path, model) == 1
    assert "MADE_UP_KEY is not set" in capsys.readouterr().out
    assert model.asked == []


def test_the_last_round_does_not_choose() -> None:
    lines = [
        {"round": turn, "session": "s0", "places": list(range(7)), "right": right}
        for turn, right in enumerate(
            [[True] * 2 + [False] * 5, [True] * 2 + [None] * 5, [False] * 2 + [True] * 5]
        )
    ]
    assert chosen({"s0": [written(n, "alpha") for n in range(7)]}, lines) == {"s0": [2, 3, 4, 5, 6]}


def test_the_lead_compares_the_right_option_with_the_longest_wrong_one() -> None:
    assert lead({"options": ["ab", "abcd", "a", "abc"], "right": 1}) == pytest.approx(4 / 3)
    assert lead({"options": ["ab", "abcd", "a", "abc"], "right": 0}) == pytest.approx(0.5)
