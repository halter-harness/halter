"""Two ways to offer the same cua-driver 0.87 to a model, so a test can compare them on one desktop.

``CuaThree`` forwards the three tools cua-driver offers by itself. ``CodeTool`` offers one tool that runs the model's own
JavaScript, whose functions (``desktop.js``) call cua-driver's basic actions. The JavaScript runs in QuickJS with no
file, network or process access, so it can do nothing but those actions. Each caller has a cua-driver process of its own
that stays up between calls."""
from __future__ import annotations

import asyncio
import concurrent.futures
import functools
import json
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any

from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client
from mcp.types import CallToolResult, ImageContent, TextContent

from agentenv_protocol import ForwardedTool, ToolContext, server_instructions
from agentenv_protocol.computer import ReadyCheck, computer_driver
from agentenv_protocol.computer import X11Driver

HERE = Path(__file__).resolve().parent
VERSION = "0.87.0"
QUIET = {"DO_NOT_TRACK": "1", "CUA_DRIVER_RS_TELEMETRY_ENABLED": "false", "CUA_DRIVER_RS_UPDATE_CHECK": "false"}
#: The actions the model's code may use. The rest of cua-driver (ending programs, recordings, settings) is left out.
ACTIONS = frozenset({"list_apps", "list_windows", "get_window_state", "launch_app", "bring_to_front", "invoke_menu",
                     "click", "hover", "drag", "type_text", "press_key", "set_value", "scroll", "clipboard_read",
                     "clipboard_write", "get_desktop_state"})
#: A name a shell would read as more than an app's: this tool starts apps and never runs commands.
COMMAND = re.compile(r"[;|&$`<>]|^[/.~]")
CALL_SECONDS = 60
MOST_TEXT = 16_000
MOST_PICTURES = 3
SUPPORTS = [{"os": {"type": "linux", "display": ["x11"]}, "arch": ["amd64"]}]


def _executable() -> str:
    import cua_driver
    return str(Path(cua_driver.__file__).parent / "bin" / "cua-driver")


class _Server:
    """One ``cua-driver mcp`` process and the task that owns it, since its connection must close where it opened."""

    def __init__(self, *flags: str) -> None:
        self._flags, self._asks, self._task = flags, asyncio.Queue(), None

    async def ask(self, method: str, *args: Any) -> Any:
        if self._task is None or self._task.done():
            self._asks = asyncio.Queue()
            self._task = asyncio.create_task(self._serve())
        answer = asyncio.get_running_loop().create_future()
        await self._asks.put((method, args, answer))
        done, _ = await asyncio.wait({answer, self._task}, return_when=asyncio.FIRST_COMPLETED)
        if answer not in done:
            raise RuntimeError("cua-driver stopped before it answered, so the action may have happened")
        return answer.result()

    async def _serve(self) -> None:
        start = StdioServerParameters(command=_executable(), args=["mcp", *self._flags], env={**os.environ, **QUIET})
        async with stdio_client(start) as (read, write), ClientSession(read, write) as session:
            hello = await session.initialize()
            while True:
                method, args, answer = await self._asks.get()
                try:
                    result = hello if method == "hello" else await getattr(session, method)(*args)
                except Exception as e:  # the model gets every failure of the driver as the answer of its call
                    answer.set_exception(RuntimeError(f"{type(e).__name__}: {e}"))
                else:
                    answer.set_result(result)


class _Both(X11Driver):
    flags: tuple[str, ...] = ()

    def __init__(self) -> None:
        super().__init__()
        self._servers: dict[str | None, _Server] = {}

    def _server(self) -> _Server:
        return self._servers.setdefault(ToolContext.current().caller.session, _Server(*self.flags))

    async def ready_checks(self) -> list[ReadyCheck]:
        said = (await asyncio.to_thread(subprocess.run, [_executable(), "--version"], capture_output=True, text=True,
                                        timeout=20, env={**os.environ, **QUIET})).stdout.strip()
        return [ReadyCheck("cua-driver", VERSION in said, said or "no answer"), *await super().ready_checks()]


@computer_driver(name="cua-three", supports=SUPPORTS)
class CuaThree(_Both):
    flags = ("--foreground", "--grant", "existing-profile")

    def forwarded_tools(self) -> list[ForwardedTool]:
        return [ForwardedTool.listed(t, functools.partial(self._forward, t["name"])) for t in _three()["tools"]]

    @server_instructions
    def said_at_connect(self) -> str:
        return _three()["instructions"]

    async def bundled_skill(self) -> tuple[str, str, dict[str, str]]:
        return await asyncio.to_thread(_skill_pack)

    async def _forward(self, tool: str, /, **arguments: Any) -> CallToolResult:
        try:
            return await self._server().ask("call_tool", tool, arguments)
        except RuntimeError as e:
            return _text(str(e), failed=True)


