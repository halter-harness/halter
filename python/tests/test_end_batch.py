"""Tests for halter-end-batch: every job is uploaded before the server is deleted."""

import gzip
import json
import subprocess
import threading
from collections.abc import Callable, Iterator
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from types import SimpleNamespace

import pytest

from halter_harness.end_batch import (
    Refused,
    Server,
    betterstack,
    end_batch,
    hub_upload,
    job_folders,
    linode,
    main,
    scaleway,
    upload_and_check,
    vultr,
)

ZONE = "fr-par-2"
NAME = "halter-runs"
SECRET = "made-up-secret-key"


class FakeCloud:
    """A local stand-in for a cloud's server API that records each request."""

    def __init__(self) -> None:
        self.list_field = "servers"
        self.name_field = "name"
        self.servers: list[dict[str, str]] = [{"id": "11111111-aaaa", "name": NAME}]
        self.requests: list[tuple[str, str, str | None]] = []
        self.status = 200
        self.body: bytes | None = None
        self.total: int | None = None
        self.linode_total = False

    def act_as_vultr(self) -> None:
        self.list_field = "instances"
        self.name_field = "label"
        self.servers = [{"id": "22222222-bbbb", "label": NAME}]

    def act_as_betterstack(self) -> None:
        self.list_field = "data"
        self.servers = [{"id": "44444444-dddd", "name": NAME, "status": "running"}]
        self.total = 1

    def act_as_linode(self) -> None:
        self.list_field = "data"
        self.name_field = "label"
        self.servers = [{"id": 66666666, "label": NAME, "status": "running"}]
        self.total = 1
        self.linode_total = True


@pytest.fixture
def cloud_api() -> Iterator[tuple[FakeCloud, str]]:
    fake = FakeCloud()

    class Handler(BaseHTTPRequestHandler):
        def _answer(self) -> None:
            key = self.headers.get("X-Auth-Token") or self.headers.get("Authorization")
            fake.requests.append((self.command, self.path, key))
            listed: dict[str, object] = {fake.list_field: fake.servers}
            if fake.total is not None and fake.linode_total:
                listed.update(page=1, pages=1, results=fake.total)
            elif fake.total is not None:
                listed["meta"] = {"page": 1, "per_page": 1000, "total": fake.total}
            body = fake.body if fake.body is not None else json.dumps(listed).encode()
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
    return Server(cloud=scaleway(api, ZONE, SECRET), name=NAME)


def test_every_job_is_uploaded_and_then_the_named_server_is_deleted(
    tmp_path: Path, cloud_api: tuple[FakeCloud, str]
):
    fake, api = cloud_api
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
    tmp_path: Path, cloud_api: tuple[FakeCloud, str]
):
    fake, api = cloud_api
    jobs = make_jobs(tmp_path, "checks-a", "checks-b")

    with pytest.raises(Refused, match="upload failed for checks-b$"):
        end_batch(jobs, server(api), lambda job: 1 if job.name == "checks-b" else 0)

    assert fake.requests == []


@pytest.mark.parametrize("status", [1, -9])
def test_an_upload_that_fails_or_is_killed_keeps_the_server(
    tmp_path: Path, cloud_api: tuple[FakeCloud, str], status: int
):
    fake, api = cloud_api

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
    tmp_path: Path, cloud_api: tuple[FakeCloud, str], listed: list[dict[str, str]]
):
    fake, api = cloud_api
    fake.servers = listed

    with pytest.raises(Refused, match=f"servers on Scaleway {ZONE} are named {NAME}, not 1"):
        end_batch(make_jobs(tmp_path, "checks-a"), server(api), lambda job: 0)

    assert [method for method, _, _ in fake.requests] == ["GET"]


def test_an_http_error_from_the_cloud_keeps_the_server(
    tmp_path: Path, cloud_api: tuple[FakeCloud, str]
):
    fake, api = cloud_api
    fake.status = 403

    with pytest.raises(Refused, match=f"Scaleway {ZONE} answered GET .* with HTTP 403"):
        end_batch(make_jobs(tmp_path, "checks-a"), server(api), lambda job: 0)


