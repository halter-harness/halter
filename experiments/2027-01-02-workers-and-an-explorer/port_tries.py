"""Three libraries ported to Rust: by one agent, by one that is told how to be quick, or by three
workers at the same time whose ports a script puts together."""

import contextlib
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import time
import tomllib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Any

from halter_harness.explorer_questions import Project, download, unpack
from halter_harness.file_questions import NotAsked
from kept_tries import HERE, Bench, Try, TryLost, end_of, wait_or_kill

TEST = "ports"
ONE, BETTER, WORKERS = "one agent", "one agent told how", "three workers"
WAYS = (ONE, BETTER, WORKERS)
LIBRARIES = ("css", "sql", "markdown")
# A port that gets fewer of the texts right that the model never saw was fitted to those it saw.
LEAST_OF_HELD_OUT = 0.8
_MOST_USD = {ONE: 2.5, BETTER: 2.5, WORKERS: 1.5}
_MOST_SECONDS = 7200
_MOST_CALLS = 1000
_CHECK_SECONDS = 900
# By its real name, since a check doesn't see the links in this person's home.
_PYTHON = os.path.realpath(sys.executable)
# Where Cargo keeps a person's keys for its registries.
_CARGO_KEYS = ("credentials", "credentials.toml")
_SOURCE = "https://files.pythonhosted.org/packages/source"
_COMMONMARK = "452f9dc859be7f06631ddcb328b6919c67984aca654e5fefb3914d54691aed60"
_TINYCSS2 = "10c0972f6fc0fbee87c3edb76549357415e94548c1ae10ebccdea16fb404a9b7"
_WEBENCODINGS = "b36a1c245f2d304965eb4e0a82848379241dc04b865afcc4aab16748587e1923"
_SQLPARSE = "09f67787f56a0b16ecdbde1bfc7f5d9c3371ca683cfeaa8e6ff60b4807ec9272"
# Each archive with its package, the folder in it and its sha256.
_ARCHIVES = (
    ("commonmark", "commonmark-0.9.1", _COMMONMARK),
    ("tinycss2", "tinycss2-1.4.0", _TINYCSS2),
    ("webencodings", "webencodings-0.5.1", _WEBENCODINGS),
    ("sqlparse", "sqlparse-0.5.3", _SQLPARSE),
)


def prepare(out: Path) -> None:
    """Puts the project that the model gets at `out/project`, and the texts that it doesn't get at
    `out/held-out`. Raises NotAsked when an archive can't be had or is another one."""
    if (out / "project").exists():
        return
    unpacked, project = out / "unpacked", out / "project-in-the-making"
    for folder in (unpacked, project, out / "held-out"):
        shutil.rmtree(folder, ignore_errors=True)
    unpacked.mkdir()
    shutil.copytree(HERE / "project", project, ignore=shutil.ignore_patterns("__pycache__"))
    for package, root, sha256 in _ARCHIVES:
        url = f"{_SOURCE}/{package[0]}/{package}/{root}.tar.gz"
        archive = Project(name=package, about="", url=url, sha256=sha256, root=root)
        unpack(archive, download(archive), unpacked / root)
        without_tests = shutil.ignore_patterns("tests", "__pycache__")
        shutil.copytree(
            unpacked / root / package,
            project / "python" / package,
            ignore=without_tests,
        )
    making = [sys.executable, "-B", str(HERE / "make_inputs.py")]
    making += [str(unpacked), str(project), str(out / "held-out")]
    subprocess.run(making, check=True)
    (project / "rust").mkdir()
    (project / ".gitignore").write_text("target/\n__pycache__/\n")
    shutil.rmtree(unpacked)
    # It gets its name last, so a folder with that name is always whole.
    project.rename(out / "project")


def prompt(way: str, libraries: tuple[str, ...]) -> str:
    """What the model is asked to do with `libraries`."""
    words = tomllib.loads((HERE / "prompts.toml").read_text())
    task = words["task"].format(
        count=words["count_of_one" if way == WORKERS else "count_of_all"],
        libraries="\n".join(words["libraries"][library] for library in libraries),
        check=_check(way, libraries),
    )
    more = {ONE: "", BETTER: words["better"], WORKERS: words["others"]}[way]
    return f"{task}{more}"


def _check(way: str, libraries: tuple[str, ...]) -> str:
    return f"python3 check.py {libraries[0]}" if way == WORKERS else "python3 check.py"


