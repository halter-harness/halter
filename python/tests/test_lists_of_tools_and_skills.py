"""The program of experiments/2027-01-02-lists-of-tools-and-skills, with made-up tools and hosts."""

import json
import re
import socket
import sys
import tarfile
import threading
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from datetime import UTC, datetime
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

import pytest

FOLDER = Path(__file__).parents[2] / "experiments" / "2027-01-02-lists-of-tools-and-skills"
OWN = {path.stem for path in FOLDER.glob("*.py")}

# Other experiments have a `measure.py` too, so these modules are forgotten again once loaded.
with pytest.MonkeyPatch.context() as loading:
    loading.syspath_prepend(FOLDER)
    for name in OWN:
        loading.delitem(sys.modules, name, raising=False)
    import catalogue
    import counts
    import hosts
    import made_up_project
    import measure
    import sessions
    import skill_lists
    import skill_sessions
    import tool_sessions
    import word_search

    for name in OWN:
        sys.modules.pop(name, None)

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


# Has the host below send the bytes of an answer as they are and hang up.
NO_STATUS = 0


class Host(ThreadingHTTPServer):
    """A server that lets every connection of a run wait.

    With the usual room for five it resets some of the 16 that a run opens at once. Such a call is
    made again and stays booked at its highest price, so the cost would differ from run to run.
    """

    request_queue_size = 128


@contextmanager
def host(answer: Callable[[Json], tuple[int, Any]]) -> Iterator[tuple[str, list[Json]]]:
    """A host on this machine that gives each request the status and the body of `answer`."""
    asked: list[Json] = []

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, format: str, *args: Any) -> None:
            """Print nothing."""

        def do_GET(self) -> None:
            self._send(*answer({}))

        def do_POST(self) -> None:
            body = json.loads(self.rfile.read(int(self.headers["content-length"])))
            asked.append(
                body | {"headers": {name.lower(): value for name, value in self.headers.items()}}
            )
            self._send(*answer(body))

        def _send(self, status: int, given: Any) -> None:
            if status == NO_STATUS:
                self.wfile.write(given)
                return
            self.send_response(status)
            self.end_headers()
            self.wfile.write(given if isinstance(given, bytes) else json.dumps(given).encode())

    server = Host(("127.0.0.1", 0), Handler)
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


def test_conditions_at_the_top_of_a_definition_are_left_out() -> None:
    # Anthropic's API refuses a tool whose schema has one of these there.
    inner = {"anyOf": [{"type": "string"}, {"type": "null"}]}
    schema = {"type": "object", "properties": {"id": inner}, "anyOf": [{"required": ["id"]}]}
    made = catalogue.Tool("a__b", "a", "Get it", schema)
    assert made.definition["input_schema"] == {"type": "object", "properties": {"id": inner}}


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


def test_a_search_puts_the_tool_that_is_most_about_the_words_first() -> None:
    def order(query: str, *tools: catalogue.Tool) -> list[str]:
        return [it.name for it in catalogue.best_five(tools, query)]

    filler = [tool(f"x__other_{at}", "Show a page") for at in range(4)]
    # A rare word says more than a common one.
    assert order("show invoice", *filler, tool("a__b", "An invoice"))[0] == "a__b"
    # The words of a name count twice.
    assert order("invoice", tool("a__b", "Invoice list"), tool("a__invoice", "list"))[0] == (
        "a__invoice"
    )
    # A short description that holds the word is more about it than a long one.
    long = tool("a__long", "Invoice and customer with address, city, country, phone and email")
    assert order("invoice", *filler, long, tool("a__short", "Invoice"))[0] == "a__short"
    # Two of the words beat one of them said again and again.
    often = tool("a__often", "Refund, refund, refund, refund, refund")
    once = tool("a__once", "Refund invoice, by card, later")
    assert order("refund invoice", *filler, often, once)[0] == "a__once"


def test_words_meet_in_every_form() -> None:
    words = word_search.words_of
    assert words("listOpenIssues of the API") == ["list", "open", "issu", "api"]
    assert words("issue, deleting, delete, red, x") == ["issu", "delet", "delet", "red"]
    for one, many in (("repository", "repositories"), ("invoice", "invoices"), ("file", "files")):
        assert words(one) == words(many)


def test_a_search_gives_at_most_five_tools() -> None:
    many = [tool(f"a__send_{at}", "Send it") for at in range(9)]
    assert len(catalogue.find(many, "send").splitlines()) == 5


