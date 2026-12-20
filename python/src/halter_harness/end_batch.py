"""End a batch of runs on a rented server: keep every job on Harbor Hub, then delete the server.

The server is billed by the hour until it is deleted, and nobody may be watching when a batch
ends. So the batch's last command, and a timer set as the batch starts, both run this. An
agent's log can echo the key it was handed, so it first replaces each key it is given with
`<key>` in every plain job file, then searches every job file again and keeps the server when a
key is still found, in a name or a packed archive, or a link is. It then uploads every job
folder privately, and deletes the server only when every upload worked, since deleting it also
deletes the only other copy of the jobs. Harbor Hub can refuse a large job's archive after
taking each of its trials, and then the job's own files are uploaded again without the trials.
Harbor uploads a trial only once it has a result, so a trial still running when the timer fires
is lost with the server. Its folder is named in the output, since a resume would run it again.
"""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.error
import urllib.parse
import urllib.request
from collections.abc import Callable, Sequence
from dataclasses import dataclass, field
from pathlib import Path

from halter_harness.hub_trials import lacks_only_its_job_files
from halter_harness.secret_search import (
    Unreadable,
    files_holding,
    mask_secrets,
    secrets_from_settings,
)

# Better Stack serves each zone's API from its own host.
BETTERSTACK_API = "https://{zone}.betterstackcloud.com"
LINODE_API = "https://api.linode.com"
SCALEWAY_API = "https://api.scaleway.com"
VULTR_API = "https://api.vultr.com"

# Harbor writes this file in every job folder it starts.
JOB_CONFIG_FILE = "config.json"

# Harbor writes this file in a trial's folder when the trial ends.
RESULT_FILE = "result.json"

# Long enough for a slow API, short enough that a timer run doesn't hang for good.
HTTP_SECONDS = 60


class Refused(Exception):
    """The server is kept. The message says why."""


@dataclass(frozen=True)
class Cloud:
    """One provider's API: where its servers are listed and deleted, and the key that may."""

    title: str
    servers_url: str
    # The key is in these headers, so they stay out of the record's printed form.
    headers: dict[str, str] = field(repr=False)
    # The field of the server list that holds the servers, and the field that holds a name.
    list_field: str
    name_field: str
    # The query parameter that asks the list for one name, where the cloud has one, and any
    # other parameters the list needs.
    name_parameter: str | None
    list_parameters: dict[str, str] = field(default_factory=dict[str, str])
    # Where a cloud's list says how many servers there are in all, so a list cut short by its
    # page is refused rather than searched in part.
    total_path: tuple[str, ...] = ()


def linode(api: str, token: str) -> Cloud:
    """Return Linode's API for instances, where a server's name is its label.

    The list is read as one page of the largest size the API allows, and a longer list is
    refused, which keeps the server.
    """
    return Cloud(
        title="Linode",
        servers_url=f"{api}/v4/linode/instances",
        headers={"Authorization": f"Bearer {token}"},
        list_field="data",
        name_field="label",
        name_parameter=None,
        list_parameters={"page_size": "500"},
        total_path=("results",),
    )


def scaleway(api: str, zone: str, secret_key: str) -> Cloud:
    """Return Scaleway's Elastic Metal API for one zone."""
    return Cloud(
        title=f"Scaleway {zone}",
        servers_url=f"{api}/baremetal/v1/zones/{zone}/servers",
        headers={"X-Auth-Token": secret_key},
        list_field="servers",
        name_field="name",
        name_parameter="name",
    )


def vultr(api: str, api_key: str) -> Cloud:
    """Return Vultr's API for cloud instances, where a server's name is its label."""
    return Cloud(
        title="Vultr",
        servers_url=f"{api}/v2/instances",
        headers={"Authorization": f"Bearer {api_key}"},
        list_field="instances",
        name_field="label",
        name_parameter="label",
    )


