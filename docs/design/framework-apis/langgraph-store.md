# LangGraph Store: verified API notes for the withsay memory connector

Checked on 2026-12-11 against the wheel of **`langgraph-checkpoint` 4.3.2** (PyPI, https://pypi.org/project/langgraph-checkpoint/4.3.2/; it ships `langgraph.store.base` and `langgraph.store.memory`) and the tarball of **`@langchain/langgraph-checkpoint` 1.2.3** (npm, https://registry.npmjs.org/@langchain/langgraph-checkpoint/-/langgraph-checkpoint-1.2.3.tgz). Both were downloaded without dependencies, unpacked under `target/` and deleted afterwards. **Nothing was installed, imported or run.** Every behaviour is "read in source". Marks: **VERIFIED**, **DIFFERS-FROM-BRIEF**, **(u)** (the implementing agent checks it and records the result here, `frameworks.md` §8.1).

No import-time side effect, telemetry or home-directory write was looked for or found in these two modules; (u) for the Postgres-backed stores, which were not downloaded.

## Python `BaseStore` (`langgraph/store/base/__init__.py`), VERIFIED signatures

```python
def get(self, namespace: tuple[str, ...], key: str, *, refresh_ttl: bool | None = None) -> Item | None
def search(self, namespace_prefix: tuple[str, ...], /, *, query: str | None = None, filter: dict[str, Any] | None = None,
           limit: int = 10, offset: int = 0, refresh_ttl: bool | None = None) -> list[SearchItem]
def put(self, namespace: tuple[str, ...], key: str, value: Mapping[str, Any], index: Literal[False] | list[str] | None = None,
        *, ttl: float | None | NotProvided = NOT_PROVIDED) -> None
def delete(self, namespace: tuple[str, ...], key: str) -> None
def list_namespaces(self, *, prefix=None, suffix=None, max_depth: int | None = None, limit: int = 100, offset: int = 0) -> list[tuple[str, ...]]
def batch(self, ops: Iterable[Op]) -> list[Result]                     # abstract; everything above is built on it
# async twins: aget, asearch, aput, adelete, alist_namespaces, abatch
```

- **DIFFERS-FROM-BRIEF: there is no `alist` / `list`.** Items are listed with `search(prefix)` (no `query`, no `filter`); namespaces with `list_namespaces`.
- **`Item`** (`__slots__`): `value: dict[str, Any]`, `key: str`, `namespace: tuple[str, ...]`, `created_at`, `updated_at`. `SearchItem` adds `score`. **There is no metadata apart from `value`, and no fixed text field**: the dict's shape is the application's.
- **`search`**: the prefix is **positional-only**; `limit` defaults to **10**; paging is by `offset`.
- **`put`** replaces the whole value. `index`: `None` = the store's configured fields, `False` = do not index, a list = these field paths. `ttl` defaults to the sentinel `NOT_PROVIDED` (the store's default TTL); a real `ttl` on a store without TTL support raises `NotImplementedError`. `value=None` through `PutOp` is a delete.
- **Namespace rules** (`_validate_namespace`, `:1315-1343`): not empty; labels are non-empty strings without `.` and without NUL; the root label cannot be `langgraph`.
- **`InMemoryStore`** (`langgraph/store/memory/__init__.py:413-425`): a `put` builds a **new `Item` with `created_at` and `updated_at` both set to now**, so an update resets `created_at`. A no-query search returns `candidates[offset:offset + limit]` in the store's own order.

## JS `BaseStore` (`dist/store/base.d.ts`), VERIFIED signatures

```ts
get(namespace: string[], key: string): Promise<Item | null>
search(namespacePrefix: string[], options?: { filter?: Record<string, any>; limit?: number; offset?: number; query?: string }): Promise<SearchItem[]>
put(namespace: string[], key: string, value: Record<string, any>, index?: false | string[]): Promise<void>
delete(namespace: string[], key: string): Promise<void>
listNamespaces(options?: { prefix?: string[]; suffix?: string[]; maxDepth?: number; limit?: number; offset?: number }): Promise<string[][]>
interface Item { value: Record<string, any>; key: string; namespace: string[]; createdAt: Date; updatedAt: Date }
```
Same model, async only, no `ttl` argument on `put`, `limit` default 10 (`dist/store/memory.js:148-150`). (u) The JS `InMemoryStore` appears to keep `createdAt` on an update and set `updatedAt` (`memory.js:110-116`, three lines seen, the branch not read), unlike Python. Same namespace rules (`base.js:24-33`). No TypeScript connector this round (`frameworks.md` §15.10); these facts are recorded so that one is a port.

