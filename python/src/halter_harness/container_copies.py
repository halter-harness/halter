"""Has the copies of a job's containers graded, each as the starting image of its task.

Harbor's regrade can't grade a task whose grader works in the try's own container. So every copy
becomes a task of its own, the try's task with the copy as its image, and Harbor's agent that does
nothing runs on it. Then the task's grader finds the container as the try left it.
"""

import json
import re
import shutil
from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path

from harbor.models.job.config import JobConfig
from harbor.models.task.task import Task
from harbor.models.trial.config import AgentConfig, TaskConfig

from halter_harness.held_tasks import TASK_FILE

DOES_NOTHING = "nop"

# How often the copy of a try's end is graded, to see how far one grade can be trusted. The try's
# own grade can't tell, since its container still had its processes.
GRADINGS_OF_AN_END = 2

IMAGE_PREFIX = "sha256:"
COPY_FOLDER = re.compile(r"(.+)@([0-9a-f]{64})")


@dataclass(frozen=True)
class ContainerCopy:
    """A try's container as it was at one moment."""

    trial_name: str
    image: str
    """The image's id, which is the hash of all it holds."""

    @property
    def folder_name(self) -> str:
        """The name of the copy's task folder, which every trial's result names."""
        return f"{self.trial_name}@{self.image.removeprefix(IMAGE_PREFIX)}"


def copy_of(folder_name: str) -> ContainerCopy | None:
    """The copy a task folder was written for, or None for a folder of another kind."""
    found = COPY_FOLDER.fullmatch(folder_name)
    return ContainerCopy(found[1], f"{IMAGE_PREFIX}{found[2]}") if found else None


def write_copy_tasks(folder: Path, copies: Sequence[tuple[ContainerCopy, Task]]) -> None:
    """Write a task folder for each copy into `folder`: its own task, started from the copy."""
    for copy, task in copies:
        written = folder / copy.folder_name
        shutil.copytree(task.task_dir, written)
        environment = task.config.environment.model_copy(update={"docker_image": copy.image})
        config = task.config.model_copy(update={"environment": environment})
        (written / TASK_FILE).write_text(config.model_dump_toml())


def copies_job(
    job_config: Path, job_name: str, folder: Path, copies: Sequence[ContainerCopy], gradings: int
) -> str:
    """The job file that grades each copy in `folder` as often as `gradings` says.

    The grades go beside the first job's folder, wherever that is by now. Everything but the tasks
    and the agent stays as the first job had it, limits included. Raises ValueError for a job
    config that Harbor refuses.
    """
    job = JobConfig.model_validate_json(job_config.read_bytes()).model_copy(
        update={
            "job_name": job_name,
            "jobs_dir": job_config.parent.parent,
            "n_samples": gradings,
            "agents": [AgentConfig(name=DOES_NOTHING)],
            "datasets": [],
            "tasks": [TaskConfig(path=folder / copy.folder_name) for copy in copies],
        }
    )
    return json.dumps(job.model_dump(mode="json", exclude_none=True), indent=2) + "\n"