# A zone such as us-west-2a. It becomes part of a host name, so nothing else may get in.
ZONE_PATTERN = re.compile(r"[a-z0-9]+(-[a-z0-9]+)*")


def betterstack(api: str, zone: str, token: str) -> Cloud:
    """Return Better Stack Cloud's API for one zone.

    Its server list has no name filter, so one page holds as many servers as the API allows,
    and a list longer than that page is refused, which keeps the server.
    """
    if not ZONE_PATTERN.fullmatch(zone):
        raise Refused(f"Better Stack zone {zone!r} is not a zone name")
    return Cloud(
        title=f"Better Stack {zone}",
        servers_url=f"{api.format(zone=zone)}/v1/servers",
        headers={"Authorization": f"Bearer {token}"},
        list_field="data",
        name_field="name",
        name_parameter=None,
        list_parameters={"per_page": "1000"},
        total_path=("meta", "total"),
    )


@dataclass(frozen=True)
class Server:
    """The server to delete: its cloud and its name there."""

    cloud: Cloud
    name: str


Uploader = Callable[[Path], int]


def harbor_upload(job: Path) -> int:
    """Upload one job folder to Harbor Hub as a private job, and return Harbor's exit status."""
    # A timer starts this with a bare PATH, so Harbor is found beside this package's Python.
    harbor = Path(sys.executable).parent / "harbor"
    return subprocess.run([str(harbor), "upload", str(job), "--private"], check=False).returncode


# The job-level files Harbor puts in a job's archive beside its trials.
JOB_FILES = ("config.json", "lock.json", "result.json", "analysis.md", "job.log")
# Written in a job folder whose files went up alone, with each file's hash. Harbor Hub can't
# replace that archive, so a later run of the batch's end can tell when it went stale.
FILES_ALONE_MARK = ".halter-job-files-alone.json"

TrialCheck = Callable[[Path], bool]


def _job_file_hashes(job: Path) -> dict[str, str]:
    """The sha256 of each job-level file the job folder has."""
    return {
        name: hashlib.sha256((job / name).read_bytes()).hexdigest()
        for name in JOB_FILES
        if (job / name).is_file()
    }


def _stale_since_files_alone(job: Path) -> bool:
    """Say whether the job's files changed since they went up alone, naming the job if so."""
    mark = job / FILES_ALONE_MARK
    if not mark.is_file():
        return False
    try:
        if json.loads(mark.read_text()) == _job_file_hashes(job):
            return False
    # A mark or a job file that can't be read is a doubt, and a doubt keeps the server.
    except (OSError, ValueError):
        pass
    print(
        f"halter-end-batch: {job.name}: its job files changed since they went up alone, and "
        "Harbor Hub can't replace that archive, so the server is kept to copy them by hand"
    )
    return True


def _upload_files_alone(job: Path, upload: Uploader, scratch: Path) -> int:
    """Upload a copy of the job's own files without its trials, and mark the job when it works."""
    alone = scratch / job.name
    try:
        alone.mkdir(parents=True)
        for name in JOB_FILES:
            if (job / name).is_file():
                shutil.copy2(job / name, alone / name)
    except OSError as error:
        print(f"halter-end-batch: {job.name}: its job files could not be copied: {error}")
        return 1
    status = upload(alone)
    if status != 0:
        return status
    try:
        (job / FILES_ALONE_MARK).write_text(json.dumps(_job_file_hashes(job)))
    except OSError as error:
        print(f"halter-end-batch: {job.name}: the mark of its upload could not be written: {error}")
        return 1
    print(
        f"halter-end-batch: {job.name}: its archive holds only its job files, and each "
        "trial is on Harbor Hub on its own"
    )
    return 0