@computer_driver(name="code-tool", supports=SUPPORTS)
class CodeTool(_Both):
    flags = ("--legacy-mcp",)

    def __init__(self) -> None:
        super().__init__()
        self._programs: dict[str | None, _Program] = {}

    def forwarded_tools(self) -> list[ForwardedTool]:
        tool = {"name": "desktop", "title": None, "description": (HERE / "desktop.md").read_text().strip(),
                "inputSchema": {"type": "object", "required": ["code"], "additionalProperties": False,
                                "properties": {"code": {"type": "string", "description": "JavaScript to run"}}},
                "annotations": {"readOnlyHint": False}}
        return [ForwardedTool.listed(tool, self._run)]

    async def _run(self, code: str) -> CallToolResult:
        key = ToolContext.current().caller.session
        program = self._programs.get(key)
        if program is None or program.stuck:
            program = self._programs[key] = _Program(self._server(), asyncio.get_running_loop())
        return await program.run(code)


class _Program:
    """One caller's JavaScript, whose variables stay between calls. QuickJS belongs to one thread, so it has its own."""

    def __init__(self, server: _Server, loop: asyncio.AbstractEventLoop) -> None:
        self._server, self._loop, self.stuck = server, loop, False
        self._thread = concurrent.futures.ThreadPoolExecutor(1)
        self._context: Any = None
        self._printed: list[str] = []
        self._pictures: list[ImageContent] = []
        self._deadline = 0.0

    async def run(self, code: str) -> CallToolResult:
        self._deadline = time.monotonic() + CALL_SECONDS
        try:
            failed = await asyncio.wait_for(asyncio.wrap_future(self._thread.submit(self._work, code)), CALL_SECONDS + 15)
        except TimeoutError:
            self.stuck = True
            return _text("The code ran for over a minute without an end, so it was given up and its variables are gone.",
                         failed=True)
        text = "\n".join(line for line in self._printed if line) or "(done, nothing printed and nothing changed)"
        if len(text) > MOST_TEXT:
            text = f"{text[:MOST_TEXT]}\n(cut: {len(text) - MOST_TEXT} more characters. look(text) shows only matching rows)"
        return CallToolResult(isError=failed, content=[TextContent(type="text", text=text), *self._pictures[-MOST_PICTURES:]])

    def _work(self, code: str) -> bool:
        import quickjs
        if self._context is None:
            self._context = quickjs.Context()
            self._context.set_memory_limit(256 << 20)
            self._context.add_callable("__print", self._print)
            self._context.add_callable("__call", self._call)
            self._context.eval((HERE / "desktop.js").read_text())
        self._printed, self._pictures, failed = [], [], False
        before = self._context.eval("__used = {}; __open()")
        try:
            self._context.eval(f"__run({json.dumps(code)})")
            while self._context.execute_pending_job():
                pass
            self._context.eval("__settled()")
        except quickjs.JSException as e:
            failed = True
            # Past the first "at", the trace names only this tool's own functions.
            self._printed.append("STOPPED: " + str(e).split("\n    at ")[0].strip())
        self._deadline = time.monotonic() + 10
        try:
            self._printed.append(self._context.eval(f"__changes({before})"))
        except quickjs.JSException as e:
            self._printed.append("(what changed could not be read: " + str(e).split("\n")[0] + ")")
        return failed

    def _print(self, text: str) -> None:
        self._printed.append(text)

    def _call(self, tool: str, arguments: str) -> str:
        args = json.loads(arguments)
        if time.monotonic() > self._deadline:
            return json.dumps({"error": f"this call passed its {CALL_SECONDS} seconds"})
        if tool == "__wait":
            time.sleep(args["seconds"])
            return "{}"
        if tool not in ACTIONS:
            return json.dumps({"error": "there is no such action"})
        if tool == "launch_app" and COMMAND.search(args.get("name") or ""):
            return json.dumps({"error": "open() takes the name of an app, not a command or a path"})
        keep = args.pop("__keep_picture", False)
        asked = asyncio.run_coroutine_threadsafe(self._server.ask("call_tool", tool, args), self._loop)
        try:
            result = asked.result(30)
        except Exception as e:  # the model's code sees any failure of the driver as an error it can catch
            return json.dumps({"error": str(e) or type(e).__name__})
        said = "\n".join(c.text for c in result.content if isinstance(c, TextContent))
        if keep:
            self._pictures += [c for c in result.content if isinstance(c, ImageContent)]
        return json.dumps({"error": said[:1500]} if result.isError else {"data": result.structuredContent or {}, "said": said[:1500]})


def _text(text: str, failed: bool = False) -> CallToolResult:
    return CallToolResult(isError=failed, content=[TextContent(type="text", text=text)])


@functools.cache
def _three() -> dict:
    """What ``cua-driver mcp`` says at connect and the tools it lists, saved from the pinned version."""
    return json.loads((HERE / "three.json").read_text())


def _skill_pack() -> tuple[str, str, dict[str, str]]:
    """cua-driver's own guide, which its executable writes into a home of its own."""
    with tempfile.TemporaryDirectory(prefix="cua-skill-") as home:
        (Path(home) / ".claude").mkdir()
        subprocess.run([_executable(), "mcp-config", "--client", "claude"], capture_output=True, check=True, timeout=60,
                       env={**os.environ, "HOME": home, **QUIET})
        folder = Path(home) / ".cua-driver" / "skills" / "cua-driver"
        files = {p.name: p.read_text(encoding="utf-8") for p in sorted(folder.iterdir()) if p.is_file()}
    _, top, body = files.pop("SKILL.md").split("---\n", 2)
    return next(line.partition(":")[2].strip() for line in top.splitlines() if line.startswith("description:")), body.lstrip("\n"), files
