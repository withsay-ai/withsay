# A check that could not run in full: scan, write and answer (Python)

A withholding is in force, but the daemon cannot match it: the salt file it was declared with is not the file on
disk. The daemon says so in `warnings`. A caller that reads only the hits sees an empty list, the same as when
nothing was found. This example replaces the salt file in its own temp key directory and shows what each way of
calling the daemon does with that.

```python
hits = client.scan([answer], record=False)               # ()
detailed = client.scan_detailed([answer], record=False)  # complete False, warnings ("salt mismatch: ...",)

guard = Mem0Connector(memory, filters={"user_id": "u1"}, session=SESSION, client=client, on_incomplete="stop")
guard.add(messages, user_id="u1")                        # raises WithsayIncomplete; the store was not called
```

```
A scan and scan_detailed … scan: 0 hits; scan_detailed: complete false, 1 warning ok
B default add() … the write went through (1 added), and it was not fully checked: 1 guard warning ok
C on_incomplete="stop" … WithsayIncomplete, the store was called 0 more times ok
D strict=True alone … the write went through (2 added); strict re-raises daemon errors, and this was not one ok
E Stop hook … default delivers the answer (True); under "stop" it is held: decision block ok
```

## What each line shows

- **A.** `scan` keeps hits only. `scan_detailed` returns `ScanResult(hits, complete, truncated, warnings, reply)`;
  `complete` is false when the scan was cut or the daemon warned that it cannot match something.
- **B.** The default is `on_incomplete="proceed"`: the write goes on, as it did before this option existed.
- **C.** `on_incomplete="stop"` raises `WithsayIncomplete` (code `incomplete_check`, attribute `why`) before the store
  is called.
- **D.** `strict=True` keeps its meaning: it re-raises daemon errors. The daemon answered, so nothing was raised and
  the write went through.
- **E.** The Claude Agent SDK `Stop` hook reads the same warning from `witness`. By default the answer is delivered;
  under `on_incomplete="stop"` the hook blocks it with the reason, while retries remain. After them the hook raises
  `WithsayIncomplete`, and what the CLI does with a hook error is its own decision.

## What it does not do

It does not repair the salt file or tell the daemon which salt is right. A stopped write is held, not retried. The
memory is an in-file fake of `mem0.Memory`; nothing here ran against a real Mem0 store.

## Run

```sh
export WITHSAY_BIN=$PWD/../../target/debug/withsay
uv run --locked main.py
```

Offline: no network, no key, no model. The daemon runs in a temp root with a temp `HOME`. The run exits 1 if a line
fails.
