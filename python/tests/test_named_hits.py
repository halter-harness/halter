"""Tests for naming the search hits in a conversation on its way to a model."""

import json
from pathlib import Path
from typing import Any

import pytest

from halter_harness import named_hits
from halter_harness.named_hits import HitNamer, with_named_hits

CART = "class Cart:\n    def add(self, item):\n        self.items.append(item)\n\nLIMIT = 4\n"
HIT = "        self.items.append(item)"
NAMED_HIT = f"[in Cart.add]{HIT}"


@pytest.fixture
def namer(tmp_path: Path) -> HitNamer:
    """Names hits in a made-up project whose copy lies elsewhere."""
    lib = tmp_path / "project" / "lib"
    lib.mkdir(parents=True)
    (lib / "cart.py").write_text(CART)
    (lib / "other.py").write_text("def other():\n    pass\n" + HIT + "\n")
    (tmp_path / "work").mkdir()
    (tmp_path / "secret.py").write_text(CART)
    return HitNamer(tmp_path / "project", tmp_path / "work")


@pytest.mark.parametrize("command", ["grep -rn append lib", "rg -n append | head", ""])
def test_a_hit_with_its_path_gets_the_name_after_the_number(namer: HitNamer, command: str) -> None:
    assert namer.name(command, f"lib/cart.py:3:{HIT}\n") == (f"lib/cart.py:3:{NAMED_HIT}\n", 1)


def test_a_path_may_start_with_a_dot_or_be_the_full_one(namer: HitNamer, tmp_path: Path) -> None:
    for path in ("./lib/cart.py", f"{tmp_path}/work/lib/cart.py"):
        assert namer.name("grep", f"{path}:3:{HIT}") == (f"{path}:3:{NAMED_HIT}", 1)


@pytest.mark.parametrize("folder", ["lib", "./lib", "'lib'"])
def test_a_path_counts_from_the_folder_that_the_command_goes_to(
    namer: HitNamer, folder: str
) -> None:
    command = f"cd {folder} && grep -rn append ."
    assert namer.name(command, f"./cart.py:3:{HIT}") == (f"./cart.py:3:{NAMED_HIT}", 1)
    assert namer.name("grep -rn append .", f"./cart.py:3:{HIT}")[1] == 0


@pytest.mark.parametrize(
    "command",
    [
        "grep -n append lib/cart.py",
        "grep -n 'a # b' lib/cart.py",
        "cd lib; grep -n append cart.py|head",
        "grep -n it's lib/cart.py",
    ],
)
def test_a_hit_without_a_path_is_looked_up_in_the_file_that_the_command_names(
    namer: HitNamer, command: str
) -> None:
    assert namer.name(command, f"1:class Cart:\n3:{HIT}") == (
        f"1:[in Cart]class Cart:\n3:{NAMED_HIT}",
        2,
    )


@pytest.mark.parametrize(
    ("command", "output"),
    [
        ("grep -n append lib", f"3:{HIT}"),
        # Both files hold that text on line 3, in functions of different names.
        ("cat lib/cart.py; grep -n append lib/other.py", f"3:{HIT}"),
        ("cat lib; grep -n append cart.py", f"3:{HIT}"),
        ("ls lib; grep -n append cart.py", f"3:{HIT}"),
        ("grep -n append lib/cart.py", "3:another text"),
        ("grep -n append lib/cart.py", "99:class Cart:"),
        ("grep -n append lib/cart.py", "0:LIMIT = 4"),
        ("grep -n '' lib/cart.py", "4:"),
        ("grep", "lib/cart.py:5:LIMIT = 4"),
        ("grep", "lib/gone.py:3:text"),
        ("grep -n append lib/cart.py", "9" * 5000 + ":text"),
        ("grep", f"lib/cart.py:{'9' * 5000}:text"),
        ("grep", f"../secret.py:3:{HIT}"),
        ("grep", f"/etc/passwd:3:{HIT}"),
        ("echo " + "x" * 5000, "3:text"),
    ],
)
def test_what_is_no_sure_hit_stays_as_it_was(namer: HitNamer, command: str, output: str) -> None:
    assert namer.name(command, output) == (output, 0)