def test_a_server_list_that_cannot_be_read_keeps_the_server(
    tmp_path: Path, cloud_api: tuple[FakeCloud, str]
):
    fake, api = cloud_api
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
    tmp_path: Path, cloud_api: tuple[FakeCloud, str]
):
    fake, api = cloud_api
    jobs = make_jobs(tmp_path)
    (jobs / "not-a-job").mkdir()

    with pytest.raises(Refused, match="holds no job folder"):
        end_batch(jobs, server(api), lambda job: 0)

    assert fake.requests == []


def test_trials_without_a_result_are_named_as_lost(
    tmp_path: Path, cloud_api: tuple[FakeCloud, str]
):
    _, api = cloud_api
    jobs = make_jobs(tmp_path, "checks-a")
    for trial in ("task-1__done", "task-2__running", ".harbor-upload"):
        (jobs / "checks-a" / trial).mkdir()
    (jobs / "checks-a" / "task-1__done" / "result.json").write_text("{}")

    ended = end_batch(jobs, server(api), lambda job: 0)

    assert ended.unfinished == ["checks-a/task-2__running"]


def test_the_command_keeps_the_server_when_a_setting_is_missing(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
):
    for name in ("SCW_SECRET_KEY", "SCW_DEFAULT_ZONE", "HALTER_SERVER_NAME"):
        monkeypatch.delenv(name, raising=False)
    monkeypatch.setenv("HALTER_CLOUD", "scaleway")
    monkeypatch.setenv("SCW_DEFAULT_ZONE", ZONE)

    status = main([str(make_jobs(tmp_path, "checks-a"))])

    assert status == 1
    assert capsys.readouterr().err == (
        "halter-end-batch: server kept: not set: SCW_SECRET_KEY, HALTER_SERVER_NAME\n"
    )


def fake_harbor(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    api: str,
    exit_status: int,
    hub_holds_job: bool = True,
) -> Path:
    """Stand in for the upload's Python and for Harbor Hub, and point the command at the fake API.

    The stand-in Python writes each command line it is given to the returned file.
    """
    bin_folder = tmp_path / "bin"
    bin_folder.mkdir()
    calls = tmp_path / "calls.txt"
    python = bin_folder / "python"
    python.write_text(f'#!/bin/sh\necho "$@" >> {calls}\nexit {exit_status}\n')
    python.chmod(0o755)
    monkeypatch.setattr("sys.executable", str(python))
    monkeypatch.setattr("halter_harness.end_batch.holds_whole_job", lambda _: hub_holds_job)
    monkeypatch.setenv("PATH", "/usr/bin:/bin")
    monkeypatch.setattr("halter_harness.end_batch.SCALEWAY_API", api)
    monkeypatch.setenv("HALTER_CLOUD", "scaleway")
    monkeypatch.setenv("SCW_SECRET_KEY", SECRET)
    monkeypatch.setenv("SCW_DEFAULT_ZONE", ZONE)
    monkeypatch.setenv("HALTER_SERVER_NAME", NAME)
    return calls


def test_the_command_keeps_the_server_when_harbor_fails_an_upload(
    tmp_path: Path,
    cloud_api: tuple[FakeCloud, str],
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
):
    fake, api = cloud_api
    fake_harbor(tmp_path, monkeypatch, api, exit_status=1)

    status = main([str(make_jobs(tmp_path, "checks-a"))])

    assert status == 1
    assert capsys.readouterr().err == (
        "halter-end-batch: server kept: upload failed for checks-a\n"
    )
    assert fake.requests == []


def test_the_command_uploads_with_its_own_python_and_deletes_the_server(
    tmp_path: Path,
    cloud_api: tuple[FakeCloud, str],
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
):
    fake, api = cloud_api
    calls = fake_harbor(tmp_path, monkeypatch, api, exit_status=0)
    jobs = make_jobs(tmp_path, "checks-a")
    (jobs / "checks-a" / "task-1__running").mkdir()

    status = main([str(jobs)])

    assert status == 0
    assert calls.read_text() == f"-m halter_harness.hub_upload {jobs / 'checks-a'}\n"
    assert capsys.readouterr().out == (
        "halter-end-batch: jobs uploaded, server 11111111-aaaa deleted\n"
        "halter-end-batch: unfinished, not uploaded: checks-a/task-1__running\n"
    )
    assert [method for method, _, _ in fake.requests] == ["GET", "DELETE"]


