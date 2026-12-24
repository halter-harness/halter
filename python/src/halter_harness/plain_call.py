"""One message to a model over the chat completions API, with nothing around it."""

import http.client
import json
import os
import urllib.error
import urllib.request
from typing import Any

TIMEOUT_SECONDS = 600


class CallFailed(Exception):
    """A model gave no reply. The message names no key."""


class NoCost(Exception):
    """A reply came without its token counts, so what it cost is not known."""


class NoRedirect(urllib.request.HTTPRedirectHandler):
    """Follows no redirect, since the key would go to the host it names."""

    def redirect_request(self, *args: Any) -> None:
        """Nothing to follow, which leaves the redirect as a failed call."""


def plain_call(profile: dict[str, Any], text: str) -> tuple[str, float]:
    """A model's reply to `text` and its cost with no cache counted.

    Raises CallFailed when no reply came, and NoCost when it holds no token counts.
    """
    model, price = profile["model"], profile["price_usd_per_million_tokens"]
    key = os.environ.get(model["api_key_env"])
    if not key:
        raise CallFailed(f"{model['api_key_env']} is not set")
    body = {"model": model["id"], "messages": [{"role": "user", "content": text}]}
    request = urllib.request.Request(
        f"{model['base_url']}/chat/completions",
        json.dumps(body).encode(),
        {"authorization": f"Bearer {key}", "content-type": "application/json"},
    )
    try:
        opener = urllib.request.build_opener(NoRedirect)
        with opener.open(request, timeout=TIMEOUT_SECONDS) as response:
            answer = json.load(response)
    except urllib.error.HTTPError as error:
        raise CallFailed(f"{model['id']}: status {error.code}") from None
    except (OSError, ValueError, http.client.HTTPException) as error:
        raise CallFailed(f"{model['id']}: {type(error).__name__}") from None
    match answer:
        case {"usage": {"prompt_tokens": int(sent), "completion_tokens": int(got)}}:
            cost = (sent * price["input"] + got * price["output"]) / 1e6
        case _:
            raise NoCost(f"{model['id']}: a reply without its token counts")
    match answer:
        case {"choices": [{"message": {"content": str(said)}}, *_]}:
            return said, cost
        case _:
            return "", cost
