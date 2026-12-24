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

# What Halter allows a reply when its profile doesn't say.
MOST_OUTPUT_TOKENS = 64_000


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
    """A model behind the chat completions API, with the most tokens it may write in one reply and
    its prices for a million tokens."""

    id: str
    base_url: str
    key_name: str
    most_output_tokens: int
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
            most = held["model"].get("max_output_tokens", MOST_OUTPUT_TOKENS)
            return PlainModel(name, base_url, key_name, most, input_usd, output_usd)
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
    body = {
        "model": model.id,
        "messages": [{"role": "user", "content": text}],
        "max_tokens": model.most_output_tokens,
    }
    request = urllib.request.Request(
        f"{model.base_url.rstrip('/')}/chat/completions",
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
        case {"choices": [{"finish_reason": "stop", "message": {"content": said}}, *_]}:
            return said or "", cost
        case {"choices": [{"finish_reason": why}, *_]}:
            raise CallFailed(f"{model.id}: the reply ended with {why}", cost)
        case _:
            raise CallFailed(f"{model.id}: a reply with nothing in it", cost)