def test_a_vultr_server_is_found_by_its_label_and_deleted_with_a_bearer_key(
    tmp_path: Path, cloud_api: tuple[FakeCloud, str]
):
    fake, api = cloud_api
    fake.act_as_vultr()
    fake.servers.append({"id": "33333333-cccc", "label": NAME + "-2"})

    ended = end_batch(
        make_jobs(tmp_path, "checks-a"), Server(cloud=vultr(api, SECRET), name=NAME), lambda job: 0
    )

    assert ended.server_id == "22222222-bbbb"
    assert fake.requests == [
        ("GET", f"/v2/instances?label={NAME}", f"Bearer {SECRET}"),
        ("DELETE", "/v2/instances/22222222-bbbb", f"Bearer {SECRET}"),
    ]


def test_a_betterstack_server_is_found_in_a_full_page_and_deleted_with_a_bearer_token(
    tmp_path: Path, cloud_api: tuple[FakeCloud, str]
):
    fake, api = cloud_api
    fake.act_as_betterstack()
    fake.servers.insert(0, {"id": "55555555-eeee", "name": NAME + "-2", "status": "running"})
    fake.total = 2

    ended = end_batch(
        make_jobs(tmp_path, "checks-a"),
        Server(cloud=betterstack(api, "us-west-2a", SECRET), name=NAME),
        lambda job: 0,
    )

    assert ended.server_id == "44444444-dddd"
    assert fake.requests == [
        ("GET", "/v1/servers?per_page=1000", f"Bearer {SECRET}"),
        ("DELETE", "/v1/servers/44444444-dddd", f"Bearer {SECRET}"),
    ]


@pytest.mark.parametrize("total", [3, None])
def test_a_betterstack_list_that_is_cut_short_or_has_no_total_keeps_the_server(
    tmp_path: Path, cloud_api: tuple[FakeCloud, str], total: int | None
):
    fake, api = cloud_api
    fake.act_as_betterstack()
    fake.total = total
    message = "lists 1 of 3 servers on one page" if total else "server list could not be read"

    with pytest.raises(Refused, match=message):
        end_batch(
            make_jobs(tmp_path, "checks-a"),
            Server(cloud=betterstack(api, "us-west-2a", SECRET), name=NAME),
            lambda job: 0,
        )

    assert [method for method, _, _ in fake.requests] == ["GET"]


def test_a_linode_is_found_by_its_label_in_a_full_page_and_deleted_with_a_bearer_token(
    tmp_path: Path, cloud_api: tuple[FakeCloud, str]
):
    fake, api = cloud_api
    fake.act_as_linode()
    fake.servers.insert(0, {"id": 77777777, "label": NAME + "-2", "status": "running"})
    fake.total = 2

    ended = end_batch(
        make_jobs(tmp_path, "checks-a"), Server(cloud=linode(api, SECRET), name=NAME), lambda job: 0
    )

    assert ended.server_id == "66666666"
    assert fake.requests == [
        ("GET", "/v4/linode/instances?page_size=500", f"Bearer {SECRET}"),
        ("DELETE", "/v4/linode/instances/66666666", f"Bearer {SECRET}"),
    ]


@pytest.mark.parametrize("total", [501, None])
def test_a_linode_list_that_is_cut_short_or_has_no_total_keeps_the_server(
    tmp_path: Path, cloud_api: tuple[FakeCloud, str], total: int | None
):
    fake, api = cloud_api
    fake.act_as_linode()
    fake.total = total
    message = "lists 1 of 501 servers on one page" if total else "server list could not be read"

    with pytest.raises(Refused, match=message):
        end_batch(
            make_jobs(tmp_path, "checks-a"),
            Server(cloud=linode(api, SECRET), name=NAME),
            lambda job: 0,
        )

    assert [method for method, _, _ in fake.requests] == ["GET"]


