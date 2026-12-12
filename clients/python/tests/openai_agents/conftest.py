"""Loop-level scenario runner (frameworks.md §11.2): a real `Agent` driven offline by `ScriptedModel`."""

from __future__ import annotations

import json
import uuid
from collections.abc import Awaitable, Callable
from typing import Any

import pytest
from agents import Agent, FunctionTool, RunConfig, SQLiteSession
from agents.testing import ScriptedModel, assistant_message, function_call

from withsay.openai_agents import report_completion, run_verified, tool_error, with_errata
from withsay.testing import Outcome, RecordingClient, capture_warnings

Runner = Callable[..., Awaitable[Outcome]]
OFFLINE = RunConfig(tracing_disabled=True)


def stub_tools(scenario: dict[str, Any], outcome: Outcome) -> list[FunctionTool]:
    """One FunctionTool per scripted tool name; each answers from the call spec of its call id."""
    specs: dict[str, tuple[int, int, dict[str, Any]]] = {}
    for t, turn in enumerate(scenario["turns"]):
        for c, call in enumerate(turn.get("calls", [])):
            specs[f"t{t}c{c}"] = (t, c, call)

    async def invoke(ctx: Any, args: str) -> Any:
        t, c, call = specs[ctx.tool_call_id]
        # A raw FunctionTool has no failure handler (a raise aborts the run), so do what
        # `@function_tool(failure_error_function=tool_error)` does; test_adapter covers that path for real.
        result = tool_error(ctx, RuntimeError(call["raises"])) if "raises" in call else json.dumps(call.get("returns"))
        outcome.tool_results.append({"turn": t, "call": c, "executed": True, "result": result})
        return result if "raises" in call else call.get("returns")

    names = {call["tool"] for _, _, call in specs.values()} - {"report_completion"}
    schema = {"type": "object", "properties": {}, "additionalProperties": True}
    return [FunctionTool(name=n, description=n, params_json_schema=schema, on_invoke_tool=invoke,
                         strict_json_schema=False) for n in sorted(names)]  # fmt: skip


def script(scenario: dict[str, Any]) -> ScriptedModel:
    steps: list[Any] = []
    for t, turn in enumerate(scenario["turns"]):
        if "final" in turn:
            steps.append([assistant_message(turn["final"])])
        else:
            steps.append([function_call(c["tool"], c.get("args", {}), call_id=f"t{t}c{i}")
                          for i, c in enumerate(turn["calls"])])  # fmt: skip
    return ScriptedModel(steps)


async def run_scenario(scenario: dict[str, Any], client: RecordingClient, **overrides: Any) -> Outcome:
    with capture_warnings() as warnings:
        outcome = await _run(scenario, client, {**scenario.get("options", {}), **overrides})
    outcome.warnings = len(warnings)
    return outcome


async def _run(scenario: dict[str, Any], client: RecordingClient, options: dict[str, Any]) -> Outcome:
    opts = {k: v for k, v in options.items() if k not in ("tiers", "session")}
    # Recorders live per session label for the process: a fresh label per run unless the scenario names one.
    label = options.get("session") or f"{scenario['id']}-{uuid.uuid4().hex[:8]}"
    outcome = Outcome(client=client)
    model = script(scenario)
    agent = Agent(name="agent", model=model, instructions=with_errata("You are a test agent."),
                  tools=[*stub_tools(scenario, outcome), report_completion])  # fmt: skip
    try:
        for req in scenario.get("setup", []):
            client.request(req["op"], req["params"])
        result = await run_verified(agent, "go", session=SQLiteSession(label), client=client, tiers=(0,),
                                    tools=scenario.get("tools"), run_config=OFFLINE, **opts)  # fmt: skip
        outcome.final = str(result.final_output)
    except Exception as e:
        outcome.raised = e
    for t, call in enumerate(model.calls):
        outcome.model_sees[t] = f"{call.system_instructions}\n{json.dumps(call.input, default=str)}"
    return outcome


@pytest.fixture
def runner() -> Runner:
    return run_scenario
