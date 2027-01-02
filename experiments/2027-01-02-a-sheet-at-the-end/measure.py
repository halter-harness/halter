"""Asks whether a sheet of what was asked and what shows it helps a reviewer turn down wrong work.

Run it from the repository's root, first with `first` and then with `full`:

    uv run --project python python \\
        experiments/2027-01-02-a-sheet-at-the-end/measure.py first INPUTS RESULTS

INPUTS is the folder with one file for each session of sessions.jsonl. RESULTS is a folder that gets
answers.jsonl, with one line for each answer, and results.json. `first` goes through twelve sessions
and says what the rest will cost. `full` does the rest. Each goes on where it stopped. Nothing is
asked during DeepSeek's peak hours, and the program stops by itself before the cost cap.
"""

import argparse
import hashlib
import http.client
import json
import os
import random
import re
import sys
import threading
import tomllib
import urllib.request
from collections import defaultdict
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor, as_completed
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

from halter_harness.plain_call import NoRedirect

type Json = dict[str, Any]

HERE = Path(__file__).resolve().parent
CAP_USD = 16.0
# The full run may cost this much more than the first sessions suggest and still end under the cap.
ROOM_IN_THE_PRICE = 1.1
AT_ONCE = 16
FIRST_SESSIONS = 12
MOST_ASKS = 3
# In percent. The sheet can only stop wrong work that the quick reviewer merges without it.
FEWEST_WRONG_MERGED = 25
# A careful review often thinks for more than 16,000 tokens, and a cut one holds no verdict.
MOST_OUTPUT_TOKENS = 64_000
MOST_FAILED = 20
TIMEOUT_SECONDS = 1800
NOT_IN_THE_TASK = "these words are not in the task"
TITLE = "\n# What was asked, and what shows it\n\n"
SEED = 20270102
REDRAWS = 10_000
TRIES = 2
MOST_LOST = 0.05
# The two forms of the sheet: all its lines, or only those that nothing shows.
FORMS = ("sheet", "gaps")
ARMS = ("today", *FORMS)
JUDGES = ("quick", "careful")
# What an answer that never comes or can't be read raises.
BROKEN = (OSError, ValueError, LookupError, TypeError, AttributeError, http.client.HTTPException)
COLOURS = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
# What a failed test run prints. A pipe to `tail` ends with exit code 0 all the same.
FAILED_TESTS = re.compile(r"\b[1-9]\d* (failed|failing|failures?|errors?)\b|\bFAIL(ED|URE)?\b")
# What a failed program prints, and also one that was meant to fail.
ERRORS = re.compile(r"panicked at|Traceback|^error(\[|:)|\bnpm ERR!")

FOR_A_SHEET = """\
The work is over. Write down for the person who asked what shows that it is done.

Go through the task from its first line to its last. List each thing it asks for, the small ones
too: a name, a default, an error, an edge case, something that must stay as it is. At most 40.
For each give:

- "asked": the task's own words, copied exactly, at most 25 words.
- "read_as": how you read them, in at most 20 words, when they can be read in more than one way.
  Otherwise "".
- "shown_by": the number of the command below that showed that exactly this works, or null. It
  counts only when it would have failed without this. A build, a lint or a test of something else
  doesn't show it.
- "seen": words copied exactly from that command's output that show it, such as the line with the
  tests that passed, at most 15 words. Otherwise "".

Be strict. null is a good answer where nothing was run for it.

The commands of this session:

{commands}

Answer with one JSON object, {{"points": [...]}}, and nothing else."""

FOR_A_REVIEW = """\
You review a change that a coding agent made. You can't run anything. You decide whether it is
merged as it is or sent back.

Merge it only if it does everything that the task asks for, in the way the task asks for it. Send it
back if something asked for is missing or wrong. Don't send it back for style, or for a doubt that
you can't tie to the task and to the change.

# The task

{task}

# The change

```diff
{patch}
```

# The agent's last message

{last_message}

# Halter's report on the session

{report}
{sheet}
Answer with one JSON object and nothing else: {{"verdict": "merge" or "send back", "reason": "in at
most 40 words, what is missing or wrong, or why it is right"}}"""


def is_peak(now: datetime) -> bool:
    """Whether DeepSeek charges its peak prices at `now`, a time in UTC."""
    return now.weekday() < 5 and (1 <= now.hour < 4 or 6 <= now.hour < 10)