def test_the_catalogue_keeps_each_group_and_holds_every_tool_once() -> None:
    def row(package: str, name: str) -> Json:
        return {"package": package, "tool_name": name, "tool_description": None, "input_schema": ""}

    bare = catalogue.catalogue_from([row("one", "a")], {"groups": {}, "others": {"z": "one"}})
    assert bare.others == [catalogue.Tool("z__a", "z", "", {"type": "object"})]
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


def test_today_s_list_holds_whole_descriptions_or_none() -> None:
    whole = {f"- {it['name']}: {it['description']}" for it in skill_lists.SKILLS}
    bare = {f"- {it['name']}" for it in skill_lists.SKILLS}
    kept = []
    for request in REQUESTS[:2]:
        lines = skill_lists.block("some-in-full", 300, request).splitlines()
        assert lines[1].startswith(
            "A skill is a folder with instructions for one kind of task. When"
        )
        own = {text for text in lines if text.startswith("- ")}
        assert own <= whole | bare
        kept.append(own & whole)
    # Each request draws its own, and the same ones in every try.
    assert kept[0] != kept[1]
    again = skill_lists.block("some-in-full", 300, REQUESTS[0]).splitlines()
    assert kept[0] == whole & set(again)


def test_which_other_skills_a_request_meets_is_drawn() -> None:
    first = [skill["name"] for skill in skill_lists.SKILLS[:20]]
    drawn = [
        [skill["name"] for skill in skill_lists.installed(it, 20)]
        for it in (REQUESTS[0], REQUESTS[-1])
    ]
    assert drawn[0] != drawn[1]
    assert first not in drawn
    assert drawn[0] == [skill["name"] for skill in skill_lists.installed(REQUESTS[0], 20)]


@pytest.mark.parametrize(
    ("most", "text"),
    [
        (30, "Fill in forms, also scanned"),
        (27, "Fill in forms, also scanned"),
        (26, "Fill in forms, also"),
        (14, "Fill in forms"),
        (7, "Fill in"),
        (6, "Fill"),
        (3, "Fil"),
    ],
)
def test_a_description_is_cut_at_the_end_of_a_word(most: int, text: str) -> None:
    assert skill_lists.shortened("Fill in forms, also scanned", most) == text


def test_every_description_is_cut_to_the_longest_length_that_fits() -> None:
    skills = [{"name": "a", "description": "one two"}, {"name": "b", "description": "six ten"}]
    # "- a: one two" and its line break take 13 bytes, and "- a: one" takes 9.
    assert skill_lists.all_shortened(skills, 26) == "- a: one two\n- b: six ten\n"
    assert skill_lists.all_shortened(skills, 25) == "- a: one\n- b: six\n"


def test_the_hint_puts_the_skill_that_is_most_about_the_words_first() -> None:
    def order(text: str, *skills: tuple[str, str]) -> list[str]:
        made = [{"name": name, "description": told} for name, told in skills]
        return [skill["name"] for skill in skill_lists.likely(text, made)]

    filler = [(f"other-{at}", "Show a page") for at in range(4)]
    assert order("show invoice", *filler, ("bills", "An invoice"))[0] == "bills"
    assert order("invoice", ("bills", "Invoice list"), ("invoice", "list")) == ["invoice", "bills"]
    long = ("long", "Invoice and customer with address, city, country, phone and email")
    assert order("invoice", *filler, long, ("short", "Invoice")) == ["short", "long"]
    often = ("often", "Refund, refund, refund, refund, refund")
    once = ("once", "Refund invoice, by card, later")
    assert order("refund invoice", *filler, often, once) == ["once", "often"]
    assert len(order("show", *filler, ("x", "show"), ("y", "show"))) == 5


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
        ("for s in trl grpo; do cat $HALTER_SKILLS/$s/SKILL.md; done", ["trl", "grpo"]),
        ("cat trl.py", []),
        ("cat docs/trl/readme.md", []),
        ("ls $HALTER_SKILLS", []),
        ("ls $HALTER_SKILLS | grep docx", []),
        ("cat /home/user/.halter/skills/trl/SKILL.md", ["trl"]),
        ("head -50 $HALTER_SKILLS/trl/scripts/run.py", ["trl"]),
        ("grep -n rewards $HALTER_SKILLS/trl/SKILL.md", ["trl"]),
        ("find $HALTER_SKILLS/trl -name '*.md' -exec cat {} +", ["trl"]),
        ("find $HALTER_SKILLS/trl -name '*.md' | xargs cat", ["trl"]),
        ("ls $HALTER_SKILLS/trl && cat $HALTER_SKILLS/grpo/SKILL.md", ["grpo"]),
        ("ls $HALTER_SKILLS/trl", []),
        ("find $HALTER_SKILLS/trl -name SKILL.md", []),
        ("cd $HALTER_SKILLS/trl && ls", []),
        ("for s in trl grpo; do ls $HALTER_SKILLS/$s; done", []),
        ("grep -ril rewards $HALTER_SKILLS/trl", []),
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
        ("git status", "exit code 0\nOn branch main\nnothing to commit, working tree clean"),
        ("python build.py", "exit code 0\n(output left out in this test)"),
        ("cd docs", "exit code 0\n"),
        ("cd docs &&", "exit code 0\n"),
        ("echo $HALTER_SKILLS", "exit code 0\n/home/user/.halter/skills"),
        ("for f in *.py; do cat a.py; done", "exit code 0\nx = 1\n"),
        ("cat a.py && git status", "exit code 0\nx = 1\n"),
        ("echo hi", "exit code 0\n"),
        ("cat 'a.py", "exit code 0\nx = 1\n"),
    ],
)
def test_the_stand_in_shell_shows_only_the_made_up_files(command: str, answer: str) -> None:
    files = {"a.py": "x = 1\n", "docs/b.md": None}
    assert made_up_project.run(command, files, {}) == answer


