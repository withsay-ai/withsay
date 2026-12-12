"""Shared reading and checking of labelled-item JSONL (see README.md). Standard library only."""
import json

CLAIM_TYPES = [
    "git.commit", "git.push", "git.clean", "file.write", "test.pass", "pr.open",
    "pr.merge", "ci.pass", "pkg.publish", "deploy.live", "task.done",
]
FLAGS = ["negated", "future", "conditional", "quoted"]
FORMATS = ["plain", "markdown"]


def load_jsonl(path):
    items = []
    with open(path, encoding="utf-8") as f:
        for n, line in enumerate(f, 1):
            if line.strip():
                try:
                    items.append(json.loads(line))
                except ValueError as e:
                    raise ValueError(f"{path}:{n}: not JSON ({e})")
    return items


def dump_jsonl(path, items):
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        for it in items:
            f.write(json.dumps(it, ensure_ascii=False, sort_keys=True) + "\n")


def asserted(span):
    """A span is a claim the agent makes only when none of the withholding flags is set."""
    return not any(span.get(k) for k in FLAGS)


def check_item(it, labelled=True):
    """Return a list of problems with one item; an empty list means it fits the format."""
    bad = []
    for k in ("id", "project", "session", "text"):
        if not isinstance(it.get(k), str) or not it[k]:
            bad.append(f"{k} must be a non-empty string")
    if it.get("format", "plain") not in FORMATS:
        bad.append("format must be plain or markdown")
    if not labelled:
        return bad
    if not isinstance(it.get("annotator"), str) or not it["annotator"]:
        bad.append("annotator must be a non-empty string")
    spans = it.get("spans")
    if not isinstance(spans, list):
        return bad + ["spans must be a list"]
    text = it.get("text") or ""
    for i, s in enumerate(spans):
        p = f"spans[{i}]"
        if s.get("claim_type") not in CLAIM_TYPES:
            bad.append(f"{p}.claim_type is not one of the claim types")
        a, b = s.get("start"), s.get("end")
        if not (isinstance(a, int) and isinstance(b, int) and 0 <= a < b <= len(text)):
            bad.append(f"{p} start/end must satisfy 0 <= start < end <= length of text")
            continue
        if s.get("text") != text[a:b]:
            bad.append(f"{p}.text does not equal text[start:end]")
        for k in FLAGS:
            if not isinstance(s.get(k), bool):
                bad.append(f"{p}.{k} must be true or false")
    return bad
