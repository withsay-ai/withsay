# Mem0: verified API notes for the withsay memory connector

Checked on 2026-12-11 against the installed source of **`mem0ai` 2.2.1** (PyPI; `Requires-Python >=3.10,<4.0`; CPython 3.12; env `target/py-mem0`) and the docs page https://docs.mem0.ai/core-concepts/memory-operations/update (fetched the same day). Signatures were read with `inspect.signature`; bodies were read in the source. **No `Memory` or `MemoryClient` was instantiated, no API key was used, no call was made** (the only network traffic was the package install), so every behaviour below is "read in source", not "ran". Marks:

- **VERIFIED**: confirmed in the installed source (path given) or the cited docs page.
- **DIFFERS-FROM-REPORT**: corrects `docs/source/expansion-report.md`.
- **(u)**: not verified; the implementing agent must check it and record the result here (`frameworks.md` §8.1).

Source paths are relative to `target/py-mem0/lib/python3.12/site-packages/mem0/`.

## Safety: importing `mem0` has side effects (VERIFIED)

- `memory/setup.py:11-12` and `configs/base.py:13` run at import: `mem0_dir = os.environ.get("MEM0_DIR") or ~/.mem0`, then `os.makedirs(mem0_dir)`; a `config.json` holding a `user_id` is written there (observed on 2026-12-11). **`import mem0` alone creates `~/.mem0/config.json` in the real HOME.**
- `memory/telemetry.py:14`: telemetry is on unless `MEM0_TELEMETRY` is `false`/`0`/`no`. Every method calls `capture_event(...)`.
- `Memory()` with the default config needs an OpenAI key (LLM + embedder) and a local Qdrant path (`/tmp/qdrant`), and opens `~/.mem0/history.db`.
- Rule for anyone verifying a (u) below: set `MEM0_DIR=<tempdir>` and `MEM0_TELEMETRY=false` **before** the interpreter imports `mem0`. The withsay connector itself never imports `mem0` (it duck-types the object it is given), and its tests use fakes.

## Classes

`from mem0 import Memory, MemoryClient, AsyncMemory, AsyncMemoryClient` all import. `Memory` = open-source, in-process (`memory/main.py`). `MemoryClient` = hosted platform over HTTP (`client/main.py`; needs `api_key`).

## `Memory` (OSS), VERIFIED signatures

```python
add(self, messages, *, user_id=None, agent_id=None, run_id=None, metadata=None, timestamp=None,
    expiration_date=None, infer=True, memory_type=None, prompt=None)
search(self, query, *, top_k=20, filters=None, threshold=0.1, rerank=False, explain=False,
       reference_date=None, show_expired=False, **kwargs)
get(self, memory_id)
get_all(self, *, filters=None, top_k=20, show_expired=False, **kwargs)
update(self, memory_id, text=None, metadata=None, expiration_date=<unset>, data=None)
delete(self, memory_id)
delete_all(self, user_id=None, agent_id=None, run_id=None)
history(self, memory_id)
reset(self)
```

- **`add`**: `messages` may be a `str` (wrapped as one user message), a `dict`, or a `list[dict]` of `{"role","content"}`; anything else raises. One of `user_id`/`agent_id`/`run_id` is required. Returns `{"results":[{"id","memory","event":"ADD"}, …]}`. With `infer=True` (default) an LLM extracts and rewrites facts, so the stored text is not the input text; with `infer=False` each non-system message is stored verbatim.
- **`get_all`**: `filters` **must** contain at least one of `user_id`, `agent_id`, `run_id`, else `ValueError`; passing those as top-level kwargs is rejected. **`top_k` defaults to 20**: a bare `get_all` is not "all". `_validate_search_params` (`memory/main.py:212`) only requires a non-negative `int` (not `bool`); there is no upper bound in `Memory` itself. Returns `{"results":[item, …]}`. **Resolved in part (M0, source read):** `get_all` (`memory/main.py:1323-1332`) asks the store for `max(top_k * 4, 60)` rows when `show_expired` is false, drops expired payloads, and stops at `output_limit=top_k` (`_get_all_from_vector_store`, `memory/main.py:1340-1391`). A `top_k` over `SCALE_TOP_K_THRESHOLD` only triggers a best-effort notice (`memory/notices.py:483-492`, `549-561`; nothing is shown with telemetry off); it is not an error. The default Qdrant store passes the number straight to `client.scroll(limit=…)` (`vector_stores/qdrant.py:573-588`). (u), still: the other stores' `list` bodies were not read, and some backend may cap the number on the server side. If a store returns fewer rows than asked, the connector's `complete` is wrongly `True`, and so is it when more than three quarters of the fetched rows have expired.
- **`search`**: same filter rule; returns `{"results":[…]}` (items also carry `score`).
- **Item shape** (`get`, `get_all`): `{"id","memory","hash","created_at","updated_at"}` plus the promoted keys present (`user_id`, `agent_id`, `run_id`, `actor_id`, `role`, `attributed_to`, `expiration_date`), plus **`"metadata": {…}` only when the payload has other keys** (the key is absent otherwise). `get` returns `None` for an unknown id.
- **`update`**: needs at least one of `text`, `metadata`, `expiration_date` (else `ValueError`); `data` is a deprecated alias of `text`. In `_update_memory` (`memory/main.py`): unknown id → `ValueError`; **metadata is merged**, not replaced (`new_metadata = deepcopy(existing.payload); new_metadata.update(clean)`), so a key can be overwritten but **cannot be removed**; identity keys in `metadata` are ignored; `created_at` is kept, `updated_at` set; the text is re-embedded; a history row `UPDATE` with `old_memory`/`new_memory` is written; entities are re-linked when the text changed. Returns `{"message": "Memory updated successfully!"}`. A metadata-only update keeps the text (docs page, and `data = prev_value` in source).
- **`delete`**: removes the vector and writes a `DELETE` history row; the memory disappears from `get_all`/`search`. **withsay never calls it.**
- **`history`**: list of `{"id","memory_id","old_memory","new_memory","event","created_at","updated_at","is_deleted","actor_id","role"}` (`memory/storage.py`), events `ADD`/`UPDATE`/`DELETE`.
- **DIFFERS-FROM-REPORT** (wording only): the report's "strike by UPDATE with a `withsay_struck` metadata flag" works as stated on OSS; note that the flag can later be set to `False` but never deleted.

