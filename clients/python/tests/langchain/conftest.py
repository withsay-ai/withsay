"""Loop-level scenario runner (frameworks.md §11.2): a real `create_agent` whose scripted model replays the turns."""

from __future__ import annotations

from collections.abc import Callable
from importlib.util import find_spec
from typing import Any

import pytest

if find_spec("langchain") is None:
    collect_ignore_glob = ["*.py"]  # the langchain extra needs Python >= 3.11
else:
    from langchain.agents import create_agent
    from langchain.messages import AIMessage, HumanMessage, ToolMessage
    from langchain_core.language_models import BaseChatModel
    from langchain_core.messages import BaseMessage
    from langchain_core.outputs import ChatGeneration, ChatResult
    from langchain_core.tools import BaseTool, StructuredTool, ToolException

    from withsay.langchain import WithsayMiddleware
    from withsay.testing import Outcome, RecordingClient, capture_warnings

    class ScriptedModel(BaseChatModel):
        """Replays scripted replies in order and records every input it was given. No network."""

        script: list[AIMessage]
        seen: list[list[BaseMessage]]

        def bind_tools(self, tools: Any, **kwargs: Any) -> Any:  # create_agent calls it whenever tools exist
            return self

        @property
        def _llm_type(self) -> str:
            return "scripted"

        def _generate(
            self, messages: list[BaseMessage], stop: Any = None, run_manager: Any = None, **kw: Any
        ) -> ChatResult:
            if len(messages) == 1 and "summar" in messages[0].text.lower():  # Deep Agents' summariser
                return ChatResult(generations=[ChatGeneration(message=AIMessage(content="SUMMARY-OF-EARLIER-WORK"))])
            self.seen.append(list(messages))
            return ChatResult(generations=[ChatGeneration(message=self.script.pop(0))])

    def seen_text(messages: list[BaseMessage]) -> str:
        return "\n".join(m.text for m in messages)

    def turn_message(t: int, turn: dict[str, Any]) -> AIMessage:
        if "final" in turn:
            return AIMessage(content=turn["final"])
        calls = [{"name": c["tool"], "args": c.get("args", {}), "id": f"t{t}c{i}", "type": "tool_call"}
                 for i, c in enumerate(turn["calls"])]  # fmt: skip
        return AIMessage(content="", tool_calls=calls)

    def stub_tools(scenario: dict[str, Any], executed: set[tuple[int, int]]) -> list[BaseTool]:
        """One tool per scripted name; a call answers with the first unused scripted call of that name and args."""
        script = [(t, i, c) for t, turn in enumerate(scenario["turns"]) for i, c in enumerate(turn.get("calls", []))]
        names = {c["tool"] for _, _, c in script} - {"report_completion"}

        def make(name: str) -> BaseTool:
            def run(**args: Any) -> Any:
                t, i, c = next(x for x in script if x[2]["tool"] == name and x[2].get("args", {}) == args
                               and (x[0], x[1]) not in executed)  # fmt: skip
                executed.add((t, i))
                if "raises" in c:
                    raise ToolException(c["raises"])
                return c.get("returns")

            schema = {"type": "object", "properties": {}, "additionalProperties": True}
            return StructuredTool.from_function(func=run, name=name, description=name, args_schema=schema,
                                                handle_tool_error=True)  # fmt: skip

        return [make(n) for n in sorted(names)]

    def run_scenario(scenario: dict[str, Any], client: RecordingClient, **overrides: Any) -> Outcome:
        with capture_warnings() as warnings:
            outcome = _run(scenario, client, {**scenario.get("options", {}), **overrides})
        outcome.warnings = len(warnings)
        return outcome

    def _run(scenario: dict[str, Any], client: RecordingClient, options: dict[str, Any]) -> Outcome:
        outcome = Outcome(client=client)
        executed: set[tuple[int, int]] = set()
        model = ScriptedModel(script=[turn_message(t, turn) for t, turn in enumerate(scenario["turns"])], seen=[])
        try:
            for req in scenario.get("setup", []):
                client.request(req["op"], req["params"])
            mw = WithsayMiddleware(client=client, tools=scenario.get("tools"), **{**options, "tiers": (0,)})
            agent = create_agent(model, tools=stub_tools(scenario, executed), system_prompt="You are a test agent.",
                                 middleware=[mw])  # fmt: skip
            out = agent.invoke(
                {"messages": [HumanMessage("go")]}, {"configurable": {"thread_id": "lc-" + scenario["id"]}}
            )
            last = out["messages"][-1]
            outcome.final = last.text if isinstance(last, AIMessage) and not last.tool_calls else None
            for m in out["messages"]:
                if isinstance(m, ToolMessage) and m.tool_call_id.startswith("t"):
                    t, i = (int(x) for x in m.tool_call_id[1:].split("c"))
                    ran = (t, i) in executed or m.name == "report_completion"
                    outcome.tool_results.append({"turn": t, "call": i, "executed": ran, "result": m.text})
        except Exception as e:
            outcome.raised = e
        outcome.model_sees = {t: seen_text(msgs) for t, msgs in enumerate(model.seen)}
        return outcome

    Runner = Callable[..., Outcome]

    @pytest.fixture
    def runner() -> Runner:
        return run_scenario

    @pytest.fixture
    def make_model() -> Callable[..., ScriptedModel]:
        """`make_model(*replies, **fields)`: a fresh scripted model."""
        return lambda *script, **kw: ScriptedModel(script=list(script), seen=[], **kw)