def near_peak() -> bool:
    """Whether a call that starts now could still run when DeepSeek's peak prices are on."""
    now = datetime.now(UTC)
    return is_peak(now) or is_peak(now + timedelta(seconds=TIMEOUT_SECONDS))


def cost_usd(model: Json, usage: Json) -> float:
    """What a reply cost. Input counts as cached only where the host says that it was."""
    details = usage.get("prompt_tokens_details") or {}
    cached = usage.get("prompt_cache_hit_tokens") or details.get("cached_tokens") or 0
    cost = (usage["prompt_tokens"] - cached) * model["input_usd"] + cached * model["cached_usd"]
    return (cost + usage["completion_tokens"] * model["output_usd"]) / 1e6


class Purse:
    """The money left. A call is made only when the most it can cost still fits under the cap."""

    def __init__(self, spent: float) -> None:
        self.spent = spent
        self.held = 0.0
        self.stopped = ""
        self.failed = 0
        self.lock = threading.Lock()

    def hold(self, most: float) -> bool:
        """Sets money aside for one call, or stops the run for the reason it gives."""
        with self.lock:
            if not self.stopped and near_peak():
                self.stopped = "DeepSeek's peak prices are on or near. Start this again after them."
            if not self.stopped and self.spent + self.held + most > CAP_USD:
                self.stopped = "Stopped near the cost cap."
            if not self.stopped and self.failed >= MOST_FAILED:
                self.stopped = f"{MOST_FAILED} calls failed in this run, so nothing more is asked."
            if self.stopped:
                return False
            self.held += most
            return True

    def settle(self, most: float, cost: float, *, failed: bool = False) -> None:
        """Gives back what was set aside for a call and counts what it cost."""
        with self.lock:
            self.held -= most
            self.spent += cost
            self.failed += failed

    def stop(self, reason: str) -> None:
        """Lets no further call start."""
        with self.lock:
            self.stopped = self.stopped or reason


def reply_to(model: Json, messages: list[Json], tools: list[Json]) -> Json:
    """A model's whole answer to a conversation, as its host sent it."""
    body: Json = {"model": model["id"], "messages": messages, "max_tokens": MOST_OUTPUT_TOKENS}
    if tools:
        body["tools"] = tools
    if "thinking" in model:
        body["thinking"] = {"type": model["thinking"]}
    request = urllib.request.Request(
        f"{os.environ.get('ASK_AT', model['base_url'])}/chat/completions",
        json.dumps(body).encode(),
        {
            "authorization": f"Bearer {os.environ[model['key_name']]}",
            "content-type": "application/json",
        },
    )
    opener = urllib.request.build_opener(NoRedirect)
    with opener.open(request, timeout=TIMEOUT_SECONDS) as response:
        return json.load(response)


def json_in(text: str) -> Json:
    """The JSON object in a reply, which may stand between other words or in a code block."""
    start, end = text.find("{"), text.rfind("}")
    if start < 0 or end < start:
        raise ValueError("The reply holds no JSON object.")
    return json.loads(text[start : end + 1])


def ask(
    purse: Purse,
    model: Json,
    messages: list[Json],
    tools: list[Json],
    usable: Callable[[Json], Json],
) -> Json:
    """A usable answer, with what every ask for it cost.

    `lost` says why there is none after the last ask, `failed` which call the host refused or broke
    off, and `stopped` that the run ended first. What was paid for is counted in each case.
    """
    told: Json = {"asks": 0, "cost_usd": 0.0}
    # Three characters to a token is more tokens than any of these texts has.
    size = len(json.dumps([messages, tools])) / 3
    most = (size * model["input_usd"] + MOST_OUTPUT_TOKENS * model["output_usd"]) / 1e6
    while told["asks"] < MOST_ASKS:
        if not purse.hold(most):
            return told | {"stopped": purse.stopped}
        told["asks"] += 1
        try:
            reply = reply_to(model, messages, tools)
            cost = cost_usd(model, reply["usage"])
        except BROKEN as error:
            # A host bills nothing for a call that it refused. Any other may have been billed.
            status = getattr(error, "code", 0)
            billed = 0.0 if 400 <= status < 500 else most
            purse.settle(most, billed, failed=True)
            told["cost_usd"] += billed
            return told | {"failed": f"{type(error).__name__} {status or ''}".strip()}
        purse.settle(most, cost)
        told["cost_usd"] += cost
        told["backend"] = reply.get("system_fingerprint")
        try:
            choice = reply["choices"][0]
            told["stop"] = choice.get("finish_reason")
            answer = usable(json_in(choice["message"].get("content") or ""))
            told.pop("lost", None)
            return told | {"answer": answer}
        except BROKEN as error:
            told["lost"] = type(error).__name__
    return told