def upload_with_fallback(
    job: Path, upload: Uploader, lacks_only_job_files: TrialCheck, scratch: Path
) -> int:
    """Upload a job, and when Harbor Hub refuses its archive, upload its job files alone.

    A failed upload is tried once more, since the failure may pass. Harbor Hub can refuse a large
    job's archive after taking every trial on its own. When it then holds every trial and no
    archive of the job, the job's own files are uploaded again without the trials, as a small
    archive, and the job is whole on Harbor Hub. Returns 0 then, and otherwise a failed upload's
    status, which keeps the server. A job whose files went up alone and changed since is kept too.
    """
    status = upload(job)
    if status != 0:
        print(f"halter-end-batch: {job.name}: upload failed with status {status}, trying again")
        status = upload(job)
    if status == 0:
        return 1 if _stale_since_files_alone(job) else 0
    if not lacks_only_job_files(job):
        return status
    return _upload_files_alone(job, upload, scratch)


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
    # Harbor keeps its own state in dot folders, such as .harbor-upload, and never names a trial so.
    return [
        f"{job.name}/{trial.name}"
        for job in jobs
        for trial in sorted(job.iterdir())
        if trial.is_dir() and not trial.name.startswith(".") and not (trial / RESULT_FILE).is_file()
    ]


def upload_all(jobs: Sequence[Path], upload: Uploader) -> None:
    """Upload every job, and refuse if any upload failed, naming each one."""
    failed = [job.name for job in jobs if upload(job) != 0]
    if failed:
        raise Refused(f"upload failed for {', '.join(failed)}")


def _request(cloud: Cloud, method: str, url: str) -> bytes:
    request = urllib.request.Request(url, method=method, headers=cloud.headers)
    try:
        with urllib.request.urlopen(request, timeout=HTTP_SECONDS) as response:
            return response.read()
    except urllib.error.HTTPError as error:
        raise Refused(f"{cloud.title} answered {method} {url} with HTTP {error.code}") from None
    except (urllib.error.URLError, TimeoutError) as error:
        raise Refused(f"{cloud.title} could not be reached: {error}") from None


def server_id(server: Server) -> str:
    """Return the id of the one server on the cloud with exactly this name."""
    cloud = server.cloud
    parameters = dict(cloud.list_parameters)
    if cloud.name_parameter is not None:
        parameters[cloud.name_parameter] = server.name
    query = urllib.parse.urlencode(parameters)
    body = _request(cloud, "GET", f"{cloud.servers_url}?{query}")
    try:
        answer = json.loads(body)
        listed = answer[cloud.list_field]
        ids = [str(entry["id"]) for entry in listed if entry[cloud.name_field] == server.name]
        total = len(listed)
        for key in cloud.total_path:
            answer = answer[key]
        if cloud.total_path:
            total = answer
    except (ValueError, KeyError, TypeError):
        raise Refused(f"{cloud.title}'s server list could not be read") from None
    if total != len(listed):
        raise Refused(f"{cloud.title} lists {len(listed)} of {total} servers on one page")
    if len(ids) != 1:
        raise Refused(f"{len(ids)} servers on {cloud.title} are named {server.name}, not 1")
    return ids[0]


def delete_server(server: Server) -> str:
    """Delete the server by its name and return its id."""
    found = server_id(server)
    _request(server.cloud, "DELETE", f"{server.cloud.servers_url}/{found}")
    return found


@dataclass(frozen=True)
class Ended:
    """What a deleted server left behind."""

    server_id: str
    unfinished: list[str]
    masked: list[str]


def mask_job_secrets(jobs: Path, secrets: Sequence[str]) -> list[str]:
    """Replace each secret with `<key>` in the plain files under `jobs`, and name those files."""
    try:
        return mask_secrets(jobs, secrets)
    except Unreadable as error:
        raise Refused(f"jobs not searched for keys: {error}") from None


def refuse_secrets(jobs: Path, secrets: Sequence[str]) -> None:
    """Refuse when a file under `jobs` holds a secret, is a link or can't be searched, by name."""
    try:
        holding = files_holding(jobs, secrets)
    except Unreadable as error:
        raise Refused(f"jobs not searched for keys: {error}") from None
    if holding:
        raise Refused(f"a key or a link is in {', '.join(holding)}")


