"""Tests for the guesses at the recall test's questions without a session."""

import json
import threading
from collections.abc import Iterator
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

import pytest

from halter_harness.recall_guesses import chosen, lead, main

KEY = "made-up-key-1"


class Model(ThreadingHTTPServer):
    """A model that picks the longest option, or does what `says` tells it to."""

    def __init__(self) -> None:
        super().__init__(("127.0.0.1", 0), Answering)
        self.asked: list[str] = []
        self.keys: set[str] = set()
        self.status = 200
        self.says: str | None = None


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
        }
        self.send_response(self.server.status)
        self.end_headers()
        self.wfile.write(json.dumps(reply).encode())


def longest(text: str) -> str:
    picked = []
    for number, question in enumerate(text.split("\n\n")[1:], start=1):
        options = question.strip().split("\n")[1:]
        picked.append(f"{number}: {max(options, key=len)[0]}")
    return "\n".join(picked)


@pytest.fixture
def model(monkeypatch: pytest.MonkeyPatch) -> Iterator[Model]:
    monkeypatch.setenv("MADE_UP_KEY", KEY)
    monkeypatch.setenv("NO_PROXY", "127.0.0.1")
    server = Model()
    thread = threading.Thread(target=server.serve_forever, args=(0.01,))
    thread.start()
    yield server
    server.shutdown()
    thread.join()
    server.server_close()


def written(number: int, right: str) -> dict[str, Any]:
    return {"text": f"why {number}?", "options": [right, "beta", "gamma", "delta"], "right": 0}


# The right option is the longest in the first four questions of seven and the shortest in the rest.
SEVEN = [written(n, "the longest of all" if n < 4 else "a") for n in range(7)]


def run(tmp_path: Path, model: Model, cap_usd: float = 9.0) -> int:
    profile = tmp_path / "profile.toml"
    profile.write_text(
        f'[model]\nid = "made-up"\napi_key_env = "MADE_UP_KEY"\n'
        f'base_url = "http://127.0.0.1:{model.server_port}/v1"\n'
        "[price_usd_per_million_tokens]\ninput = 10.0\noutput = 100.0\n"
    )
    lines = [
        {"session": "s0", "written": SEVEN[:3]},
        {"session": "s0", "written": SEVEN[3:]},
        {"session": "s1", "written": SEVEN},
    ]
    path = tmp_path / "written.jsonl"
    path.write_text("".join(json.dumps(line) + "\n" for line in lines))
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
    assert "0 of 12 asked, 12 calls failed, the last one with made-up: status 401" in shown.out
    assert KEY not in shown.out + shown.err
    model.status = 200
    assert run(tmp_path, model) == 0


def test_a_reply_that_answers_nothing_is_asked_for_three_times(
    tmp_path: Path, model: Model, capsys: pytest.CaptureFixture[str]
) -> None:
    model.says = "I can't see the session."
    assert run(tmp_path, model) == 0
    assert len(model.asked) == 36
    counted = json.loads(capsys.readouterr().out)["guessed_right"]["made-up"]
    assert counted["all"] == {"asked": 0, "right": 0}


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