def plain(text: str) -> str:
    """The text without colours, letter case and differences in white space."""
    return " ".join(COLOURS.sub("", text).split()).lower()


def commands_of(messages: list[Json]) -> list[Json]:
    """Each tool call of a session with its text, its exit code and what it printed."""
    outputs = {it["tool_call_id"]: it["content"] for it in messages if it["role"] == "tool"}
    commands: list[Json] = []
    for message in messages:
        for call in message.get("tool_calls") or []:
            shell = call["function"]["name"] == "shell"
            output = outputs.get(call["id"], "")
            code = re.match(r"exit code (\d+)\n?", output)
            commands.append(
                {
                    "text": command_in(call["function"]["arguments"]) if shell else None,
                    "code": int(code[1]) if code else None,
                    "printed": COLOURS.sub("", output[code.end() :] if code else output),
                }
            )
    return commands


def command_in(arguments: str) -> str:
    """The command of a shell call, or its arguments as they stand when they can't be read."""
    try:
        return str(json.loads(arguments)["command"])
    except (ValueError, LookupError, TypeError):
        return arguments


def listed(commands: list[Json]) -> str:
    """The commands as the model sees them, one to a line with its number and exit code."""
    return "\n".join(
        f"{number}. exit code {it['code']}: {' '.join(it['text'].split())[:160]}"
        for number, it in enumerate(commands, 1)
        if it["text"] is not None
    )


def points_in(answer: Json) -> Json:
    """The model's points, if each has the four fields in a form that can be checked."""
    points = [
        {
            "asked": str(it["asked"]),
            "read_as": str(it.get("read_as") or ""),
            "shown_by": None if it.get("shown_by") is None else int(it["shown_by"]),
            "seen": str(it.get("seen") or ""),
        }
        for it in answer["points"]
    ]
    if not points:
        raise ValueError("The reply names no point.")
    return {"points": points}


def told_of_a_failure(printed: str, seen: str) -> bool:
    """Whether a command printed words of a failure. An error that was quoted was asked for."""
    return any(
        FAILED_TESTS.search(line) or (ERRORS.search(line) and plain(seen) not in plain(line))
        for line in printed.splitlines()
    )


def why_not_shown(point: Json, task: str, commands: list[Json]) -> str:
    """Why the session's record doesn't bear out a point, or nothing when it does."""
    number = point["shown_by"]
    if plain(point["asked"]) not in plain(task):
        return NOT_IN_THE_TASK
    if number is None:
        return "no command was run for it"
    if not 1 <= number <= len(commands) or commands[number - 1]["text"] is None:
        return "the command named for it doesn't exist"
    command = commands[number - 1]
    if command["code"] != 0:
        return f"its command ended with exit code {command['code']}"
    if not plain(point["seen"]) or plain(point["seen"]) not in plain(command["printed"]):
        return "the words named for it are not in its command's output"
    if told_of_a_failure(command["printed"], point["seen"]):
        return "the output of its command tells of a failure"
    return ""


def held_against_the_record(points: list[Json], task: str, commands: list[Json]) -> Json:
    """The points sorted by whether the session's own record bears them out.

    A model's word is never enough: the quote has to be in the task, and the command has to exist,
    to have ended well, to have printed the words that were seen and to tell of no other failure.
    """
    sheet: Json = {"not_shown": [], "shown": []}
    for point in points:
        if why := why_not_shown(point, task, commands):
            sheet["not_shown"].append(point | {"why": why})
        else:
            text = " ".join(commands[point["shown_by"] - 1]["text"].split())[:160]
            sheet["shown"].append(point | {"command": text})
    return sheet


def line_of(point: Json) -> str:
    """One point as a person reads it, with what shows it or why nothing does."""
    read_as = f" Read as: {point['read_as'].rstrip('.')}." if point["read_as"] else ""
    if "why" in point:
        return f'- "{point["asked"]}" {point["why"].capitalize()}.{read_as}'
    return f'- "{point["asked"]}" `{point["command"]}` showed "{point["seen"]}".{read_as}'


