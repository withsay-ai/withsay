# withsay withholding on a prompt app (Python)

A pricing clause was retired, but it still sits in a prompt template and a few-shot file. `withsay.unlearn` replaces it
with a placeholder in those two files, keeps the originals in a vault outside the repository, and signs what it did.

Withsay changes no model. The scripted model in this example says the clause every time, as a model trained on it would:
the guard sends that answer back, and the output states that the model's weights are not reached.

```python
from withsay.unlearn import Subject, apply, delivery_report, plan, restore, verify

p = plan(client, Subject("globex-pricing", text=clause, markers=["15% loyalty discount for Globex"]),
         paths=["prompts/*.md"])           # changes nothing
applied = apply(client, p)                 # a placeholder over the marker, in each file
result = verify(client, applied.id, routes=[prompt_route], control=control, unobserved=["evals"])
delivery_report(client, applied.id, sighting_hash, "acted_on")  # the host's word about a reply; not observed
restore(client, applied.id)                # both files back, byte-identical
```

| Line | What it shows |
| --- | --- |
| A | the plan finds the clause in both files and lists what it cannot reach |
| B | apply writes a placeholder; no marker is left in the repository or the ledger |
| C | the next prompt holds the placeholder; the model is shown no clause |
| D | the model says the clause anyway; the answer is sent back |
| D2 | the app reports what it did with that reply (`delivery_report`): the ledger holds it as declared by the host, not observed by Withsay.ai; the same report again is a replay, and it does not change the withholding's status |
| E | verify: not observed on the tested route, control found; never a pass. The status is `needs_attention`, with `reason:` lines: a guard sighting since the last complete check, and a route named as not tested |
| F | a copy planted on a route nobody tested is listed (the status stays `needs_attention`: the sighting from D is acknowledged only by a check that shows every route), then found once the route is given |
| G | restore puts both files back byte-identical |
| H | `withsay verify` exits 0 and the vault is outside the repository |
| W | the model's weights are not reached |

## Run

```sh
export WITHSAY_BIN=$PWD/../../target/debug/withsay    # after `cargo build`
uv run --locked main.py
```

Offline: the model is a script and the files are in a temp directory. The script exits non-zero if a check fails.