@pytest.mark.parametrize(
    ("command", "answer"),
    [
        ("ls $HALTER_SKILLS", "exit code 0\npdf\ntables"),
        ("ls /home/user/.halter/skills/", "exit code 0\npdf\ntables"),
        ("ls $HALTER_SKILLS | grep -i PDF", "exit code 0\npdf"),
        ("ls $HALTER_SKILLS | grep forms", "exit code 1\n"),
        ("ls $HALTER_SKILLS | grep '('", "exit code 1\n"),
        ("ls $HALTER_SKILLS/pdf", "exit code 0\nSKILL.md"),
        (
            r"grep -ril 'forms\|nothing' $HALTER_SKILLS",
            "exit code 0\n/home/user/.halter/skills/pdf/SKILL.md",
        ),
        (
            "grep -ri csv $HALTER_SKILLS",
            "exit code 0\n---\nname: tables\ndescription: Reads CSV\n---",
        ),
        ("cat $HALTER_SKILLS/other/SKILL.md", "exit code 1\nNo such file or directory"),
    ],
)
def test_the_stand_in_shell_shows_the_skills(command: str, answer: str) -> None:
    skills = {"pdf": "Fills in forms", "tables": "Reads CSV"}
    assert made_up_project.run(command, {"a.py": "x = 1\n"}, skills) == answer


def test_a_loop_over_all_skills_shows_the_start_of_each_up_to_a_limit() -> None:
    loops = (
        "for s in $(ls $HALTER_SKILLS); do head -5 $HALTER_SKILLS/$s/SKILL.md; done",
        "head -5 $HALTER_SKILLS/*/SKILL.md",
    )
    for command in loops:
        few = made_up_project.run(command, {}, {"pdf": "Fills in forms", "tables": "Reads CSV"})
        assert few.count("description: ") == 2
        many = made_up_project.run(command, {}, {f"skill-{at}": "x" * 200 for at in range(300)})
        assert many.endswith("\n(The rest was cut.)")
        assert len(many) < 17_000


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
    return tool_sessions.watch(call, TOOLS, listed, invented, {}), invented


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
    # A call without a name says nothing about names.
    assert seen("call_tool", {"input": {}}) == ("call_tool needs the name of a tool.", [])


def test_a_skill_is_picked_when_a_command_reads_it() -> None:
    def watch(command: str) -> Any:
        call = hosts.Call("1", "shell", {"command": command})
        return skill_sessions.watch(call, {"a.csv": None}, {"trl": "", "grpo": ""})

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


def test_the_next_request_holds_what_each_call_gave(tmp_path: Path) -> None:
    purse = hosts.Purse(tmp_path / "cost", 1.0)
    replies = [chat_reply(("shell", {"command": "ls"})), chat_reply()]
    with host(lambda body: (200, replies.pop(0))) as (url, asked):
        start = start_with(lambda call: "a.py", [])
        sessions.run(start, CHAT | {"url": url}, lambda talk: hosts.ask(talk, KEY, purse))
    assert asked[1]["messages"][-2]["tool_calls"][0]["id"] == "call-0"
    assert asked[1]["messages"][-1] == {
        "role": "tool",
        "tool_call_id": "call-0",
        "content": "a.py",
    }