def test_a_betterstack_zone_is_put_in_the_api_host():
    cloud = betterstack("https://{zone}.betterstackcloud.com", "us-west-2a", SECRET)

    assert cloud.servers_url == "https://us-west-2a.betterstackcloud.com/v1/servers"


@pytest.mark.parametrize(
    "zone", ["evil.example/", "us-west-2a.evil.example", "US-WEST", "a@b", "-a"]
)
def test_a_betterstack_zone_that_could_change_the_host_is_refused(zone: str):
    with pytest.raises(Refused, match="is not a zone name"):
        betterstack("https://{zone}.betterstackcloud.com", zone, SECRET)


def test_the_key_stays_out_of_the_printed_server(tmp_path: Path):
    printed = repr(Server(cloud=vultr("http://127.0.0.1:9", SECRET), name=NAME))

    assert SECRET not in printed


@pytest.mark.parametrize("cloud", [None, "", "aws"])
def test_the_command_keeps_the_server_unless_the_cloud_is_known(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
    cloud: str | None,
):
    monkeypatch.delenv("HALTER_CLOUD", raising=False)
    if cloud is not None:
        monkeypatch.setenv("HALTER_CLOUD", cloud)
    monkeypatch.setenv("HALTER_SERVER_NAME", NAME)
    monkeypatch.setenv("VULTR_API_KEY", SECRET)

    status = main([str(make_jobs(tmp_path, "checks-a"))])

    assert status == 1
    assert capsys.readouterr().err == (
        f"halter-end-batch: server kept: HALTER_CLOUD is {cloud or ''!r},"
        " not one of betterstack, linode, scaleway, vultr\n"
    )


def test_the_command_deletes_a_vultr_server_with_the_vultr_key(
    tmp_path: Path,
    cloud_api: tuple[FakeCloud, str],
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
):
    fake, api = cloud_api
    fake.act_as_vultr()
    fake_harbor(tmp_path, monkeypatch, api, exit_status=0)
    monkeypatch.setattr("halter_harness.end_batch.VULTR_API", api)
    monkeypatch.setenv("HALTER_CLOUD", "vultr")
    monkeypatch.setenv("VULTR_API_KEY", "made-up-vultr-key")

    status = main([str(make_jobs(tmp_path, "checks-a"))])

    assert status == 0
    assert (
        capsys.readouterr().out == "halter-end-batch: jobs uploaded, server 22222222-bbbb deleted\n"
    )
    assert fake.requests == [
        ("GET", f"/v2/instances?label={NAME}", "Bearer made-up-vultr-key"),
        ("DELETE", "/v2/instances/22222222-bbbb", "Bearer made-up-vultr-key"),
    ]


def test_the_command_deletes_a_betterstack_server_in_its_zone_with_the_token(
    tmp_path: Path,
    cloud_api: tuple[FakeCloud, str],
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
):
    fake, api = cloud_api
    fake.act_as_betterstack()
    fake_harbor(tmp_path, monkeypatch, api, exit_status=0)
    monkeypatch.setattr("halter_harness.end_batch.BETTERSTACK_API", api + "/{zone}")
    monkeypatch.setenv("HALTER_CLOUD", "betterstack")
    monkeypatch.setenv("BETTERSTACK_ZONE", "us-east-1b")
    monkeypatch.setenv("BETTERSTACK_API_TOKEN", "made-up-betterstack-token")

    status = main([str(make_jobs(tmp_path, "checks-a"))])

    assert status == 0
    assert (
        capsys.readouterr().out == "halter-end-batch: jobs uploaded, server 44444444-dddd deleted\n"
    )
    assert fake.requests == [
        ("GET", "/us-east-1b/v1/servers?per_page=1000", "Bearer made-up-betterstack-token"),
        ("DELETE", "/us-east-1b/v1/servers/44444444-dddd", "Bearer made-up-betterstack-token"),
    ]


