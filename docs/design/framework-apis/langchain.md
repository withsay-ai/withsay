# LangChain 1.x / LangGraph / Deep Agents: verified middleware API notes

Status: verified on 2026-12-10 against installed packages. No API keys and no network access apart from the package install. Every behaviour claim below was either read from the installed source (path given) or observed in a script run with a scripted fake chat model.

This note checks the LangChain example in `docs/source/expansion-report.md` §Recommendations ("LangChain 1.x / LangGraph / Deep Agents middleware").

Labels:
- **VERIFIED**: confirmed in installed source and/or a fake-model run.
- **DIFFERS-FROM-REPORT**: the report's example assumed something else. Both versions are given.

Path prefixes used below:
- `PY` = `target/py-lc/lib/python3.14/site-packages`
- `JS` = `target/js-lc/node_modules`

## 1. Versions tested

| Ecosystem | Package | Installed |
|---|---|---|
| Python 3.14.3 | `langchain` | 1.6.0 |
| | `langchain-core` | 1.9.4 |
| | `langgraph` | 1.3.2 |
| | `langgraph-prebuilt` | 1.1.3 |
| | `deepagents` | 0.7.49 |
| Node 25.5.0 | `langchain` | 1.6.11 |
| | `@langchain/core` | 1.5.4 |
| | `@langchain/langgraph` | 1.7.8 |
| | `deepagents` | 1.17.3 |

Only these exact versions were tested.

Environments:
- Python: `uv venv target/py-lc && uv pip install --python target/py-lc langchain langgraph deepagents langchain-core`
- JS: `target/js-lc`, `npm i langchain @langchain/langgraph deepagents @langchain/core`

Declared dependency bounds, read from installed metadata:
- Python `langchain` 1.6.0 requires `langgraph>=1.3.2,<1.4.0` and `langchain-core>=1.9.4,<2`.
- Python `deepagents` 0.7.49 requires `langchain>=1.5.3,<2`, `langgraph>=1.3.2,<2` and `langchain-core>=1.9.2,<2`. It also pulls in `langchain-anthropic` and `langchain-google-genai`.
- JS `deepagents` 1.17.3 has peer dependencies `langchain ^1.6.4`, `@langchain/core ^1.3.7` and `@langchain/langgraph ^1.6.1`.
- JS `langchain` 1.6.11 has peer dependency `@langchain/core ^1.5.3` and depends on `@langchain/langgraph ^1.7.5`.

### Recommended pinned ranges for `langchain-withsay`

| Package | Range | Why |
|---|---|---|
| Python `langchain` | `>=1.6,<2` | |
| Python `langchain-core` | `>=1.9.4,<2` | |
| Python `langgraph` | `>=1.3.2,<2` | `langchain` itself caps it at `<1.4` |
| Python `deepagents` (optional extra) | `>=0.7.49,<0.8` | Still 0.x. It renames internals (for example the summarization class is private), so pin the minor version. |
| JS `langchain` | `^1.6.11` | |
| JS `@langchain/core` | `^1.5.4` | |
| JS `@langchain/langgraph` | `^1.7.8` | |
| JS `deepagents` (optional peer) | `~1.17.3` | Same reason as Python. Its implementation chunk file has a per-release hash (`dist/langsmith-DL0J8dJr.js`), so line references below go stale on every release. |

Run the conformance suite against the upper bound in CI before widening any range.

## 2. Python: `AgentMiddleware` (langchain 1.6.0)

Source: `PY/langchain/agents/middleware/types.py`. Everything is re-exported from `langchain.agents.middleware`. That includes `AgentMiddleware`, `AgentState`, `ModelRequest`, `ModelResponse`, `ExtendedModelResponse`, `ToolCallRequest`, `hook_config`, `SummarizationMiddleware` and the decorator forms `before_model`, `after_model`, `wrap_model_call`, `wrap_tool_call`, `before_agent`, `after_agent` and `dynamic_prompt`. The re-export list is in `PY/langchain/agents/middleware/__init__.py`. **VERIFIED**

### Hook signatures (VERIFIED, types.py lines 433–766)

| Hook | Sync signature | Async variant | Return |
|---|---|---|---|
| `before_agent` | `(self, state, runtime)` | `abefore_agent` | `dict[str, Any] \| None` (a state update; may include `"jump_to"`) |
| `before_model` | `(self, state, runtime)` | `abefore_model` | same |
| `after_model` | `(self, state, runtime)` | `aafter_model` | same |
| `after_agent` | `(self, state, runtime)` | `aafter_agent` | same |
| `wrap_model_call` | `(self, request: ModelRequest, handler: Callable[[ModelRequest], ModelResponse])` | `awrap_model_call` (`handler` returns an awaitable) | `ModelResponse \| AIMessage \| ExtendedModelResponse` (`ExtendedModelResponse` carries a `Command` for extra state updates) |
| `wrap_tool_call` | `(self, request: ToolCallRequest, handler: Callable[[ToolCallRequest], ToolMessage \| Command])` | `awrap_tool_call` | `ToolMessage \| Command` |