def test_one_right_pick_among_those_of_a_reply_is_enough() -> None:
    def watch(call: hosts.Call) -> Any:
        return skill_sessions.watch(call, {}, {"trl": "", "grpo": ""})

    both = chat_reply(
        ("shell", {"command": "cat $HALTER_SKILLS/trl/SKILL.md"}),
        ("shell", {"command": "cat $HALTER_SKILLS/grpo/SKILL.md"}),
    )
    record = sessions.run(start_with(watch, ["grpo"]), CHAT, scripted(both))
    assert record is not None
    assert (record["outcome"], record["pick"]) == ("right", ["trl", "grpo"])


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


def test_a_reply_says_whether_it_was_cut_off() -> None:
    chat, claude = (hosts.conversation(it, "system", [], "request") for it in (CHAT, CLAUDE))
    usage = {"input_tokens": 1000, "output_tokens": 100}
    plain = {"content": [{"type": "text", "text": "Done."}], "usage": usage}
    assert chat.take(chat_reply(stop="length")).cut_off
    assert not chat.take(chat_reply()).cut_off
    assert "tool_calls" not in chat.messages[-1]
    assert claude.take(plain | {"stop_reason": "max_tokens"}).cut_off
    last = claude.take(plain | {"stop_reason": "end_turn"})
    assert not last.cut_off
    assert last.cost_usd == pytest.approx((1000 + 1000) / 1e6)


def test_each_kind_of_token_has_its_own_price() -> None:
    prices = {"input_usd": 2, "cache_write_usd": 3, "cached_usd": 0.5, "output_usd": 7}
    tokens = {"new": 1000, "written": 100, "cached": 10, "output": 1}
    assert hosts.cost_usd(prices, tokens) == pytest.approx((2000 + 300 + 5 + 7) / 1e6)


def test_arguments_that_are_no_object_are_kept_as_none() -> None:
    talk = hosts.Chat(CHAT, "system", [], "request")
    reply = chat_reply(("shell", ["ls"]))
    broken = chat_reply(("shell", {}))
    broken["choices"][0]["message"]["tool_calls"][0]["function"]["arguments"] = '{"command'
    assert talk.take(reply).calls[0].input is None
    assert talk.take(broken).calls[0].input is None
    # A host could refuse every later request with the broken arguments in it.
    assert talk.messages[-1]["tool_calls"][0]["function"]["arguments"] == "{}"


def test_a_call_with_broken_arguments_is_told_so_and_picks_nothing() -> None:
    broken = chat_reply(("linear__get_issue", ["ENG-1"]))
    start = start_with(lambda call: seen(call.name, call.input)[0], ["linear__get_issue"])
    answers: list[Any] = []

    def ask(talk: Any) -> hosts.Reply:
        answers.append(talk.messages[-1]["content"])
        return talk.take(broken if len(answers) == 1 else chat_reply())

    record = sessions.run(start, CHAT, ask)
    assert record is not None
    assert record["outcome"] == "none"
    assert answers[1] == "The input of this call is not a JSON object, so nothing was done."


def test_a_busy_host_is_asked_again_and_costs_nothing(tmp_path: Path) -> None:
    statuses = [429, 408, 409, 200]
    purse = hosts.Purse(tmp_path / "cost", 1.0)
    waits: list[float] = []
    with host(lambda body: (statuses.pop(0), chat_reply())) as (url, _):
        _, reply = asked_of(url, purse, waits=waits)
    assert waits == [5, 20, 60]
    assert purse.spent_usd == pytest.approx(reply.cost_usd)


def test_a_refusal_is_not_repeated_and_hides_the_key(tmp_path: Path) -> None:
    purse = hosts.Purse(tmp_path / "cost", 1.0)
    with host(lambda body: (400, f"{'x' * 290} {KEY}".encode())) as (url, asked):
        with pytest.raises(hosts.Refused, match=r"status 400: x+ \[key\]$") as refused:
            asked_of(url, purse)
    assert refused.value.status == 400
    assert len(asked) == 1
    assert purse.spent_usd == 0


