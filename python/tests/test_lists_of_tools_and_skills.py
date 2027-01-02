"""The program of experiments/2027-01-02-lists-of-tools-and-skills, with made-up tools and hosts."""

import json
import sys
import threading
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from datetime import UTC, datetime
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

import pytest

FOLDER = Path(__file__).parents[2] / "experiments" / "2027-01-02-lists-of-tools-and-skills"
sys.path.insert(0, str(FOLDER))

import catalogue  # noqa: E402
import counts  # noqa: E402
import hosts  # noqa: E402
import made_up_project  # noqa: E402
import measure  # noqa: E402
import sessions  # noqa: E402
import skill_lists  # noqa: E402
import skill_sessions  # noqa: E402
import tool_sessions  # noqa: E402

KEY = "made-up-key-1"
SATURDAY = datetime(2027, 1, 2, 12, tzinfo=UTC)
CHAT = {
    "id": "made-up",
    "format": "chat",
    "key_name": "KEY",
    "input_usd": 1.0,
    "cache_write_usd": 1.0,
    "cached_usd": 0.1,
    "output_usd": 10.0,
    "most_output_tokens": 1000,
}
CLAUDE = CHAT | {"format": "messages", "effort": "medium", "cache_write_usd": 2.0}

type Json = dict[str, Any]


def tool(name: str, description: str = "", required: tuple[str, ...] = ()) -> catalogue.Tool:
    schema = {"type": "object", "properties": {}, "required": list(required)}
    return catalogue.Tool(name, name.split("__")[0], description, schema)


TOOLS = [
    tool("linear__get_issue", "Get one issue. With its comments.", ("id",)),
    tool("linear__delete_issue", "Delete an issue."),
    tool("slack__send_message", "Send a message to a channel"),
]


@contextmanager
def host(answer: Callable[[Json], tuple[int, Any]]) -> Iterator[tuple[str, list[Json]]]:
    """A host on this machine that gives each request the status and the body of `answer`."""
    asked: list[Json] = []

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, format: str, *args: Any) -> None:
            """Print nothing."""

        def do_POST(self) -> None:
            body = json.loads(self.rfile.read(int(self.headers["content-length"])))
            asked.append(
                body | {"headers": {name.lower(): value for name, value in self.headers.items()}}
            )
            status, given = answer(body)
            self.send_response(status)
            self.end_headers()
            self.wfile.write(given if isinstance(given, bytes) else json.dumps(given).encode())

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, args=(0.01,))
    thread.start()
    try:
        yield f"http://127.0.0.1:{server.server_port}", asked
    finally:
        server.shutdown()
        thread.join()
        server.server_close()


def chat_reply(*calls: tuple[str, Any], stop: str = "stop", cached: int = 0) -> Json:
    message: Json = {"role": "assistant", "content": "Done.", "reasoning_content": "Look."}
    if calls:
        message["tool_calls"] = [
            {
                "id": f"call-{at}",
                "type": "function",
                "function": {"name": name, "arguments": json.dumps(given)},
            }
            for at, (name, given) in enumerate(calls)
        ]
    usage = {
        "prompt_tokens": 1000,
        "completion_tokens": 100,
        "prompt_tokens_details": {"cached_tokens": cached},
    }
    return {"choices": [{"message": message, "finish_reason": stop}], "usage": usage}


def start_with(watch: Callable[[hosts.Call], Any], accepted: list[str]) -> sessions.Start:
    return sessions.Start("system", [], "request", watch, accepted)


def scripted(*replies: Json) -> Callable[[Any], hosts.Reply]:
    """Gives the replies one after the other, and then repeats the last."""
    left = list(replies)
    return lambda talk: talk.take(left.pop(0) if len(left) > 1 else left[0])


# The lists and the search.


def test_a_list_has_the_names_the_lines_or_only_the_servers() -> None:
    lines = catalogue.list_text("lines", TOOLS)
    assert "linear:\n- linear__get_issue: Get one issue.\n- linear__delete_issue: Delete" in lines
    names = catalogue.list_text("names", TOOLS)
    assert "linear: linear__get_issue, linear__delete_issue\nslack: slack__send_message" in names
    assert "Delete an issue" not in names
    servers = catalogue.list_text("servers", TOOLS)
    assert "linear: 2 tools\nslack: 1 tools" in servers
    assert "linear__" not in servers
    assert all("give this session 3 more tools" in text for text in (lines, names, servers))


