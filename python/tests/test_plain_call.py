"""Tests for a single message to a model."""

import tomllib
from pathlib import Path
from typing import Any

import pytest
from made_up_model import KEY, MadeUpModel, answering

from halter_harness.plain_call import CallFailed, NoCost, plain_call


@pytest.fixture
def profile(tmp_path: Path, model: MadeUpModel) -> dict[str, Any]:
    model.says = lambda text: f"you said {text}"
    return tomllib.loads(model.profile(tmp_path / "profile.toml").read_text())


def test_a_reply_comes_with_its_cost(profile: dict[str, Any], model: MadeUpModel) -> None:
    assert plain_call(profile, "hello") == ("you said hello", pytest.approx(0.01))
    assert model.keys == {f"Bearer {KEY}"}


@pytest.mark.parametrize("choices", [[], [{"message": {"content": None}}]])
def test_a_reply_without_text_is_paid_for(
    profile: dict[str, Any], model: MadeUpModel, choices: Any
) -> None:
    model.instead = {"choices": choices}
    assert plain_call(profile, "hello") == ("", pytest.approx(0.01))


@pytest.mark.parametrize("usage", [None, {}, {"prompt_tokens": 5}])
def test_a_reply_without_token_counts_is_told_apart_from_no_reply(
    profile: dict[str, Any], model: MadeUpModel, usage: Any
) -> None:
    model.instead = {"usage": usage}
    with pytest.raises(NoCost):
        plain_call(profile, "hello")


def test_a_refused_call_names_its_status_and_not_the_key(
    profile: dict[str, Any], model: MadeUpModel
) -> None:
    model.status = 401
    with pytest.raises(CallFailed) as failed:
        plain_call(profile, "hello")
    assert str(failed.value) == "made-up: status 401"
    assert failed.value.__cause__ is None


def test_a_model_that_is_not_there_is_a_failed_call(profile: dict[str, Any]) -> None:
    with answering(lambda _: "") as gone:
        port = gone.server_port
    profile["model"]["base_url"] = f"http://127.0.0.1:{port}/v1"
    with pytest.raises(CallFailed, match="made-up: URLError"):
        plain_call(profile, "hello")


def test_the_key_does_not_follow_a_redirect(profile: dict[str, Any], model: MadeUpModel) -> None:
    with answering(lambda _: "caught") as other:
        model.status = 302
        model.sends_to = f"http://127.0.0.1:{other.server_port}/"
        with pytest.raises(CallFailed, match="status 302"):
            plain_call(profile, "hello")
        assert other.keys == set()


def test_no_key_sends_nothing(
    profile: dict[str, Any], model: MadeUpModel, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.delenv("MADE_UP_KEY")
    with pytest.raises(CallFailed, match="MADE_UP_KEY is not set"):
        plain_call(profile, "hello")
    assert model.asked == []