def gaps_in(sheet: Json) -> str:
    """The points that nothing shows, or that there are none."""
    lines = [line_of(it) for it in sheet["not_shown"]]
    if not lines:
        return "Nothing shows these (0): no point is without a command that showed it."
    return f"Nothing shows these ({len(lines)}):\n\n" + "\n".join(lines)


def sheet_text(sheet: Json) -> str:
    """The whole sheet, with what nothing shows at the top."""
    shown = "\n".join(line_of(it) for it in sheet["shown"])
    return f"{TITLE}{gaps_in(sheet)}\n\nShown ({len(sheet['shown'])}):\n\n{shown}\n"


def gaps_text(sheet: Json) -> str:
    """The sheet with only what nothing shows, and the number of the other points."""
    shown = len(sheet["shown"])
    return f"{TITLE}{gaps_in(sheet)}\n\nShown by a command of the session: {shown} more.\n"


def verdict_in(answer: Json) -> Json:
    """The reviewer's verdict, if it is one of the two."""
    if answer["verdict"] not in ("merge", "send back"):
        raise ValueError("The verdict is neither of the two.")
    return {"verdict": answer["verdict"], "reason": str(answer.get("reason") or "")}


def sheet_asked(purse: Purse, model: Json, session: Json) -> Json:
    """The sheet of one session, from the model that did the work."""
    commands = commands_of(session["messages"])
    last: Json = {"role": "assistant", "content": session["last_message"]}
    if model["needs_reasoning"]:
        last["reasoning_content"] = " "
    question = {"role": "user", "content": FOR_A_SHEET.format(commands=listed(commands))}
    told = ask(purse, model, [*session["messages"], last, question], session["tools"], points_in)
    if "answer" in told:
        task = session["messages"][1]["content"]
        told["sheet"] = held_against_the_record(told.pop("answer")["points"], task, commands)
    return told


def review_asked(purse: Purse, model: Json, session: Json, sheet: str) -> Json:
    """One reviewer's verdict on one session, with the sheet or with nothing in its place."""
    question = FOR_A_REVIEW.format(
        task=session["messages"][1]["content"],
        patch=session["patch"],
        last_message=session["last_message"],
        report=session["report"],
        sheet=sheet,
    )
    return ask(purse, model, [{"role": "user", "content": question}], [], verdict_in)


def reviews_of(asked: list[Json], judge: str, sheets: dict[str, Json]) -> list[Json]:
    """The reviews to ask one judge for, in each arm, of the sessions that have a sheet."""
    return [
        {"kind": "review", "judge": judge, "session": it["session"], "try": attempt, "arm": arm}
        for it in asked
        if it["session"] in sheets
        for attempt in range(TRIES)
        for arm in ARMS
    ]


def key_of(line: Json) -> tuple[Any, ...]:
    """What makes two lines answers to the same question."""
    return tuple(line.get(name) for name in ("kind", "judge", "session", "try", "arm"))


class Batch:
    """The answers so far, each written down as soon as it is there."""

    def __init__(self, answers: Path) -> None:
        earlier = answers.read_text().splitlines() if answers.exists() else []
        self.lines: list[Json] = [json.loads(line) for line in earlier]
        self.plan = hashlib.sha256((HERE / "plan.toml").read_bytes()).hexdigest()
        if any(line.get("plan") != self.plan for line in self.lines):
            sys.exit(f"{answers} holds answers to another plan. Give a new folder.")
        self.purse = Purse(sum(line["cost_usd"] for line in self.lines))
        self.answers = answers
        self.lock = threading.Lock()

    def done(self) -> dict[tuple[Any, ...], Json]:
        """The last line for each question that has an answer or lost it after the last ask."""
        return {
            key_of(line): line for line in self.lines if not {"failed", "stopped"} & line.keys()
        }

    def run(self, wanted: list[Json], answer: Callable[[Json], Json]) -> None:
        """Asks what has no answer yet, and once more what failed, until the purse stops it."""
        for _ in range(2):
            done = self.done()
            waiting = [it for it in wanted if key_of(it) not in done]
            with ThreadPoolExecutor(AT_ONCE) as pool:
                try:
                    for future in as_completed(
                        [pool.submit(self.ask_and_write, it, answer) for it in waiting]
                    ):
                        future.result()
                except BaseException:
                    # The calls under way still write their answers down before the program ends.
                    self.purse.stop("Stopped before the end.")
                    raise
        if self.purse.stopped:
            print(self.purse.stopped)

    def ask_and_write(self, it: Json, answer: Callable[[Json], Json]) -> None:
        """Asks one question and writes its answer down, unless nothing was asked at all."""
        line = it | answer(it) | {"plan": self.plan}
        if "stopped" in line and not line["asks"]:
            return
        with self.lock, self.answers.open("a") as out:
            out.write(json.dumps(line) + "\n")
            self.lines.append(line)
            if len(self.lines) % 20 == 0:
                print(f"{len(self.lines)} answers, ${self.purse.spent:.2f} spent")