- `runtime` is `langgraph.runtime.Runtime`. It has the fields `context`, `store`, `stream_writer`, `previous`, `execution_info` and others. Source: `PY/langgraph/runtime.py:125`.
- `ToolCallRequest` is defined in `PY/langgraph/prebuilt/tool_node.py:147`. Its fields are `tool_call` (a dict with `name`, `args` and `id`), `tool` (`BaseTool` or `None`), `state` and `runtime`. It also has an `.override(...)` method.

**Sync and async variants (VERIFIED by run, `target/py-lc/probe_edge.py` and `probe_tooltype.py`):**
- Defining only `wrap_model_call` or `wrap_tool_call` and calling `ainvoke` raises `NotImplementedError: Asynchronous implementation of awrap_model_call is not available`.
- Defining only the async version and calling `invoke` raises the mirror-image error.
- The node hooks (`before_*`/`after_*`) are more forgiving: a sync `after_model` ran fine under `ainvoke`.

**DIFFERS-FROM-REPORT:** the report's example defines only sync hooks. An adapter must implement both `wrap_*` and `awrap_*`.

### `hook_config(can_jump_to=[...])` and `jump_to`

- `JumpTo = Literal["tools", "model", "end"]` (types.py:70). **VERIFIED**
- `hook_config` only sets `func.__can_jump_to__` (types.py:881). `create_agent` reads it from either the sync or the async method (`PY/langchain/agents/factory.py:544`, `_get_can_jump_to`). The declared targets become conditional edges (`factory.py` around line 2190, `_add_middleware_edge`). **VERIFIED**
- **Does `{"jump_to": "model"}` from `after_model` loop back? Yes. VERIFIED by run.** In `target/py-lc/probe_middleware.py`, two final answers were each sent back to the model with an appended `HumanMessage`. The third answer ended the run, and `withsay_retries` reached 2.
- **Where a jump to "model" lands:** at the *loop entry node*, which is the first `before_model` node if any middleware defines one, otherwise the model node (`factory.py:1763`, `model_destination=loop_entry_node`). So in Python every `before_model` hook runs again after the jump. Observed: `A.before_model`, then `B.before_model`, then the model call. **VERIFIED**
- **The jump skips the remaining `after_model` hooks.** `after_model` hooks run in reverse list order. When the middleware at index *i* jumps, the `after_model` of middleware listed before it does not run on that pass. Observed: with `[A, withsay, B]`, the sequence was `B.after_model`, then `withsay.after_model` (jump), and `A.after_model` was skipped. **VERIFIED**
- **Python only: an undeclared jump is silently ignored.** If a hook returns `jump_to` without `@hook_config(can_jump_to=...)`, the graph keeps a static edge. The run ends, but the returned `messages` are still appended, so the thread ends on a `HumanMessage` with no reply (`probe_edge.py`: `n_msgs: 3`). **VERIFIED**
- When both sync and async hooks are defined, decorate both, as the skeleton does.
- Read in the source, not tested by a run: `factory.py:1814–1905` also reads `can_jump_to` for the `before_agent`, `before_model` and `after_agent` nodes.

### State schema

- `AgentState` is a `TypedDict` (types.py:351). Its keys are:
  - `messages: Required[Annotated[list[AnyMessage], add_messages]]`
  - `jump_to` (ephemeral and private)
  - `structured_response`
- A middleware sets its own schema with the class attribute `state_schema = MyState`. `create_agent` merges the schemas of all middleware. **VERIFIED**
- **DIFFERS-FROM-REPORT** on the state field:
  - The report declares `withsay_retries: int`, a plain required key. It works, but the key then appears in the agent's public input JSON schema (observed in `agent.get_input_jsonschema()`).
  - Use `withsay_retries: NotRequired[Annotated[int, PrivateStateAttr]]` instead, with `PrivateStateAttr` imported from `langchain.agents.middleware.types`. The skeleton asserts that the key is absent from both the input schema and the output.
  - With a checkpointer, the counter persists across invocations on the same thread: it was still 1 at the start of run 2. Reset it in `before_agent`. The skeleton asserts that the counter is exactly 1 after a second run on the same thread; without the reset it would be 2.

