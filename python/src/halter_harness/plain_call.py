"""One message to a model over the chat completions API, with nothing around it."""

import http.client
import json
import os
import tomllib
import urllib.error
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from typing import Any

TIMEOUT_SECONDS = 600


class CallFailed(Exception):
    """A model gave no whole reply. The message names no key.

    `cost_usd` is what a refused or cut-off reply cost. It is 0 when no reply came, since the cost
    of a call that was lost on the way is not known.
    """

    def __init__(self, message: str, cost_usd: float = 0.0) -> None:
        super().__init__(message)
        self.cost_usd = cost_usd


class NoCost(Exception):
    """A reply came without its token counts, so what it cost is not known."""


class NotPlain(Exception):
    """A profile lacks something that a plain call needs, or sets something it would not send."""


class NoRedirect(urllib.request.HTTPRedirectHandler):
    """Follows no redirect, since the key would go to the host it names."""

    def redirect_request(self, *args: Any) -> None:
        """Nothing to follow, which leaves the redirect as a failed call."""


@dataclass(frozen=True)
class PlainModel:
    """A model behind the chat completions API, with its prices for a million tokens."""

    id: str
    base_url: str
    key_name: str
    input_usd: float
    output_usd: float


def model_in(profile: Path) -> PlainModel:
    """The model that a profile names. Raises NotPlain when `plain_call` could not ask it as
    Halter does, or could not tell what a reply cost."""
    held = tomllib.loads(profile.read_text())
    match held:
        case {
            "model": {
                "provider": "openai-compatible",
                "id": str(name),
                "base_url": str(base_url),
                "api_key_env": str(key_name),
            },
            "price_usd_per_million_tokens": {
                "input": int() | float() as input_usd,
                "output": int() | float() as output_usd,
            },
        } if "effort" not in held["model"]:
            return PlainModel(name, base_url, key_name, input_usd, output_usd)
        case _:
            raise NotPlain(
                f"{profile}: a plain call needs an openai-compatible model with its base_url, "
                "api_key_env and prices, and with no effort"
            )


def plain_call(model: PlainModel, text: str) -> tuple[str, float]:
    """A model's whole reply to `text` and its cost with no cache counted.

    Raises CallFailed when no reply came or it was refused or cut off, and NoCost when it holds no
    token counts.
    """
    key = os.environ.get(model.key_name)
    if not key:
        raise CallFailed(f"{model.key_name} is not set")
    body = {"model": model.id, "messages": [{"role": "user", "content": text}]}
    request = urllib.request.Request(
        f"{model.base_url}/chat/completions",
        json.dumps(body).encode(),
        {"authorization": f"Bearer {key}", "content-type": "application/json"},
    )
    try:
        opener = urllib.request.build_opener(NoRedirect)
        with opener.open(request, timeout=TIMEOUT_SECONDS) as response:
            answer = json.load(response)
    except urllib.error.HTTPError as error:
        raise CallFailed(f"{model.id}: status {error.code}") from None
    except (OSError, ValueError, http.client.HTTPException) as error:
        raise CallFailed(f"{model.id}: {type(error).__name__}") from None
    match answer:
        case {"usage": {"prompt_tokens": int(sent), "completion_tokens": int(got)}}:
            cost = (sent * model.input_usd + got * model.output_usd) / 1e6
        case _:
            raise NoCost(f"{model.id}: a reply without its token counts")
    match answer:
        case {"choices": [{"finish_reason": "content_filter" | "length" as why}, *_]}:
            raise CallFailed(f"{model.id}: the reply ended with {why}", cost)
        case {"choices": [{"message": {"content": str(said)}}, *_]}:
            return said, cost
        case _:
            return "", cost
