"""Finds the tasks a job names in a folder of tasks, each with the content the job expects."""

import tomllib
from collections.abc import Mapping
from pathlib import Path

from harbor.environments.definition import should_upload_environment_dir
from harbor.models.task.task import Task
from harbor.models.task.verifier_mode import task_has_any_separate_verifier
from harbor.publisher.packager import Packager
from pydantic import ValidationError

from halter_harness.kept_work import SHARED, KeptAs

TASK_FILE = "task.toml"
PATCH_ARTIFACT = "/logs/artifacts/model.patch"
COMPOSE_FILE = Path("environment", "docker-compose.yaml")


def held_tasks(folder: Path, wanted: Mapping[str, str]) -> tuple[dict[str, Task], list[str]]:
    """Return the tasks in `folder` by name, and why any of them can't be used.

    `wanted` gives each task's digest, so a job never runs or grades a task that changed since.
    """
    tasks: dict[str, Task] = {}
    seen: set[str] = set()
    problems = []
    for task_file in sorted(folder.glob(f"*/{TASK_FILE}")):
        # Only the wanted tasks are loaded, so a broken task nobody asks for can't refuse the
        # job. A task.toml that can't be read names no task, and a wanted task left unfound that
        # way is reported as missing.
        try:
            name = tomllib.loads(task_file.read_text()).get("task", {}).get("name")
        except (OSError, tomllib.TOMLDecodeError):
            continue
        if name not in wanted:
            continue
        seen.add(name)
        try:
            task = Task(task_file.parent, disable_verification=True)
        except (OSError, ValueError, ValidationError) as error:
            problems.append(f"{task_file.parent}: Harbor can't load {name}: {error}")
            continue
        content_hash, _ = Packager.compute_content_hash(task_file.parent)
        if f"sha256:{content_hash}" != wanted[name]:
            problems.append(f"{task_file.parent}: {name} differs from the version the job names")
        else:
            tasks[name] = task
    problems += [f"{folder}: holds no folder for {name}" for name in wanted if name not in seen]
    return tasks, problems


def graded_by(task: Task) -> KeptAs | None:
    """What the task's grader looks at, or None when no state of a try can be kept for it.

    A DeepSWE task's grader is given the patch of the work. Any other can be given a copy of the
    container, but only when it works in there, finds all it needs on the container's own disk, and
    Harbor starts that container without writing the task's first files into it.
    """
    sources = [
        artifact if isinstance(artifact, str) else artifact.source
        for artifact in task.config.artifacts
    ]
    if PATCH_ARTIFACT in sources:
        return KeptAs.PATCH
    alone = not (task.task_dir / COMPOSE_FILE).exists()
    on_its_disk = not any(source.startswith(SHARED) for source in sources)
    written_over = should_upload_environment_dir(
        task.paths.environment_dir, docker_image=task.config.environment.docker_image or "a copy"
    )
    in_there = not task_has_any_separate_verifier(task.config)
    whole = alone and on_its_disk and in_there and not written_over
    return KeptAs.CONTAINER if whole else None