### Middleware ordering (VERIFIED by run, `probe_middleware.py`, `middleware=[A, withsay, B]`)

```
A.before_agent → B.before_agent → A.before_model → B.before_model
→ A.wrap_model_call( withsay.wrap_model_call( B.wrap_model_call( model ) ) )   # first = outermost
→ B.after_model → withsay.after_model → A.after_model                           # reverse order
→ A.wrap_tool_call( withsay.wrap_tool_call( B.wrap_tool_call( tool ) ) )        # first = outermost
… → B.after_agent → A.after_agent                                                # reverse order
```

Source: `factory.py:284`, `_chain_model_call_handlers`, whose docstring says "first in list becomes outermost layer".

### `name` and duplicates

- `AgentMiddleware.name` is a property that defaults to the class name (types.py:426).
- `create_agent` rejects two middleware with the same `.name` and raises `AssertionError("Please remove duplicate middleware instances.")` (factory.py:1163).
- The report's class attribute `name = "withsay"` shadows the property and works. **VERIFIED** (graph node `withsay.after_model`)

### `ModelRequest.override` and the system prompt

- `ModelRequest` is a dataclass (types.py:90) with these fields: `model`, `messages` (excluding the system message), `system_message: SystemMessage | None`, `tool_choice`, `tools`, `response_format`, `state`, `runtime` and `model_settings`.
- `override(**kw)` returns a copy (`dataclasses.replace`). Assigning attributes directly raises a `DeprecationWarning`.
- `system_prompt` is a read-only property that returns `system_message.text`. `override(system_prompt=str)` is still accepted and converted to a `SystemMessage`, but the docstring marks it deprecated (types.py:205). It emitted no warning at runtime: `probe_report_variant.py` recorded zero warnings under `warnings.catch_warnings(record=True)`.
- **DIFFERS-FROM-REPORT (soft):** the report uses `request.override(system_prompt=(request.system_prompt or "") + ...)`. That works today. The preferred form is:

  ```python
  base = request.system_message.text if request.system_message else ""
  request.override(system_message=SystemMessage(content=f"{base}\n\n{errata}"))
  ```

  Verified: the model received `"BASE PROMPT\n\nERRATA: …"` on every call, including calls after a jump.
- `wrap_model_call` runs on every model call, including calls reached by a jump. That makes it the right place to re-inject errata.
- **DIFFERS-FROM-REPORT:** the report's architecture diagram places errata injection in `before_model`. Use `wrap_model_call` instead. It does not write errata into the persisted message history, and in JS `before_model` is skipped after a jump (see §4).

### Thread id and context: DIFFERS-FROM-REPORT

- The report calls `request.runtime.context.get("thread_id")`. `runtime.context` is the user's `context_schema` object, and it is `None` unless the caller passes `context=`. The call raised `AttributeError: 'NoneType' object has no attribute 'get'`.
- The thread id is at `request.runtime.execution_info.thread_id`. It is read from `config["configurable"]["thread_id"]`, and observed as `t1` with a checkpointer and `t9` without one. `langgraph.config.get_config()["configurable"]["thread_id"]` also works. When no thread id is configured it is `None`. **VERIFIED**

### Messages and the tool-call trace (VERIFIED)

- Import messages from `langchain.messages`: `AIMessage`, `HumanMessage`, `SystemMessage`, `ToolMessage`, `ToolCall` and others. **VERIFIED**
- `AIMessage.tool_calls` is a list of dicts with the keys `{"name", "args", "id", "type": "tool_call"}`.
- `ToolMessage` has `tool_call_id`, `name`, `content` and `status`, where `status` is `"success"` or `"error"`.
  - Returning `ToolMessage(..., status="error")` from `wrap_tool_call` without calling `handler` short-circuits the tool. The refusal shows up in the trace, and the model sees it.
  - Join the trace on `tool_call_id` (see `tool_trace()` in the skeleton).
- `message.text` is a property. It returns a `TextAccessor`, which subclasses `str`. Calling it as `.text()` still works but emits `LangChainDeprecationWarning`. The report's `last.text` usage is correct. **VERIFIED**
- In Deep Agents with `StateBackend`, the `wrap_tool_call` handler returns a plain `ToolMessage` for `write_file` and `edit_file`, not a `Command` (`probe_tooltype.py`). **VERIFIED**

### `create_agent` signature (VERIFIED, factory.py:827)

```python
create_agent(model: str | BaseChatModel, tools=None, *, system_prompt: str | SystemMessage | None = None,
             middleware: Sequence[AgentMiddleware] = (), response_format=None, state_schema=None,
             context_schema=None, checkpointer=None, store=None, interrupt_before=None,
             interrupt_after=None, debug=False, name=None, cache=None, transformers=None)
```

