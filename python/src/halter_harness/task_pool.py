"""Read a benchmark's task folders into the facts a split needs: name, digest and project."""

from dataclasses import dataclass
from pathlib import Path

from harbor.models.dataset.manifest import DatasetInfo, DatasetManifest, DatasetTaskRef
from harbor.models.task.task import Task
from harbor.publisher.packager import Packager
from pydantic import ValidationError

TASK_FILE = "task.toml"


@dataclass(frozen=True)
class Dataset:
    """One benchmark's dataset as the owner names it, and the folder that holds its tasks."""

    benchmark: str
    name: str
    version: str
    tasks_folder: Path


@dataclass(frozen=True)
class PoolTask:
    """One task of the pool, with the project its tasks are kept together by."""

    benchmark: str
    name: str
    digest: str
    project: str


@dataclass(frozen=True)
class PoolRefused:
    """A tasks folder that can't be read, with every reason found."""

    reasons: tuple[str, ...]


def read_pool(
    dataset: Dataset, family_of: dict[tuple[str, str], str]
) -> tuple[PoolTask, ...] | PoolRefused:
    """Read every task in the dataset's folder, sorted by name.

    A task's digest is Harbor's content hash of its folder, the same one a trial's lock
    records. Tasks share a project when they share a family or the repository their metadata
    names, directly or through other tasks, and a task with neither is its own project. A
    folder with no task, a task that Harbor can't load and two folders with one task name are
    refused.
    """
    reasons: list[str] = []
    found: dict[str, tuple[str, list[str]]] = {}
    for task_file in sorted(dataset.tasks_folder.glob(f"*/{TASK_FILE}")):
        try:
            task = Task(task_file.parent, disable_verification=True)
        except (OSError, ValueError, ValidationError) as error:
            reasons.append(f"{task_file.parent}: Harbor can't load the task: {error}")
            continue
        if task.name in found:
            reasons.append(f"{task_file.parent}: a second folder for {task.name}")
            continue
        content_hash, _ = Packager.compute_content_hash(task_file.parent)
        family = family_of.get((dataset.benchmark, task.name))
        groups = [key for key in (family, _repository(task)) if key is not None]
        found[task.name] = (f"sha256:{content_hash}", groups)
    if not found and not reasons:
        reasons.append(f"{dataset.tasks_folder}: holds no folder with a {TASK_FILE}")
    if reasons:
        return PoolRefused(tuple(reasons))
    project_of = _projects({name: groups for name, (_, groups) in found.items()})
    return tuple(
        PoolTask(dataset.benchmark, name, found[name][0], project_of[name])
        for name in sorted(found)
    )


def _projects(groups_of: dict[str, list[str]]) -> dict[str, str]:
    """Name each task's project: every family and repository joined to it through any task.

    A family that covers part of a repository pulls the rest of that repository in, so no
    shared material can end up on both sides of the split. A project is named by its families
    and repositories in sorted order, and a task with none is named after itself.
    """
    parent: dict[str, str] = {}

    def root(key: str) -> str:
        while parent.setdefault(key, key) != key:
            key = parent[key]
        return key

    for groups in groups_of.values():
        for other in groups[1:]:
            parent[root(other)] = root(groups[0])
    members: dict[str, set[str]] = {}
    for groups in groups_of.values():
        for key in groups:
            members.setdefault(root(key), set()).add(key)
    return {
        name: " + ".join(sorted(members[root(groups[0])])) if groups else name
        for name, groups in groups_of.items()
    }


def dataset_content_digest(dataset: Dataset, tasks: tuple[PoolTask, ...]) -> str:
    """Harbor's content hash of a dataset made of these tasks, with no extra files."""
    manifest = DatasetManifest(
        dataset=DatasetInfo(name=dataset.name, version=dataset.version),
        tasks=[DatasetTaskRef(name=task.name, digest=task.digest) for task in tasks],
    )
    return f"sha256:{manifest.compute_content_hash()}"


def _repository(task: Task) -> str | None:
    """The repository a task's metadata names, without its scheme or `.git`, in lower case."""
    url = task.config.metadata.get("repository_url")
    if not isinstance(url, str) or not url.strip():
        return None
    address = url.strip().lower().split("://", 1)[-1].rstrip("/")
    return address.removesuffix(".git")