def end_batch(jobs: Path, server: Server, upload: Uploader, secrets: Sequence[str] = ()) -> Ended:
    """Upload every job folder under `jobs`, then delete the server and say what was lost.

    Each of `secrets` in a plain job file is first replaced with `<key>`. Nothing is uploaded and
    the server is kept while any job name or file still holds one, or a job file is a link.
    """
    folders = job_folders(jobs)
    masked = mask_job_secrets(jobs, secrets)
    refuse_secrets(jobs, secrets)
    unfinished = unfinished_trials(folders)
    upload_all(folders, upload)
    return Ended(server_id=delete_server(server), unfinished=unfinished, masked=masked)


# The settings each cloud needs, besides HALTER_CLOUD and HALTER_SERVER_NAME.
CLOUD_SETTINGS = {
    "betterstack": ("BETTERSTACK_API_TOKEN", "BETTERSTACK_ZONE"),
    "linode": ("LINODE_TOKEN",),
    "scaleway": ("SCW_SECRET_KEY", "SCW_DEFAULT_ZONE"),
    "vultr": ("VULTR_API_KEY",),
}


def _server_from_environment() -> Server:
    cloud_name = os.environ.get("HALTER_CLOUD", "")
    if cloud_name not in CLOUD_SETTINGS:
        raise Refused(f"HALTER_CLOUD is {cloud_name!r}, not one of {', '.join(CLOUD_SETTINGS)}")
    names = (*CLOUD_SETTINGS[cloud_name], "HALTER_SERVER_NAME")
    missing = [name for name in names if not os.environ.get(name)]
    if missing:
        raise Refused(f"not set: {', '.join(missing)}")
    return Server(cloud=_cloud(cloud_name), name=os.environ["HALTER_SERVER_NAME"])


def _cloud(cloud_name: str) -> Cloud:
    if cloud_name == "betterstack":
        return betterstack(
            BETTERSTACK_API, os.environ["BETTERSTACK_ZONE"], os.environ["BETTERSTACK_API_TOKEN"]
        )
    if cloud_name == "linode":
        return linode(LINODE_API, os.environ["LINODE_TOKEN"])
    if cloud_name == "scaleway":
        return scaleway(SCALEWAY_API, os.environ["SCW_DEFAULT_ZONE"], os.environ["SCW_SECRET_KEY"])
    return vultr(VULTR_API, os.environ["VULTR_API_KEY"])


def main(argv: Sequence[str] | None = None) -> int:
    """Run `halter-end-batch JOBS`. Exit 0 once the server is deleted, 1 when it is kept."""
    parser = argparse.ArgumentParser(prog="halter-end-batch", description=__doc__)
    parser.add_argument("jobs", type=Path, help="the folder Harbor writes job folders into")
    parser.add_argument(
        "--secret-settings",
        type=Path,
        action="append",
        default=[],
        help="a NAME=value file whose values must not be uploaded; may be given again",
    )
    arguments = parser.parse_args(argv)
    try:
        secrets = [
            value
            for settings in arguments.secret_settings
            for value in secrets_from_settings(settings)
        ]
        with tempfile.TemporaryDirectory(prefix="halter-job-files-") as scratch:

            def upload(job: Path) -> int:
                return upload_with_fallback(
                    job, harbor_upload, lacks_only_its_job_files, Path(scratch)
                )

            ended = end_batch(arguments.jobs, _server_from_environment(), upload, secrets)
    except (Unreadable, Refused) as refusal:
        print(f"halter-end-batch: server kept: {refusal}", file=sys.stderr)
        return 1
    if ended.masked:
        print(f"halter-end-batch: key replaced with <key> in {', '.join(ended.masked)}")
    print(f"halter-end-batch: jobs uploaded, server {ended.server_id} deleted")
    if ended.unfinished:
        print(f"halter-end-batch: unfinished, not uploaded: {', '.join(ended.unfinished)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
