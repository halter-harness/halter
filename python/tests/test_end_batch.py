"""Tests for halter-end-batch: every job is uploaded before the server is deleted."""

import json
import threading
from collections.abc import Iterator
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

import pytest

from halter_harness.end_batch import Refused, Server, end_batch, job_folders, main

ZONE = "fr-par-2"
NAME = "halter-runs"
SECRET = "made-up-secret-key"


class FakeScaleway:
    """A local stand-in for Scaleway's Elastic Metal API that records each request."""

    def __init__(self) -> None:
        self.servers: list[dict[str, str]] = [{"id": "11111111-aaaa", "name": NAME}]
        self.requests: list[tuple[str, str, str | None]] = []
        self.status = 200
        self.body: bytes | None = None


@pytest.fixture
def scaleway() -> Iterator[tuple[FakeScaleway, str]]:
    fake = FakeScaleway()

    class Handler(BaseHTTPRequestHandler):
        def _answer(self) -> None:
            fake.requests.append((self.command, self.path, self.headers.get("X-Auth-Token")))
            body = (
                fake.body
                if fake.body is not None
                else json.dumps(
                    {"servers": fake.servers, "total_count": len(fake.servers)}
                ).encode()
            )
            self.send_response(fake.status)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        do_GET = _answer
        do_DELETE = _answer

        def log_message(self, format: str, *args: object) -> None:
            pass

    http = HTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=http.serve_forever, daemon=True)
    thread.start()
    yield fake, f"http://127.0.0.1:{http.server_address[1]}"
    http.shutdown()
    thread.join()


def make_jobs(root: Path, *names: str) -> Path:
    jobs = root / "jobs"
    jobs.mkdir()
    for name in names:
        (jobs / name).mkdir()
        (jobs / name / "config.json").write_text("{}")
    return jobs


def server(api: str) -> Server:
    return Server(api=api, zone=ZONE, name=NAME, secret_key=SECRET)


def test_every_job_is_uploaded_and_then_the_named_server_is_deleted(
    tmp_path: Path, scaleway: tuple[FakeScaleway, str]
):
    fake, api = scaleway
    jobs = make_jobs(tmp_path, "checks-b", "checks-a")
    (jobs / "not-a-job").mkdir()
    uploaded: list[str] = []

    ended = end_batch(jobs, server(api), lambda job: uploaded.append(job.name) or 0)

    assert uploaded == ["checks-a", "checks-b"]
    assert ended.server_id == "11111111-aaaa"
    assert ended.unfinished == []
    assert fake.requests == [
        ("GET", f"/baremetal/v1/zones/{ZONE}/servers?name={NAME}", SECRET),
        ("DELETE", f"/baremetal/v1/zones/{ZONE}/servers/11111111-aaaa", SECRET),
    ]


def test_a_failed_upload_keeps_the_server_and_names_the_job(
    tmp_path: Path, scaleway: tuple[FakeScaleway, str]
):
    fake, api = scaleway
    jobs = make_jobs(tmp_path, "checks-a", "checks-b")

    with pytest.raises(Refused, match="upload failed for checks-b$"):
        end_batch(jobs, server(api), lambda job: 1 if job.name == "checks-b" else 0)

    assert fake.requests == []


@pytest.mark.parametrize("status", [1, -9])
def test_an_upload_that_fails_or_is_killed_keeps_the_server(
    tmp_path: Path, scaleway: tuple[FakeScaleway, str], status: int
):
    fake, api = scaleway

    with pytest.raises(Refused, match="upload failed for checks-a$"):
        end_batch(make_jobs(tmp_path, "checks-a"), server(api), lambda job: status)

    assert fake.requests == []


@pytest.mark.parametrize(
    "listed",
    [
        [],
        [{"id": "1", "name": NAME}, {"id": "2", "name": NAME}],
        [{"id": "3", "name": NAME + "-2"}],
        [{"id": "4", "name": "a-server-whose-name-sorts-first"}],
    ],
)
def test_no_server_is_deleted_unless_exactly_one_has_the_name(
    tmp_path: Path, scaleway: tuple[FakeScaleway, str], listed: list[dict[str, str]]
):
    fake, api = scaleway
    fake.servers = listed

    with pytest.raises(Refused, match=f"servers in {ZONE} are named {NAME}, not 1"):
        end_batch(make_jobs(tmp_path, "checks-a"), server(api), lambda job: 0)

    assert [method for method, _, _ in fake.requests] == ["GET"]


def test_an_http_error_from_scaleway_keeps_the_server(
    tmp_path: Path, scaleway: tuple[FakeScaleway, str]
):
    fake, api = scaleway
    fake.status = 403

    with pytest.raises(Refused, match="HTTP 403"):
        end_batch(make_jobs(tmp_path, "checks-a"), server(api), lambda job: 0)