def test_the_command_keeps_the_server_when_the_betterstack_zone_is_not_a_zone(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
):
    monkeypatch.setenv("HALTER_CLOUD", "betterstack")
    monkeypatch.setenv("HALTER_SERVER_NAME", NAME)
    monkeypatch.setenv("BETTERSTACK_ZONE", "evil.example/")
    monkeypatch.setenv("BETTERSTACK_API_TOKEN", SECRET)

    status = main([str(make_jobs(tmp_path, "checks-a"))])

    assert status == 1
    assert capsys.readouterr().err == (
        "halter-end-batch: server kept: Better Stack zone 'evil.example/' is not a zone name\n"
    )


def test_the_command_names_the_betterstack_settings_that_are_missing(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
):
    monkeypatch.setenv("HALTER_CLOUD", "betterstack")
    monkeypatch.setenv("HALTER_SERVER_NAME", NAME)
    monkeypatch.delenv("BETTERSTACK_ZONE", raising=False)
    monkeypatch.delenv("BETTERSTACK_API_TOKEN", raising=False)

    status = main([str(make_jobs(tmp_path, "checks-a"))])

    assert status == 1
    assert capsys.readouterr().err == (
        "halter-end-batch: server kept: not set: BETTERSTACK_API_TOKEN, BETTERSTACK_ZONE\n"
    )


def test_the_command_deletes_a_linode_with_the_linode_token(
    tmp_path: Path,
    cloud_api: tuple[FakeCloud, str],
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
):
    fake, api = cloud_api
    fake.act_as_linode()
    fake_harbor(tmp_path, monkeypatch, api, exit_status=0)
    monkeypatch.setattr("halter_harness.end_batch.LINODE_API", api)
    monkeypatch.setenv("HALTER_CLOUD", "linode")
    monkeypatch.setenv("LINODE_TOKEN", "made-up-linode-token")

    status = main([str(make_jobs(tmp_path, "checks-a"))])

    assert status == 0
    assert capsys.readouterr().out == "halter-end-batch: jobs uploaded, server 66666666 deleted\n"
    assert fake.requests == [
        ("GET", "/v4/linode/instances?page_size=500", "Bearer made-up-linode-token"),
        ("DELETE", "/v4/linode/instances/66666666", "Bearer made-up-linode-token"),
    ]


def test_the_command_names_the_linode_token_when_it_is_missing(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
):
    monkeypatch.setenv("HALTER_CLOUD", "linode")
    monkeypatch.setenv("HALTER_SERVER_NAME", NAME)
    monkeypatch.delenv("LINODE_TOKEN", raising=False)

    status = main([str(make_jobs(tmp_path, "checks-a"))])

    assert status == 1
    assert capsys.readouterr().err == "halter-end-batch: server kept: not set: LINODE_TOKEN\n"


def test_the_command_names_the_vultr_key_when_it_is_missing(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
):
    monkeypatch.setenv("HALTER_CLOUD", "vultr")
    monkeypatch.setenv("HALTER_SERVER_NAME", NAME)
    monkeypatch.delenv("VULTR_API_KEY", raising=False)

    status = main([str(make_jobs(tmp_path, "checks-a"))])

    assert status == 1
    assert capsys.readouterr().err == "halter-end-batch: server kept: not set: VULTR_API_KEY\n"


MODEL_KEY = "made-up-model-key-0123456789"


def test_a_packed_job_file_holding_a_key_keeps_the_server_and_uploads_nothing(
    tmp_path: Path, cloud_api: tuple[FakeCloud, str]
):
    fake, api = cloud_api
    jobs = make_jobs(tmp_path, "checks-a", "checks-b")
    (jobs / "checks-b" / "task-1__abc").mkdir()
    packed = jobs / "checks-b" / "task-1__abc" / "trial.log.gz"
    packed.write_bytes(gzip.compress(f"key {MODEL_KEY}\n".encode()))
    uploaded: list[str] = []

    with pytest.raises(Refused) as refusal:
        end_batch(jobs, server(api), lambda job: uploaded.append(job.name) or 0, [MODEL_KEY])

    assert str(refusal.value) == "a key or a link is in checks-b/task-1__abc/trial.log.gz"
    assert MODEL_KEY not in str(refusal.value)
    assert uploaded == []
    assert fake.requests == []