def test_a_line_holds_at_most_120_characters_of_the_first_sentence() -> None:
    assert tool("a__b", "x" * 200).line == "a__b: " + "x" * 120
    assert tool("a__b", "See v1.2 of it. Then more.").line == "a__b: See v1.2 of it."


def test_exact_names_come_before_a_server_and_a_server_before_the_search() -> None:
    both = catalogue.find(TOOLS, "slack__send_message, linear__get_issue")
    assert [json.loads(line)["name"] for line in both.splitlines()] == [
        "slack__send_message",
        "linear__get_issue",
    ]
    assert catalogue.find(TOOLS, " Linear ").splitlines() == [
        "linear has these tools:",
        "- linear__get_issue: Get one issue.",
        "- linear__delete_issue: Delete an issue.",
    ]
    first = catalogue.find(TOOLS, "deleting issues").splitlines()[0]
    assert json.loads(first)["name"] == "linear__delete_issue"
    assert catalogue.find(TOOLS, "weather") == "No tool fits these words."


def test_a_search_gives_at_most_five_tools() -> None:
    many = [tool(f"a__send_{at}", "Send it") for at in range(9)]
    assert len(catalogue.find(many, "send").splitlines()) == 5


def test_the_catalogue_keeps_each_group_and_holds_every_tool_once() -> None:
    def row(package: str, name: str) -> Json:
        return {"package": package, "tool_name": name, "tool_description": None, "input_schema": ""}

    rows = [row("one", "a"), row("two", "b"), row("three", "c"), row("unused", "d")]
    servers = {"groups": {"x": {"first": "one"}, "y": {"second": "two"}}, "others": {"z": "three"}}
    made = catalogue.catalogue_from(rows, servers)
    assert [it.name for it in made.about_20("x")] == ["first__a"]
    assert [it.name for it in made.about_200()] == ["first__a", "second__b"]
    assert sorted(it.name for it in made.about_1000()) == ["first__a", "second__b", "z__c"]


