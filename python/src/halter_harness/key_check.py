"""Check that every model key a batch holds is taken by its host, before the batch builds anything.

A key the host refuses fails every trial that uses it, and a batch learns that only after its builds
and its first jobs. So once the keys are asked for, the batch lists the models of each key's host
with that key: a call that costs nothing and needs no model. OpenRouter lists its models for anyone,
so it is asked about the key itself. A host that refuses the key (status 401) or can't be reached
stops the batch before it starts. Any other answer is only noted, since some hosts serve their
models without serving the list, and a key scoped to model calls may be refused the list alone.

Each Halter arm is checked at its profile's host, a reference harness at the host Harbor gives
its model's provider, and a confirm's judge at Anthropic's API. An arm's keys are read from the
arms' settings and the judge's from its own, since both can name ANTHROPIC_API_KEY. A key whose
host has no models list this check knows is noted as not checked. The key is sent only to that
host, never on to where it redirects, and never printed: a refusal names the variable, the host
and the status.
"""

import argparse
import sys
import tomllib
import urllib.error
import urllib.request
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path
from urllib.parse import urlsplit

from harbor.agents.agent_auth_resolution import PROVIDERS, ModelApiFormat, provider_aliases

from halter_harness.batch_inputs import (
    PLAN_FILE,
    Refused,
    named_arms,
    profile_key_variable,
    reference_key_variable,
)
from halter_harness.decision import Split
from halter_harness.inspector_plan import BadInspectorPlan, has_arms, profiles_of, read_arms
from halter_harness.secret_search import Unreadable, settings_by_name

ANTHROPIC_BASE_URL = "https://api.anthropic.com"
OPENAI_BASE_URL = "https://api.openai.com/v1"
# The Anthropic API version the models list is asked for in.
ANTHROPIC_VERSION = "2023-06-01"
# The judge reads its key from this variable.
JUDGE_KEY = "ANTHROPIC_API_KEY"
# Seconds to wait for a host before the check counts it as unreachable.
CHECK_SECONDS = 20.0


@dataclass(frozen=True)
class KeyHost:
    """A key's variable and the page of its host that answers only a good key, if one is known."""

    variable: str
    check_url: str | None
    anthropic: bool
    # The judge's key comes from the judge's settings, and every other key from the arms'.
    judge: bool = False


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    """Refuse every redirect, so the key's header never goes to a host it wasn't meant for."""

    def redirect_request(self, *args: object, **kwargs: object) -> None:
        """Follow no redirect: urllib then reports the 3xx answer as the status."""
        return None


_OPENER = urllib.request.build_opener(_NoRedirect)


def _check_url(base_url: str, path: str) -> str:
    """A page under a base URL, joined as Halter joins its own endpoints."""
    return base_url.rstrip("/") + "/" + path


def _host_for_format(variable: str, api_format: str | None, base_url: str | None) -> KeyHost:
    """Where a key of one API format is checked, with no models list for a format it can't be."""
    if base_url is not None and api_format == ModelApiFormat.ANTHROPIC_MESSAGES:
        return KeyHost(variable, _check_url(base_url, "v1/models"), anthropic=True)
    if base_url is not None and api_format in (
        ModelApiFormat.OPENAI_CHAT_COMPLETIONS,
        ModelApiFormat.OPENAI_RESPONSES,
    ):
        # OpenRouter shows its models to anyone, so its list says nothing of a key.
        path = "key" if urlsplit(base_url).hostname == "openrouter.ai" else "models"
        return KeyHost(variable, _check_url(base_url, path), anthropic=False)
    return KeyHost(variable, None, anthropic=False)


def _halter_host(profile_path: Path, arm: str) -> KeyHost | None:
    """Where a Halter arm's key is checked, or None when its profile reads no key."""
    variable = profile_key_variable(profile_path, arm)
    if variable is None:
        return None
    model = tomllib.loads(profile_path.read_text())["model"]
    provider = model.get("provider")
    base_url = model.get("base_url")
    if provider == "anthropic":
        return _host_for_format(
            variable, ModelApiFormat.ANTHROPIC_MESSAGES, base_url or ANTHROPIC_BASE_URL
        )
    if provider == "openai-responses":
        return _host_for_format(
            variable, ModelApiFormat.OPENAI_RESPONSES, base_url or OPENAI_BASE_URL
        )
    url = base_url if isinstance(base_url, str) and provider == "openai-compatible" else None
    return _host_for_format(variable, ModelApiFormat.OPENAI_CHAT_COMPLETIONS, url)


def _reference_host(model: str, arm: str) -> KeyHost:
    """Where a reference harness's key is checked: the host Harbor gives the model's provider."""
    variable = reference_key_variable(model, arm)
    provider = model.split("/", 1)[0]
    access = PROVIDERS[provider_aliases().get(provider, provider)]
    api_format = access.default_api_format
    base_url = access.base_urls.get(api_format) if api_format is not None else None
    return _host_for_format(variable, api_format, base_url)


