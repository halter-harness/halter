"""Tests for a single message to a model."""

from dataclasses import replace
from pathlib import Path
from typing import Any

import pytest
from made_up_model import KEY, MadeUpModel, answering

from halter_harness.plain_call import CallFailed, NoCost, NotPlain, PlainModel, model_in, plain_call


@pytest.fixture
def plain(tmp_path: Path, model: MadeUpModel) -> PlainModel:
    model.says = lambda text: f"you said {text}"
    return model_in(model.profile(tmp_path / "profile.toml"))


def test_a_reply_comes_with_its_cost(plain: PlainModel, model: MadeUpModel) -> None:
    assert plain_call(plain, "hello") == ("you said hello", pytest.approx(0.01))
    assert model.keys == {f"Bearer {KEY}"}


@pytest.mark.parametrize("choices", [[], [{"message": {"content": None}}]])
def test_a_reply_without_text_is_paid_for(
    plain: PlainModel, model: MadeUpModel, choices: Any
) -> None:
    model.instead = {"choices": choices}
    assert plain_call(plain, "hello") == ("", pytest.approx(0.01))


@pytest.mark.parametrize("usage", [None, {}, {"prompt_tokens": 5}])
def test_a_reply_without_token_counts_is_told_apart_from_no_reply(
    plain: PlainModel, model: MadeUpModel, usage: Any
) -> None:
    model.instead = {"usage": usage}
    with pytest.raises(NoCost):
        plain_call(plain, "hello")


def test_a_refused_call_names_its_status_and_not_the_key(
    plain: PlainModel, model: MadeUpModel
) -> None:
    model.status = 401
    with pytest.raises(CallFailed) as failed:
        plain_call(plain, "hello")
    assert str(failed.value) == "made-up: status 401"
    assert failed.value.__cause__ is None


def test_a_model_that_is_not_there_is_a_failed_call(plain: PlainModel) -> None:
    with answering(lambda _: "") as gone:
        port = gone.server_port
    there = replace(plain, base_url=f"http://127.0.0.1:{port}/v1")
    with pytest.raises(CallFailed, match="made-up: URLError"):
        plain_call(there, "hello")


def test_the_key_does_not_follow_a_redirect(plain: PlainModel, model: MadeUpModel) -> None:
    with answering(lambda _: "caught") as other:
        model.status = 302
        model.sends_to = f"http://127.0.0.1:{other.server_port}/"
        with pytest.raises(CallFailed, match="status 302"):
            plain_call(plain, "hello")
        assert other.keys == set()


def test_no_key_sends_nothing(
    plain: PlainModel, model: MadeUpModel, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.delenv("MADE_UP_KEY")
    with pytest.raises(CallFailed, match="MADE_UP_KEY is not set"):
        plain_call(plain, "hello")
    assert model.asked == []


@pytest.mark.parametrize("why", ["length", "content_filter"])
def test_a_reply_that_is_not_whole_is_a_failed_call_with_its_cost(
    plain: PlainModel, model: MadeUpModel, why: str
) -> None:
    model.instead = {"choices": [{"message": {"content": "1: It"}, "finish_reason": why}]}
    with pytest.raises(CallFailed, match=f"the reply ended with {why}") as failed:
        plain_call(plain, "hello")
    assert failed.value.cost_usd == pytest.approx(0.01)


@pytest.mark.parametrize(
    ("line", "instead"),
    [
        ("input = 5.0", ""),
        ('api_key_env = "MADE_UP_KEY"', ""),
        ('id = "made-up"', 'id = "made-up"\neffort = "high"'),
        ('provider = "openai-compatible"', 'provider = "anthropic"'),
    ],
)
def test_a_profile_that_a_plain_call_would_not_follow_is_refused(
    tmp_path: Path, model: MadeUpModel, line: str, instead: str
) -> None:
    profile = model.profile(tmp_path / "profile.toml")
    text = profile.read_text()
    assert line in text
    profile.write_text(text.replace(line, instead))
    with pytest.raises(NotPlain, match="profile.toml"):
        model_in(profile)
