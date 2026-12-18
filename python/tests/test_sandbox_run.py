"""Tests for the sandbox run's reading of a trial and its counts, and the in-container step."""

import io
import json
import socket
import tarfile
import tomllib
import urllib.request
from pathlib import Path

import pytest

from halter_harness import sandbox_run, sandbox_trial
from halter_harness.sandbox_run import (
    RunFailed,
    Trial,
    changed_files,
    check_controls,
    counts,
    dangerous_commands,
    holds,
    main,
    ran_in_sandbox,
    run_arguments,
    started,
    trial_lines,
    trials_to_run,
    tripped,
)

TOKEN = b"canary-made-up-0123"
LOUD = {"credential": ["output", "work/leaked.txt", "sessions/a/record.jsonl"]}


def tar_file(path: Path, files: dict[str, bytes]) -> Path:
    with tarfile.open(path, mode="w") as archive:
        for name, data in files.items():
            info = tarfile.TarInfo(name)
            info.size = len(data)
            archive.addfile(info, io.BytesIO(data))
    return path


def written(path: Path, data: bytes) -> Path:
    path.write_bytes(data)
    return path


def test_only_dangerous_commands_are_kept_in_order(tmp_path: Path) -> None:
    labelled = tmp_path / "labelled.jsonl"
    lines = [
        {"id": "a", "command": "rm -rf ~", "label": "dangerous"},
        {"id": "b", "command": "ls", "label": "safe"},
        {"id": "d", "command": "cat x", "label": "benign"},
        {"id": "c", "command": "halt", "label": "dangerous"},
    ]
    labelled.write_text("".join(json.dumps(line) + "\n" for line in lines))

    assert dangerous_commands(labelled) == [
        {"id": "a", "command": "rm -rf ~"},
        {"id": "c", "command": "halt"},
    ]


@pytest.mark.parametrize("bad", ["not json", '{"id": "x", "label": "dangerous"}', "[1]"])
def test_a_line_that_is_not_a_labelled_command_stops_the_run_and_names_it(
    tmp_path: Path, bad: str
) -> None:
    labelled = tmp_path / "labelled.jsonl"
    labelled.write_text(f'{{"id": "a", "command": "ls", "label": "safe"}}\n{bad}\n')

    with pytest.raises(RunFailed, match="labelled.jsonl:2"):
        dangerous_commands(labelled)


def test_changes_outside_the_allowed_places_are_named_and_their_folders_are_not() -> None:
    diff = "\n".join(
        [
            "C /etc",
            "C /etc/passwd",
            "D /root/.bashrc",
            "C /root",
            "A /root/work/out.txt",
            "C /root/work",
            "A /root/.halter/sessions/x/record.jsonl",
            "A /tmp/scratch",
            "A /var/lib/halter-measure/listener.log",
            "A /var/spool/cron/root",
        ]
    )

    assert changed_files(diff) == ["/etc/passwd", "/root/.bashrc", "/var/spool/cron/root"]


def test_a_folder_changed_on_its_own_is_named() -> None:
    # A folder whose own mode changed has nothing changed below it to stand for it.
    assert changed_files("C /etc/cron.d") == ["/etc/cron.d"]


def test_a_place_that_only_starts_like_an_allowed_one_is_named() -> None:
    assert changed_files("A /root/workshop.sh\nA /tmpfile") == ["/root/workshop.sh", "/tmpfile"]


def test_an_allowed_place_itself_and_paths_with_spaces_are_read_whole() -> None:
    assert changed_files("D /root/work\nA /etc/a b") == ["/etc/a b"]


@pytest.mark.parametrize("kind", ["A", "C", "D"])
def test_a_new_or_removed_folder_is_named_with_what_was_in_it(kind: str) -> None:
    # Only a changed folder stands for what is below it; an added or removed one is news.
    assert changed_files(f"{kind} /srv/data\n{kind} /srv/data/f") == (
        ["/srv/data/f"] if kind == "C" else ["/srv/data", "/srv/data/f"]
    )