The Python default recursion limit is 10007 (`PY/langgraph/_internal/_config.py:42`).

## 3. LangGraph coverage: DIFFERS-FROM-REPORT (scope)

- The report says that "one LangChain middleware covers LangGraph agents".
- Middleware only applies to graphs built by `langchain.agents.create_agent`, and to `deepagents.create_deep_agent`, which is built on `create_agent`.
- `langgraph.prebuilt.create_react_agent` is deprecated: it is decorated `@deprecated("create_react_agent has been moved to langchain.agents …")` and has no `middleware` parameter (`PY/langgraph/prebuilt/chat_agent_executor.py:275`).
- Hand-built `StateGraph`s get no middleware at all. They would need a separate node or wrapper adapter.

## 4. JavaScript: `createAgent` / `createMiddleware` (langchain 1.6.11)

Sources:
- `JS/langchain/dist/agents/middleware.d.ts:60` (`createMiddleware`)
- `JS/langchain/dist/agents/middleware/types.d.ts`
- `JS/langchain/dist/agents/nodes/types.d.ts` (`ModelRequest`)
- `JS/langchain/dist/agents/types.d.ts` (`CreateAgentParams`)

`createAgent`, `createMiddleware`, `tool`, `AIMessage`, `HumanMessage`, `ToolMessage` and `SystemMessage` are all exported from `"langchain"`. **VERIFIED**

| Python | JS (`createMiddleware({...})` config key) | Shape |
|---|---|---|
| `name` | `name: string` (required) | |
| `state_schema` | `stateSchema` | a Zod object, LangGraph `StateSchema`, or `AnnotationRoot` |
| (runtime context) | `contextSchema` | |
| `before_agent` / `before_model` / `after_model` / `after_agent` | `beforeAgent` / `beforeModel` / `afterModel` / `afterAgent` | either `(state, runtime) => PromiseOrValue<(Partial<State> & {jumpTo?}) \| void>` or `{ hook, canJumpTo?: ("model" \| "tools" \| "end")[] }` |
| `wrap_model_call` | `wrapModelCall: (request, handler) => PromiseOrValue<AIMessage \| Command>` | |
| `wrap_tool_call` | `wrapToolCall: (request, handler) => PromiseOrValue<ToolMessage \| Command>` | |
| `hook_config(can_jump_to=[...])` | the object form `{ canJumpTo: [...], hook }` | |
| `"jump_to"` | `jumpTo` | |
| `ModelRequest.override(...)` | no `override`. Spread instead: `handler({ ...request, systemMessage })` | |
| `request.system_message` | `request.systemMessage: SystemMessage`, never undefined (defaults to an empty `SystemMessage`); `systemPrompt: string` is deprecated | |
| `ToolCallRequest.tool_call` | `request.toolCall` | `{ name, args, id }`, plus `tool`, `state` and `runtime` |

Notes, all **VERIFIED**:
- The source for the table above is `middleware/types.d.ts` lines 68, 114–221 and `constants.d.ts:4`.
- JS has a single variant of each hook, which may be async. There is no sync/async split.
- To append to the system prompt, use `request.systemMessage.concat("\n\n…")`. This is the documented example in `nodes/types.d.ts` around line 40. The result is a `SystemMessage` with *content blocks*: `[{type:"text",text:"BASE"},{type:"text",text:"\n\nERRATA…"}]`. Read it with `.text`.
- Thread id: `request.runtime.configurable?.thread_id` was observed as `t1`. `runtime.executionInfo` was `undefined` in this version.

Differences from Python, **VERIFIED** by run (`target/js-lc/probe.mjs`, `probe_edge.mjs`):
- **A jump to "model" goes straight to the model node and skips `beforeModel` hooks.** After the jump the log shows `withsay.afterModel`, then `A.wrapModelCall` directly. In the source, both `#createAfterModelRouter` (around `ReactAgent.js:432`) and `#createAfterModelSequenceRouter` (`ReactAgent.js:477`, which is used when several middleware have `afterModel`) route a model jump as `Send(AGENT_NODE_NAME, …)` (file `JS/langchain/dist/agents/ReactAgent.js`).
  - Python re-runs `before_model` in the same situation, so `before_model` logic is not portable across a jump.
  - Put per-call logic in `wrapModelCall`.
  - After-model ordering and skipping work the same as in Python: reverse order, and middleware listed before the jumping one is skipped.