@pytest.mark.parametrize(
    "unreadable",
    [
        {"choices": [{"message": {"content": "x"}}]},
        {"choices": [{"message": {"content": "x"}}], "usage": None},
        {"choices": [{"message": None}], "usage": {}},
        ["x"],
        b"<html>",
    ],
)
def test_a_reply_that_cannot_be_read_counts_at_its_highest_price(
    tmp_path: Path, unreadable: Any
) -> None:
    replies = [unreadable, chat_reply()]
    purse = hosts.Purse(tmp_path / "cost", 1.0)
    with host(lambda body: (200, replies.pop(0))) as (url, _):
        talk, reply = asked_of(url, purse)
    # The first reply has no usage, so its 1,000 tokens of output may all have been paid for.
    assert purse.spent_usd > 1000 * 10 / 1e6 + reply.cost_usd
    assert [it["role"] for it in talk.messages] == ["system", "user", "assistant"]


@pytest.mark.parametrize("sent", [b"", b"HTTP/1.1 200 OK\r\ncontent-length: 9\r\n\r\n{"])
def test_a_call_cut_off_is_made_again_and_stays_at_its_highest_price(
    tmp_path: Path, sent: bytes
) -> None:
    answers: list[tuple[int, Any]] = [(NO_STATUS, sent), (200, chat_reply())]
    purse = hosts.Purse(tmp_path / "cost", 1.0)
    waits: list[float] = []
    with host(lambda body: answers.pop(0)) as (url, asked):
        _, reply = asked_of(url, purse, waits=waits)
    assert waits == [5]
    assert len(asked) == 2
    # The host may have charged for all 1,000 tokens of output before it hung up.
    assert purse.spent_usd > 1000 * 10 / 1e6 + reply.cost_usd


def test_a_host_out_of_reach_is_asked_again_and_then_loses_the_session(tmp_path: Path) -> None:
    purse = hosts.Purse(tmp_path / "cost", 1.0)
    waits: list[float] = []
    # Nothing listens on this port, and holding it keeps another program from taking it.
    with socket.socket() as held, pytest.raises(hosts.Lost):
        held.bind(("127.0.0.1", 0))
        asked_of(f"http://127.0.0.1:{held.getsockname()[1]}", purse, waits=waits)
    assert waits == [5, 20, 60]
    assert purse.spent_usd > 4 * 1000 * 10 / 1e6


def test_a_host_that_stays_away_loses_the_session(tmp_path: Path) -> None:
    waits: list[float] = []
    with host(lambda body: (500, b"")) as (url, asked), pytest.raises(hosts.Lost):
        asked_of(url, hosts.Purse(tmp_path / "cost", 1.0), waits=waits)
    assert waits == [5, 20, 60]
    assert len(asked) == 4


def test_a_call_that_could_pass_the_cap_is_never_made(tmp_path: Path) -> None:
    # 1,000 tokens of output for $0.01, and the request itself.
    with host(lambda body: (200, chat_reply())) as (url, asked):
        with pytest.raises(hosts.CapReached):
            asked_of(url, hosts.Purse(tmp_path / "cost", 0.01))
        assert asked == []
        asked_of(url, hosts.Purse(tmp_path / "cost", 0.0105))
        assert len(asked) == 1
        long = hosts.conversation(CHAT | {"url": url}, "system", [], "x" * 5000)
        with pytest.raises(hosts.CapReached):
            hosts.ask(long, KEY, hosts.Purse(tmp_path / "other", 0.0105))
    assert len(asked) == 1


def test_a_purse_remembers_a_call_that_never_ended(tmp_path: Path) -> None:
    purse = hosts.Purse(tmp_path / "cost", 1.0)
    purse.settle(purse.set_aside(0.5), 0.1)
    purse.set_aside(0.3)
    again = hosts.Purse(tmp_path / "cost", 1.0)
    assert again.spent_usd == pytest.approx(0.4)
    with pytest.raises(hosts.CapReached):
        again.set_aside(0.61)
    again.set_aside(0.2)
    again.set_aside(0.3)
    assert again.spent_usd == pytest.approx(0.9)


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