def key_hosts(experiment: Path) -> list[KeyHost]:
    """Every key the experiment's arms and judge read, with the host each is checked at."""
    try:
        plan = tomllib.loads((experiment / PLAN_FILE).read_text())
    except (OSError, UnicodeDecodeError, tomllib.TOMLDecodeError) as error:
        raise Refused(f"{experiment / PLAN_FILE}: can't be read: {error}") from None
    if plan.get("kind") == "measurement" and has_arms(experiment):
        try:
            hosts = [_halter_host(profile, name) for name, profile in profiles_of(experiment)]
            has_judge = "judge" in read_arms(experiment)
        except BadInspectorPlan as error:
            raise Refused(str(error)) from None
        judge_url = _check_url(ANTHROPIC_BASE_URL, "v1/models")
        judge = [KeyHost(JUDGE_KEY, judge_url, anthropic=True)] if has_judge else []
        return [*(host for host in hosts if host is not None), *judge]
    hosts: list[KeyHost] = []
    for name, arm in named_arms(plan):
        if arm.get("kind") == "reference":
            hosts.append(_reference_host(str(arm.get("model")), name))
        elif arm.get("kind") == "halter":
            host = _halter_host(experiment.parent.parent / str(arm.get("profile")), name)
            if host is not None:
                hosts.append(host)
    if plan.get("tasks", {}).get("split") == Split.HELD_OUT:
        judge_url = _check_url(ANTHROPIC_BASE_URL, "v1/models")
        hosts.append(KeyHost(JUDGE_KEY, judge_url, anthropic=True, judge=True))
    return hosts


def _request(host: KeyHost, url: str, key: str) -> urllib.request.Request:
    """The request that checks a key, with the key in the header the host reads."""
    if host.anthropic:
        headers = {"x-api-key": key, "anthropic-version": ANTHROPIC_VERSION}
    else:
        headers = {"Authorization": f"Bearer {key}"}
    return urllib.request.Request(url, headers=headers, method="GET")


@dataclass(frozen=True)
class Checked:
    """What one key's check found: a problem that stops the batch, or a line to note."""

    problem: str | None
    note: str


def check_key(host: KeyHost, key: str) -> Checked:
    """Ask the key's host for its page with the key, and say what the answer means."""
    if host.check_url is None:
        return Checked(None, f"{host.variable} not checked: its host has no models list to ask")
    where = urlsplit(host.check_url).hostname
    try:
        with _OPENER.open(_request(host, host.check_url, key), timeout=CHECK_SECONDS) as answer:
            status = answer.status
    except urllib.error.HTTPError as error:
        status = error.code
    except (urllib.error.URLError, OSError) as error:
        # The reason can name the host but never the key, which only a header carries.
        problem = f"{host.variable}: {where} could not be reached: {type(error).__name__}"
        return Checked(problem, problem)
    if status == 200:
        return Checked(None, f"{host.variable} taken by {where}")
    if status == 401:
        problem = f"{host.variable}: {where} refused the key (status 401)"
        return Checked(problem, problem)
    return Checked(None, f"{host.variable} not checked: {where} answered status {status}, not 200")


def _keys(settings: Sequence[Path]) -> dict[str, str]:
    """Every key the files hold, by name, a later file's line winning."""
    keys: dict[str, str] = {}
    for file in settings:
        keys |= settings_by_name(file)
    return keys


def check_keys(
    experiments: Sequence[Path], settings: Sequence[Path], judge_settings: Sequence[Path] = ()
) -> list[str]:
    """Check every key the experiments read, print what each check found, and return each problem.

    The arms' keys are read from `settings` and the judge's from `judge_settings`.
    """
    arm_keys, judge_keys = _keys(settings), _keys(judge_settings)
    seen: set[KeyHost] = set()
    problems: list[str] = []
    for experiment in experiments:
        for host in key_hosts(experiment):
            if host in seen:
                continue
            seen.add(host)
            key = (judge_keys if host.judge else arm_keys).get(host.variable)
            if key is None:
                who = "the judge's" if host.judge else "the arms'"
                problems.append(f"{host.variable}: no settings file of {who} holds it")
                continue
            checked = check_key(host, key)
            if checked.problem is not None:
                problems.append(checked.problem)
            else:
                print(f"key_check: {checked.note}")
    return problems


def main(argv: Sequence[str] | None = None) -> int:
    """Run `python -m halter_harness.key_check --settings FILE... EXPERIMENT...`.

    Exit 0 when every key is taken, and 1 when one is not or a plan can't be read.
    """
    parser = argparse.ArgumentParser(prog="key_check", description=__doc__)
    parser.add_argument(
        "--settings",
        type=Path,
        action="append",
        default=[],
        help="a NAME=value file that holds the arms' keys; give it once per file",
    )
    parser.add_argument(
        "--judge-settings",
        type=Path,
        action="append",
        default=[],
        help="a NAME=value file that holds the judge's key",
    )
    parser.add_argument("experiments", type=Path, nargs="+", help="the batch's experiment folders")
    arguments = parser.parse_args(argv)
    try:
        problems = check_keys(arguments.experiments, arguments.settings, arguments.judge_settings)
    except (Refused, Unreadable) as error:
        print(f"key_check: {error}", file=sys.stderr)
        return 1
    for problem in problems:
        print(f"key_check: {problem}", file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
