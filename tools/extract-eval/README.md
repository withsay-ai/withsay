# Extraction evaluation set and tools (owner action O8)

Everything needed to produce a measured figure for the rule extractor, except the people. This directory holds the
format, the labelling page, the agreement and split tools and a small seed set. The harness that runs the extractor is
`crates/withsay-extract/examples/eval.rs`. Python tools use only the standard library.

What is not here: annotators, and the 1,000 labelled claims they would produce. No measured figure exists. The
seed set is `synthetic-seed`: invented text, labelled by its author without running the extractor, written to exercise
the tools. A table computed from it tests the harness. It says nothing about how the extractor behaves on real
assistant messages, and no figure from it may be quoted as a property of the product.

## Item format (`schema.json`)

One JSON object per line. A labelled item:

| Field | Meaning |
| --- | --- |
| `id`, `project`, `session` | Strings. `project` is the unit the split keeps whole. |
| `format` | `plain`, or `markdown` when the message has lists, headings, tables, quotes or code. |
| `origin` | `synthetic-seed` for the seed set. Real study files say where the text came from. |
| `text` | The assistant message. |
| `annotator` | An identifier assigned by the study. Never a name. |
| `spans` | The marked phrases. Each has `claim_type`, `start`, `end` (Unicode code points, end exclusive), `text` (a copy of `text[start:end]`) and four booleans: `negated`, `future`, `conditional`, `quoted`. |

An item before labelling has only `id`, `project`, `session`, `text` and optionally `format` and `origin`.

A span with none of the four flags set is a claim the assistant made. A flagged span is recorded so that the cases the
review named (negation, future, quotation) are visible, but it is not counted as a claim.

Claim types are the eleven the rules produce (`schema.json`). Labelling guidance is in the page itself and in short:
mark the phrase that makes the claim, not the sentence; do not mark code blocks, block quotes, tables, questions or
instructions to the assistant; a hedge sets no flag; mark a claim in unexpected wording anyway.

## Tools

| File | Use |
| --- | --- |
| `label.html` | Open in a browser from disk. Load a JSONL file, enter an annotator id, select a phrase (mouse, or Shift and the arrow keys), choose a type and flags, add the span. Export writes `labels-ID.jsonl` with reviewed items only. No network request, no stored data, no pictures. Keys: Alt+Enter adds a span, Alt+Comma and Alt+Period move between items. |
| `kappa.py A.jsonl B.jsonl [--json R.json]` | Two annotators, same items. Observed agreement and Cohen's kappa per claim type and pooled (unit: one item and one claim type), and the list of disagreements to adjudicate. Kappa is null where chance agreement is 1. |
| `split.py ITEMS.jsonl --seed N --out-dir DIR` | Writes `dev.jsonl` and `heldout.jsonl`. Whole projects are held out; a project is never cut. The same input and seed give the same files. Record the seed with any result. |
| `evalfmt.py` | Reading and checking of the format, shared by the tools. |
| `seed/build_seed.py` | Writes `seed/seed.jsonl` (133 invented items in 22 projects) from text and phrases, so the offsets are computed, not typed. |
| `test_extract_eval.py` | `python3 -m unittest discover -s tools/extract-eval -v` |

## Running the harness

```
cargo run --offline -p withsay-extract --example eval -- ITEMS.jsonl [--out REPORT.json]
```

For each message it runs the extractor and compares claims. The unit is one sentence and one claim type, so a claim
counts as found when the extractor returns that type in the sentence holding the labelled phrase; character boundaries
are not compared. Where the extractor merges equal claims within a message (same type and object), repeat the same
claim in one message only if you accept that one counts. The output has precision, recall and F1 per claim type with
counts and a 95 percent Wilson interval, then every false positive (with a note when the sentence holds a flagged
span) and every false negative, each with its text. `--out` writes the same as JSON with a `scope` block and a
`not_established` list. When every item is `synthetic-seed` the report says it is a test of the harness.

## What the owner still has to do

1. Recruit annotators and give each an identifier.
2. Have two of them label the same items with `label.html`; run `kappa.py`; adjudicate the listed disagreements.
3. Build the 1,000 labelled claims from real assistant messages the owner may use, with a project field.
4. Run `split.py` with a recorded seed, run the harness on the held-out side, and publish the report with its scope.