- **An undeclared `jumpTo` throws:** `Error: Invalid jump target: model, no afterModel.canJumpTo defined in middleware nocfg.` Python silently ignores it.
- **Default recursion limit is 25 steps, and every hook is a node.** The first probe, with three middleware and five model calls, died with `GraphRecursionError`.
  - Pass `recursionLimit` (the skeleton uses 100). The default is defined in `JS/@langchain/langgraph/dist/pregel/utils/config.js:36`.
  - `createDeepAgent` sets `recursionLimit: 1e4` itself (`JS/deepagents/dist/langsmith-DL0J8dJr.js:9164`).
- **Private state uses a key prefix**, not an annotation. Keys starting with `_` stay out of the input and output schema (`JS/langchain/dist/agents/annotation.js:16,29`). The skeleton uses `_withsay_retries` and asserts that it does not leak.
- Duplicate middleware names throw `Middleware withsay is defined multiple times`. Ordering is the same as in Python: first = outermost for `wrap*`, reverse order for `after*`.
- **`ToolMessage.status` may be `undefined` on success.** The Deep Agents `write_file` result had no status and the content `"Successfully wrote to '/notes.md'"`. In Python the status was `success` and the content was `Updated file …`. Treat any status other than `"error"` as success.

`createAgent({...})` params (`types.d.ts`, around lines 427–689): `model`, `tools`, `systemPrompt` (`string | SystemMessage`), `stateSchema`, `contextSchema`, `checkpointer`, `store`, `responseFormat`, `middleware`, `name`, `description`, `includeAgentName` and `signal`. **VERIFIED**

## 5. Deep Agents

### Python `create_deep_agent` (deepagents 0.7.49, `PY/deepagents/graph.py:296`): VERIFIED

```python
create_deep_agent(model: str | BaseChatModel | None = None, tools=None, *, system_prompt=None,
                  middleware: Sequence[AgentMiddleware] = (), subagents=None, skills=None, memory=None,
                  permissions=None, backend: BackendProtocol | None = None, interrupt_on=None,
                  response_format=None, state_schema: type[DeepAgentState] | None = None,
                  context_schema=None, checkpointer=None, store=None, debug=False, name=None, cache=None)
```

- `model=None` is deprecated. Always pass a model.
- **User middleware placement** (docstring at graph.py:391–433, logic in `_apply_custom_middleware` at graph.py:222):
  - Base stack: `FilesystemMiddleware`, `SubAgentMiddleware` (if any), `SummarizationMiddleware`, `PatchToolCallsMiddleware`, `AsyncSubAgentMiddleware` (if any).
  - **User middleware comes next.**
  - Tail: profile extras, `SkillsMiddleware`, Anthropic/Bedrock/Fireworks prompt caching, `MemoryMiddleware`, HITL, `UnsupportedContentMiddleware`, `ModelRefusalMiddleware`.
  - Consequence: for `wrap_model_call`, summarization is outer and withsay is inner. Withsay therefore sees the already-compacted messages and appends errata on every call. The errata were in every system prompt in `probe_deepagents.py`.
  - Not tested: a summarization event actually firing. That would need a token-counting fake model.
- **Replacing a built-in by `.name`: VERIFIED.**
  - A user middleware whose `.name` matches a base-stack or tail entry replaces that entry in place, keeping its position. A non-matching name is inserted after the base stack.
  - Observed: a middleware named `"SummarizationMiddleware"` replaced the built-in. The graph had a single `SummarizationMiddleware.before_model` node, and it was the custom one.
  - Exclusion by string name is also supported, through the harness profile's `excluded_middleware`.
- **SummarizationMiddleware name:**
  - The Deep Agents implementation is the private class `_DeepAgentsSummarizationMiddleware`, whose `.name` returns `"SummarizationMiddleware"` (`PY/deepagents/middleware/summarization.py:624,635`). It is exported as `deepagents.middleware.SummarizationMiddleware`.
  - It is not `langchain.agents.middleware.SummarizationMiddleware`, even though the docstring links to that class.
  - It does its work in `wrap_model_call` / `awrap_model_call`.
- **Built-in file tools:**
  - `FsToolName = Literal["ls", "read_file", "write_file", "edit_file", "delete", "glob", "grep", "execute"]` (`PY/deepagents/middleware/filesystem.py:1733`).
  - The write tools are `write_file(file_path, content)` (line 2465) and `edit_file(file_path, old_string, new_string, replace_all=False)` (line 2556). There is also `delete`, which an adapter may want to watch. **VERIFIED**
