"""What a finished try saved of its work at the first "done", next to the work it ended with."""

import json
from dataclasses import dataclass
from hashlib import sha256
from pathlib import Path

from halter_harness.first_done import SAVED
from halter_harness.kept_work import END_PATCH, FIRST_PATCH, FOLDER, KeptAs
from halter_harness.trial_files import unreadable_reason

# The patch a DeepSWE task's grader is given, where Harbor keeps it with the trial.
GRADED_PATCH = Path("artifacts", "logs", "artifacts", "model.patch")

RESULT = "result.json"

MOST_PATCH_BYTES = 1 << 30


@dataclass(frozen=True)
class Unchanged:
    """The work was the same at the first "done" and at the end, or the model never said so."""

    done_seq: int | None


@dataclass(frozen=True)
class Changed:
    """The work changed after the first "done", when it was `patch`."""

    done_seq: int
    patch: bytes


@dataclass(frozen=True)
class Copied:
    """The whole container was copied into images of Docker on the machine the try ran on."""

    done_seq: int | None
    first: str
    """The image as it was at the first "done", or the last one when the model never said so."""
    end: str

    @property
    def changed(self) -> bool:
        """Whether anything ran after the first "done"."""
        return self.first != self.end


@dataclass(frozen=True)
class NotSaved:
    """The try has no first state that can be trusted.

    `reason` holds no words that came out of the sandbox, so it can be published.
    """

    reason: str


def first_state(trial_folder: Path) -> Unchanged | Changed | Copied | NotSaved:
    """Read what a trial saved at the first "done".

    A saved patch at the end has to be the patch the grader was given, byte for byte. Otherwise
    its patch at the first "done" isn't one the grader would have been given either. The model could
    change that first patch in the rest of the run, so it has to match the digest in the trial's
    result, which the model could not reach.
    """
    try:
        result = json.loads((trial_folder / RESULT).read_bytes())
        saved = result["agent_result"]["metadata"][SAVED]
        kept_as, done_seq = KeptAs(saved["kept_as"]), saved["done_seq"]
        first, end, problem = saved["first"], saved["end"], saved["problem"]
    except (OSError, ValueError, KeyError, TypeError):
        return NotSaved(f"{RESULT} doesn't tell how the saving went")
    if problem is not None:
        return NotSaved(problem)
    match kept_as:
        case KeptAs.PATCH:
            return _of_patches(trial_folder, done_seq, first)
        case KeptAs.CONTAINER:
            return Copied(done_seq, first if done_seq is not None else end, end)


def _of_patches(
    trial_folder: Path, done_seq: int | None, digest: str | None
) -> Unchanged | Changed | NotSaved:
    saved_in = trial_folder / "agent" / FOLDER
    graded = _read(trial_folder / GRADED_PATCH, trial_folder)
    end = _read(saved_in / END_PATCH, trial_folder)
    if isinstance(graded, NotSaved):
        return graded
    if isinstance(end, NotSaved):
        return end
    if end != graded:
        return NotSaved("the patch saved at the end is not the one the grader was given")
    if done_seq is None:
        return Unchanged(None)
    first = _read(saved_in / FIRST_PATCH, trial_folder)
    if isinstance(first, NotSaved):
        return first
    if sha256(first).hexdigest() != digest:
        return NotSaved(f"{FIRST_PATCH} was changed after it was saved")
    return Unchanged(done_seq) if first == graded else Changed(done_seq, first)


def _read(path: Path, trial_folder: Path) -> bytes | NotSaved:
    reason = unreadable_reason(path, trial_folder, MOST_PATCH_BYTES)
    if reason is not None:
        return NotSaved(f"{path.name} {reason}")
    try:
        return path.read_bytes()
    except OSError as error:
        return NotSaved(f"{path.name} can't be read: {error.strerror}")
