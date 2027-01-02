"""Tests for the check that each key of a batch is taken by its host, against a local server."""

import threading
from collections.abc import Iterator
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

import pytest
from test_batch_inputs import (
    COMMIT_A,
    comparison,
    graded_twice,
    halter,
    measurement,
    reference,
    write_experiment,
)

from halter_harness.key_check import KeyHost, check_keys, key_hosts, main

GOOD_KEY = "made-up-key-the-host-takes"
BAD_KEY = "made-up-key-the-host-refuses"


class ModelsList(BaseHTTPRequestHandler):
    """A host that lists its models for the good key and refuses any other.

    Under /broken it fails, under /scoped it refuses the list to any key, and under /moved it
    sends the caller on to /elsewhere.
    """

    seen: list[tuple[str, str | None, str | None]] = []

    def do_GET(self) -> None:  # noqa: N802 - the name http.server calls
        bearer = self.headers.get("Authorization")
        anthropic = self.headers.get("x-api-key")
        ModelsList.seen.append((self.path, bearer, anthropic))
        if self.path.endswith("/broken/models"):
            self.send_response(500)
        elif self.path.endswith("/scoped/models"):
            self.send_response(403)
        elif self.path.endswith("/moved/models"):
            self.send_response(302)
            self.send_header("Location", "/elsewhere/models")
        elif bearer == f"Bearer {GOOD_KEY}" or anthropic == GOOD_KEY:
            self.send_response(200)
        else:
            self.send_response(401)
        self.end_headers()

    def log_message(self, format: str, *args: object) -> None:  # noqa: A002 - http.server's name
        """Keep the test output clean."""


@pytest.fixture
def host() -> Iterator[str]:
    """The base URL of a models list on this machine."""
    ModelsList.seen = []
    server = HTTPServer(("127.0.0.1", 0), ModelsList)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    yield f"http://127.0.0.1:{server.server_address[1]}"
    server.shutdown()
    server.server_close()
    thread.join()


def profile(root: Path, name: str, provider: str, base_url: str | None) -> None:
    folder = root / "harbor"
    folder.mkdir(parents=True, exist_ok=True)
    url = f'base_url = "{base_url}"\n' if base_url is not None else ""
    (folder / name).write_text(
        f'schema_version = 1\n[model]\nprovider = "{provider}"\n{url}'
        f'api_key_env = "{name.split(".")[0].upper()}_API_KEY"\n'
    )


def settings(tmp_path: Path, text: str, name: str = "model.env") -> Path:
    file = tmp_path / name
    file.write_text(text)
    return file


def experiment_with(tmp_path: Path, baseline: str, candidate: str) -> Path:
    return write_experiment(tmp_path, comparison(baseline, candidate))


def test_the_key_of_a_run_graded_twice_is_checked(tmp_path: Path, host: str):
    arm = halter(COMMIT_A, "local.toml")
    experiment = write_experiment(tmp_path, graded_twice(arm, arm))
    profile(tmp_path, "local.toml", "openai-compatible", f"{host}/v1/")

    (problem,) = check_keys([experiment], [settings(tmp_path, "LOCAL_API_KEY=made-up-refused\n")])
    assert "refused the key" in problem


def test_a_halter_arm_is_checked_at_its_profiles_host_and_a_taken_key_passes(
    tmp_path: Path, host: str, capsys: pytest.CaptureFixture[str]
):
    experiment = experiment_with(
        tmp_path, halter(COMMIT_A, "local.toml"), halter(COMMIT_A, "local.toml")
    )
    profile(tmp_path, "local.toml", "openai-compatible", f"{host}/v1/")

    assert check_keys([experiment], [settings(tmp_path, f"LOCAL_API_KEY={GOOD_KEY}\n")]) == []
    assert ("/v1/models", f"Bearer {GOOD_KEY}", None) in ModelsList.seen
    assert "key_check: LOCAL_API_KEY taken by 127.0.0.1" in capsys.readouterr().out


def test_a_key_the_host_refuses_is_named_without_its_value(
    tmp_path: Path, host: str, capsys: pytest.CaptureFixture[str]
):
    experiment = experiment_with(
        tmp_path, halter(COMMIT_A, "local.toml"), halter(COMMIT_A, "local.toml")
    )
    profile(tmp_path, "local.toml", "openai-compatible", host)
    model_env = settings(tmp_path, f'LOCAL_API_KEY="{BAD_KEY}"\n')

    assert main(["--settings", str(model_env), str(experiment)]) == 1
    error = capsys.readouterr().err
    assert error == "key_check: LOCAL_API_KEY: 127.0.0.1 refused the key (status 401)\n"
    assert BAD_KEY not in error
    assert ModelsList.seen == [("/models", f"Bearer {BAD_KEY}", None)]


def test_each_key_and_host_is_checked_once_and_every_key_taken_exits_zero(
    tmp_path: Path, host: str
):
    experiment = experiment_with(
        tmp_path, halter(COMMIT_A, "local.toml"), halter(COMMIT_A, "local.toml")
    )
    profile(tmp_path, "local.toml", "openai-compatible", host)
    model_env = settings(tmp_path, f"LOCAL_API_KEY=old\nLOCAL_API_KEY={GOOD_KEY}\n")

    assert main(["--settings", str(model_env), str(experiment), str(experiment)]) == 0
    assert len(ModelsList.seen) == 1