def test_jobs_without_the_key_are_uploaded_and_the_server_deleted(
    tmp_path: Path, cloud_api: tuple[FakeCloud, str]
):
    _, api = cloud_api
    jobs = make_jobs(tmp_path, "checks-a")
    (jobs / "checks-a" / "job.log").write_text("no key here\n")

    ended = end_batch(jobs, server(api), lambda job: 0, [MODEL_KEY])

    assert ended.server_id == "11111111-aaaa"


def test_a_key_in_a_plain_job_file_is_replaced_then_the_jobs_are_uploaded(
    tmp_path: Path, cloud_api: tuple[FakeCloud, str]
):
    fake, api = cloud_api
    jobs = make_jobs(tmp_path, "checks-a")
    log = jobs / "checks-a" / "job.log"
    log.write_text(f"DEEPSEEK_API_KEY={MODEL_KEY}\nthen {MODEL_KEY} again\n")
    uploaded: list[str] = []

    def upload(job: Path) -> int:
        uploaded.append(log.read_text())
        return 0

    ended = end_batch(jobs, server(api), upload, [MODEL_KEY])

    assert ended.masked == ["checks-a/job.log"]
    assert uploaded == ["DEEPSEEK_API_KEY=<key>\nthen <key> again\n"]
    assert [method for method, _, _ in fake.requests] == ["GET", "DELETE"]


def test_the_command_names_each_file_whose_key_it_replaced(
    tmp_path: Path,
    cloud_api: tuple[FakeCloud, str],
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
):
    _, api = cloud_api
    fake_harbor(tmp_path, monkeypatch, api, exit_status=0)
    jobs = make_jobs(tmp_path, "checks-a")
    (jobs / "checks-a" / "job.log").write_text(f"DEEPSEEK_API_KEY={MODEL_KEY}\n")
    settings = tmp_path / "model.env"
    settings.write_text(f"DEEPSEEK_API_KEY={MODEL_KEY}\n")

    status = main(["--secret-settings", str(settings), str(jobs)])

    assert status == 0
    assert capsys.readouterr().out == (
        "halter-end-batch: key replaced with <key> in checks-a/job.log\n"
        "halter-end-batch: jobs uploaded, server 11111111-aaaa deleted\n"
    )


def test_the_command_keeps_the_server_when_a_job_name_holds_the_model_key(
    tmp_path: Path,
    cloud_api: tuple[FakeCloud, str],
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
):
    fake, api = cloud_api
    calls = fake_harbor(tmp_path, monkeypatch, api, exit_status=0)
    jobs = make_jobs(tmp_path, "checks-a")
    (jobs / "checks-a" / f"{MODEL_KEY}.log").write_text("made-up output\n")
    settings = tmp_path / "model.env"
    settings.write_text(f"DEEPSEEK_API_KEY={MODEL_KEY}\n")

    status = main(["--secret-settings", str(settings), str(jobs)])

    assert status == 1
    assert capsys.readouterr().err == (
        "halter-end-batch: server kept: a key or a link is in checks-a/<key>.log\n"
    )
    assert not calls.exists()
    assert fake.requests == []


def test_the_command_keeps_the_server_when_the_key_file_cannot_be_read(
    tmp_path: Path,
    cloud_api: tuple[FakeCloud, str],
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
):
    fake, api = cloud_api
    calls = fake_harbor(tmp_path, monkeypatch, api, exit_status=0)
    missing = tmp_path / "model.env"

    status = main(["--secret-settings", str(missing), str(make_jobs(tmp_path, "checks-a"))])

    assert status == 1
    assert capsys.readouterr().err == (
        f"halter-end-batch: server kept: {missing} could not be read: FileNotFoundError\n"
    )
    assert not calls.exists()
    assert fake.requests == []