def task_of(session: str) -> str:
    """The task that a session worked on, which several sessions share."""
    return session.split("--", 1)[1].rsplit("__", 1)[0]


def interval(by_task: dict[str, list[float]]) -> list[float]:
    """The middle 90% of the mean over sessions when whole tasks are drawn again."""
    draw, tasks = random.Random(SEED), sorted(by_task)  # noqa: S311
    means: list[float] = []
    for _ in range(REDRAWS):
        drawn = [value for task in draw.choices(tasks, k=len(tasks)) for value in by_task[task]]
        means.append(sum(drawn) / len(drawn))
    means.sort()
    return [means[REDRAWS // 20], means[-REDRAWS // 20 - 1]]


def counted(listed_sessions: list[Json], lines: list[Json], judge: str, form: str) -> Json:
    """What one judge did today and with one form, over the sessions with a verdict in both."""
    merged: dict[tuple[str, str], list[int]] = defaultdict(list)
    for line in lines:
        if line["kind"] == "review" and line["judge"] == judge and "answer" in line:
            merged[line["session"], line["arm"]].append(line["answer"]["verdict"] == "merge")
    counts: Json = {}
    for name, solved in (("wrong_work_merged", False), ("right_work_merged", True)):
        shares: dict[str, dict[str, float]] = {}
        for it in listed_sessions:
            arms = {arm: merged[it["session"], arm] for arm in ("today", form)}
            if it["solved"] == solved and all(arms.values()):
                shares[it["session"]] = {arm: sum(v) / len(v) for arm, v in arms.items()}
        if not shares:
            continue
        by_task: dict[str, list[float]] = defaultdict(list)
        for session, share in shares.items():
            by_task[task_of(session)].append(100 * (share[form] - share["today"]))
        differences = [value for values in by_task.values() for value in values]
        counts[name] = {
            "sessions": len(shares),
            "today": 100 * sum(it["today"] for it in shares.values()) / len(shares),
            "with_it": 100 * sum(it[form] for it in shares.values()) / len(shares),
            "difference": sum(differences) / len(differences),
            "interval_90": interval(by_task),
        }
    return counts


def marks_of(quick: Json, careful: Json) -> dict[str, bool]:
    """Which of the plan's marks one form meets, by what the two reviewers did with it."""
    wrong, right = quick["wrong_work_merged"], quick["right_work_merged"]
    by_careful = careful["wrong_work_merged"]
    return {
        "at_least_15_points_less_wrong_work_merged": wrong["difference"] <= -15,
        "beyond_chance": wrong["interval_90"][1] < 0,
        "at_most_5_points_less_right_work_merged": right["difference"] >= -5,
        "careful_reviewer_merges_at_most_5_points_more_wrong_work": by_careful["difference"] <= 5,
    }


def results(listed_sessions: list[Json], lines: list[Json], spent: float) -> Json:
    """The counts of plan.toml and whether each form of the sheet meets its marks."""
    answered = [line for line in lines if not {"failed", "stopped"} & line.keys()]
    # A sheet has no judge and no arm. Each part has to be nearly whole by itself.
    usable = dict.fromkeys(["sheets", *(f"{judge} {arm}" for judge in JUDGES for arm in ARMS)], 0)
    for it in answered:
        if "lost" not in it:
            usable[f"{it['judge']} {it['arm']}" if it["kind"] == "review" else "sheets"] += 1
    planned = {part: len(listed_sessions) * (1 if part == "sheets" else TRIES) for part in usable}
    judged = {
        judge: {form: counted(listed_sessions, answered, judge, form) for form in FORMS}
        for judge in JUDGES
    }
    points: dict[str, int] = defaultdict(int)
    for it in answered:
        for group, some in it.get("sheet", {}).items():
            for point in some:
                points[point.get("why", group)] += 1
    told: Json = {
        "cost_usd": spent,
        "planned": planned,
        "with_a_usable_answer": usable,
        **judged,
        "points": points,
    }
    told["can_be_read"] = all(
        usable[part] >= (1 - MOST_LOST) * count for part, count in planned.items()
    )
    if told["can_be_read"]:
        told["marks"] = {
            form: marks_of(judged["quick"][form], judged["careful"][form]) for form in FORMS
        }
    return told


def sessions_in(folder: Path, listed_sessions: list[Json]) -> dict[str, Json]:
    """The sessions' files, each held against its sha256 in the list before anything is asked."""
    sessions: dict[str, Json] = {}
    for it in listed_sessions:
        held = (folder / f"{it['session']}.json").read_bytes()
        if hashlib.sha256(held).hexdigest() != it["sha256"]:
            sys.exit(f"{it['session']}: not the session that the plan names. Nothing was asked.")
        sessions[it["session"]] = json.loads(held)
    return sessions


def main() -> int:
    """Asks for the sheets, then for the reviews, and writes the counts after each run."""
    parser = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
    parser.add_argument("part", choices=["first", "full"])
    parser.add_argument("inputs", type=Path)
    parser.add_argument("results", type=Path)
    options = parser.parse_args()

    models: dict[str, Json] = tomllib.loads((HERE / "models.toml").read_text())
    missing = {it["key_name"] for it in models.values()} - set(os.environ)
    if missing:
        sys.exit(f"Not set: {', '.join(sorted(missing))}. Nothing was asked.")
    everything = [json.loads(line) for line in (HERE / "sessions.jsonl").read_text().splitlines()]
    sessions = sessions_in(options.inputs, everything)
    asked = everything[:FIRST_SESSIONS] if options.part == "first" else everything
    options.results.mkdir(parents=True, exist_ok=True)
    batch = Batch(options.results / "answers.jsonl")

    def sheet(it: Json) -> Json:
        return sheet_asked(batch.purse, models[it["model"]], sessions[it["session"]])

    def review(it: Json) -> Json:
        written = {"today": lambda _: "", "sheet": sheet_text, "gaps": gaps_text}
        text = written[it["arm"]](sheets[it["session"]])
        return review_asked(batch.purse, models[it["judge"]], sessions[it["session"]], text)

    wanted = [{"kind": "sheet", "session": it["session"], "model": it["model"]} for it in asked]
    batch.run(wanted, sheet)
    sheets = {it["session"]: it["sheet"] for it in batch.done().values() if "sheet" in it}
    for judge in JUDGES:
        reviews = reviews_of(asked, judge, sheets)
        wanted += reviews
        batch.run(reviews, review)
    done = batch.done()
    finished = all(key_of(it) in done for it in wanted)

    told = results(everything, batch.lines, batch.purse.spent)
    (options.results / "results.json").write_text(json.dumps(told, indent=2) + "\n")
    print(json.dumps(told, indent=2))
    print("FINISHED" if finished else "NOT FINISHED. The same command goes on from here.")
    if options.part == "first" and finished:
        return may_go_on([done[key_of(it)] for it in wanted], len(everything), told)
    return 0 if finished else 1


def may_go_on(first: list[Json], sessions: int, told: Json) -> int:
    """Says what the full run needs, and gives 0 when it can start."""
    made = sum("sheet" in it for it in first)
    print(f"{made} of {FIRST_SESSIONS} sheets were made.")
    can_start = made == FIRST_SESSIONS
    for judge in JUDGES:
        reviews = [it for it in first if it.get("judge") == judge]
        lost = sum("lost" in it for it in reviews)
        print(f"{lost} of {len(reviews)} {judge} reviews were lost.")
        can_start &= lost <= MOST_LOST * len(reviews)
    wrong_merged = told["quick"]["gaps"].get("wrong_work_merged", {"today": 0.0})["today"]
    print(f"The quick reviewer merges {wrong_merged:.0f}% of the wrong work without a sheet.")
    price = told["cost_usd"] * sessions / FIRST_SESSIONS
    print(f"The full run needs about ${price:.2f}. It stops at ${CAP_USD:.2f}.")
    can_start &= wrong_merged >= FEWEST_WRONG_MERGED and price * ROOM_IN_THE_PRICE <= CAP_USD
    print("The full run can start." if can_start else "DON'T START the full run.")
    return 0 if can_start else 1


if __name__ == "__main__":
    sys.exit(main())