def test_an_anthropic_profile_sends_the_key_in_anthropics_header(tmp_path: Path, host: str):
    experiment = experiment_with(
        tmp_path, halter(COMMIT_A, "claude.toml"), halter(COMMIT_A, "claude.toml")
    )
    profile(tmp_path, "claude.toml", "anthropic", host)

    assert check_keys([experiment], [settings(tmp_path, f"CLAUDE_API_KEY={GOOD_KEY}\n")]) == []
    assert ModelsList.seen == [("/v1/models", None, GOOD_KEY)]


@pytest.mark.parametrize("path, status", [("broken", 500), ("scoped", 403)])
def test_a_host_that_answers_anything_but_200_or_401_is_only_noted(
    tmp_path: Path, host: str, capsys: pytest.CaptureFixture[str], path: str, status: int
):
    experiment = experiment_with(
        tmp_path, halter(COMMIT_A, "local.toml"), halter(COMMIT_A, "local.toml")
    )
    profile(tmp_path, "local.toml", "openai-compatible", f"{host}/{path}")

    assert check_keys([experiment], [settings(tmp_path, f"LOCAL_API_KEY={GOOD_KEY}\n")]) == []
    assert capsys.readouterr().out == (
        f"key_check: LOCAL_API_KEY not checked: 127.0.0.1 answered status {status}, not 200\n"
    )


def test_a_redirect_is_not_followed_so_the_key_goes_nowhere_else(
    tmp_path: Path, host: str, capsys: pytest.CaptureFixture[str]
):
    experiment = experiment_with(
        tmp_path, halter(COMMIT_A, "local.toml"), halter(COMMIT_A, "local.toml")
    )
    profile(tmp_path, "local.toml", "openai-compatible", f"{host}/moved")

    assert check_keys([experiment], [settings(tmp_path, f"LOCAL_API_KEY={GOOD_KEY}\n")]) == []
    assert ModelsList.seen == [("/moved/models", f"Bearer {GOOD_KEY}", None)]
    assert "answered status 302" in capsys.readouterr().out


def test_the_judges_key_and_an_arms_key_of_one_name_are_each_checked_from_their_own_file(
    tmp_path: Path, host: str
):
    experiment = write_experiment(
        tmp_path,
        comparison(halter(COMMIT_A, "anthropic.toml"), halter(COMMIT_A, "anthropic.toml")).replace(
            'split = "dev"', 'split = "held-out"'
        ),
    )
    profile(tmp_path, "anthropic.toml", "anthropic", host)
    model_env = settings(tmp_path, f"ANTHROPIC_API_KEY={BAD_KEY}\n")
    judge_env = settings(tmp_path, f"ANTHROPIC_API_KEY={GOOD_KEY}\n", name="judge.env")

    with pytest.MonkeyPatch.context() as patch:
        patch.setattr("halter_harness.key_check.ANTHROPIC_BASE_URL", host)
        problems = check_keys([experiment], [model_env], [judge_env])

    assert problems == ["ANTHROPIC_API_KEY: 127.0.0.1 refused the key (status 401)"]
    assert ModelsList.seen == [("/v1/models", None, BAD_KEY), ("/v1/models", None, GOOD_KEY)]


def test_a_host_that_cant_be_reached_is_named(tmp_path: Path, host: str):
    experiment = experiment_with(
        tmp_path, halter(COMMIT_A, "local.toml"), halter(COMMIT_A, "local.toml")
    )
    closed = "http://127.0.0.1:9"
    profile(tmp_path, "local.toml", "openai-compatible", closed)

    problems = check_keys([experiment], [settings(tmp_path, f"LOCAL_API_KEY={GOOD_KEY}\n")])

    assert problems == ["LOCAL_API_KEY: 127.0.0.1 could not be reached: URLError"]


def test_a_key_no_settings_file_holds_is_a_problem(tmp_path: Path, host: str):
    experiment = experiment_with(
        tmp_path, halter(COMMIT_A, "local.toml"), halter(COMMIT_A, "local.toml")
    )
    profile(tmp_path, "local.toml", "openai-compatible", host)

    assert check_keys([experiment], [settings(tmp_path, "OTHER_API_KEY=x\n")]) == [
        "LOCAL_API_KEY: no settings file of the arms' holds it"
    ]
    assert ModelsList.seen == []


def test_hosts_follow_the_profile_harbor_and_the_judge(tmp_path: Path):
    experiment = write_experiment(
        tmp_path,
        comparison(reference("deepseek/example-model"), halter(COMMIT_A, "responses.toml")).replace(
            'split = "dev"', 'split = "held-out"'
        ),
    )
    profile(tmp_path, "responses.toml", "openai-responses", None)

    assert key_hosts(experiment) == [
        KeyHost("DEEPSEEK_API_KEY", "https://api.deepseek.com/models", anthropic=False),
        KeyHost("RESPONSES_API_KEY", "https://api.openai.com/v1/models", anthropic=False),
        KeyHost(
            "ANTHROPIC_API_KEY", "https://api.anthropic.com/v1/models", anthropic=True, judge=True
        ),
    ]


