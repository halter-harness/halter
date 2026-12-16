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
    records. Its project is its family when the map names one, otherwise the repository its
    metadata names, otherwise the task alone. A folder with no task, a task that Harbor can't
    load and two folders with one task name are refused.
    """
    reasons: list[str] = []
    tasks: dict[str, PoolTask] = {}
    for task_file in sorted(dataset.tasks_folder.glob(f"*/{TASK_FILE}")):
        try:
            task = Task(task_file.parent, disable_verification=True)
        except (OSError, ValueError, ValidationError) as error:
            reasons.append(f"{task_file.parent}: Harbor can't load the task: {error}")
            continue
        if task.name in tasks:
            reasons.append(f"{task_file.parent}: a second folder for {task.name}")
            continue
        content_hash, _ = Packager.compute_content_hash(task_file.parent)
        tasks[task.name] = PoolTask(
            benchmark=dataset.benchmark,
            name=task.name,
            digest=f"sha256:{content_hash}",
            project=family_of.get((dataset.benchmark, task.name)) or _repository(task) or task.name,
        )
    if not tasks and not reasons:
        reasons.append(f"{dataset.tasks_folder}: holds no folder with a {TASK_FILE}")
    if reasons:
        return PoolRefused(tuple(reasons))
    return tuple(tasks[name] for name in sorted(tasks))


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
