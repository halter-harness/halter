"""Turn a Halter session record into an ATIF trace, the trace format Harbor and Phoenix read.

ATIF refuses any field it doesn't define, so everything that is Halter's own travels in the
`extra` data of the trace, a step, a tool call or a result. The session's boundary goes on the
trace, and each question about a call, its review and its decision go on that call. The totals
come from the record's last `prompt_ended` line, so they hold the failed model calls too.

A helper is a second conversation inside the session, with a record of its own. Its trace is nested
in the session's, and the step it ran after or the call that asked for it points at it.

The steps are the conversation the session ended on. After a rewind the lines it left behind go
in the trace's `extra` as they are, tokens included, so the totals can still be added up.
"""

import json
from collections.abc import Mapping
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from harbor.models.trajectories import (
    Agent,
    FinalMetrics,
    Metrics,
    Observation,
    ObservationResult,
    Step,
    SubagentTrajectoryRef,
    ToolCall,
    Trajectory,
)

ATIF_VERSION = "ATIF-v1.7"
TRACE_FILENAME = "trajectory.json"
# The record formats this package reads. A newer one may hold lines that change what the others
# mean, as a rewind does, so it is refused and never read as if it were one of these.
RECORD_VERSIONS = (2, 3)


class RecordNotTraceable(Exception):
    """The record breaks a rule every Halter record keeps, so no trace can be made from it."""


def trace_from_record(
    lines: list[dict[str, Any]], helpers: Mapping[int, dict[str, Any]] | None = None
) -> dict[str, Any]:
    """Build the ATIF document for a session record's lines, checked by Harbor's own model.

    `helpers` are the documents made from the helpers' own records, by the helpers' numbers. Where
    one isn't given, the lines about that helper still say what it used.

    Raises RecordNotTraceable when the first line is not the session's start, when a tool's
    result names a call no reply made, or when the lines are no tree, as `active_path` says.
    """
    if not lines or lines[0].get("type") != "session_started":
        raise RecordNotTraceable("the record's first line is not session_started")
    path = active_path(lines)
    on_path = {line["seq"] for line in path}
    left = [line for line in lines if line["seq"] not in on_path]
    # The session's totals count every branch, so they are read from the last line that has them
    # and not from the last one on the path.
    totals = [line["session_totals"] for line in lines if line["type"] == "prompt_ended"]
    # A session can be given more tools after its start, and a rewind leaves it those.
    more = [line["more_tools"]["specs"] for line in lines if "more_tools" in line]
    builder = _TraceBuilder(
        lines[0],
        tools=[*lines[0]["tools"], *(tool for specs in more for tool in specs)],
        left=left,
        totals=totals[-1] if totals else None,
        helpers=helpers or {},
    )
    for line in path[1:]:
        builder.add(line)
    return builder.finish().to_json_dict()