def test_a_hit_that_was_cut_short_is_still_named(tmp_path: Path) -> None:
    long = "    return " + "x" * 200
    (tmp_path / "a.py").write_text(f"def long():\n{long}")
    namer = HitNamer(tmp_path, tmp_path)
    assert namer.name("grep", f"a.py:0:{long}")[1] == 0
    assert namer.name("grep", f"a.py:2:{long[:100]} [cut]")[1] == 1


def test_a_path_with_an_unusual_sign_is_found_in_a_command(tmp_path: Path) -> None:
    (tmp_path / "@shop").mkdir()
    (tmp_path / "@shop" / "cart.py").write_text(CART)
    namer = HitNamer(tmp_path, tmp_path)
    assert namer.name("grep -n append @shop/cart.py", f"3:{HIT}")[1] == 1


def test_a_file_too_large_to_read_gets_no_names(
    namer: HitNamer, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(named_hits, "_LARGEST_BYTES", len(CART) - 1)
    assert namer.name("grep", f"lib/cart.py:3:{HIT}")[1] == 0


def chat(arguments: str, output: str) -> dict[str, Any]:
    """A request in the chat completions format with one call and its result."""
    function = {"name": "shell", "arguments": arguments}
    return {
        "model": "made-up",
        "messages": [
            {"role": "system", "content": "You are a test."},
            {"role": "assistant", "tool_calls": [{"id": "one", "function": function}]},
            {"role": "tool", "tool_call_id": "one", "content": output},
        ],
    }


def test_a_chat_request_has_its_results_named_and_nothing_else_changed(namer: HitNamer) -> None:
    asked = chat('{"command": "grep -n append lib/cart.py"}', f"3:{HIT}")
    body, count = with_named_hits(json.dumps(asked).encode(), namer)
    asked["messages"][2]["content"] = f"3:{NAMED_HIT}"
    assert (json.loads(body), count) == (asked, 1)


@pytest.mark.parametrize("as_parts", [False, True])
def test_a_messages_request_has_its_results_named(namer: HitNamer, as_parts: bool) -> None:
    def request(text: str) -> dict[str, Any]:
        content = [{"type": "text", "text": text}, {"type": "image"}] if as_parts else text
        call = {"type": "tool_use", "id": "one", "input": {"command": "grep -n a lib/cart.py"}}
        result = {"type": "tool_result", "tool_use_id": "one", "content": content}
        empty, note = result | {"content": ""}, {"type": "text", "text": "Go on."}
        return {
            "messages": [
                {"role": "user", "content": [{"type": "text", "text": f"3:{HIT}"}]},
                {"role": "assistant", "content": [{"type": "text", "text": "I look."}, call]},
                {"role": "user", "content": [note, empty, result, note]},
            ]
        }

    body, count = with_named_hits(json.dumps(request(f"3:{HIT}")).encode(), namer)
    assert (json.loads(body), count) == (request(f"3:{NAMED_HIT}"), 1)


@pytest.mark.parametrize("arguments", ["", "{not json", "[]", '{"path": "lib/cart.py"}'])
def test_a_call_with_no_command_still_has_hits_with_a_path_named(
    namer: HitNamer, arguments: str
) -> None:
    asked = chat(arguments, f"3:{HIT}\nlib/cart.py:3:{HIT}")
    assert with_named_hits(json.dumps(asked).encode(), namer)[1] == 1


@pytest.mark.parametrize(
    "body", [b"", b"not json", b"[]", b'{"input": "text"}', b'{ "messages": [] }']
)
def test_a_body_with_nothing_to_name_passes_byte_for_byte(namer: HitNamer, body: bytes) -> None:
    assert with_named_hits(body, namer) == (body, 0)