def test_an_openrouter_key_is_checked_on_its_own_since_the_models_list_is_open_to_anyone(
    tmp_path: Path,
):
    experiment = experiment_with(
        tmp_path, halter(COMMIT_A, "router.toml"), halter(COMMIT_A, "other.toml")
    )
    profile(tmp_path, "router.toml", "openai-compatible", "https://openrouter.ai/api/v1")
    profile(tmp_path, "other.toml", "openai-compatible", "https://openrouter.ai.example.org/v1")

    assert [host.check_url for host in key_hosts(experiment)] == [
        "https://openrouter.ai/api/v1/key",
        "https://openrouter.ai.example.org/v1/models",
    ]


def test_an_anthropic_profile_with_no_base_url_is_checked_at_anthropic(tmp_path: Path):
    experiment = experiment_with(
        tmp_path, halter(COMMIT_A, "claude.toml"), halter(COMMIT_A, "claude.toml")
    )
    profile(tmp_path, "claude.toml", "anthropic", None)

    assert (
        key_hosts(experiment)
        == [KeyHost("CLAUDE_API_KEY", "https://api.anthropic.com/v1/models", anthropic=True)] * 2
    )


def test_a_key_whose_host_has_no_models_list_is_noted_as_not_checked(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
):
    experiment = experiment_with(tmp_path, reference("gemini/example-model"), halter(COMMIT_A))
    model_env = settings(tmp_path, "GOOGLE_API_KEY=made-up\nEXAMPLE_API_KEY=made-up\n")

    assert check_keys([experiment], [model_env]) == []
    assert capsys.readouterr().out == (
        "key_check: GOOGLE_API_KEY not checked: its host has no models list to ask\n"
        "key_check: EXAMPLE_API_KEY not checked: its host has no models list to ask\n"
    )


def test_a_task_check_plan_reads_no_key(tmp_path: Path):
    experiment = write_experiment(tmp_path, 'kind = "task-checks"\n')

    assert key_hosts(experiment) == []


def test_each_arms_key_is_checked_at_its_own_host(tmp_path: Path, host: str):
    experiment = experiment_with(
        tmp_path, halter(COMMIT_A, "first.toml"), halter(COMMIT_A, "second.toml")
    )
    profile(tmp_path, "first.toml", "openai-compatible", f"{host}/one")
    profile(tmp_path, "second.toml", "openai-compatible", f"{host}/two")
    model_env = settings(tmp_path, f"FIRST_API_KEY={GOOD_KEY}\nSECOND_API_KEY={BAD_KEY}\n")

    assert check_keys([experiment], [model_env]) == [
        "SECOND_API_KEY: 127.0.0.1 refused the key (status 401)"
    ]
    assert [path for path, _, _ in ModelsList.seen] == ["/one/models", "/two/models"]


def test_the_key_of_every_arm_of_a_measurement_is_checked(tmp_path: Path, host: str):
    plan = measurement(halter(COMMIT_A, "first.toml"), halter(COMMIT_A, "second.toml"))
    experiment = write_experiment(tmp_path, plan)
    profile(tmp_path, "first.toml", "openai-compatible", f"{host}/one")
    profile(tmp_path, "second.toml", "openai-compatible", f"{host}/two")
    model_env = settings(tmp_path, f"FIRST_API_KEY={GOOD_KEY}\nSECOND_API_KEY={BAD_KEY}\n")

    assert check_keys([experiment], [model_env]) == [
        "SECOND_API_KEY: 127.0.0.1 refused the key (status 401)"
    ]


def test_a_profile_of_another_provider_is_not_checked_at_its_base_url(
    tmp_path: Path, host: str, capsys: pytest.CaptureFixture[str]
):
    experiment = experiment_with(
        tmp_path, halter(COMMIT_A, "other.toml"), halter(COMMIT_A, "other.toml")
    )
    profile(tmp_path, "other.toml", "made-up-provider", host)

    assert check_keys([experiment], [settings(tmp_path, "OTHER_API_KEY=made-up\n")]) == []
    assert ModelsList.seen == []
    assert "OTHER_API_KEY not checked" in capsys.readouterr().out


def test_a_plan_or_a_settings_file_that_cant_be_read_stops_the_batch(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
):
    experiment = experiment_with(tmp_path, halter(COMMIT_A), halter(COMMIT_A))

    assert main(["--settings", str(tmp_path / "missing.env"), str(experiment)]) == 1
    assert main([str(tmp_path / "experiments" / "missing")]) == 1
    errors = capsys.readouterr().err.splitlines()
    assert len(errors) == 2
    assert errors[1].endswith(
        "plan.toml: can't be read: [Errno 2] No such file or directory: "
        f"'{tmp_path / 'experiments' / 'missing' / 'plan.toml'}'"
    )