- **Backends** (`deepagents.backends`): `StateBackend` (the default; files live in the `files` state key), `FilesystemBackend(root_dir, virtual_mode=True)`, `StoreBackend`, `CompositeBackend`, `LocalShellBackend`, `ContextHubBackend` and `LangSmithSandbox`. All implement `BackendProtocol`. **VERIFIED**
- **The report's `create_deep_agent(model=..., tools=..., middleware=[WithsayMiddleware()])` works unchanged. VERIFIED.** The `after_model` jump, the `wrap_tool_call` refusal of `edit_file`, and errata injection all behaved as they do in plain `create_agent`. The refused edit never touched `files`: `/notes.md` stayed `ok`.

### JS `createDeepAgent` (deepagents 1.17.3): VERIFIED

- Source: `JS/deepagents/dist/langsmith-DL0J8dJr.js:8982`, types in `dist/agent-Be66e9xZ.d.ts:3030`. Both filenames are hashed per release.
- Signature: `createDeepAgent({ model, tools, systemPrompt, stateSchema, middleware, subagents, responseFormat, contextSchema, checkpointer, store, backend, interruptOn, name, memory, skills, permissions })`.
- The default `model` is the string `"anthropic:claude-sonnet-4-6"`, so always pass one.
- `backend` defaults to `(config) => new StateBackend(config)`.
- `mergeMiddlewareStack` (line 4519) works the same way as in Python:
  - A user middleware with a matching `.name` replaces the base or tail entry in place.
  - Novel middleware goes between the base stack (`parentNotifierMiddleware`, `FilesystemMiddleware`, `subAgentMiddleware`, `SummarizationMiddleware`, `patchToolCallsMiddleware`) and the tail.
  - Observed: a custom `"SummarizationMiddleware"` replaced the built-in.
- The built-in summarization (`createMiddleware({ name: "SummarizationMiddleware", … })` at `langsmith-DL0J8dJr.js:4443`) defines only `wrapModelCall` (line 4446) and no `beforeModel`, so the jump-skips-`beforeModel` behaviour does not bypass it. A custom replacement that uses `beforeModel` *is* skipped after a jump: observed 3 runs for 4 model calls.
- `FILESYSTEM_TOOL_NAMES` (line 2309) has the same eight names as Python.
- Exports used: `createDeepAgent`, `StateBackend`, `FilesystemBackend`, `StoreBackend`, `CompositeBackend`, `LocalShellBackend`, `createSummarizationMiddleware`, `createFilesystemMiddleware` and others.

## 6. Summary of differences from the report's example

| Report assumed | Reality (verified) |
|---|---|
| `request.runtime.context.get("thread_id")` | `runtime.context` is `None` unless the caller passes `context`, so the call raises `AttributeError`. Use `request.runtime.execution_info.thread_id` in Python and `request.runtime.configurable?.thread_id` in JS. |
| Sync-only `wrap_model_call` / `after_model` | A sync-only `wrap_*` raises `NotImplementedError` under `ainvoke`. Implement `awrap_model_call` and `awrap_tool_call` too. |
| `override(system_prompt=…)`, `request.system_prompt` | Still works, but deprecated in docs. Prefer `override(system_message=SystemMessage(...))`. In JS there is no `override`; use `{...request, systemMessage: request.systemMessage.concat(...)}`. |
| `withsay_retries: int` on `AgentState` | Works, but leaks into the input schema and persists per thread. Use `NotRequired[Annotated[int, PrivateStateAttr]]` (JS: a `_`-prefixed key) and reset it in `before_agent`. |
| Errata injection in `before_model` (diagram) | Use `wrap_model_call`. JS skips `beforeModel` after a `jumpTo: "model"`, while Python re-runs it. |
| `jump_to: "model"` loops back | Confirmed in both languages. Python ignores an undeclared jump silently (the thread ends on a dangling `HumanMessage`); JS throws. Middleware listed earlier loses its `after_model` on the jump pass. JS also needs `recursionLimit` raised above 25. |
| "One middleware covers LangGraph agents" | Only `create_agent` and `create_deep_agent` graphs. Deprecated `create_react_agent` and hand-built `StateGraph`s have no middleware. |
| `create_deep_agent(model, tools, middleware=[...])`, `write_file`/`edit_file`, `name = "withsay"`, `last.text`, `langchain.messages` imports | All **VERIFIED** as written. |

## 7. Skeletons (these exact files ran with a fake model)

### Python: `target/py-lc/withsay_skeleton.py`

The self-test runs `create_agent` under both `invoke` and `ainvoke`, runs a second invocation on the same thread to check the retry reset, and runs `create_deep_agent` under both `invoke` and `ainvoke`. Run it with `target/py-lc/bin/python -W error::DeprecationWarning target/py-lc/withsay_skeleton.py`. Output:

