# withsay unlearn + Claude Agent SDK (Python)

A withholding of one pricing memo from an agent's note file, `CLAUDE.md` and memory store, with `withsay_hooks()`
attached. Withsay changes no model: a withholding acts on the channels it is given and on nothing else, and every
result prints what was acted on, what was looked at and what was never reached.

```python
hooks = withsay_hooks(client=client)  # UserPromptSubmit notice, Stop guard; withhold_context=True is refused
plan = unlearn.plan(client, subject, [store], paths=["notes/**"], recovery=True)
applied = unlearn.apply(client, plan, [store])
```

The hooks cannot rewrite the context a live session already holds (`withhold_context=True` raises `ValueError`),
so the plan names the session whose transcript holds the memo and says to restart it.

## Run

```sh
WITHSAY_BIN=/path/to/withsay uv run main.py
```

You need [uv](https://docs.astral.sh/uv/). The example starts its own `withsay serve` in a temporary root with its
own `WITHSAY_HOME`, key directory and `CLAUDE_CONFIG_DIR`, and never touches your `~/.claude`. It is offline: the
SDK's CLI is never started; a scripted model's turns are replayed as the hook inputs the CLI would send. The hooks,
the files, the daemon, the vault and the ledger are real. It exits 1 if a check fails.

## Lines

| | What it shows |
| --- | --- |
| A | The plan finds the memo in three channels, lists the live transcript as found and not reached, and changes nothing |
| B | Apply writes placeholders; no receipt and no file of the repository holds the memo |
| C | A fresh session reads the files and the store and is shown placeholders only |
| N | The next prompt of the live session carries the notice (UserPromptSubmit) |
| D | The live session's answer repeats the memo; the Stop hook sends it back; the second answer is released |
| L | The live context was not rewritten: restart the session |
| E | Verify: not observed on the tested route, control found; the status is needs_attention, and the `reason:` lines say why: the transcript is found and not reached, and the answer in D is a guard sighting |
| F | A copy on an untested store is listed, then found once its route is given |
| G | Restore returns the files and the store byte-identical |
| H | `withsay verify` exits 0; the vault is under `WITHSAY_HOME`, outside the repository |