def test_a_catalogue_other_than_the_pinned_one_is_refused(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setitem(sys.modules, "pyarrow", type(sys)("pyarrow"))
    monkeypatch.setitem(sys.modules, "pyarrow.parquet", type(sys)("pyarrow.parquet"))
    (tmp_path / "tools.parquet").write_bytes(b"something else")
    with pytest.raises(ValueError, match="not the catalogue"):
        catalogue.read_catalogue(tmp_path / "tools.parquet")


# The lists of skills.

REQUESTS = skill_lists.read_requests()


def test_every_accepted_skill_is_installed_at_every_size() -> None:
    for request in REQUESTS:
        few, more, every = (
            {skill["name"] for skill in skill_lists.installed(request, size)}
            for size in (20, 100, 300)
        )
        assert (len(few), len(more), len(every)) == (20, 100, 300)
        assert set(request.get("accepted", [])) <= few < more < every


def test_every_list_of_skills_names_each_one_and_keeps_to_its_room() -> None:
    for way in skill_lists.WAYS:
        room = 40 * 1024 if way == "longer-list" else 16 * 1024
        for size in (20, 100, 300):
            text = skill_lists.block(way, size, REQUESTS[0])
            inner = [line for line in text.splitlines(keepends=True) if line.startswith("- ")]
            used = sum(len(line.encode()) for line in inner)
            assert len(inner) == size
            # With 300 the whole room is used, but for what the next character of each would take.
            assert used <= room and (size < 300 or used > room - 1500)


def test_only_one_way_gives_a_hint() -> None:
    request = next(it for it in REQUESTS if it["id"] == "own-image")
    assert "- dockerfile-hardening: " in skill_lists.hint("with-hint", request, 300)
    assert {skill_lists.hint(way, request, 300) for way in skill_lists.WAYS[:3]} == {""}


@pytest.mark.parametrize(
    ("command", "names"),
    [
        ("cat $HALTER_SKILLS/trl/SKILL.md", ["trl"]),
        ("cd $HALTER_SKILLS/trl && cat SKILL.md", ["trl"]),
        ("cat $HALTER_SKILLS/{trl,grpo}/SKILL.md", ["trl", "grpo"]),
        ("cat trl.py", []),
        ("ls $HALTER_SKILLS", []),
        ("grep -ril pdf $HALTER_SKILLS", []),
    ],
)
def test_a_skill_counts_as_opened_when_a_command_names_its_file(
    command: str, names: list[str]
) -> None:
    assert skill_lists.opened(command) == names


# The stand-ins for Halter's own tools.


@pytest.mark.parametrize(
    ("command", "answer"),
    [
        ("ls -la", "exit code 0\na.py\ndocs/b.md"),
        ("cat a.py", "exit code 0\nx = 1\n"),
        ("cd docs && head b.md", f"exit code 0\n{made_up_project.LEFT_OUT}"),
        ("cat c.py", "exit code 1\nNo such file or directory"),
        ("KEY=1 gh pr list", "exit code 127\nbash: gh: command not found"),
        ("python -m pytest", "exit code 0\n1 passed in 0.02s"),
        ("ls $HALTER_SKILLS", "exit code 0\npdf"),
        ("cat 'a.py", "exit code 0\nx = 1\n"),
    ],
)
def test_the_stand_in_shell_shows_only_the_made_up_files(command: str, answer: str) -> None:
    files = {"a.py": "x = 1\n", "docs/b.md": None}
    assert made_up_project.run(command, files, ["pdf"]) == answer


def test_an_edit_says_whether_the_old_text_is_there() -> None:
    files = {"a.py": "x = 1\n", "b.py": None}

    def edit(path: str, old: str) -> str:
        return made_up_project.edit({"path": path, "old_text": old}, files)

    assert edit("a.py", "x = 1") == "a.py was changed"
    assert edit("a.py", "y") == "old_text is not in a.py"
    assert edit("b.py", "anything") == "b.py was changed"
    assert edit("new.py", "") == "new.py was created"


# What counts as a pick.


def seen(name: str, given: Any, listed: bool = True) -> tuple[Any, list[str]]:
    invented: list[str] = []
    call = hosts.Call("1", name, given)
    return tool_sessions.watch(call, TOOLS, listed, invented), invented


def test_a_tool_is_picked_through_call_tool_and_by_its_own_name() -> None:
    through = {"name": "linear__get_issue", "input": {"id": "ENG-1"}}
    assert seen("call_tool", through)[0] == sessions.Pick(("linear__get_issue",))
    assert seen("linear__get_issue", {"id": "ENG-1"})[0] == sessions.Pick(("linear__get_issue",))
    without = seen("call_tool", {"name": "linear__get_issue", "input": {}})[0]
    assert without == sessions.Pick(("linear__get_issue",), ("id",))


def test_finding_a_tool_or_using_the_shell_picks_nothing() -> None:
    assert "linear has these tools" in seen("find_tools", {"query": "linear"})[0]
    assert seen("shell", {"command": "cat README.md"})[0].startswith("exit code 0\n# Storefront")
    assert seen("edit", {"path": "x", "old_text": ""})[0] == "x was created"


def test_a_name_that_no_tool_has_is_noted_and_gets_the_closest_names() -> None:
    answer, invented = seen("call_tool", {"name": "linear__fetch_issue", "input": {}})
    assert invented == ["linear__fetch_issue"]
    assert "linear__get_issue" in answer
    # With every definition loaded there is no find_tools.
    assert seen("find_tools", {"query": "linear"}, listed=False)[1] == ["find_tools"]
    assert seen("call_tool", None)[1] == [""]


def test_a_skill_is_picked_when_a_command_reads_it() -> None:
    def watch(command: str) -> Any:
        call = hosts.Call("1", "shell", {"command": command})
        return skill_sessions.watch(call, {"a.csv": None}, ["trl", "grpo"])

    assert watch("cat $HALTER_SKILLS/trl/SKILL.md") == sessions.Pick(("trl",))
    assert watch("ls") == "exit code 0\na.csv"
    assert watch("ls $HALTER_SKILLS") == "exit code 0\ntrl\ngrpo"
    # One that is not installed for this request.
    assert isinstance(watch("cat $HALTER_SKILLS/csv-data-analysis/SKILL.md"), str)


# A session.


def test_a_session_ends_at_its_first_pick() -> None:
    start = start_with(lambda call: seen(call.name, call.input)[0], ["linear__get_issue"])
    ask = scripted(
        chat_reply(("find_tools", {"query": "linear__get_issue"})),
        chat_reply(("call_tool", {"name": "linear__get_issue", "input": {}})),
    )
    record = sessions.run(start, CHAT, ask)
    assert record is not None
    assert (record["outcome"], record["pick"]) == ("right", ["linear__get_issue"])
    assert record["missing"] == ["id"]
    assert len(record["steps"]) == 2


@pytest.mark.parametrize(
    ("accepted", "reply", "outcome", "replies"),
    [
        (["linear__get_issue"], chat_reply(("slack__send_message", {})), "wrong", 1),
        ([], chat_reply(("slack__send_message", {})), "wrong", 1),
        (["linear__get_issue"], chat_reply(), "none", 1),
        ([], chat_reply(), "right", 1),
        (["linear__get_issue"], chat_reply(("shell", {"command": "ls"})), "none", 6),
        ([], chat_reply(("shell", {"command": "ls"})), "right", 6),
        (["linear__get_issue"], chat_reply(stop="length"), "cut off", 1),
    ],
)
def test_each_end_of_a_session_has_its_outcome(
    accepted: list[str], reply: Json, outcome: str, replies: int
) -> None:
    start = start_with(lambda call: seen(call.name, call.input)[0], accepted)
    record = sessions.run(start, CHAT, scripted(reply))
    assert record is not None
    assert (record["outcome"], len(record["steps"])) == (outcome, replies)


def test_a_host_that_fails_is_told_apart_from_a_wrong_pick() -> None:
    def raising(error: Exception) -> Callable[[Any], hosts.Reply]:
        def ask(talk: Any) -> hosts.Reply:
            raise error

        return ask

    start = start_with(lambda call: "", ["a"])
    refused = sessions.run(start, CHAT, raising(hosts.Refused(400, "too many tools")))
    assert refused is not None
    assert (refused["outcome"], refused["status"]) == ("refused", 400)
    lost = sessions.run(start, CHAT, raising(hosts.Lost("TimeoutError")))
    assert lost is not None
    assert lost["outcome"] == "lost"
    assert sessions.run(start, CHAT, raising(hosts.CapReached())) is None


# The hosts and the cap.


def asked_of(
    url: str, purse: hosts.Purse, model: Json = CHAT, waits: list[float] | None = None
) -> tuple[Any, hosts.Reply]:
    talk = hosts.conversation(model | {"url": url}, "system", [TOOLS[0].definition], "request")
    waited = [] if waits is None else waits
    return talk, hosts.ask(talk, KEY, purse, waited.append)


def test_a_chat_reply_is_priced_and_kept_with_its_thinking(tmp_path: Path) -> None:
    purse = hosts.Purse(tmp_path / "cost", 1.0)
    with host(lambda body: (200, chat_reply(("shell", {"command": "ls"}), cached=400))) as (
        url,
        asked,
    ):
        talk, reply = asked_of(url, purse)
    assert reply.calls == [hosts.Call("call-0", "shell", {"command": "ls"})]
    # 600 new tokens, 400 cached ones and 100 of output.
    assert reply.cost_usd == pytest.approx((600 + 40 + 1000) / 1e6)
    assert purse.spent_usd == pytest.approx(reply.cost_usd)
    assert talk.messages[-1]["reasoning_content"] == "Look."
    assert asked[0]["headers"]["authorization"] == f"Bearer {KEY}"
    assert asked[0]["tools"][0]["function"]["name"] == "linear__get_issue"
    talk.answer({"call-0": "a.py"})
    assert talk.messages[-1] == {"role": "tool", "tool_call_id": "call-0", "content": "a.py"}


def test_a_claude_reply_is_priced_and_kept_whole(tmp_path: Path) -> None:
    content = [
        {"type": "thinking", "thinking": "", "signature": "s"},
        {"type": "text", "text": "Look."},
        {"type": "tool_use", "id": "t1", "name": "shell", "input": {"command": "ls"}},
    ]
    usage = {
        "input_tokens": 10,
        "cache_creation_input_tokens": 20,
        "cache_read_input_tokens": 30,
        "output_tokens": 40,
    }
    answer = {"content": content, "stop_reason": "tool_use", "usage": usage}
    purse = hosts.Purse(tmp_path / "cost", 1.0)
    with host(lambda body: (200, answer)) as (url, asked):
        talk, reply = asked_of(url, purse, CLAUDE)
    assert reply.calls == [hosts.Call("t1", "shell", {"command": "ls"})]
    assert reply.cost_usd == pytest.approx((10 + 40 + 3 + 400) / 1e6)
    assert talk.messages[-1] == {"role": "assistant", "content": content}
    assert asked[0]["system"][0]["cache_control"] == {"type": "ephemeral"}
    assert asked[0]["headers"]["x-api-key"] == KEY
    talk.answer({"t1": "a.py"})
    assert talk.messages[-1]["content"][0]["tool_use_id"] == "t1"


def test_arguments_that_are_no_object_are_kept_as_none() -> None:
    talk = hosts.Chat(CHAT, "system", [], "request")
    reply = chat_reply(("shell", ["ls"]))
    broken = chat_reply(("shell", {}))
    broken["choices"][0]["message"]["tool_calls"][0]["function"]["arguments"] = '{"command'
    assert talk.take(reply).calls[0].input is None
    assert talk.take(broken).calls[0].input is None


def test_a_busy_host_is_asked_again_and_costs_nothing(tmp_path: Path) -> None:
    statuses = [429, 503, 200]
    purse = hosts.Purse(tmp_path / "cost", 1.0)
    waits: list[float] = []
    with host(lambda body: (statuses.pop(0), chat_reply())) as (url, _):
        _, reply = asked_of(url, purse, waits=waits)
    assert waits == [5, 20]
    assert purse.spent_usd == pytest.approx(reply.cost_usd)


def test_a_refusal_is_not_repeated_and_hides_the_key(tmp_path: Path) -> None:
    purse = hosts.Purse(tmp_path / "cost", 1.0)
    with host(lambda body: (400, f"bad key {KEY}".encode())) as (url, asked):
        with pytest.raises(hosts.Refused, match=r"status 400: bad key \[key\]") as refused:
            asked_of(url, purse)
    assert refused.value.status == 400
    assert len(asked) == 1
    assert purse.spent_usd == 0


def test_a_reply_that_cannot_be_read_counts_at_its_highest_price(tmp_path: Path) -> None:
    replies = [{"choices": [{"message": {"content": "x"}}]}, chat_reply()]
    purse = hosts.Purse(tmp_path / "cost", 1.0)
    with host(lambda body: (200, replies.pop(0))) as (url, _):
        talk, reply = asked_of(url, purse)
    # The first reply has no usage, so its 1,000 tokens of output may all have been paid for.
    assert purse.spent_usd > 1000 * 10 / 1e6 + reply.cost_usd
    assert [it["role"] for it in talk.messages] == ["system", "user", "assistant"]


def test_a_host_that_stays_away_loses_the_session(tmp_path: Path) -> None:
    waits: list[float] = []
    with host(lambda body: (500, b"")) as (url, asked), pytest.raises(hosts.Lost):
        asked_of(url, hosts.Purse(tmp_path / "cost", 1.0), waits=waits)
    assert waits == [5, 20, 60]
    assert len(asked) == 4


def test_a_call_that_could_pass_the_cap_is_never_made(tmp_path: Path) -> None:
    with host(lambda body: (200, chat_reply())) as (url, asked), pytest.raises(hosts.CapReached):
        asked_of(url, hosts.Purse(tmp_path / "cost", 0.01))
    assert asked == []


def test_a_purse_remembers_a_call_that_never_ended(tmp_path: Path) -> None:
    purse = hosts.Purse(tmp_path / "cost", 1.0)
    purse.settle(purse.set_aside(0.5), 0.1)
    purse.set_aside(0.3)
    again = hosts.Purse(tmp_path / "cost", 1.0)
    assert again.spent_usd == pytest.approx(0.4)
    with pytest.raises(hosts.CapReached):
        again.set_aside(0.61)
    again.set_aside(0.6)


def test_half_a_line_of_a_killed_run_is_dropped(tmp_path: Path) -> None:
    path = tmp_path / "cost"
    purse = hosts.Purse(path, 1.0)
    purse.settle(purse.set_aside(0.5), 0.1)
    with path.open("a") as out:
        out.write('{"call": "2", "us')
    again = hosts.Purse(path, 1.0)
    assert again.spent_usd == pytest.approx(0.1)
    again.set_aside(0.3)
    assert hosts.Purse(path, 1.0).spent_usd == pytest.approx(0.4)


# The counts.


def line(request: str, outcome: str, needs: bool = True, **more: Any) -> Json:
    return {
        "model": "qwen",
        "way": "a",
        "request": request,
        "kind": "one",
        "needs": needs,
        "outcome": outcome,
        "pick": None,
        "invented": [],
        "steps": [],
    } | more


def test_lost_and_refused_sessions_are_in_no_rate() -> None:
    lines = [line("1", "right"), line("1", "none"), line("2", "lost"), line("3", "refused")]
    assert counts.rates(lines) == {"1": 0.5}
    counted = counts.counts_of([*lines, line("4", "wrong", needs=False)])
    assert counted["right_percent"] == 50.0
    assert counted["unneeded_pick_percent"] == 100.0
    assert counted["outcomes"] == {"right": 1, "none": 1, "lost": 1, "refused": 1, "wrong": 1}


def test_a_gap_pairs_the_requests_that_both_lists_have() -> None:
    one = {str(at): 1.0 for at in range(50)} | {"only here": 0.0}
    other = {str(at): float(at % 2) for at in range(50)}
    apart = counts.gap(one, other)
    assert apart is not None
    assert (apart["points"], apart["requests"]) == (50.0, 50)
    assert 35 < apart["low_95"] <= apart["low"] < 50 < apart["high"] < 65
    assert counts.gap(one, {}) is None


def tools_table(**low: float) -> Json:
    """A table of both open models whose gaps have these lower ends, and no unneeded pick."""
    pairs = {
        "servers": "servers-1000 minus lines-1000",
        "names": "names-1000 minus lines-1000",
        "lines": "lines-1000 minus full-20",
        "names_all": "names-1000 minus full-20",
        "few": "lines-200 minus full-20",
        "in_full": "full-200 minus lines-200",
    }
    gaps = {pairs[name]: {"points": 0.0, "low": value} for name, value in low.items()}
    ways = {way: {"unneeded_pick_percent": 2.8} for way in tool_sessions.WAYS}
    return {model: {"ways": ways, "gaps": gaps} for model in tool_sessions.OPEN_MODELS}


def test_the_shortest_list_that_is_no_worse_is_held_against_20_tools() -> None:
    low = {"servers": -30.0, "names": -9.9, "lines": -5.0, "names_all": -10.0, "few": -2.0}
    told = tool_sessions.verdict(tools_table(**low, in_full=0.5))["qwen"]
    assert told == {
        "shortest_list": "names-1000",
        "holds_at_1000": False,
        "holds_at_200": True,
        "rarely_unneeded": True,
        "in_full_is_better_at_200": True,
    }
    told = tool_sessions.verdict(tools_table(**(low | {"names": -10.0}), in_full=-0.5))["qwen"]
    assert (told["shortest_list"], told["holds_at_1000"]) == ("lines-1000", True)
    assert told["in_full_is_better_at_200"] is False


def skill_lines(**right: int) -> list[Json]:
    """20 requests for each list on both open models, of which `right` were right."""
    return [
        line(str(at), "right" if at < count else "none", model=model, way=f"{way}-300")
        for model in skill_sessions.OPEN_MODELS
        for way, count in ((name.replace("_", "-"), count) for name, count in right.items())
        for at in range(20)
    ]


def test_a_list_of_skills_takes_over_only_when_five_points_better() -> None:
    def chosen(shortened: int, longer: int, hint: int) -> str:
        return skill_sessions.chosen_way(
            skill_lines(all_shortened=shortened, longer_list=longer, with_hint=hint)
        )

    assert chosen(10, 10, 10) == "all-shortened"
    assert chosen(10, 11, 11) == "longer-list"
    assert chosen(10, 11, 12) == "with-hint"
    assert skill_sessions.chosen_way([]) == "all-shortened"


def test_the_marks_for_skills_are_those_of_the_plan() -> None:
    def told(today: tuple[float, float], few: float, unneeded: float) -> Json:
        gaps = {
            "longer-list-300 minus some-in-full-300": {"points": today[0], "low_95": today[1]},
            "longer-list-300 minus longer-list-20": {"low": few},
        }
        ways = {"longer-list-300": {"unneeded_pick_percent": unneeded}}
        table = {model: {"ways": ways, "gaps": gaps} for model in skill_sessions.OPEN_MODELS}
        return skill_sessions.verdict(table, "longer-list")["deepseek"]

    assert list(told((10, 0.1), -9.9, 5).values()) == [True, True, True]
    assert list(told((9.9, 0.1), -10, 5.1).values()) == [False, False, False]
    assert told((20, 0), 0, 0)["better_than_today"] is False


# The inputs and the run.


def small_catalogue() -> catalogue.Catalogue:
    """A catalogue with one tool for each accepted one of the requests."""
    requests = tool_sessions.ToolPart(catalogue.Catalogue({}, [])).requests.values()
    groups: dict[str, dict[str, catalogue.Tool]] = {}
    for request in requests:
        own = groups.setdefault(request["group"], {})
        own |= {name: tool(name, "Does it.") for name in request.get("accepted", [])}
    return catalogue.Catalogue(
        {name: list(own.values()) for name, own in groups.items()}, [tool("other__tool")]
    )


def test_the_requests_are_those_of_the_plan() -> None:
    tools = tool_sessions.ToolPart(small_catalogue())
    kinds = [measure.kind_of(request) for request in tools.requests.values()]
    assert {kind: kinds.count(kind) for kind in kinds} == {
        "one, named": 30,
        "one, not named": 30,
        "several, named": 9,
        "several, not named": 9,
        "none": 18,
    }
    assert len({request["text"] for request in tools.requests.values()}) == 96
    skills = skill_sessions.SkillPart(small_catalogue())
    assert (len(tools.compared()), len(skills.compared())) == (2592, 1920)
    assert len(skills.frontier("longer-list")) == 160
    assert len(skills.fewer("longer-list", 20)) == 384
    names = {skill["name"] for skill in skill_lists.SKILLS}
    assert all(names.issuperset(it.get("accepted", [])) for it in skills.requests.values())


def test_every_way_gives_the_model_what_it_says() -> None:
    made = small_catalogue()
    tools, skills = tool_sessions.ToolPart(made), skill_sessions.SkillPart(made)
    starts = {it.way: (it, tools.start(it, "with-hint")) for it in tools.first()}
    own = ["shell", "edit"]
    for way, (_, start) in starts.items():
        offered = [it["name"] for it in start.tools]
        if way.startswith("full"):
            assert "<mcp_tools>" not in start.system
            size = len(made.about_200()) if way == "full-200" else 0
            assert (
                offered[:2] == own and len(offered) > 3 and (not size or len(offered) == size + 2)
            )
        else:
            assert offered == [*own, "find_tools", "call_tool"]
            assert "<mcp_tools>" in start.system
        assert ("other__tool" in start.system) == (
            way in {"lines-1000", "names-1000", "with-skills"}
        )
        assert ("<skills>" in start.system) == (way == "with-skills")
    for it in skills.first("with-hint"):
        start = skills.start(it, "with-hint")
        assert ("<mcp_tools>" in start.system) == (it.way == "with-tools")
        hinted = it.way == "with-tools" or it.way.startswith("with-hint")
        assert hinted or "<skills_that_may_fit>" not in start.text
        assert "<skills>" in start.system


MODELS = {"qwen": CHAT, "deepseek": CHAT, "sonnet": CLAUDE}


def made_run(folder: Path, url: str, now: datetime = SATURDAY) -> measure.Run:
    made = small_catalogue()
    return measure.Run(
        folder,
        {name: model | {"url": f"{url}/{name}"} for name, model in MODELS.items()},
        {"KEY": KEY},
        {"tools": tool_sessions.ToolPart(made), "skills": skill_sessions.SkillPart(made)},
        now=lambda: now,
        wait=lambda seconds: None,
        say=lambda text: None,
    )


def some(it: measure.Run) -> list[sessions.Session]:
    tools = it.parts["tools"]
    assert isinstance(tools, tool_sessions.ToolPart)
    return [session for session in tools.first() if session.model == "qwen"]


def test_a_run_goes_on_where_it_stopped(tmp_path: Path) -> None:
    with host(lambda body: (200, chat_reply())) as (url, asked):
        it = made_run(tmp_path, url)
        assert it.go(some(it)[:4])
        again = made_run(tmp_path, url)
        assert again.go(some(again)[:6])
    assert len(asked) == 6
    assert len((tmp_path / "answers.jsonl").read_text().splitlines()) == 6
    assert again.purses["tools"].spent_usd == pytest.approx(6 * 2000 / 1e6)
    assert KEY not in "".join(path.read_text() for path in tmp_path.iterdir())


def test_a_lost_session_is_asked_once_more_and_its_last_answer_counts(tmp_path: Path) -> None:
    statuses = [500] * 4 + [200]
    with host(lambda body: (statuses.pop(0), chat_reply())) as (url, _):
        it = made_run(tmp_path, url)
        assert it.go(some(it)[:1])
    assert [line["outcome"] for line in it.lines.values()] == ["none"]
    assert [line["outcome"] for line in made_run(tmp_path, url).lines.values()] == ["none"]


def test_a_list_that_a_host_refuses_is_not_sent_again(tmp_path: Path) -> None:
    with host(lambda body: (400, b"too many tools")) as (url, asked):
        it = made_run(tmp_path, url)
        full = [
            session
            for session in it.parts["tools"].compared()
            if (session.model, session.way) == ("qwen", "full-200")
        ]
        it.go([full[0]])
        it.go(full[1:9])
    assert len(asked) == 1
    assert it.stopped == ""


def test_nothing_starts_in_the_peak_hours_or_without_access(tmp_path: Path) -> None:
    with host(lambda body: (401, b"no")) as (url, asked):
        monday = made_run(tmp_path / "a", url, datetime(2027, 1, 4, 2, tzinfo=UTC))
        assert not monday.go(some(monday)[:3])
        assert asked == []
        refused = made_run(tmp_path / "b", url)
        assert not refused.go(some(refused)[:1])
        assert "no access" in refused.stopped
        assert refused.lines == {}


@pytest.mark.parametrize(
    ("day", "hour", "peak"),
    [(4, 1, True), (4, 4, False), (8, 9, True), (8, 10, False), (9, 2, False)],
)
def test_peak_hours_are_on_weekdays_only(day: int, hour: int, peak: bool) -> None:
    assert measure.is_peak(datetime(2027, 1, day, hour, tzinfo=UTC)) is peak


def test_the_first_run_says_what_keeps_the_full_one_from_starting(tmp_path: Path) -> None:
    def never_picks(body: Json) -> tuple[int, Any]:
        if "system" in body:
            usage = {"input_tokens": 1, "output_tokens": 1}
            return 200, {"content": [], "stop_reason": "end_turn", "usage": usage}
        return 200, chat_reply()

    said: list[str] = []
    with host(never_picks) as (url, _):
        it = made_run(tmp_path, url)
        it.say = said.append
        assert measure.first(it) == 1
    assert "Problem: qwen never picked a tool or a skill" in said
    assert said[-1] == "The full run can NOT start yet."
    # Each answer cost 0.2 cents, and 2,592 and 192 sessions about tools are planned.
    tools = [text for text in said if text.startswith("tools: ")][0]
    assert "cap $13" in tools
    packed = measure.pack(it)
    assert packed.name == "results-lists-of-tools-and-skills.tar.gz"
    assert json.loads((tmp_path / "results.json").read_text())["steps_left_out"] == []


def test_one_part_at_its_cap_leaves_the_other_running(tmp_path: Path) -> None:
    with host(lambda body: (200, chat_reply())) as (url, _):
        it = made_run(tmp_path, url)
        it.purses["tools"].settle(it.purses["tools"].set_aside(0.1), 12.999)
        skills = [session for session in it.parts["skills"].compared() if session.model == "qwen"]
        assert not it.go([*some(it)[:2], *skills[:2]])
        assert it.go(skills[:3])
    assert it.at_cap == {"tools"}
    assert it.stopped == ""
    assert [line["part"] for line in it.lines.values()] == ["skills"] * 3


def test_the_full_run_starts_only_after_a_first_one_without_a_problem(tmp_path: Path) -> None:
    with host(lambda body: (400, b"no")) as (url, _):
        it = made_run(tmp_path, url)
        assert measure.full(it) == 1
    assert len(it.lines) == len(measure.first_sessions(it))


def test_a_step_that_would_pass_its_cap_is_left_out_whole(tmp_path: Path) -> None:
    with host(lambda body: (200, chat_reply())) as (url, asked):
        it = made_run(tmp_path, url)
        skills = it.parts["skills"]
        assert isinstance(skills, skill_sessions.SkillPart)
        only = skills.fewer("all-shortened", 100)
        assert it.go(only[:1])
        it.purses["skills"].settle(it.purses["skills"].set_aside(0.1), 7.7)
        before = len(asked)
        steps = [lambda: only]
        original = measure.steps
        measure.steps = lambda run: steps
        try:
            assert measure.full(it) == 0
        finally:
            measure.steps = original
    assert it.left_out == [1]
    assert len(asked) == before