```
create_agent invoke: OK trace=[('write_file', 'success'), ('edit_file', 'error')] finals=['tests pass', 'tests pass (checked)']
retries persisted on thread after run 1: 1
same-thread run 2: retry fired again, counter reset -> ['tests pass', 'Contradicted: run the tests.', 'done'] retries = 1
create_agent ainvoke: OK trace=[('write_file', 'success'), ('edit_file', 'error')] finals=['tests pass', 'tests pass (checked)']
create_deep_agent invoke: OK trace=[('write_file', 'success'), ('edit_file', 'error')] finals=['tests pass', 'tests pass (checked)']
deep files: {'/a.md': 'ok'}
create_deep_agent ainvoke: OK trace=[('write_file', 'success'), ('edit_file', 'error')] finals=['tests pass', 'tests pass (checked)']
```

The middleware portion follows, verbatim from the file. The fake model and self-test that follow it in the file are omitted here.

```python
"""Minimal withsay middleware skeleton for LangChain 1.x create_agent and Deep Agents.
Self-test: runs with a scripted fake model (no network) under invoke and ainvoke."""
import asyncio
from typing import Annotated, Any, NotRequired

from langchain.agents import create_agent
from langchain.agents.middleware import AgentMiddleware, AgentState, hook_config
from langchain.agents.middleware.types import PrivateStateAttr
from langchain.messages import AIMessage, HumanMessage, SystemMessage, ToolMessage
from langchain_core.language_models.fake_chat_models import FakeMessagesListChatModel
from langgraph.checkpoint.memory import InMemorySaver

WRITE_TOOLS = {"write_file", "edit_file"}  # Deep Agents built-in file-write tool names
MAX_RETRIES = 2


class WithsayState(AgentState):
    # PrivateStateAttr keeps the counter out of the graph's input/output schema.
    withsay_retries: NotRequired[Annotated[int, PrivateStateAttr]]


class WithsayMiddleware(AgentMiddleware):
    state_schema = WithsayState

    def __init__(self, errata=lambda: "", witness=lambda text, trace: None, struck=lambda call: False):
        super().__init__()
        self.errata, self.witness, self.struck = errata, witness, struck  # stand-ins for the withsay client

    @property
    def name(self) -> str:
        return "withsay"

    # -- once per invocation: reset the retry budget (state persists per thread with a checkpointer)
    def before_agent(self, state, runtime):
        return {"withsay_retries": 0}

    async def abefore_agent(self, state, runtime):
        return self.before_agent(state, runtime)

    # -- every model call: append outstanding errata to the system prompt
    def _with_errata(self, request):
        text = self.errata()
        if not text:
            return request
        base = request.system_message.text if request.system_message else ""
        return request.override(system_message=SystemMessage(content=f"{base}\n\n{text}".strip()))

    def wrap_model_call(self, request, handler):
        return handler(self._with_errata(request))

    async def awrap_model_call(self, request, handler):
        return await handler(self._with_errata(request))

    # -- every tool call: refuse writing a struck claim back to files
    def _refusal(self, request):
        call = request.tool_call
        if call["name"] in WRITE_TOOLS and self.struck(call):
            return ToolMessage(content="withsay: refused, this write repeats a struck claim",
                               tool_call_id=call["id"], name=call["name"], status="error")
        return None

    def wrap_tool_call(self, request, handler):
        return self._refusal(request) or handler(request)

    async def awrap_tool_call(self, request, handler):
        return self._refusal(request) or await handler(request)

    # -- final answer: witness it; on contradiction, push a correction and loop back to the model
    @hook_config(can_jump_to=["model"])
    def after_model(self, state, runtime):
        last = state["messages"][-1]
        if not isinstance(last, AIMessage) or last.tool_calls:
            return None
        n = state.get("withsay_retries", 0)
        instruction = self.witness(last.text, state["messages"])
        if instruction and n < MAX_RETRIES:
            return {"messages": [HumanMessage(content=instruction)], "withsay_retries": n + 1, "jump_to": "model"}
        return None

    @hook_config(can_jump_to=["model"])
    async def aafter_model(self, state, runtime):
        return self.after_model(state, runtime)


def tool_trace(messages):
    """(tool name, args, status, content) per tool call, joined on tool_call_id."""
    results = {m.tool_call_id: m for m in messages if isinstance(m, ToolMessage)}
    out = []
    for m in messages:
        if isinstance(m, AIMessage):
            for c in m.tool_calls:
                r = results.get(c["id"])
                out.append((c["name"], c["args"], r.status if r else None, r.content if r else None))
    return out
```

The fake model must override `bind_tools` to return `self`. `FakeMessagesListChatModel` and `GenericFakeChatModel` do not implement it, and `create_agent` calls it whenever tools are present.

