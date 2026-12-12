# withsay unlearn + Google ADK (Python)

A withholding of one pricing memo from an agent's note file, `CLAUDE.md` and memory store, with `WithsayPlugin`
attached. Withsay changes no model: a withholding acts on the channels it is given and on nothing else, and every
result prints what was acted on, what was looked at and what was never reached.

```python
plugin = WithsayPlugin(client=client, withhold_context=True)
runner = InMemoryRunner(app=App(name=APP, root_agent=agent, plugins=[plugin]))
```

With `withhold_context=True`, `before_model_callback` sends the text of the request (text parts and the strings in
tool results) to the daemon and puts the placeholder over the memo, in copies: the model reads placeholders, and the
events the session service stores keep their text. The gate sends back an answer that repeats the memo, even when the run's
requests held only placeholders.

## Run

```sh
WITHSAY_BIN=/path/to/withsay uv run main.py
```

You need Python 3.11 or later and [uv](https://docs.astral.sh/uv/). The example starts its own `withsay serve` in a
temporary root with its own `WITHSAY_HOME`. It is offline: a scripted `BaseLlm` replays fixed responses; ADK, the
tools, the plugin, the files, the daemon, the vault and the ledger are real. It exits 1 if a check fails.

## Lines

| | What it shows |
| --- | --- |
| A | The plan finds the memo in three channels, lists the exported event log as a `log:` channel, found and not edited, and changes nothing |
| B | Apply writes placeholders; no receipt holds the memo |
| C | A fresh session is shown placeholders only |
| N | `before_model_callback` adds the notice to the model's request |
| L | The request is rewritten before every model call; the stored events are not |
| D | The model repeats the memo although this run's requests held only placeholders; the gate sends the answer back |
| E | Verify: not observed on the tested route, control found; the status is needs_attention |
| F | A copy on an untested store is listed, then found once its route is given |
| G | Restore returns the files and the store byte-identical |
| H | `withsay verify` exits 0; the vault is under `WITHSAY_HOME`, outside the repository |
