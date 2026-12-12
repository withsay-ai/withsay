# A check that could not run in full: scan and write (TypeScript)

The same scenario as [`partial-scan-python`](../partial-scan-python/), lines A to C, with the TypeScript client. A
withholding is in force, but the daemon cannot match it: the example replaces the salt file in its own temp key
directory, and the daemon says so in `warnings`. `scan` returns hits only and shows none; `scanDetailed` says the
scan was not complete.

```ts
const hits = await client.scan([answer], { record: false });             // []
const detailed = await client.scanDetailed([answer], { record: false });  // complete false, warnings ['salt mismatch: ...']

const guard = new Mem0Connector(memory, { filters: { user_id: 'u1' }, session: 'partial-scan', client, onIncomplete: 'stop' });
await guard.add(messages, { userId: 'u1' });                              // throws WithsayIncomplete; the store was not called
```

```
A scan and scanDetailed … scan: 0 hits; scanDetailed: complete false, 1 warning ok
B default add() … the write went through (1 added), and it was not fully checked: 1 guard warning ok
C onIncomplete: 'stop' … WithsayIncomplete, the store was called 0 more times ok
```

- **A.** `scanDetailed` returns `{ hits, complete, truncated, warnings, reply }`; `complete` is false when the scan
  was cut or the daemon warned that it cannot match something.
- **B.** The default is `onIncomplete: 'proceed'`: the write goes on.
- **C.** `onIncomplete: 'stop'` throws `WithsayIncomplete` (code `incomplete_check`, property `why`) before the store is
  called.

It does not repair the salt file. The memory is an in-file fake of `Memory` from `mem0ai/oss`; nothing here ran against
a real Mem0 store.

## Run

```sh
npm ci        # once; installs the local client from ../../clients/typescript (its dist/ must be built)
WITHSAY_BIN=$PWD/../../target/debug/withsay npm start
```

`npm start` runs `node main.ts` and relies on Node's built-in type stripping (`engines` asks for 22.18 or later).
Offline: no network, no key, no model. The run exits 1 if a line fails.