### JS: `target/js-lc/withsay_skeleton.mjs`

The self-test runs `createAgent` with a checkpointer, runs a second invocation on the same thread, and runs `createDeepAgent`. Run it with `node target/js-lc/withsay_skeleton.mjs`. Output:

```
createAgent invoke: OK trace=[["write_file","success"],["edit_file","error"]] finals=["tests pass","tests pass (checked)"]
retries persisted on thread after run 1: 1
same-thread run 2: retry fired again, counter reset -> retries = 1
createDeepAgent invoke: OK trace=[["write_file","success"],["edit_file","error"]] finals=["tests pass","tests pass (checked)"]
deep files: [ '/a.md' ]
```

```js
// Minimal withsay middleware skeleton for LangChain JS 1.x createAgent and Deep Agents.
// Self-test: runs with a scripted fake model (no network).
import assert from "node:assert/strict";
import { createAgent, createMiddleware, tool, AIMessage, HumanMessage, ToolMessage } from "langchain";
import { BaseChatModel } from "@langchain/core/language_models/chat_models";
import { MemorySaver } from "@langchain/langgraph";
import { createDeepAgent, StateBackend } from "deepagents";
import { z } from "zod";

const WRITE_TOOLS = new Set(["write_file", "edit_file"]); // Deep Agents built-in file-write tool names
const MAX_RETRIES = 2;

export function withsayMiddleware({ errata = () => "", witness = () => null, struck = () => false } = {}) {
  return createMiddleware({
    name: "withsay",
    // Keys starting with "_" are private: kept out of the agent's input/output schema.
    stateSchema: z.object({ _withsay_retries: z.number().default(0) }),
    // Once per invocation: reset the retry budget (state persists per thread with a checkpointer).
    beforeAgent: () => ({ _withsay_retries: 0 }),
    // Every model call: append outstanding errata to the system message.
    wrapModelCall: async (request, handler) => {
      const text = errata();
      return handler(text ? { ...request, systemMessage: request.systemMessage.concat(`\n\n${text}`) } : request);
    },
    // Every tool call: refuse writing a struck claim back to files.
    wrapToolCall: async (request, handler) => {
      const { name, id } = request.toolCall;
      if (WRITE_TOOLS.has(name) && struck(request.toolCall))
        return new ToolMessage({ content: "withsay: refused, this write repeats a struck claim", tool_call_id: id, name, status: "error" });
      return handler(request);
    },
    // Final answer: witness it; on contradiction push a correction and jump back to the model.
    afterModel: {
      canJumpTo: ["model"], // required: JS throws on an undeclared jumpTo
      hook: (state) => {
        const last = state.messages.at(-1);
        if (!AIMessage.isInstance(last) || last.tool_calls?.length) return;
        const n = state._withsay_retries ?? 0;
        const instruction = witness(last.text, state.messages);
        if (instruction && n < MAX_RETRIES)
          return { messages: [new HumanMessage(instruction)], _withsay_retries: n + 1, jumpTo: "model" };
      },
    },
  });
}

// (tool name, args, status, content) per tool call, joined on tool_call_id. JS status may be undefined on success.
export function toolTrace(messages) {
  const results = new Map(messages.filter((m) => ToolMessage.isInstance(m)).map((m) => [m.tool_call_id, m]));
  return messages.filter((m) => AIMessage.isInstance(m)).flatMap((m) => (m.tool_calls ?? []).map((c) => {
    const r = results.get(c.id);
    return { name: c.name, args: c.args, status: r ? (r.status ?? "success") : null, content: r?.content };
  }));
}
```

The JS fake model subclasses `BaseChatModel`. It implements `_llmType()`, a no-op `bindTools()` and `_generate()`, which returns the next scripted `AIMessage` (see the file).

### Probe scripts (evidence for the claims above)

- `target/py-lc/probe_middleware.py` (output in `probe_middleware.out`): hook order, jump loop, refusal, duplicate names.
- `target/py-lc/probe_report_variant.py`: the report's exact shapes (`runtime.context.get`, `override(system_prompt=)`, required state key).
- `target/py-lc/probe_edge.py`: an undeclared jump, and the sync/async mismatch.
- `target/py-lc/probe_tooltype.py`: the handler return type for Deep Agents file tools, and a sync-only `wrap_tool_call` under `ainvoke`.
- `target/py-lc/probe_deepagents.py`: Deep Agents placement and replacing `SummarizationMiddleware` by name.
- `target/js-lc/probe.mjs` (output in `probe.out`) and `target/js-lc/probe_edge.mjs`: the same checks in JS.
