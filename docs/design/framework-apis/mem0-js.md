# Mem0 JS SDK: verified API notes for the TypeScript memory connector

Checked on 2026-12-11 against the published tarball of **`mem0ai` 3.3.1** (npm, https://registry.npmjs.org/mem0ai/-/mem0ai-3.3.1.tgz; `npm pack`, unpacked under `target/`, deleted afterwards). Signatures were read in `dist/index.d.ts` (platform) and `dist/oss/index.d.ts` (OSS); bodies in `dist/index.mjs` and `dist/oss/index.mjs` (line numbers below). **No `Memory` or `MemoryClient` was ever constructed; no key, no call.** Every behaviour is "read in source", except the two import-time facts marked **RUN** below (agent MJ, 2026-12-11: see "Resolved by MJ"). Marks as in `mem0.md`: **VERIFIED**, **DIFFERS-FROM-PYTHON** (a difference from `mem0ai` 2.2.1 for Python that the port must respect), **(u)** (the implementing agent checks it and records the result here, `frameworks.md` §8.1).

## Safety (VERIFIED in source; the bare import RUN once, see below)

- Both bundles carry telemetry to PostHog, on unless `MEM0_TELEMETRY=false` (`index.mjs:7-14`, `oss/index.mjs:14720-14727`).
- Both write `config.json` under `MEM0_DIR`, else `~/.mem0` (`index.mjs:134-156`, `oss/index.mjs:14962-14986`, `16868-16890`). OSS also defaults a vector-store database to `~/.mem0/vector_store.db` (`oss/index.mjs:792`).
- The writes sit in functions reached from instance initialisation (`getOrCreateMem0UserId`, `oss/index.mjs:17298`, `17360`; `index.mjs:519`). **RUN (resolved by MJ):** a bare `import('mem0ai')` and `import('mem0ai/oss')` with `MEM0_TELEMETRY=false` write nothing and open no connection (details below).
- Rule for anyone resolving a (u): `HOME=<tempdir>`, `MEM0_DIR=<tempdir>`, `MEM0_TELEMETRY=false` before Node starts. The withsay connector never imports `mem0ai`; its tests use fakes.

## Classes

`import { MemoryClient } from "mem0ai"` (hosted platform, needs `apiKey`; **VERIFIED and RUN: it is also the default export**, `index_default as default` with `var index_default = MemoryClient`, `index.mjs:1168`, and `default === MemoryClient` at runtime; `mem0ai/oss` has no default export) and `import { Memory } from "mem0ai/oss"` (in-process). Every method returns a `Promise`. There are no separate async classes.

## `Memory` (OSS), VERIFIED signatures (`dist/oss/index.d.ts`)

```ts
add(messages: string | Message[], config: AddMemoryOptions): Promise<SearchResult>      // { results: MemoryItem[] }
get(memoryId: string): Promise<MemoryItem | null>
search(query: string, config: SearchMemoryOptions): Promise<SearchResult>
update(memoryId: string, config: string | UpdateMemoryOptions): Promise<{ message: string }>
delete(memoryId: string): Promise<{ message: string }>
deleteAll(config: DeleteAllMemoryOptions): Promise<{ message: string }>
history(memoryId: string): Promise<any[]>
reset(): Promise<void>
getAll(config: GetAllMemoryOptions): Promise<SearchResult>

interface AddMemoryOptions { userId?; agentId?; runId?; metadata?: Record<string, any>; filters?: SearchFilters; infer?: boolean; timestamp?; expirationDate?: string | null }
interface UpdateMemoryOptions { text?: string; data?: string /* deprecated */; metadata?: Record<string, any>; expirationDate?: string | null }
interface GetAllMemoryOptions { topK?: number; filters?: SearchFilters; showExpired?: boolean }
interface SearchFilters { user_id?: string; agent_id?: string; run_id?: string; [key: string]: any }
interface MemoryItem { id: string; memory: string; hash?; createdAt?; updatedAt?; score?; rerankScore?; metadata?: Record<string, any>; attributedTo? }
```

- **`getAll`** (`oss/index.mjs:18275`): throws on a top-level `userId` / `agentId` / `runId`; **reads `filters.user_id` / `agent_id` / `run_id` (snake case)** and throws when none is set. **DIFFERS-FROM-PYTHON:** the two spellings are mixed: `add` takes the identity as top-level camel-case `userId`, `getAll` as snake-case keys inside `filters`. (The error text of `rejectTopLevelEntityParams` suggests `filters: { userId }`, `oss/index.mjs:16957`; the code reads `user_id`.) `topK` defaults to 20, must be a non-negative integer, no upper bound here. The store is asked for `max(topK * 4, 60)` rows, expired ones are dropped, the first `topK` returned: as in Python, `complete` can be wrongly true when a backend caps the fetch or most fetched rows are expired.
- **Item shape from `getAll`**: `id`, `memory`, `hash`, `createdAt`, `updatedAt`, **`metadata` always present** (an object, `{}` when empty; DIFFERS-FROM-PYTHON, where the key is absent), plus `user_id` / `agent_id` / `run_id` / `attributedTo` when set. `metadata` is every payload key outside `PAYLOAD_METADATA_EXCLUDED_KEYS` (`user_id`, `agent_id`, `run_id`, `hash`, `data`, `createdAt`, `updatedAt`, `textLemmatized`, `attributedTo`; `oss/index.mjs:16934`), so it can also hold `expiration_date`.
- **`update`** (`oss/index.mjs:18125`, `updateMemory` at `18352`): the second argument is **an options object or a bare string** (shorthand for `{ text }`), DIFFERS-FROM-PYTHON (keywords there). Needs one of `text`, `metadata`, `expirationDate`, else throws. Unknown id → `Error("Memory with ID … not found")`. **Metadata is merged flat into the stored payload** (`{ ...existing.payload, ...stripIdentityKeys(metadata) }`): a key can be overwritten, not removed; identity keys are ignored. The text is re-embedded; a history row `UPDATE` with the previous and new text is written; `createdAt` kept, `updatedAt` set. Returns `{ message: "Memory updated successfully!" }`.
- **`add`** (`oss/index.mjs:17384`): `messages` is a non-blank string or a non-empty array of `{ role, content }`; needs `userId`, `agentId` or `runId` (or the snake keys in `config.filters`). `infer: false` stores each non-`system` message verbatim and returns `{ results: [{ id, memory, metadata: { event: "ADD" } }] }`; `infer` defaults to `true` (an LLM rewrites the facts).
- **`delete` / `deleteAll`** remove the vector. **withsay never calls them.**

## `MemoryClient` (platform), VERIFIED signatures (`dist/index.d.ts`)

```ts
add(messages: Array<Message>, options?: AddMemoryOptions & Record<string, any>): Promise<Array<Memory>>
update(memoryId: string, { text?, metadata?, timestamp?, expirationDate? }): Promise<Array<Memory>>
get(memoryId: string): Promise<Memory>
getAll(options?: GetAllMemoryOptions): Promise<PaginatedMemories>          // { count, next: string | null, previous, results: Memory[] }
search(query: string, options?: SearchMemoryOptions): Promise<{ results: Array<Memory> }>
delete(memoryId: string, options?: { deleteLinked?: boolean }): Promise<{ message: string }>
deleteAll(options?): Promise<{ message: string }>
history(memoryId: string): Promise<Array<MemoryHistory>>
batchUpdate(memories: Array<{ memoryId: string; text: string }>): Promise<string>
batchDelete(memories: Array<string>): Promise<string>

interface GetAllMemoryOptions { filters?: Record<string, any>; page?: number; pageSize?: number; startDate?; endDate?; latestOnly?; categories?; showExpired? }
interface Memory { id: string; memory?: string; metadata?: any | null; event?; data?; userId?; hash?; categories?; createdAt?; updatedAt?; … }
```

- **`update(id, { text, metadata })` is valid on both classes.** The platform sends `PUT /v1/memories/{id}/` with the given `text` and `metadata` (`index.mjs:625`); throws when no field is given.
- **Connector (fix after review):** a `getAll` response without a `results` array (either class) makes `strike` / `undo` throw, instead of reading as an empty, complete scope. `TESTED_WITH` is `'fakes of mem0ai 3.3.1 (read from source)'`: nothing was run against the real package.
- **`getAll({ filters, page, pageSize })`** (`index.mjs:662`): rejects top-level entity params; `filters` goes into the body **unchanged**, `page` / `pageSize` become the query parameters `page` / `page_size` of `POST /v3/memories/`.
- **Key conversion** (`index.mjs:228-268`): every response is passed through `snakeToCamelKeys`, **except the values under the opaque keys** `metadata`, `structuredDataSchema`, `customCategories`, `profile`. So the item is `{ id, memory, metadata, createdAt, … }` and **the `withsay_*` keys inside `metadata` come back verbatim**. Requests are snake-cased the same way, `metadata` again untouched.
- **`add`** is typed array-only (DIFFERS-FROM-PYTHON); the body is `{ messages, …snake-cased options }` (`index.mjs:608`), so a bare string is sent as is. (u) Whether the server accepts it.
- Errors: `MemoryError` and subclasses (`AuthenticationError`, `ValidationError`, `MemoryNotFoundError`, `NetworkError`, …), all `Error`.
- **Telling the classes apart**: Python's `type(memory).__module__` does not port. `MemoryClient` has `batchUpdate`; OSS `Memory` does not (both VERIFIED in the `.d.ts`).
- (u), as for Python, all needing a live call with a key, which is not allowed: the platform item shape (`metadata` typed `any | null`); the largest accepted `pageSize` and that `next` is `null` on the last page; whether `update({ metadata })` merges or replaces (the connector sends the full merged object, right either way); the status returned for an immutable memory; consolidation rewriting a struck memory.

## Resolved by MJ (2026-12-11, TypeScript connector, test 43)

Method (§15.7 rule 9): `npm pack mem0ai@3.3.1` and `npm install <tarball> better-sqlite3@12 --ignore-scripts --legacy-peer-deps` under `target/mem0-probe/` with npm's `HOME` and cache in a tempdir; then one `node` run with `env -i`, a fresh `HOME`, `MEM0_DIR` and `TMPDIR` (all tempdirs, separate from npm's) and `MEM0_TELEMETRY=false`, and a preload that replaced `net.Socket.prototype.connect`, `dns.lookup` and `fetch` with recorders that throw. The run imported both entry points, read the exports, waited 1.5 s and exited. No class was constructed, no method called. The install, the cache and the tempdirs were deleted afterwards.