def test_the_counts_of_a_list_are_told_by_kind_and_price() -> None:
    def step(usd: float) -> Json:
        return {"usd": usd, "tokens": {"new": 5, "written": 1, "cached": 2, "output": 3}}

    lines = [
        line("1", "right", steps=[step(0.1), step(0.2)]),
        line("2", "wrong", kind="several", steps=[step(0.3)], invented=["x"], missing=["id"]),
        line("3", "right", needs=False, steps=[step(0.1), step(0.1)]),
        line("2", "right", model="deepseek"),
        line("1", "wrong", way="b"),
    ]
    told = counts.table(lines, [("a", "b"), ("a", "c")])
    assert list(told) == ["deepseek", "qwen"]
    own = told["qwen"]["ways"]["a"]
    assert own["right_percent_by_kind"] == {"one": 100.0, "several": 0.0}
    assert (own["sessions"], own["replies_a_session"], own["usd"]) == (3, 1.67, 0.8)
    assert own["tokens"] == {"new": 25, "written": 5, "cached": 10, "output": 15}
    assert own["sessions_with_an_invented_name"] == own["picks_without_a_required_input"] == 1
    # Only the request that both lists have counts, and the one that needs nothing never does.
    gap = told["qwen"]["gaps"]["a minus b"]
    assert (gap["points"], gap["requests"]) == (100.0, 1)
    assert list(told["qwen"]["gaps"]) == ["a minus b"]
    assert counts.counts_of([line("1", "lost")])["replies_a_session"] is None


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
    table = tools_table(**(low | {"names": -10.0}), in_full=0.0)
    table["qwen"]["ways"]["lines-1000"]["unneeded_pick_percent"] = 5.1
    told = tool_sessions.verdict(table)["qwen"]
    assert told["rarely_unneeded"] is False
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


def test_a_look_through_the_folder_of_skills_is_told_apart() -> None:
    def looked(command: str, pick: list[str] | None = None, name: str = "shell") -> bool:
        steps = [{"calls": [{"name": "edit", "input": None}]}]
        steps += [{"calls": [{"name": name, "input": {"command": command}}]}]
        return skill_sessions.searched({"pick": pick, "steps": steps})

    assert looked("ls $HALTER_SKILLS")
    assert looked("ls /home/user/.halter/skills")
    assert not looked("ls")
    assert not looked("ls $HALTER_SKILLS", name="other")
    assert not looked("cat $HALTER_SKILLS/trl/SKILL.md", ["trl"])


def test_a_mark_without_sessions_is_neither_passed_nor_missed() -> None:
    empty = {model: {"ways": {}, "gaps": {}} for model in skill_sessions.OPEN_MODELS}
    assert set(skill_sessions.verdict(empty, "with-hint")["qwen"].values()) == {None}
    told = tool_sessions.verdict(empty)["qwen"]
    assert told.pop("shortest_list") == "lines-1000"
    assert set(told.values()) == {None}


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
    assert told((20, 0), 0, 0)["better_than_in_full"] is False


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


TOOL_OF_200 = small_catalogue().about_200()[0].name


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
    starts = {it.way: tools.start(it) for it in tools.first("with-hint")}
    beside = "with-skills-with-hint"
    own = ["shell", "edit"]
    for way, start in starts.items():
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
        assert ("other__tool" in start.system) == (way in {"lines-1000", "names-1000", beside})
        assert ("<skills>" in start.system) == (way == beside)
    for it in skills.first("with-hint"):
        start = skills.start(it)
        assert ("<mcp_tools>" in start.system) == it.way.startswith("with-tools")
        hinted = "with-hint" in it.way
        assert hinted or "<skills_that_may_fit>" not in start.text
        assert "<skills>" in start.system


def test_sessions_share_a_start_only_when_their_lists_are_the_same() -> None:
    made = small_catalogue()
    parts = [tool_sessions.ToolPart(made), skill_sessions.SkillPart(made)]
    for part in parts:
        starts: dict[str, set[str]] = {}
        for it in part.first("with-hint"):
            start = part.start(it)
            starts.setdefault(it.shared_start, set()).add(f"{start.system}{start.tools}")
        assert all(len(systems) == 1 for systems in starts.values())
        # A list that is the same for every request is in the host's cache after the first.
        assert len(starts) < len(part.first("with-hint"))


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
    return [session for session in tools.first("all-shortened") if session.model == "qwen"]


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
        assert not refused.go(refused.parts["tools"].compared()[:200])
        # Those already under way end, and no other starts.
        assert len(asked) <= measure.AT_ONCE
        assert "no access" in refused.stopped
        assert refused.lines == {}


@pytest.mark.parametrize(
    ("day", "hour", "peak"),
    [
        (4, 1, True),
        (4, 4, False),
        (4, 5, False),
        (4, 6, True),
        (8, 9, True),
        (8, 10, False),
        (9, 2, False),
    ],
)
def test_peak_hours_are_on_weekdays_only(day: int, hour: int, peak: bool) -> None:
    assert measure.is_peak(datetime(2027, 1, day, hour, tzinfo=UTC)) is peak