def active_path(lines: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """The lines of the conversation a session is in now, from line 0 to its last line.

    A record is a tree: each line names its parent, and a rewind of the conversation names the
    line it went back to. The path is found by following the parents back from the last line, as
    `active_path` does in the Rust core. `lines` are a whole record.

    Raises RecordNotTraceable when a line is not at the place its `seq` names, or when a line on
    the path has no parent before it.
    """
    for at, line in enumerate(lines):
        if line.get("seq") != at:
            raise RecordNotTraceable(f"line {at}: its seq is {line.get('seq')}")
    path = lines[-1:]
    while path and path[-1]["seq"] != 0:
        line = path[-1]
        parent = line.get("parent")
        if not isinstance(parent, int) or not 0 <= parent < line["seq"]:
            raise RecordNotTraceable(f"line {line['seq']}: its parent is {parent}")
        path.append(lines[parent])
    return path[::-1]


def read_record(path: Path) -> list[dict[str, Any]]:
    """Read a record's lines, dropping a last line cut short by a kill.

    Raises RecordNotTraceable when a line is not a JSON object, or when the session's first line
    names a format this package does not know.
    """
    lines: list[dict[str, Any]] = []
    # Each line is decoded on its own, since a kill can cut the last one inside a character.
    texts = path.read_bytes().splitlines()
    for number, text in enumerate(texts, start=1):
        try:
            line = json.loads(text.decode())
        # Too deep a line or too long a number raises neither of JSON's own errors.
        except (ValueError, RecursionError):
            # Only the last line can be torn: Halter writes each line whole before the next.
            if number == len(texts):
                break
            raise RecordNotTraceable(f"{path}: line {number} is not JSON") from None
        if not isinstance(line, dict):
            raise RecordNotTraceable(f"{path}: line {number} is not a JSON object")
        lines.append(line)
    if lines and lines[0].get("type") == "session_started":
        version = lines[0].get("schema_version")
        if version not in RECORD_VERSIONS:
            known = " and ".join(map(str, RECORD_VERSIONS))
            raise RecordNotTraceable(
                f"{path}: its format is version {version}, and this package reads {known}"
            )
    return lines


@dataclass
class _TraceBuilder:
    """The trace so far, built one record line at a time."""

    first: dict[str, Any]
    # Every tool the model was offered, in the order it got them.
    tools: list[dict[str, Any]]
    # The lines of the branches that rewinds left, and the session's totals over every branch.
    left: list[dict[str, Any]]
    totals: dict[str, Any] | None
    # The document of each helper's own record, by its number.
    helpers: Mapping[int, dict[str, Any]]
    helper_traces: list[Trajectory] = field(default_factory=list[Trajectory])
    steps: list[Step] = field(default_factory=list[Step])
    # Halter's own lines waiting for the next step: clears, the model's notes, runs of the check,
    # jobs, helpers, resumes, failed checkpoints and lines a later Halter adds. Failed and stopped
    # model calls wait for the next reply instead.
    waiting: list[dict[str, Any]] = field(default_factory=list[dict[str, Any]])
    waiting_for_reply: list[dict[str, Any]] = field(default_factory=list[dict[str, Any]])
    request_sha256: str | None = None
    step_of_call: dict[str, Step] = field(default_factory=dict[str, Step])
    file_hashes: dict[str, dict[str, Any]] = field(default_factory=dict[str, dict[str, Any]])
    endings: list[dict[str, Any]] = field(default_factory=list[dict[str, Any]])

    def __post_init__(self) -> None:
        prompt = self.first["prompt"]
        self.steps.append(
            Step(
                step_id=1,
                timestamp=self.first["ts"],
                source="system",
                message=prompt["text"],
                extra={"prompt_version": prompt["version"], "prompt_sha256": prompt["sha256"]},
            ),
        )

    def add(self, line: dict[str, Any]) -> None:
        """Fold one record line into the trace."""
        kind = line["type"]
        if kind in ("prompt_started", "user_message", "guard_message"):
            self._add_user(line)
        elif kind == "rewound":
            self._add_rewind(line)
        elif kind == "compacted":
            self._add_compaction(line)
        elif kind == "turn_started":
            self.request_sha256 = line["request_sha256"]
        elif kind == "assistant_message":
            self._add_reply(line)
        elif kind == "tool_call_started":
            self._add_file_hashes(line)
            self._add_server(line)
        elif kind == "tool_call_finished":
            self._add_result(line)
        elif kind in ("approval_requested", "approval_reviewed", "approval_decided"):
            self._add_to_call("approval", line)
        elif kind == "hook_finished":
            self._add_to_call("hooks", line)
        elif kind in ("model_call_failed", "model_call_stopped"):
            self.waiting_for_reply.append(_without_position(line))
        elif kind == "prompt_ended":
            self._add_ending(line)
        else:
            if kind == "helper_started":
                self._add_helper(line)
            # context_cleared, notes_written, part_titled, the check's runs, the start and end of a
            # job or a helper, what an inspection showed, session_resumed, checkpoint_failed and any
            # line a later Halter adds go on the next step as they are.
            self.waiting.append(_without_position(line))

    def finish(self) -> Trajectory:
        """The finished trace, with the record's totals and every note no step took."""
        extra: dict[str, Any] = {
            "halter": self.first["halter"],
            "mode": self.first["mode"],
            "profile_sha256": self.first["profile_sha256"],
            "limits": self.first["limits"],
            "prompt_endings": self.endings,
        }
        if "project_instructions" in self.first:
            extra["project_instructions"] = self.first["project_instructions"]
        if "boundary" in self.first:
            extra["boundary"] = self.first["boundary"]
        if "extensions" in self.first:
            extra["extensions"] = self.first["extensions"]
        if self.left:
            # With their places in the record, which show where each branch began.
            extra["left_by_rewinds"] = self.left
        if self.waiting or self.waiting_for_reply:
            left = self.waiting + self.waiting_for_reply
            extra["after_last_step"] = sorted(left, key=lambda line: line["ts"])
        return Trajectory(
            schema_version=ATIF_VERSION,
            session_id=self.first["session_id"],
            agent=_agent(self.first, self.tools),
            steps=self.steps,
            final_metrics=_final_metrics(self.totals, len(self.steps)),
            extra=extra,
            subagent_trajectories=self.helper_traces or None,
        )

    def _add_helper(self, line: dict[str, Any]) -> None:
        # An explorer or an advisor runs inside the call that asked for it. An inspector runs after
        # the model's last reply, so its result has no call.
        document = self.helpers.get(line["helper"])
        if document is None:
            return
        trace_id = f"helper-{line['helper']}"
        trace = Trajectory.model_validate({**document, "trajectory_id": trace_id})
        self.helper_traces.append(trace)
        call = line.get("call_id")
        replies = (step for step in reversed(self.steps) if step.source == "agent")
        step = next(replies, None) if call is None else self.step_of_call.get(call)
        if step is None:
            raise RecordNotTraceable(f"line {line['seq']}: a helper with no reply before it")
        if step.observation is None:
            step.observation = Observation(results=[])
        step.observation.results.append(
            ObservationResult(
                source_call_id=call,
                subagent_trajectory_ref=[SubagentTrajectoryRef(trajectory_id=trace_id)],
                extra={"helper": line["helper"], "role": line["role"]},
            )
        )

    def _add_ending(self, line: dict[str, Any]) -> None:
        # A model call that failed or stopped after the prompt's last reply belongs to this
        # prompt's ending, not to the first reply of the next prompt.
        ending = {
            key: value
            for key, value in _without_position(line).items()
            if key not in ("type", "ts", "prompt_totals", "session_totals")
        }
        if self.waiting_for_reply:
            ending["calls_after_last_reply"] = self.waiting_for_reply
            self.waiting_for_reply = []
        self.endings.append(ending)

    def _add_user(self, line: dict[str, Any]) -> None:
        extra: dict[str, Any] = {"prompt": line["prompt"]}
        if line["type"] == "user_message":
            extra["sent_mid_run"] = True
        if line["type"] == "guard_message":
            # The step is Halter's message, not the task's, and the guard names the rule.
            extra["guard"] = line["guard"]
        if line.get("attached"):
            extra["attached"] = line["attached"]
        self.steps.append(
            Step(
                step_id=len(self.steps) + 1,
                timestamp=line["ts"],
                source="user",
                message=line["text"],
                extra=self._take_waiting(extra),
            )
        )

    def _add_rewind(self, line: dict[str, Any]) -> None:
        # The model reads what Halter told it about the rewind as a user's message. With nothing
        # to tell, the rewind is a note on the next step.
        if line["message"] is None:
            self.waiting.append(_without_position(line))
            return
        rewind = {
            key: value
            for key, value in _without_position(line).items()
            if key not in ("type", "ts", "message")
        }
        self.steps.append(
            Step(
                step_id=len(self.steps) + 1,
                timestamp=line["ts"],
                source="user",
                message=line["message"],
                extra=self._take_waiting({"rewind": rewind}),
            )
        )

    def _add_compaction(self, line: dict[str, Any]) -> None:
        # From here on the model reads these texts in place of the older turns, as a user's
        # message, so the step after this one makes sense only with them in the trace.
        compaction = {
            key: value
            for key, value in _without_position(line).items()
            if key not in ("type", "ts", "digest", "user_words")
        }
        self.steps.append(
            Step(
                step_id=len(self.steps) + 1,
                timestamp=line["ts"],
                source="user",
                message=f"{line['digest']}\n{line['user_words']}",
                extra=self._take_waiting({"compaction": compaction}),
            )
        )

    def _add_reply(self, line: dict[str, Any]) -> None:
        extra: dict[str, Any] = {"turn": line["turn"], "stop": line["stop"]}
        if line.get("backend") is not None:
            extra["backend"] = line["backend"]
        if self.request_sha256 is not None:
            extra["request_sha256"] = self.request_sha256
        usage = line.get("usage")
        if usage is not None:
            extra["cache_write_tokens"] = usage["cache_write_tokens"]
        if self.waiting_for_reply:
            extra["calls_before_this_reply"] = self.waiting_for_reply
            self.waiting_for_reply = []
        calls = [_tool_call(block) for block in line["blocks"] if block["type"] != "text"]
        step = Step(
            step_id=len(self.steps) + 1,
            timestamp=line["ts"],
            source="agent",
            model_name=line["model"],
            message="\n\n".join(
                block["text"] for block in line["blocks"] if block["type"] == "text"
            ),
            reasoning_content=reasoning_text(line["provider_content"]),
            tool_calls=calls or None,
            metrics=_metrics(usage, line.get("cost_usd")),
            extra=self._take_waiting(extra),
        )
        self.steps.append(step)
        for call in calls:
            self.step_of_call[call.tool_call_id] = step

    def _add_file_hashes(self, line: dict[str, Any]) -> None:
        # An edit names the file's hash before and after, which the viewer can't show otherwise.
        hashes = {key: line[key] for key in ("before_sha256", "after_sha256") if line.get(key)}
        if hashes:
            self.file_hashes[line["call_id"]] = hashes

    def _add_result(self, line: dict[str, Any]) -> None:
        step = self.step_of_call.get(line["call_id"])
        if step is None:
            raise RecordNotTraceable(
                f"line {line['seq']}: a result for unknown call {line['call_id']}"
            )
        extra = {
            key: line[key]
            for key in (
                "status",
                "exit_code",
                "duration_ms",
                "output_file",
                "bytes_left_out",
                "outside_text",
                "addresses",
                "pictures",
            )
            if line.get(key) is not None
        }
        extra.update(self.file_hashes.pop(line["call_id"], {}))
        if step.observation is None:
            step.observation = Observation(results=[])
        step.observation.results.append(
            ObservationResult(source_call_id=line["call_id"], content=line["output"], extra=extra)
        )

    def _add_server(self, line: dict[str, Any]) -> None:
        # The trace's own name for the tool joins the server's name to the tool's.
        if "server" in line:
            self._call_extra(line)["server"] = line["server"]

    def _add_to_call(self, name: str, line: dict[str, Any]) -> None:
        # The question about a call, its review, its decision and the hooks that ran for it go on
        # the call they are about, each kind in the order it was written, so the trace shows who
        # stopped what and who answered.
        kept = {key: value for key, value in _without_position(line).items() if key != "call_id"}
        self._call_extra(line).setdefault(name, []).append(kept)

    def _call_extra(self, line: dict[str, Any]) -> dict[str, Any]:
        """The extra data of the call a line is about, for the line to add to."""
        step = self.step_of_call.get(line["call_id"])
        if step is None or step.tool_calls is None:
            raise RecordNotTraceable(
                f"line {line['seq']}: a {line['type']} line for unknown call {line['call_id']}"
            )
        call = next(call for call in step.tool_calls if call.tool_call_id == line["call_id"])
        if call.extra is None:
            call.extra = {}
        return call.extra

    def _take_waiting(self, extra: dict[str, Any]) -> dict[str, Any]:
        if self.waiting:
            extra["before_this_step"] = self.waiting
            self.waiting = []
        return extra


def _without_position(line: dict[str, Any]) -> dict[str, Any]:
    """A record line without its place in the record, which the trace's order already gives."""
    return {key: value for key, value in line.items() if key not in ("seq", "parent")}


def _agent(first: dict[str, Any], tools: list[dict[str, Any]]) -> Agent:
    """The agent: Halter's version with its commit, the model and the tools it offered."""
    halter = first["halter"]
    version = f"{halter['version']}+{halter['commit']}" + ("-dirty" if halter["dirty"] else "")
    return Agent(
        name="halter",
        version=version,
        model_name=first["profile"]["model"]["id"],
        tool_definitions=[
            {
                "type": "function",
                "function": {
                    "name": tool["name"],
                    "description": tool["description"],
                    "parameters": tool["input_schema"],
                },
            }
            for tool in tools
        ],
    )


def _tool_call(block: dict[str, Any]) -> ToolCall:
    """A tool call of a reply. A call whose input was not JSON keeps its text in the extra data."""
    if block["type"] == "tool_call":
        arguments = (
            block["input"] if isinstance(block["input"], dict) else {"input": block["input"]}
        )
        return ToolCall(tool_call_id=block["id"], function_name=block["name"], arguments=arguments)
    return ToolCall(
        tool_call_id=block["id"],
        function_name=block["name"],
        arguments={},
        extra={"arguments_text": block["arguments"], "not_json_because": block["error"]},
    )


def _metrics(usage: dict[str, Any] | None, cost_usd: float | None) -> Metrics | None:
    """A reply's tokens, with every input token in the prompt count, as ATIF counts them."""
    if usage is None:
        return None if cost_usd is None else Metrics(cost_usd=cost_usd)
    return Metrics(
        prompt_tokens=_prompt_tokens(usage),
        completion_tokens=usage["output_tokens"],
        cached_tokens=usage["cache_read_tokens"],
        cost_usd=cost_usd,
    )


def _final_metrics(totals: dict[str, Any] | None, step_count: int) -> FinalMetrics:
    """The session's totals from its last `prompt_ended` line, or only the step count."""
    if totals is None:
        return FinalMetrics(total_steps=step_count)
    usage = totals["usage"]
    return FinalMetrics(
        total_prompt_tokens=_prompt_tokens(usage),
        total_completion_tokens=usage["output_tokens"],
        total_cached_tokens=usage["cache_read_tokens"],
        total_cost_usd=totals["cost_usd"],
        total_steps=step_count,
        extra={"turns": totals["turns"], "cache_write_tokens": usage["cache_write_tokens"]},
    )


def _prompt_tokens(usage: dict[str, Any]) -> int:
    """Every token the model read: new, read from the cache and written to it."""
    return usage["input_tokens"] + usage["cache_read_tokens"] + usage["cache_write_tokens"]


def reasoning_text(provider_content: dict[str, Any]) -> str | None:
    """The reasoning a reply carried, every source of it joined, or None."""
    return "\n\n".join(_reasoning_sources(provider_content)) or None


def reasoning_characters(provider_content: dict[str, Any]) -> int:
    """How many characters of reasoning a reply carried, each text counted once.

    A server may send the same reasoning under two names, so the longest source is counted.
    """
    return max(map(len, _reasoning_sources(provider_content)), default=0)


def _reasoning_sources(provider_content: dict[str, Any]) -> list[str]:
    """Each readable source of a reply's reasoning, in the shape of the API it came from.

    The record keeps each reply in its provider's own shape, so this is the one place outside
    the Rust adapters that knows those shapes.
    """
    message = provider_content["message"]
    if provider_content["provider"] == "openai-responses":
        return _responses_reasoning(message)
    if not isinstance(message, dict):
        return []
    if provider_content["provider"] == "openai-compatible":
        return _openai_compatible_sources(message)
    content = message.get("content")
    if not isinstance(content, list):
        return []
    thinking = [
        part["thinking"]
        for part in content
        if isinstance(part, dict) and part.get("type") == "thinking" and part.get("thinking")
    ]
    return ["\n\n".join(thinking)] if thinking else []


def _openai_compatible_sources(message: dict[str, Any]) -> list[str]:
    """Reasoning as OpenAI-compatible servers send it, under whichever name a server uses.

    Servers name it `reasoning_content` or `reasoning`, or send `reasoning_details`, a list
    whose text and summary entries are readable and whose encrypted entries are not. Mistral's
    makes it a part of `content`, which holds a list of texts itself.
    """
    details = message.get("reasoning_details")
    pieces = []
    if isinstance(details, list):
        for detail in details:
            if isinstance(detail, dict):
                pieces.extend([detail.get("text"), detail.get("summary")])
    readable = [piece for piece in pieces if isinstance(piece, str) and piece]
    sources = [
        message.get("reasoning_content"),
        message.get("reasoning"),
        "\n\n".join(readable),
        _thinking_in(message.get("content")),
    ]
    return [source for source in sources if isinstance(source, str) and source]


def _thinking_in(content: Any) -> str:
    """The text of the `thinking` parts of a message's content, empty when it has none."""
    if not isinstance(content, list):
        return ""
    texts = []
    for part in content:
        if not isinstance(part, dict) or part.get("type") != "thinking":
            continue
        thinking = part.get("thinking")
        pieces = thinking if isinstance(thinking, list) else [{"text": thinking}]
        texts.extend(piece.get("text") for piece in pieces if isinstance(piece, dict))
    return "\n\n".join(text for text in texts if isinstance(text, str) and text)


def _responses_reasoning(items: Any) -> list[str]:
    """The reasoning of a Responses reply, which the record keeps as its list of output items.

    A reasoning item holds readable text in `content`, as DeepSeek sends it, or a readable
    summary of that text, or both. Each item gives the longer of the two, and the items join
    into one source. The encrypted copy is not readable.
    """
    if not isinstance(items, list):
        return []
    texts = [
        max(_item_text(item, "content"), _item_text(item, "summary"), key=len)
        for item in items
        if isinstance(item, dict) and item.get("type") == "reasoning"
    ]
    joined = "\n\n".join(text for text in texts if text)
    return [joined] if joined else []


def _item_text(item: dict[str, Any], name: str) -> str:
    """The readable text of one list of parts in a reasoning item, joined."""
    parts = item.get(name)
    if not isinstance(parts, list):
        return ""
    pieces = [part.get("text") for part in parts if isinstance(part, dict)]
    return "\n\n".join(piece for piece in pieces if isinstance(piece, str) and piece)