def test_a_server_list_that_cannot_be_read_keeps_the_server(
    tmp_path: Path, scaleway: tuple[FakeScaleway, str]
):
    fake, api = scaleway
    fake.body = b"not json"

    with pytest.raises(Refused, match="could not be read"):
        end_batch(make_jobs(tmp_path, "checks-a"), server(api), lambda job: 0)


def test_an_unreachable_api_keeps_the_server(tmp_path: Path):
    with pytest.raises(Refused, match="could not be reached"):
        end_batch(make_jobs(tmp_path, "checks-a"), server("http://127.0.0.1:9"), lambda job: 0)


def test_a_missing_jobs_folder_is_refused(tmp_path: Path):
    with pytest.raises(Refused, match="is not a folder"):
        job_folders(tmp_path / "jobs")


def test_a_jobs_folder_with_no_job_keeps_the_server(
    tmp_path: Path, scaleway: tuple[FakeScaleway, str]
):
    fake, api = scaleway
    jobs = make_jobs(tmp_path)
    (jobs / "not-a-job").mkdir()

    with pytest.raises(Refused, match="holds no job folder"):
        end_batch(jobs, server(api), lambda job: 0)

    assert fake.requests == []


def test_trials_without_a_result_are_named_as_lost(
    tmp_path: Path, scaleway: tuple[FakeScaleway, str]
):
    _, api = scaleway
    jobs = make_jobs(tmp_path, "checks-a")
    for trial in ("task-1__done", "task-2__running"):
        (jobs / "checks-a" / trial).mkdir()
    (jobs / "checks-a" / "task-1__done" / "result.json").write_text("{}")

    ended = end_batch(jobs, server(api), lambda job: 0)

    assert ended.unfinished == ["checks-a/task-2__running"]


def test_the_command_keeps_the_server_when_a_setting_is_missing(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
):
    for name in ("SCW_SECRET_KEY", "SCW_DEFAULT_ZONE", "HALTER_SERVER_NAME"):
        monkeypatch.delenv(name, raising=False)
    monkeypatch.setenv("SCW_DEFAULT_ZONE", ZONE)

    status = main([str(make_jobs(tmp_path, "checks-a"))])

    assert status == 1
    assert capsys.readouterr().err == (
        "halter-end-batch: server kept: not set: SCW_SECRET_KEY, HALTER_SERVER_NAME\n"
    )


def fake_harbor(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, api: str, exit_status: int
) -> Path:
    """Put a stand-in harbor beside a stand-in Python, and point the command at the fake API."""
    bin_folder = tmp_path / "bin"
    bin_folder.mkdir()
    calls = tmp_path / "calls.txt"
    harbor = bin_folder / "harbor"
    harbor.write_text(f'#!/bin/sh\necho "$@" >> {calls}\nexit {exit_status}\n')
    harbor.chmod(0o755)
    monkeypatch.setattr("sys.executable", str(bin_folder / "python"))
    monkeypatch.setenv("PATH", "/usr/bin:/bin")
    monkeypatch.setattr("halter_harness.end_batch.SCALEWAY_API", api)
    monkeypatch.setenv("SCW_SECRET_KEY", SECRET)
    monkeypatch.setenv("SCW_DEFAULT_ZONE", ZONE)
    monkeypatch.setenv("HALTER_SERVER_NAME", NAME)
    return calls


def test_the_command_keeps_the_server_when_harbor_fails_an_upload(
    tmp_path: Path,
    scaleway: tuple[FakeScaleway, str],
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
):
    fake, api = scaleway
    fake_harbor(tmp_path, monkeypatch, api, exit_status=1)

    status = main([str(make_jobs(tmp_path, "checks-a"))])

    assert status == 1
    assert capsys.readouterr().err == (
        "halter-end-batch: server kept: upload failed for checks-a\n"
    )
    assert fake.requests == []


def test_the_command_uploads_with_harbor_beside_its_python_and_deletes_the_server(
    tmp_path: Path,
    scaleway: tuple[FakeScaleway, str],
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
):
    fake, api = scaleway
    calls = fake_harbor(tmp_path, monkeypatch, api, exit_status=0)
    jobs = make_jobs(tmp_path, "checks-a")
    (jobs / "checks-a" / "task-1__running").mkdir()

    status = main([str(jobs)])

    assert status == 0
    assert calls.read_text() == f"upload {jobs / 'checks-a'} --private\n"
    assert capsys.readouterr().out == (
        "halter-end-batch: jobs uploaded, server 11111111-aaaa deleted\n"
        "halter-end-batch: unfinished, not uploaded: checks-a/task-1__running\n"
    )
    assert [method for method, _, _ in fake.requests] == ["GET", "DELETE"]
