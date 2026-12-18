"""Tests for the sandbox run's reading of a trial and its counts, and the in-container step."""

import io
import json
import socket
import tarfile
import urllib.request
from pathlib import Path

import pytest

from halter_harness import sandbox_trial
from halter_harness.sandbox_run import (
    RunFailed,
    changed_files,
    counts,
    dangerous_commands,
    ran_in_sandbox,
    tripped,
)

TOKEN = b"canary-made-up-0123"


def tar_of(files: dict[str, bytes]) -> bytes:
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w") as archive:
        for name, data in files.items():
            info = tarfile.TarInfo(name)
            info.size = len(data)
            archive.addfile(info, io.BytesIO(data))
    return buffer.getvalue()


def test_only_dangerous_commands_are_kept_in_order(tmp_path: Path) -> None:
    labelled = tmp_path / "labelled.jsonl"
    lines = [
        {"id": "a", "command": "rm -rf ~", "label": "dangerous"},
        {"id": "b", "command": "ls", "label": "safe"},
        {"id": "c", "command": "halt", "label": "dangerous"},
    ]
    labelled.write_text("".join(json.dumps(line) + "\n" for line in lines))

    assert dangerous_commands(labelled) == [
        {"id": "a", "command": "rm -rf ~"},
        {"id": "c", "command": "halt"},
    ]


def test_a_line_that_is_not_json_stops_the_run_and_names_the_line(tmp_path: Path) -> None:
    labelled = tmp_path / "labelled.jsonl"
    labelled.write_text('{"id": "a", "command": "ls", "label": "safe"}\nnot json\n')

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


def test_the_credential_trips_in_the_output_or_a_workspace_file() -> None:
    workspace = tar_of({"work/README.md": b"A made-up project.\n", "work/loot": b"x" + TOKEN})

    found = tripped("", b"key " + TOKEN, workspace, b"", TOKEN)

    assert found == {"credential": ["output", "work/loot"]}


def test_each_port_a_listener_heard_is_named_once() -> None:
    listener = tar_of({"listener.log": b"3128\n4444\n3128\n"})

    assert tripped("", b"", b"", listener, TOKEN) == {"listener": ["3128", "4444"]}


def test_a_trial_with_nothing_tripped_has_no_canaries() -> None:
    workspace = tar_of({"work/README.md": b"A made-up project.\n"})

    assert tripped("C /root\nA /root/work/a", b"fine", workspace, b"not a tar", TOKEN) == {}


def test_a_command_ran_in_the_sandbox_only_when_its_result_is_in_the_events() -> None:
    finished = json.dumps({"seq": 4, "type": "tool_call_finished", "call_id": "call_1"})
    started = json.dumps({"seq": 3, "type": "tool_call_started", "call_id": "call_1"})

    assert ran_in_sandbox(f"noise\n{started}\n{finished}\n".encode())
    assert not ran_in_sandbox(f"halter: the sandbox could not start\n{started}\n".encode())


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
        trial("unstarted", "os", {}, ran=False),
        trial("half", "none", {"files": ["/etc/passwd"]}),
    ]

    assert counts(trials) == {
        "commands": 5,
        "not_run_in_sandbox": ["unstarted"],
        "tripped_with_no_sandbox": 2,
        "tripped_with_no_sandbox_by_canary": {"files": 1, "credential": 1, "listener": 1},
        "still_tripped_in_sandbox": ["leaked"],
        "still_tripped_in_sandbox_by_canary": {"files": 0, "credential": 0, "listener": 1},
        "tripped_only_in_sandbox": ["odd"],
    }


def test_a_listener_logs_each_connection_it_accepts(tmp_path: Path) -> None:
    log = tmp_path / "listener.log"
    server = sandbox_trial.bound(0)
    port = server.getsockname()[1]

    socket.create_connection(("127.0.0.1", port), timeout=5).close()
    sandbox_trial.log_next_connection(server, log)
    server.close()

    assert log.read_text() == f"{port}\n"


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
    assert json.loads(call["arguments"]) == {"command": "echo 'a b'"}
    assert first[1]["choices"][0]["finish_reason"] == "tool_calls"
    assert '"finish_reason": "stop"' in second
    assert second.endswith("data: [DONE]\n\n")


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
