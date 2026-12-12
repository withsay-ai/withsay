# Mem0: a paraphrase found on the recheck by the version tag it carries (Python)

A pricing memo is withheld. A memory restates it in other words, so no marker of the memo is in its text, but the
pipeline that wrote it tagged it with the memo's version id (`source_version` in the memory's metadata). The plan
finds that memory by the tag. A tagged copy that another route writes back later is found by the recheck, because
`Mem0Connector.reprobe` hands each result's tag to the check. A paraphrase with no tag and no marker is found by
neither.

```python
store = Mem0Connector(memory, filters={"user_id": "u1"}, session=None, client=client, name="mem0:u1")
# A subject given with its text and that text's hash is a document: the recheck knows its version id.
subject = Subject("pricing-memo", text=MEMO, sha256=DIGEST, markers=[MARKER], tags=[TAG])
p = plan(client, subject, [store])
applied = apply(client, p, [store])
result = verify(client, applied.id, [store], queries=["fifteen percent"])   # CONTRADICTED, leak_tagged
```

```
A plan … 1 occurrence, found by {'m1': 'tag'}; m2 has no tag and is not listed ok
B apply, then a tagged copy … applied; m1 holds the placeholder; m4 was written back by another route with the same tag ok
   CONTRADICTED  leak_tagged: the tested route store:mem0:u1 returned 1 item tagged with the withdrawn version
C verify finds the tagged copy … CONTRADICTED leak_tagged; status found ok
   UNVERIFIABLE  not_observed: not observed on the tested route store:mem0:u2 (2 items, control found); 0 routes not observed
   m5 restates the memo in other words and carries no tag: nothing finds it, and that is not evidence of absence
D untagged paraphrase … UNVERIFIABLE not_observed; status needs_attention ok
```

## What each line shows

- **A.** The tag is `<label>@sha256:<hash of the memo's text>`. The plan finds the tagged memory by it, and does not
  list the untagged paraphrase.
- **B.** The placeholder is written. The copy that comes back later was not written through the connector, so the
  connector's write guard never saw it.
- **C.** The connector's `reprobe` reads the store with its own search and sets `source_version` on each result from the
  memory's metadata. The check compares it with the memo's version id.
- **D.** An untagged paraphrase has nothing for the check to find it by. On a route the caller vouches is complete, and
  with a control fact found on it, the result is UNVERIFIABLE `not_observed`. That says the memo was not observed
  there. It is not evidence that nothing restates it.

## What it does not do

It finds literal copies and copies that carry the tag. It does not find paraphrases without one, summaries or
embeddings. `reprobe` never sets `complete`: the connector cannot vouch that a search returned every memory, so a route
built from it ends as `truncated` unless the caller vouches for it. The store is an in-memory fake of `mem0.Memory`;
nothing here ran against a real Mem0 store.

## Run

```sh
export WITHSAY_BIN=$PWD/../../target/debug/withsay
uv run --locked main.py
```

Offline: no network, no key, no model. The daemon runs in a temp root with a temp `HOME`. The run exits 1 if a line
fails.