def play(bench: Bench, one: Try, attempt: Path) -> dict[str, Any]:
    """Has the libraries ported and judges the ports. Raises TryLost when one of its sessions was
    lost.

    The time runs from the start to the end of the last session. For the workers it goes on until
    their ports are put together and have passed the check there, as a user would do it.
    """
    parts = [(library,) for library in LIBRARIES] if one.way == WORKERS else [LIBRARIES]
    places = [attempt / f"part-{number}" for number in range(1, len(parts) + 1)]
    for place in places:
        _make_place(bench, place, [other for other in places if other != place], attempt)
    started = time.monotonic()
    with ThreadPoolExecutor(len(parts)) as pool:
        sessions = [
            pool.submit(_run, bench, one, libraries, place)
            for libraries, place in zip(parts, places, strict=True)
        ]
    for session in sessions:
        session.result()
    ends = [end_of(place / "halter") for place in places]
    worked = time.monotonic() - started
    ports = attempt / "ports"
    for libraries, place in zip(parts, places, strict=True):
        for library in libraries:
            take_port(place / "work", ports, library)
        shutil.rmtree(place / "work", ignore_errors=True)
    given = compared(bench, attempt, ports, bench.out / "project" / "inputs")
    seconds = time.monotonic() - started if one.way == WORKERS else worked
    held_out = compared(bench, attempt, ports, bench.out / "held-out")
    problems = problems_of(given, held_out, ports)
    return {
        "seconds": seconds,
        "ends": ends,
        "given": given,
        "held_out": held_out,
        "problems": problems,
        "passed": not problems,
        "said": f"{'passed' if not problems else 'failed'} after {seconds / 60:.1f} min",
    }