def test_a_run_needs_every_key() -> None:
    models = {"a": {"key_name": "ONE"}, "b": {"key_name": "TWO"}}
    assert measure.keys_in({"ONE": "1", "TWO": "2", "HOME": "x"}, models) == {
        "ONE": "1",
        "TWO": "2",
    }
    with pytest.raises(SystemExit, match="Not set: TWO"):
        measure.keys_in({"ONE": "1", "TWO": ""}, models)


def test_the_catalogue_is_downloaded_once(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    def read(path: Path) -> bytes:
        return path.read_bytes()

    monkeypatch.setattr(measure, "read_catalogue", read)
    with host(lambda body: (200, b"made up")) as (url, _):
        monkeypatch.setattr(measure, "CATALOGUE_URL", url)
        assert measure.catalogue_in(tmp_path / "new") == b"made up"
    # The host is gone.
    assert measure.catalogue_in(tmp_path / "new") == b"made up"


def test_the_expected_cost_is_that_of_the_same_list_or_else_of_the_same_model(
    tmp_path: Path,
) -> None:
    it = made_run(tmp_path, "")
    asked = [session for session in it.parts["tools"].compared() if session.model == "qwen"]
    full, lines = ([it for it in asked if it.way == way][:3] for way in ("full-20", "lines-1000"))
    for session, usd in ((full[0], 0.1), (lines[0], 0.3)):
        it.lines[session.id] = {
            **{name: getattr(session, name) for name in ("id", "part", "model", "way")},
            "steps": [{"usd": usd / 2}, {"usd": usd / 2}],
        }
    assert measure.expected_usd(it, full)["tools"] == pytest.approx(0.2)
    names = [it for it in asked if it.way == "names-1000"][:2]
    assert measure.expected_usd(it, [*names, *lines]) == {
        "tools": pytest.approx(2 * 0.2 + 2 * 0.3),
        "skills": 0.0,
    }


def picks_at_once(body: Json) -> tuple[int, Any]:
    """Calls the last tool and opens the first skill of the list, both in the first reply."""
    last = body["tools"][-1]
    skill = (re.findall(r"(?m)^- ([\w-]+)(?=:|$)", json.dumps(body).replace("\\n", "\n")) or [""])[
        -1
    ]
    calls = [
        (last.get("function", last)["name"], {"name": TOOL_OF_200, "input": {}}),
        ("shell", {"command": f"cat $HALTER_SKILLS/{skill}/SKILL.md"}),
    ]
    if "system" in body:
        content = [
            {"type": "tool_use", "id": name, "name": name, "input": given} for name, given in calls
        ]
        usage = {"input_tokens": 1000, "output_tokens": 100}
        return 200, {"content": content, "stop_reason": "tool_use", "usage": usage}
    return 200, chat_reply(*calls)


def test_the_first_run_lets_the_full_one_start(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(counts, "DRAWS", 400)
    said: list[str] = []
    with host(picks_at_once) as (url, _):
        it = made_run(tmp_path, url)
        it.say = said.append
        assert (measure.first(it), said[-1]) == (0, "The full run can start.")
        # Every session costs 0.2 cents. 78 of the 2,784 about tools are answered.
        assert "tools: $0.16 spent, about $5.41 more for the full run, cap $13" in said
        # The full run can go without the 100 skills and both lists, and not without the rest.
        it.purses["skills"].settle(it.purses["skills"].set_aside(0.1), 3.0)
        said.clear()
        assert measure.first(it) == 0
        assert "Step 5 of the full run would pass its cap, so it would be left out." in said
        it.purses["skills"].settle(it.purses["skills"].set_aside(0.1), 2.0)
        assert measure.first(it) == 1
        assert "Problem: the full run can't go without step 2" in said
    told = measure.results(it)
    assert told["verdicts"]["tools"]["qwen"]["holds_at_1000"] is not None


def test_the_first_run_sends_every_set_of_tools_in_full_to_every_model() -> None:
    part = tool_sessions.ToolPart(small_catalogue())
    groups = {it["group"] for it in part.requests.values()}
    for model in MODELS:
        sent = {
            part.requests[it.request]["group"]
            for it in part.first("with-hint")
            if (it.model, it.way) == (model, "full-20")
        }
        assert sent == groups


def test_a_session_makes_no_call_that_could_reach_into_the_peak_hours(tmp_path: Path) -> None:
    # The peak hours start on Monday at 1 AM.
    times = [datetime(2027, 1, 4, 0, minute, tzinfo=UTC) for minute in (28, 29, 31, 32)]
    with host(lambda body: (200, chat_reply(("shell", {"command": "ls"})))) as (url, asked):
        it = made_run(tmp_path, url)
        it.now = lambda: times.pop(0)
        assert not it.go(some(it)[:1])
    assert len(asked) == 2
    assert it.lines == {}
    assert "peak prices" in it.stopped


def test_the_first_run_says_what_keeps_the_full_one_from_starting(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(counts, "DRAWS", 400)

    def never_picks(body: Json) -> tuple[int, Any]:
        if "system" in body:
            usage = {"input_tokens": 1, "output_tokens": 1}
            read = {"command": "cat $HALTER_SKILLS/trl/SKILL.md"}
            pick = {"type": "tool_use", "id": "t", "name": "shell", "input": read}
            return 200, {"content": [pick], "stop_reason": "tool_use", "usage": usage}
        return 200, chat_reply()

    said: list[str] = []
    with host(never_picks) as (url, _):
        it = made_run(tmp_path, url)
        it.say = said.append
        assert measure.first(it) == 1
    assert [text for text in said if "never picked" in text] == [
        "Problem: qwen never picked a tool or a skill",
        "Problem: deepseek never picked a tool or a skill",
    ]
    assert said[-1] == "The full run can NOT start yet."
    tools = [text for text in said if text.startswith("tools: ")][0]
    assert "cap $13" in tools
    packed = measure.pack(it)
    assert packed.name == "results-lists-of-tools-and-skills.tar.gz"
    with tarfile.open(packed) as held:
        assert [Path(name).name for name in held.getnames()] == [
            "results.json",
            "answers.jsonl",
            "cost-tools.jsonl",
            "cost-skills.jsonl",
        ]
        # The archive is passed on, so it doesn't name the account that made it.
        assert {(it.uid, it.gid, it.uname, it.gname) for it in held} == {(0, 0, "", "")}
    needs = {line["request"]: line["needs"] for line in it.lines.values()}
    assert (needs["one-1"], needs["several-1"], needs["none-1"]) == (True, True, False)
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
    said: list[str] = []
    with host(lambda body: (400, b"no")) as (url, _):
        it = made_run(tmp_path / "a", url)
        it.say = said.append
        assert measure.full(it) == 1
        # Nor does it start when it is called again.
        assert measure.full(it) == 1
    assert len(it.lines) == len(measure.first_sessions(it))
    assert "Problem: tools/qwen/full-20/one-1/1: refused, status 400: no" in said
    with host(lambda body: (401, b"no")) as (url, _):
        it = made_run(tmp_path / "b", url)
        it.say = said.append
        assert measure.full(it) == 1
    assert any(text.startswith("Problem: ") and "gives no access" in text for text in said)


def test_a_step_that_reaches_its_cap_ends_early_and_the_next_one_runs(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    said: list[str] = []
    with host(lambda body: (200, chat_reply())) as (url, _):
        it = made_run(tmp_path, url)
        it.say = said.append
        skills = [session for session in it.parts["skills"].compared() if session.model == "qwen"]
        it.go(skills[-1:])
        it.purses["tools"].settle(it.purses["tools"].set_aside(0.1), 12.999)
        tools = some(it)[:2]
        monkeypatch.setattr(measure, "steps", lambda run: [lambda: tools, lambda: skills[:2]])
        assert measure.full(it) == 0
    assert said == ["Step 1 ended early, at the cap for the tools.", "Everything else is answered."]
    assert {line["part"] for line in it.lines.values()} == {"skills"}
    assert measure.results(it)["at_cap"] == ["tools"]


def test_a_step_that_would_pass_its_cap_is_left_out_whole(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    with host(lambda body: (200, chat_reply())) as (url, asked):
        it = made_run(tmp_path, url)
        skills = it.parts["skills"]
        assert isinstance(skills, skill_sessions.SkillPart)
        only = skills.fewer("all-shortened", 100)
        assert it.go(only[:1])
        it.purses["skills"].settle(it.purses["skills"].set_aside(0.1), 7.7)
        before = len(asked)
        monkeypatch.setattr(measure, "steps", lambda run: [lambda: only])
        assert measure.full(it) == 0
    assert it.left_out == [1]
    assert len(asked) == before