## Not verified

- (u) **Order of a no-query `search` in `PostgresStore` / `AsyncPostgresStore`** (believed to be by `updated_at` descending). If so, an update moves an item to the front and offset paging over a store that is being written skips items. The connector therefore reads every page before its first `put`.
- (u) Whether a re-`put` without `ttl` restarts an item's TTL clock on stores that support TTL. Per the VERIFIED `put` note above (`ttl` defaults to `NOT_PROVIDED`, the store's default TTL), so on a store with a default TTL an item first stored with `ttl=None` (never expires) gets that default on a connector write and the store may later delete it. The connector docstring and the example README say so and advise against striking on a TTL-configured store until checked.
- (u) Whether the `index` a caller passed at the original `put` can be read back (no API for it was found). A re-`put` cannot reproduce it; the connector takes one `index` value from the caller for all its writes.
- (u) Calling the sync methods of an async-only store from inside a running event loop.
- (u) LangMem's value shape (believed `{"kind": "Memory", "content": {"content": "<text>"}}`), the reason the connector's `text_key` may be a dotted path.

## Checked by running (agent LS, 2026-12-11)

`langgraph-checkpoint` 4.3.2 was installed under `target/` with `HOME` at a tempdir, only `InMemoryStore` was used (no index model: a local `embed` function), and the install was deleted afterwards. A probe drove `withsay.langgraph_store.LangGraphStoreConnector` against it and a real `withsay serve` (scenario 19's erratum).

- **VERIFIED (run):** the `search` / `put` signatures above (`put`'s `ttl` default prints as `NOT_GIVEN`). A dotted label raises `InvalidNamespaceError`, a `ValueError` subclass. A `put` with `ttl=5` on `InMemoryStore` raises `NotImplementedError` (`supports_ttl` is `False`). After an update, `created_at == updated_at`.
- **VERIFIED (run):** `InMemoryStore.search` returns the **stored value dict itself**, not a copy: mutating a result mutates the store. The connector never mutates what it reads (every write is a deep copy).
- **VERIFIED (run):** the connector against `InMemoryStore` (one page: `InMemoryStore` keeps insertion order, so the match was the third item and multi-page paging was not exercised here): 25 items, the match struck (`scanned` 25, `complete`); another namespace untouched; `undo(erratum_id)` restores the text byte-identical and the value equal to the original apart from the four flags; `connector.put` refuses the claim and nothing is stored. With an index configured: one `embed` call per connector write (`index=None` → the store's fields, embedding the struck text, then the restored text), none with `index=False`.
- **NEW (read in the installed source, not run):** with `index=False` (or a field list that leaves out the text), `InMemoryStore` keeps the item's **old** vectors (`_extract_texts` skips the item and nothing pops `_vectors`), so a struck item is still found by a query matching the claim. Recorded in the example README.
- **Resolved, `InMemoryStore` only:** order of a no-query `search` is the store's dict order; an update keeps the item's position (`['a','b','c']` after re-putting `a`). The connector's read-all-pages-first rule is still needed for stores ordered by update time.
- **Resolved, `InMemoryStore` only (read in the installed source, not run):** the `index` of an earlier `put` cannot be read back: it survives only as the field-path keys of the private `_vectors[ns][key]`.

Still **(u)**: the order in `PostgresStore` (not installed); whether a re-`put` without `ttl` restarts the clock (no TTL-capable store was run; `InMemoryStore` has no TTL); sync methods of an async-only store inside a running loop; LangMem's value shape (`langmem` not installed; the tests use `{"kind": "Memory", "content": {"content": …}}` as believed); the JS `createdAt` branch (no TypeScript connector).

## Review fixes (agent LS, 2026-12-11)

- Before each strike or undo write the connector calls `store.get(namespace, key)` (the VERIFIED signature above, no `refresh_ttl`) and skips the item as `"changed"` if it is gone or its `value` differs from the scanned one. `get` then `put` is not atomic; a write landing between the two is still overwritten (connector limit 7).
- The new value is built inside the per-item `try`, so a value that cannot be deep-copied (e.g. a `MappingProxyType`) is that item's `skipped` message and the run continues. A struck item whose `withsay_erratum` is not a `str` is reported `"changed"` by `undo()`.