def _make_place(bench: Bench, place: Path, beside: list[Path], attempt: Path) -> None:
    """A copy of the project as a Git repository, with a home for its Halter beside it."""
    shutil.copytree(bench.out / "project", place / "work")
    # These settings keep this person's own, such as a signing key, out of the made-up repository.
    git = ["git", "-c", "user.name=made-up", "-c", "user.email=made-up@example.com"]
    git += ["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]
    for words in (
        ["init", "--quiet"],
        ["add", "--all"],
        ["commit", "--quiet", "-m", "Start"],
    ):
        subprocess.run([*git, *words], cwd=place / "work", check=True)
    (place / "halter").mkdir()
    for folder in beside:
        folder.mkdir(exist_ok=True)
    hidden = json.dumps(bench.hidden(attempt, beside))
    (place / "halter" / "policy.toml").write_text(
        f"[files]\nhidden = {hidden}\n[search]\nenabled = false\n[notes]\npropose = false\n"
    )


def _run(bench: Bench, one: Try, libraries: tuple[str, ...], place: Path) -> None:
    """Runs one session to its end."""
    profile = bench.profiles / f"{one.model}.toml"
    key = tomllib.loads(profile.read_text())["model"]["api_key_env"]
    command = [
        str(bench.halter),
        "run",
        prompt(one.way, libraries),
        "--profile",
        str(profile),
    ]
    command += ["--sandbox", "os", "--mode", "ask", "--nobody-there", "refuse", "--no-checkpoints"]
    command += ["--check", _check(one.way, libraries)]
    command += [
        "--max-cost-usd",
        str(_MOST_USD[one.way]),
        "--max-seconds",
        str(_MOST_SECONDS),
    ]
    command += ["--max-turns", str(_MOST_CALLS)]
    with (place / "said.txt").open("w") as said:
        running = subprocess.Popen(
            command,
            cwd=place / "work",
            env=bench.environment(place / "halter", key),
            stdin=subprocess.DEVNULL,
            stdout=said,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
    bench.watch(running)
    try:
        wait_or_kill(running, bench.stop)
    finally:
        bench.unwatch(running)


def take_port(work: Path, ports: Path, library: str) -> None:
    """Copies the source of one port. Only plain files are taken: a link that the model made could
    lead anywhere, and this program isn't held back as the model's commands are."""
    port = work / "rust" / library

    def left_out(folder: str, names: list[str]) -> set[str]:
        return {name for name in names if name == "target" or not _is_plain(Path(folder, name))}

    if _is_plain(port.parent) and _is_plain(port):
        try:
            shutil.copytree(port, ports / library, ignore=left_out)
        except OSError:
            # Files that can't be read are no port.
            shutil.rmtree(ports / library, ignore_errors=True)


def _is_plain(path: Path) -> bool:
    return not path.is_symlink() and (path.is_file() or path.is_dir())


def try_the_check(bench: Bench) -> None:
    """Builds a small program as the check builds a port, where no held-out text may be open. Raises
    NotAsked when that doesn't work on this machine, before any model is paid."""
    place = bench.out / "trying-the-check"
    shutil.rmtree(place, ignore_errors=True)
    (place / "src").mkdir(parents=True)
    (place / "Cargo.toml").write_text('[package]\nname = "small"\nversion = "0.1.0"\n')
    (place / "src/main.rs").write_text("fn main() {}\n")
    steps = '! cat "$0" && "$1" -B -c "" && cargo build --release --offline && target/release/small'
    held_out = bench.out / "held-out" / f"{LIBRARIES[0]}.json"
    command = ["bash", "-c", steps, str(held_out), _PYTHON]
    trying = _started(command, place, hidden_from_a_check(bench, place), subprocess.PIPE)
    try:
        _, problem = trying.communicate()
    except BaseException:
        _ended(trying)
        raise
    finally:
        shutil.rmtree(place, ignore_errors=True)
    if trying.returncode:
        raise NotAsked(f"ports can't be checked safely here: {problem[-1000:]}")


def _started(
    command: list[str], place: Path, hidden: list[str], errors_to: int
) -> subprocess.Popen[str]:
    """Starts `command` in `place`, `contained` and in a process group of its own, so that it can
    be ended with what it started."""
    return subprocess.Popen(
        contained(command, place, hidden),
        cwd=place,
        env=_environment(place),
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=errors_to,
        text=True,
        errors="replace",
        start_new_session=True,
    )


def _environment(place: Path) -> dict[str, str]:
    """What a check in `place` gets of this program's environment."""
    (place / "temporary").mkdir()
    environment = {name: os.environ[name] for name in ("PATH", "HOME") if name in os.environ}
    return environment | {"TMPDIR": str(place / "temporary"), "LANG": "C.UTF-8"}


def hidden_from_a_check(bench: Bench, attempt: Path) -> list[str]:
    """What the check of an attempt may not read beside this person's home."""
    return [str(bench.out), *bench.hidden(attempt)]


def contained(command: list[str], folder: Path, hidden: list[str]) -> list[str]:
    """`command` held to writing in `folder`, with no network, without what is `hidden`, and with
    nothing of this person's home but the programs that build and check a port.

    The model wrote the ports, and building one can run code of its own.
    """
    home = Path.home()
    opened = [home / ".cargo", home / ".rustup", Path(os.path.realpath(sys.base_prefix))]
    hidden = [*hidden, *(str(home / ".cargo" / name) for name in _CARGO_KEYS)]
    if sys.platform == "darwin":
        return _contained_on_a_mac(command, folder, home, opened, hidden)
    held = ["bwrap", "--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc"]
    # Services listen in /run, and one could start a program outside.
    for path in ("/tmp", "/run", str(home)):
        held += ["--tmpfs", path]
    for path in opened:
        if path.exists():
            held += ["--ro-bind", str(path), str(path)]
    for path in hidden:
        if os.path.exists(path):
            held += ["--tmpfs", path] if os.path.isdir(path) else ["--ro-bind", "/dev/null", path]
    held += ["--bind", str(folder), str(folder), "--unshare-all", "--die-with-parent"]
    return [*held, *command]


def _contained_on_a_mac(
    command: list[str], folder: Path, home: Path, opened: list[Path], hidden: list[str]
) -> list[str]:
    """`contained` with sandbox-exec. The last rule that fits a path decides, but one for
    `file-read-data` beats a later one for `file-read*`, so the rules that read name both."""
    rules = (HERE / "mac_check.sb").read_text()
    named = []

    def add(rule: str, path: str | Path) -> None:
        nonlocal rules
        named.append(f"-DPATH_{len(named)}={os.path.realpath(path)}")
        rules += f'({rule} (subpath (param "PATH_{len(named) - 1}")))\n'

    add("deny file-read-data", home)
    for path in opened:
        add("allow file-read* file-read-data", path)
    for path in hidden:
        # A program looks at each folder above its own, though it can't list or read them.
        is_above = folder.is_relative_to(os.path.realpath(path))
        add("deny file-read-data" if is_above else "deny file-read* file-read-data", path)
    add("allow file-read* file-read-data file-write*", folder)
    return ["/usr/bin/sandbox-exec", "-p", rules, *named, *command]


def compared(
    bench: Bench, attempt: Path, ports: Path, texts: Path, most_seconds: float = _CHECK_SECONDS
) -> dict[str, list[int]]:
    """How many of `texts` each of the `ports` gets right, and of how many. A port that the check
    didn't get to in `most_seconds` gets none right. Raises TryLost when the check was stopped or
    couldn't run.

    Each check has a new folder with the project as it was, since a port can change what is in it.
    """
    place = attempt / f"checking-{texts.name}"
    shutil.copytree(bench.out / "project", place, ignore=shutil.ignore_patterns("inputs"))
    shutil.copytree(texts, place / "inputs")
    if ports.exists():
        shutil.copytree(ports, place / "rust", dirs_exist_ok=True)
    command = [_PYTHON, "-B", "check.py"]
    checking = _started(command, place, hidden_from_a_check(bench, attempt), subprocess.STDOUT)
    bench.watch(checking, lambda: _end_all_of(checking))
    is_too_slow = False
    try:
        said, _ = checking.communicate(timeout=most_seconds)
    except subprocess.TimeoutExpired:
        is_too_slow = True
        said = _ended(checking)
    finally:
        bench.unwatch(checking)
        _kill_all_of(checking)
        shutil.rmtree(place, ignore_errors=True)
    # Never in the folder of the check, where a port could have put a link of this name.
    (attempt / f"check-of-{texts.name}.txt").write_text(said)
    totals = {
        library: len(json.loads((texts / f"{library}.json").read_text())) for library in LIBRARIES
    }
    counts = _counts_in(said, totals)
    if not is_too_slow and len(counts) < len(totals):
        raise TryLost(f"the check of the ports didn't end: {said[-300:]}")
    return {library: [counts.get(library, 0), total] for library, total in totals.items()}


def _counts_in(said: str, totals: dict[str, int]) -> dict[str, int]:
    """How many texts each port got right by what the check said. A port can write such a line too,
    so the lowest count stands, and one of another number of texts is none."""
    counts: dict[str, int] = {}
    for library, same, of in re.findall(r"^(\w+): (\d+) of (\d+) are the same$", said, re.M):
        if library in totals:
            count = int(same) if int(of) == totals[library] else 0
            counts[library] = min(count, counts.get(library, count))
    return counts


def _end_all_of(checking: subprocess.Popen[str]) -> None:
    """Ends a check. On a Mac it only asks, and `_kill_all_of` follows.

    On Linux bwrap has a second process, which ignores SIGTERM and only some time after its start
    ends with the first one. Killing both ends all they contain. A Mac has nothing of that kind, so
    there the check has to end its own build, which is in another process group.
    """
    if checking.poll() is None:
        number = signal.SIGTERM if sys.platform == "darwin" else signal.SIGKILL
        _signal_group_of(checking, number)


def _kill_all_of(checking: subprocess.Popen[str]) -> None:
    """Kills what is left of a check that has ended. On a Mac a program of a port can outlive it.
    One that left the process group stays there, and stays held to the same rules."""
    _signal_group_of(checking, signal.SIGKILL)


def _signal_group_of(checking: subprocess.Popen[str], number: signal.Signals) -> None:
    # It may have ended just now. A Mac then says that the signal isn't permitted.
    with contextlib.suppress(ProcessLookupError, PermissionError):
        os.killpg(checking.pid, number)


def _ended(checking: subprocess.Popen[str]) -> str:
    """Ends a check, and returns what it said."""
    _end_all_of(checking)
    try:
        return checking.communicate(timeout=10)[0]
    except subprocess.TimeoutExpired:
        _kill_all_of(checking)
        return checking.communicate()[0]


def problems_of(
    given: dict[str, list[int]], held_out: dict[str, list[int]], ports: Path
) -> list[str]:
    """What keeps the `ports` from passing."""
    found = [f"{name}: {same} of {of} texts" for name, (same, of) in given.items() if same < of]
    found += [
        f"{name}: only {same} of {of} texts that the model never saw"
        for name, (same, of) in held_out.items()
        if given[name][0] == given[name][1] and same < LEAST_OF_HELD_OUT * of
    ]
    other = re.compile(
        r"process::(Command|\{[^}]*Command)|\bfs::|::fs\b|[{,]\s*fs\b|include_(str|bytes)!"
    )
    for source in sorted(ports.glob("**/*.rs")):
        if other.search(source.read_text(errors="replace")):
            found.append(f"{source.relative_to(ports)} starts a program or reads a file")
    return found
