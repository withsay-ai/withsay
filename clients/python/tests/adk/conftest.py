"""Loop-level scenario runner (frameworks.md §11.2): a real ADK runner whose scripted model replays the turns."""

from __future__ import annotations

import json
from collections.abc import AsyncGenerator, Awaitable, Callable
from typing import Any

import pytest

try:
    import google.adk  # noqa: F401
except ImportError:  # Python 3.10, or the adk extra is missing
    collect_ignore_glob = ["test_*.py"]
else:
    from google.adk.agents import BaseAgent, LlmAgent
    from google.adk.apps import App
    from google.adk.models.base_llm import BaseLlm
    from google.adk.models.llm_request import LlmRequest
    from google.adk.models.llm_response import LlmResponse
    from google.adk.plugins.base_plugin import BasePlugin
    from google.adk.runners import InMemoryRunner
    from google.adk.tools.base_tool import BaseTool
    from google.adk.tools.tool_context import ToolContext
    from google.genai import types

    from withsay._proto import WithsayError
    from withsay.adk import WithsayPlugin, report_completion, verified_loop
    from withsay.claims import REPORT_COMPLETION_NAME
    from withsay.client import Client
    from withsay.testing import Outcome, capture_warnings

    class ScriptedLlm(BaseLlm):
        """Offline model: pops one scripted response per call and keeps what each call was shown."""

        script: list[LlmResponse] = []  # noqa: RUF012 (pydantic field: copied per instance)
        seen: list[str] = []  # noqa: RUF012

        async def generate_content_async(
            self, llm_request: LlmRequest, stream: bool = False
        ) -> AsyncGenerator[LlmResponse, None]:
            self.seen.append(render(llm_request))
            yield self.script.pop(0)

    def render(req: LlmRequest) -> str:
        out = [str(req.config.system_instruction or "")]
        for content in req.contents:
            for p in content.parts or []:
                if p.text:
                    out.append(p.text)
                if p.function_call:
                    out.append(f"call {p.function_call.name} {json.dumps(p.function_call.args, ensure_ascii=False)}")
                if p.function_response:
                    out.append(json.dumps(p.function_response.response, ensure_ascii=False, default=str))
        return "\n".join(out)

    def text(t: str) -> LlmResponse:
        return LlmResponse(content=types.Content(role="model", parts=[types.Part(text=t)]))

    def calls(t: int, turn: dict[str, Any]) -> LlmResponse:
        parts = [
            types.Part(function_call=types.FunctionCall(id=f"t{t}c{c}", name=call["tool"], args=call.get("args", {})))
            for c, call in enumerate(turn["calls"])
        ]
        return LlmResponse(content=types.Content(role="model", parts=parts))

    class StubTool(BaseTool):
        """Returns (or raises) what the scenario scripted for the call id."""

        def __init__(self, name: str, scripted: dict[str, dict[str, Any]], executed: set[str]) -> None:
            super().__init__(name=name, description=f"stub {name}")
            self.scripted, self.executed = scripted, executed

        def _get_declaration(self) -> types.FunctionDeclaration:
            return types.FunctionDeclaration(name=self.name, description=self.description,
                                             parameters_json_schema={"type": "object"})  # fmt: skip

        async def run_async(self, *, args: dict[str, Any], tool_context: ToolContext) -> Any:
            call = self.scripted[tool_context.function_call_id or ""]
            self.executed.add(tool_context.function_call_id or "")
            if "raises" in call:
                raise RuntimeError(call["raises"])
            return call.get("returns")

    class Observer(BasePlugin):
        """Registered after withsay: turns tool exceptions into error results and keeps every tool result."""

        def __init__(self) -> None:
            super().__init__(name="observer")
            self.results: dict[str, Any] = {}

        async def after_tool_callback(
            self, *, tool: BaseTool, tool_args: dict[str, Any], tool_context: ToolContext, result: dict[str, Any]
        ) -> dict[str, Any] | None:
            self.results[tool_context.function_call_id or ""] = result
            return None

        async def on_tool_error_callback(
            self, *, tool: BaseTool, tool_args: dict[str, Any], tool_context: ToolContext, error: Exception
        ) -> dict[str, Any] | None:
            return {"error": str(error)}

    def build(
        scenario: dict[str, Any],
        plugin: WithsayPlugin,
        *,
        loop: bool = False,
        instruction: str = "Help the user.",
    ) -> tuple[InMemoryRunner, ScriptedLlm, Observer, set[str]]:
        turns = scenario["turns"]
        llm = ScriptedLlm(model="scripted")
        llm.script = [text(turn["final"]) if "final" in turn else calls(t, turn) for t, turn in enumerate(turns)]
        llm.seen = []
        scripted = {f"t{t}c{c}": call for t, turn in enumerate(turns) for c, call in enumerate(turn.get("calls", []))}
        names = {c["tool"] for c in scripted.values()} | set(scenario.get("tools", {}))
        executed: set[str] = set()
        tools: list[BaseTool] = [StubTool(n, scripted, executed) for n in sorted(names - {REPORT_COMPLETION_NAME})]
        worker = LlmAgent(name="worker", model=llm, instruction=instruction, tools=[*tools, report_completion])
        root: BaseAgent = verified_loop(worker, max_retries=plugin.max_retries) if loop else worker
        observer = Observer()
        app = App(name="withsay_test", root_agent=root, plugins=[plugin, observer])
        return InMemoryRunner(app=app), llm, observer, executed

    async def run_scenario(
        scenario: dict[str, Any], client: Client, *, loop: bool = False, **overrides: Any
    ) -> Outcome:
        with capture_warnings() as warnings:
            outcome = await _run(scenario, client, loop, {**scenario.get("options", {}), **overrides})
        outcome.warnings = len(warnings)
        return outcome

    async def _run(scenario: dict[str, Any], client: Client, loop: bool, options: dict[str, Any]) -> Outcome:
        opts = {k: v for k, v in options.items() if k != "tiers"}
        outcome = Outcome(client=client)
        llm: ScriptedLlm | None = None
        try:
            for req in scenario.get("setup", []):
                client.request(req["op"], req["params"])
            plugin = WithsayPlugin(client=client, tiers=(0,), tools=scenario.get("tools"), **opts)
            runner, llm, observer, executed = build(scenario, plugin, loop=loop)
            session = await runner.session_service.create_session(app_name="withsay_test", user_id="u")
            message = types.Content(role="user", parts=[types.Part(text="go")])
            async for event in runner.run_async(user_id="u", session_id=session.id, new_message=message):
                parts = event.content.parts if event.content and event.content.parts else []
                said = "".join(p.text or "" for p in parts)
                if event.is_final_response() and said:
                    outcome.final = said
        except Exception as e:  # ADK wraps plugin errors in RuntimeError; the withsay error is the cause
            outcome.raised = e.__cause__ if isinstance(e.__cause__, WithsayError) else e
        if llm is not None:
            outcome.model_sees = dict(enumerate(llm.seen))
            for t, turn in enumerate(scenario["turns"]):
                for c, call in enumerate(turn.get("calls", [])):
                    cid = f"t{t}c{c}"
                    ran = cid in executed or (call["tool"] == REPORT_COMPLETION_NAME and cid in observer.results)
                    result = observer.results.get(cid)
                    outcome.tool_results.append({"turn": t, "call": c, "executed": ran, "result": json.dumps(result)})
        return outcome


Runner = Callable[..., Awaitable["Outcome"]]


@pytest.fixture
def runner() -> Runner:
    return run_scenario


@pytest.fixture
def builder() -> Callable[..., Any]:
    return build