- **Bare import (was (u)):** nothing was written under `HOME`, `MEM0_DIR` or `TMPDIR`, and no connection or DNS lookup was attempted. The writes of the Safety section happen only from instance initialisation.
- **Static imports:** `mem0ai` imports `axios` and `uuid` only; `mem0ai/oss` also imports `better-sqlite3` (a **peer** dependency, not installed by default) at module top (`oss/index.mjs:783`, `4848`), so `import('mem0ai/oss')` fails without it. Its native binding is loaded lazily, so `--ignore-scripts` sufficed for the import.
- **Default export (was (u)):** `MemoryClient`, as above.
- **Platform detection:** at runtime `typeof MemoryClient.prototype.batchUpdate === 'function'` and `Memory.prototype.batchUpdate` is `undefined`, as the connector assumes.

Still **(u)**, unchanged: each needs a live call to the hosted platform with a key, which is not allowed. Whether the server accepts a bare string in `add`; the platform item shape (`metadata` typed `any | null`); the largest accepted `pageSize` and that `next` is `null` on the last page; whether `update({ metadata })` merges or replaces (the connector sends the full merged object, right either way); the status returned for an immutable memory; consolidation rewriting a struck memory. The connector's behaviour against both classes is shown **only against the fakes** of `clients/typescript/test/mem0/fakes.ts` (built from these notes), never against a real `Memory` or `MemoryClient`.