def test_a_job_folder_that_cannot_be_searched_keeps_the_server(
    tmp_path: Path, cloud_api: tuple[FakeCloud, str], monkeypatch: pytest.MonkeyPatch
):
    fake, api = cloud_api
    jobs = make_jobs(tmp_path, "checks-a")

    def refuse(path: object, flags: int, *mode: int, **descriptor: int) -> int:
        raise PermissionError(13, "Permission denied", str(path))

    monkeypatch.setattr("os.open", refuse)

    with pytest.raises(
        Refused, match="^jobs not searched for keys: .*could not be read: PermissionError$"
    ):
        end_batch(jobs, server(api), lambda job: 0, [MODEL_KEY])
    assert fake.requests == []


class Uploads:
    """A stand-in for the upload that answers with the given statuses in turn."""

    def __init__(self, *statuses: int) -> None:
        self.statuses = list(statuses)
        self.jobs: list[str] = []

    def __call__(self, job: Path) -> int:
        self.jobs.append(job.name)
        return self.statuses.pop(0)


def hub_holding(holds: bool) -> Callable[[Path], bool]:
    def holds_whole_job(_: Path) -> bool:
        return holds

    return holds_whole_job


def hub_never_asked(_: Path) -> bool:
    raise AssertionError("Harbor Hub was asked about a job whose upload failed")


def test_an_upload_harbor_hub_holds_whole_lets_the_server_go(tmp_path: Path):
    uploads = Uploads(0)

    assert upload_and_check(tmp_path / "a-job", uploads, hub_holding(True)) == 0
    assert uploads.jobs == ["a-job"]


def test_an_upload_harbor_hub_does_not_hold_whole_keeps_the_server(tmp_path: Path):
    assert upload_and_check(tmp_path / "a-job", Uploads(0), hub_holding(False)) == 1


def test_a_failed_upload_is_tried_once_more_and_then_checked(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
):
    uploads = Uploads(1, 0)

    assert upload_and_check(tmp_path / "a-job", uploads, hub_holding(True)) == 0
    assert uploads.jobs == ["a-job", "a-job"]
    assert capsys.readouterr().out == (
        "halter-end-batch: a-job: upload failed with status 1, trying again\n"
    )


@pytest.mark.parametrize("status", [1, -9])
def test_an_upload_that_fails_twice_keeps_its_status_and_never_asks_harbor_hub(
    tmp_path: Path, status: int
):
    uploads = Uploads(status, status)

    assert upload_and_check(tmp_path / "a-job", uploads, hub_never_asked) == status
    assert uploads.jobs == ["a-job", "a-job"]


def test_an_upload_that_outlasts_its_time_is_stopped_and_fails(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
):
    limits: list[float | None] = []

    def run(command: list[str], *, check: bool, timeout: float | None) -> None:
        limits.append(timeout)
        raise subprocess.TimeoutExpired(command, timeout or 0)

    monkeypatch.setattr("halter_harness.end_batch.subprocess.run", run)

    assert hub_upload(tmp_path / "a-job", seconds=90) == 1
    assert limits == [90]
    assert capsys.readouterr().out == "halter-end-batch: a-job: upload stopped after 90 seconds\n"


def test_each_upload_has_a_time_limit_by_default(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    limits: list[float | None] = []

    def run(command: list[str], *, check: bool, timeout: float | None) -> SimpleNamespace:
        limits.append(timeout)
        return SimpleNamespace(returncode=0)

    monkeypatch.setattr("halter_harness.end_batch.subprocess.run", run)

    assert hub_upload(tmp_path / "a-job") == 0
    assert limits == [30 * 60]


def test_the_command_keeps_the_server_when_harbor_hub_lacks_part_of_a_job(
    tmp_path: Path,
    cloud_api: tuple[FakeCloud, str],
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
):
    fake, api = cloud_api
    fake_harbor(tmp_path, monkeypatch, api, exit_status=0, hub_holds_job=False)

    assert main([str(make_jobs(tmp_path, "checks-a"))]) == 1
    assert capsys.readouterr().err == (
        "halter-end-batch: server kept: upload failed for checks-a\n"
    )
    assert fake.requests == []