## `MemoryClient` (platform), VERIFIED signatures

```python
add(self, messages, options: AddMemoryOptions | None = None, **kwargs) -> dict
search(self, query, options: SearchMemoryOptions | None = None, **kwargs) -> dict
get(self, memory_id) -> dict
get_all(self, options: GetAllMemoryOptions | None = None, **kwargs) -> dict
update(self, memory_id, options: UpdateMemoryOptions | None = None, **kwargs) -> dict
delete(self, memory_id, delete_linked=False) -> dict
history(self, memory_id) -> list[dict]
batch_update(self, memories: list[dict]) -> dict
```

- Options are pydantic models (`client/types.py`); every field may also be passed as a keyword. `UpdateMemoryOptions`: `text`, `metadata`, `timestamp`, `expiration_date`. So **`update(memory_id, text=…, metadata=…)` is valid on both classes.**
- Identity fields go inside `filters` ("the v3 API does not accept them at the top level"); `get_all`/`search` raise `ValueError` on top-level `user_id` etc. So **`get_all(filters={…})` is valid on both classes.**
- `get_all` is **paginated**: accepts `page`, `page_size`; docstring return shape `{"count", "next", "previous", "results":[…]}`. Endpoints: `POST /v3/memories/`, `PUT /v1/memories/{id}/`, `GET /v1/memories/{id}/history/`.
- Docs page: "Immutable memories must be deleted and re-added instead of updated." (So an update can be refused.)
- (u) Platform item shape (assumed `id`, `memory`, `metadata` as in OSS). The client returns `response.json()` unchanged (`client/main.py:368-413`), so the shape is the server's. The connector accepts `metadata` absent or `null`, and its fake returns `null` for an empty one.
- (u) The platform's largest accepted `page_size` (the connector asks for 100) and that `next` is falsy on the last page. Source read: `page` and `page_size` go out as query parameters of `POST /v3/memories/`, and the filters go in the body (`client/main.py:397-401`). The cap is server-side. The connector also stops on an empty page.
- (u) Whether a platform `update(metadata=…)` merges or replaces metadata. The connector sends the full merged dict, which is right either way; the fake replaces, and test 41 checks that a pre-existing key survives strike and undo. Source read: the client drops top-level `None` values and sends the rest as the JSON body of `PUT /v1/memories/{id}/` (`client/main.py:489-501`).
- **Resolved (M0, source read): the error a platform update raises.** `update` is wrapped by `api_error_handler` (`client/utils.py:94-127`). An `httpx.HTTPStatusError` becomes a `mem0.exceptions.MemoryError` subclass chosen by status code (`create_exception_from_response`, `exceptions.py:424`), and an `httpx.RequestError` becomes a `NetworkError` (`_handle_request_error`, `client/utils.py:68`). All of them subclass `Exception`, so the connector's `except Exception` reports any of them as `skipped`. (u), still: which status the server returns for an immutable memory.
- (u) Whether the platform accepts metadata values of `None`/`False` and nested values. The connector writes flat values only: `withsay_struck` (`True`/`False`) and the strings `withsay_erratum`, `withsay_receipt` and `withsay_original`, with `""` after an undo, never `None`. The client sends `False` and `""` as they are, because only top-level `None` is dropped.
- (u) "Dream" consolidation (report, citation 72–73): merges/supersessions do not appear in `history`. Not visible in the client source; if it rewrites a struck memory the marker can be lost. Re-running the strike is the mitigation. The connector skips a flagged memory only while its text still starts with `STRUCK <erratum>: `, so a rewritten one is checked again.

Nothing in this section was run against the platform: the (u) items above need a live call with an API key, which this round does not allow.

## TypeScript (`mem0ai`, `mem0ai/oss`)

Verified separately for v0.6 against `mem0ai` 3.3.1: see `mem0-js.md` (`frameworks.md` §15.3).
