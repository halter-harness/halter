"""End a batch of runs on a rented server: keep every job on Harbor Hub, then delete the server.

The server is billed by the hour until it is deleted, and nobody may be watching when a batch
ends. So the batch's last command, and a timer set as the batch starts, both run this. It
uploads every job folder privately first, and deletes the server only when every upload worked,
since deleting it also deletes the only other copy of the jobs. Harbor uploads a trial only once
it has a result, so a trial still running when the timer fires is lost with the server. Its
folder is named in the output, since a resume would run it again.
"""

import argparse
import json
import os
import subprocess
import sys
import urllib.error
import urllib.request
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from pathlib import Path

SCALEWAY_API = "https://api.scaleway.com"

# Harbor writes this file in every job folder it starts.
JOB_CONFIG_FILE = "config.json"

# Harbor writes this file in a trial's folder when the trial ends.
RESULT_FILE = "result.json"

# Long enough for a slow API, short enough that a timer run doesn't hang for good.
HTTP_SECONDS = 60


class Refused(Exception):
    """The server is kept. The message says why."""


@dataclass(frozen=True)
class Server:
    """Where to find the server to delete, and the key that may delete it."""

    api: str
    zone: str
    name: str
    secret_key: str


Uploader = Callable[[Path], int]


def harbor_upload(job: Path) -> int:
    """Upload one job folder to Harbor Hub as a private job, and return Harbor's exit status."""
    # A timer starts this with a bare PATH, so Harbor is found beside this package's Python.
    harbor = Path(sys.executable).parent / "harbor"
    return subprocess.run([str(harbor), "upload", str(job), "--private"], check=False).returncode


def job_folders(jobs: Path) -> list[Path]:
    """Return the folders under `jobs` that Harbor started a job in, by name, and refuse none."""
    if not jobs.is_dir():
        raise Refused(f"{jobs} is not a folder")
    found = sorted(path.parent for path in jobs.glob(f"*/{JOB_CONFIG_FILE}"))
    if not found:
        raise Refused(f"{jobs} holds no job folder")
    return found


def unfinished_trials(jobs: Sequence[Path]) -> list[str]:
    """Return each trial folder, as job/trial, that has no result yet."""
    return [
        f"{job.name}/{trial.name}"
        for job in jobs
        for trial in sorted(job.iterdir())
        if trial.is_dir() and not (trial / RESULT_FILE).is_file()
    ]


def upload_all(jobs: Sequence[Path], upload: Uploader) -> None:
    """Upload every job, and refuse if any upload failed, naming each one."""
    failed = [job.name for job in jobs if upload(job) != 0]
    if failed:
        raise Refused(f"upload failed for {', '.join(failed)}")


def _request(server: Server, method: str, path: str) -> bytes:
    request = urllib.request.Request(
        f"{server.api}/baremetal/v1/zones/{server.zone}{path}",
        method=method,
        headers={"X-Auth-Token": server.secret_key},
    )
    try:
        with urllib.request.urlopen(request, timeout=HTTP_SECONDS) as response:
            return response.read()
    except urllib.error.HTTPError as error:
        raise Refused(f"Scaleway answered {method} {path} with HTTP {error.code}") from None
    except (urllib.error.URLError, TimeoutError) as error:
        raise Refused(f"Scaleway could not be reached: {error}") from None


def server_id(server: Server) -> str:
    """Return the id of the one server in the zone with exactly this name."""
    body = _request(server, "GET", f"/servers?name={urllib.request.quote(server.name)}")
    try:
        listed = json.loads(body)["servers"]
        ids = [entry["id"] for entry in listed if entry["name"] == server.name]
    except (ValueError, KeyError, TypeError):
        raise Refused("Scaleway's server list could not be read") from None
    if len(ids) != 1:
        raise Refused(f"{len(ids)} servers in {server.zone} are named {server.name}, not 1")
    return ids[0]


def delete_server(server: Server) -> str:
    """Delete the server by its name and return its id."""
    found = server_id(server)
    _request(server, "DELETE", f"/servers/{found}")
    return found


@dataclass(frozen=True)
class Ended:
    """What a deleted server left behind."""

    server_id: str
    unfinished: list[str]


def end_batch(jobs: Path, server: Server, upload: Uploader) -> Ended:
    """Upload every job folder under `jobs`, then delete the server and say what was lost."""
    folders = job_folders(jobs)
    unfinished = unfinished_trials(folders)
    upload_all(folders, upload)
    return Ended(server_id=delete_server(server), unfinished=unfinished)


def _server_from_environment() -> Server:
    names = ("SCW_SECRET_KEY", "SCW_DEFAULT_ZONE", "HALTER_SERVER_NAME")
    missing = [name for name in names if not os.environ.get(name)]
    if missing:
        raise Refused(f"not set: {', '.join(missing)}")
    return Server(
        api=SCALEWAY_API,
        zone=os.environ["SCW_DEFAULT_ZONE"],
        name=os.environ["HALTER_SERVER_NAME"],
        secret_key=os.environ["SCW_SECRET_KEY"],
    )


def main(argv: Sequence[str] | None = None) -> int:
    """Run `halter-end-batch JOBS`. Exit 0 once the server is deleted, 1 when it is kept."""
    parser = argparse.ArgumentParser(prog="halter-end-batch", description=__doc__)
    parser.add_argument("jobs", type=Path, help="the folder Harbor writes job folders into")
    arguments = parser.parse_args(argv)
    try:
        ended = end_batch(arguments.jobs, _server_from_environment(), harbor_upload)
    except Refused as refusal:
        print(f"halter-end-batch: server kept: {refusal}", file=sys.stderr)
        return 1
    print(f"halter-end-batch: jobs uploaded, server {ended.server_id} deleted")
    if ended.unfinished:
        print(f"halter-end-batch: unfinished, not uploaded: {', '.join(ended.unfinished)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