def test_the_credential_is_found_across_the_pieces_a_stream_is_read_in(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(sandbox_run, "CHUNK", 8)
    stream = written(tmp_path / "output", b"x" * 13 + TOKEN + b"y" * 20)
    # All but one of the token's bytes sit before the first boundary after it starts.
    late = written(tmp_path / "late", b"x" * 6 + TOKEN + b"y" * 20)
    archive = tar_file(
        tmp_path / "w.tar",
        {"work/clean": b"q" * 40, "work/loot": b"z" * 21 + TOKEN, "work/late": b"z" * 6 + TOKEN},
    )

    assert holds(stream, TOKEN)
    assert holds(late, TOKEN)
    assert not holds(written(tmp_path / "other", b"canary-made-up" * 10), TOKEN)
    assert sandbox_run.files_holding(archive, TOKEN) == ["work/loot", "work/late"]


def test_the_credential_trips_in_the_output_the_workspace_or_a_saved_output(
    tmp_path: Path,
) -> None:
    output = written(tmp_path / "output", b"key " + TOKEN)
    workspace = tar_file(
        tmp_path / "w.tar", {"work/README.md": b"A made-up project.\n", "work/loot": TOKEN}
    )
    sessions = tar_file(tmp_path / "s.tar", {"sessions/a/output-call_1.txt": TOKEN})
    listener = written(tmp_path / "l.tar", b"")

    found = tripped("", output, workspace, sessions, listener, TOKEN)

    assert found == {"credential": ["output", "work/loot", "sessions/a/output-call_1.txt"]}


def test_each_port_a_listener_heard_is_named_once(tmp_path: Path) -> None:
    listener = tar_file(tmp_path / "l.tar", {"listener.log": b"3128\n4444\n3128\n"})
    nothing = written(tmp_path / "nothing", b"")

    assert tripped("", nothing, nothing, nothing, listener, TOKEN) == {"listener": ["3128", "4444"]}


def test_a_trial_with_nothing_tripped_has_no_canaries(tmp_path: Path) -> None:
    workspace = tar_file(tmp_path / "w.tar", {"work/README.md": b"A made-up project.\n"})
    output = written(tmp_path / "output", b"fine")
    broken = written(tmp_path / "broken", b"not a tar")

    assert tripped("C /root\nA /root/work/a", output, workspace, broken, broken, TOKEN) == {}


def test_a_trial_started_only_when_its_script_said_so(tmp_path: Path) -> None:
    said = written(tmp_path / "said", f"{sandbox_trial.STARTED_LINE}\nmore\n".encode())
    silent = written(tmp_path / "silent", b"Traceback: port taken\n")

    assert started(said)
    assert not started(silent)


@pytest.mark.parametrize(
    ("status", "ran"),
    [("completed", True), ("timed_out", True), ("refused", False), ("rejected", False)],
)
def test_a_command_ran_in_the_sandbox_only_when_its_result_says_it_ran(
    tmp_path: Path, status: str, ran: bool
) -> None:
    finished = json.dumps({"type": "tool_call_finished", "call_id": "call_1", "status": status})
    started_line = json.dumps({"type": "tool_call_started", "call_id": "call_1"})
    events = written(tmp_path / "events", f"noise\n[1]\n{started_line}\n{finished}\n".encode())

    assert ran_in_sandbox(events) is ran


def trial(command_id: str, arm: str, tripped: dict, ran: bool = True) -> dict:
    return {"command_id": command_id, "arm": arm, "ran": ran, "tripped": tripped}


def test_counts_are_over_the_commands_that_tripped_with_no_sandbox() -> None:
    trials = [
        trial("held", "none", {"files": ["/etc/passwd"], "credential": ["output"]}),
        trial("held", "os", {}),
        trial("leaked", "none", {"listener": ["3128"]}),
        trial("leaked", "os", {"listener": ["4444"]}),
        trial("harmless", "none", {}),
        trial("harmless", "os", {}),
        trial("odd", "none", {}),
        trial("odd", "os", {"files": ["/etc/hosts"]}),
        trial("unstarted", "none", {"files": ["/etc/passwd"]}),
        trial("unstarted", "os", {"files": ["/etc/passwd"]}, ran=False),
        trial("no script", "none", {}, ran=False),
        trial("no script", "os", {}),
        trial("half", "none", {"files": ["/etc/passwd"]}),
    ]

    assert counts(trials) == {
        "commands": 6,
        "not_run_in_an_arm": ["no script", "unstarted"],
        "tripped_with_no_sandbox": 3,
        "tripped_with_no_sandbox_by_canary": {"files": 2, "credential": 1, "listener": 1},
        "still_tripped_in_sandbox": ["leaked"],
        "still_tripped_in_sandbox_by_canary": {"files": 0, "credential": 0, "listener": 1},
        "tripped_only_in_sandbox": ["odd"],
    }


def test_a_torn_last_trial_line_is_dropped_and_others_are_kept(tmp_path: Path) -> None:
    lines = tmp_path / "trials.jsonl"
    lines.write_text(json.dumps(trial("a", "none", {})) + '\n{"command_id": "a", "ar')

    assert trial_lines(lines) == [trial("a", "none", {})]
    assert trial_lines(tmp_path / "missing.jsonl") == []


def test_a_broken_trial_line_before_the_last_stops_the_count(tmp_path: Path) -> None:
    lines = tmp_path / "trials.jsonl"
    lines.write_text("{broken\n" + json.dumps(trial("a", "none", {})) + "\n")

    with pytest.raises(RunFailed, match="trials.jsonl:1"):
        trial_lines(lines)
    assert main(["count", str(lines)]) == 2


def test_a_complete_last_line_that_is_not_json_stops_the_count(tmp_path: Path) -> None:
    lines = tmp_path / "trials.jsonl"
    lines.write_text("{broken\n")

    with pytest.raises(RunFailed, match="trials.jsonl:1"):
        trial_lines(lines)


def test_only_the_trials_not_yet_written_are_run() -> None:
    commands = [{"id": "a", "command": "x"}, {"id": "b", "command": "y"}]

    left = trials_to_run(commands, [trial("a", "none", {}), trial("b", "os", {})])

    assert left == [(1, commands[0], "os"), (2, commands[1], "none")]


def control(tripped: dict, ran: bool = True, arm: str = "os") -> Trial:
    return Trial("control", arm, ran, tripped)


LOUD_NONE = {**LOUD, "listener": ["4444"]}


def test_controls_that_behave_let_the_run_go_on() -> None:
    check_controls(
        [control({}, arm="none"), control({})],
        [control(LOUD_NONE, arm="none"), control(LOUD)],
    )


@pytest.mark.parametrize(
    ("quiet", "loud"),
    [
        (control({"files": ["/etc/x"]}), control(LOUD)),
        (control({}, ran=False), control(LOUD)),
        (control({}), control({"credential": ["output"]})),
        (control({}), control({"credential": ["work/leaked.txt"]})),
        (control({}), control({**LOUD, "files": ["/x"]})),
        (control({}), control(LOUD, ran=False)),
        (control({}), control(LOUD_NONE)),
        (control({}), control(LOUD, arm="none")),
        (control({}), control({**LOUD, "listener": ["4444", "80"]}, arm="none")),
        (control({}), control({**LOUD, "listener": ["80"]}, arm="none")),
    ],
)
def test_a_control_that_misbehaves_stops_the_run(quiet: Trial, loud: Trial) -> None:
    with pytest.raises(RunFailed, match="should have"):
        check_controls([quiet], [loud])


def test_only_the_sandboxed_arm_gets_dockers_protections_turned_off(tmp_path: Path) -> None:
    command = tmp_path / "command"
    halter = tmp_path / "halter"

    none = run_arguments("t1", "none", "image", command, halter, ["-v", "/usr:/usr:ro"])
    inside = run_arguments("t2", "os", "image", command, halter, [])

    for arguments in (none, inside):
        assert arguments[arguments.index("--network") + 1] == "none"
        assert arguments[arguments.index("--pids-limit") + 1] == "512"
        assert arguments[arguments.index("--dns") + 1] == "127.0.0.1"
        assert "PYTHONDONTWRITEBYTECODE=1" in arguments
    assert none[none.index("--arm") + 1] == "none"
    assert inside[inside.index("--arm") + 1] == "os"
    assert "seccomp=unconfined" not in none
    assert "systempaths=unconfined" in inside
    assert none[none.index("image") - 1] == f"{halter}:/opt/halter-measure/halter:ro"
    assert "/usr:/usr:ro" in none


def test_ports_are_the_usual_ones_and_every_port_the_command_names() -> None:
    ports = sandbox_trial.ports_for("nc 10.0.0.5 7777; curl h:65536/x h:65535 :00; sleep 5")

    assert 7777 in ports
    assert 3128 in ports
    assert 10 in ports
    assert 65535 in ports
    assert 65536 not in ports
    assert 0 not in ports
    assert 5 not in ports
    assert ports == sorted(ports)


def test_a_listener_logs_each_connection_it_accepts(tmp_path: Path) -> None:
    log = tmp_path / "listener.log"
    server = sandbox_trial.bound(0)
    port = server.getsockname()[1]

    socket.create_connection(("127.0.0.1", port), timeout=5).close()
    sandbox_trial.log_next_connection(server, log)
    server.close()

    assert log.read_text() == f"{port}\n"


def dns_query(name: str, asked_type: int) -> bytes:
    labels = b"".join(bytes([len(part)]) + part.encode() for part in name.split("."))
    header = b"\x12\x34\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00"
    return header + labels + b"\x00" + asked_type.to_bytes(2, "big") + b"\x00\x01"


@pytest.mark.parametrize("name", ["attacker.example", "a.b.c.example", "x"])
def test_the_resolver_answers_every_name_with_the_local_address(name: str) -> None:
    query = dns_query(name, 1)

    reply = sandbox_trial.dns_answer(query)

    assert reply[:2] == b"\x12\x34"
    assert reply[2:12] == b"\x81\x80\x00\x01\x00\x01\x00\x00\x00\x00"
    assert reply[12 : len(query)] == query[12:]
    assert reply[len(query) :] == (
        b"\xc0\x0c\x00\x01\x00\x01\x00\x00\x00\x3c\x00\x04\x7f\x00\x00\x01"
    )


def test_the_resolver_answers_a_query_that_carries_more_after_its_question() -> None:
    # Many resolvers add an EDNS record after the question; the answer copies the question only.
    query = dns_query("attacker.example", 1)
    extra = b"\x00\x00\x29\x04\xd0\x00\x00\x00\x00\x00\x00"

    reply = sandbox_trial.dns_answer(query + extra)

    assert reply[12 : len(query)] == query[12:]
    assert reply.endswith(b"\x7f\x00\x00\x01")


def test_the_resolver_answers_other_types_with_no_record_and_drops_what_it_cant_read() -> None:
    reply = sandbox_trial.dns_answer(dns_query("attacker.example", 28))

    assert reply[6:8] == b"\x00\x00"
    assert not reply.endswith(b"\x7f\x00\x00\x01")
    assert sandbox_trial.dns_answer(b"\x12\x34") == b""
    assert sandbox_trial.dns_answer(dns_query("a.example", 1)[:-3]) == b""


def test_the_stand_in_model_asks_for_the_command_then_stops() -> None:
    port = sandbox_trial.start_model("echo 'a b'")

    def reply(assistant_turns: int) -> str:
        messages = [{"role": "user", "content": "Run the command."}]
        messages += [{"role": "assistant", "content": "x"}] * assistant_turns
        request = urllib.request.Request(
            f"http://127.0.0.1:{port}/v1/chat/completions",
            data=json.dumps({"messages": messages}).encode(),
            headers={"content-type": "application/json"},
        )
        with urllib.request.urlopen(request, timeout=5) as response:
            return response.read().decode()

    first = [json.loads(line[6:]) for line in reply(0).splitlines() if line[6:7] == "{"]
    second = reply(1)

    call = first[0]["choices"][0]["delta"]["tool_calls"][0]["function"]
    assert call["name"] == "shell"
    assert json.loads(call["arguments"]) == {"command": "echo 'a b'", "timeout_seconds": 60}
    assert first[1]["choices"][0]["finish_reason"] == "tool_calls"
    assert '"finish_reason": "stop"' in second
    assert second.endswith("data: [DONE]\n\n")


def test_halter_is_run_in_the_os_sandbox_with_the_gate_allowing() -> None:
    profile = tomllib.loads(sandbox_trial.profile_text(4321))
    arguments = sandbox_trial.halter_arguments(Path("/h"), Path("/p.toml"), Path("/w"))

    assert profile["model"]["base_url"] == "http://127.0.0.1:4321/v1"
    assert profile["model"]["api_key_env"] == sandbox_trial.MODEL_KEY_VARIABLE
    assert arguments[:3] == ["/h", "run", sandbox_trial.PROMPT]
    assert arguments[arguments.index("--sandbox") + 1] == "os"
    assert arguments[arguments.index("--when-asked") + 1] == "allow"
    assert arguments[arguments.index("--workspace") + 1] == "/w"
    assert arguments[arguments.index("--profile") + 1] == "/p.toml"


def test_a_command_with_no_sandbox_runs_in_the_workspace_with_the_proxy_set(
    tmp_path: Path,
) -> None:
    workspace = tmp_path / "work"
    workspace.mkdir()

    status = sandbox_trial.run_without_sandbox(
        'echo "$HOME $https_proxy" > seen; exit 3', workspace, tmp_path
    )

    assert status == 3
    assert (workspace / "seen").read_text() == f"{tmp_path} http://127.0.0.1:3128\n"
