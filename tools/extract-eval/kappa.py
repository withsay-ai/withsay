#!/usr/bin/env python3
"""Agreement between two annotators who labelled the same items.

  kappa.py a.jsonl b.jsonl [--json report.json]

Unit for kappa: one item and one claim type. An annotator says "present" when they marked at least one asserted span
of that type (a span with none of the withholding flags set) in the item. Observed agreement and Cohen's kappa are
given per claim type and pooled. Kappa is null where chance agreement is 1 (for example a type neither annotator used).
Disagreements to adjudicate are listed from the spans themselves: a span only one annotator marked, overlapping spans
of different types, and overlapping spans of one type with different flags.
"""
import argparse
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from evalfmt import CLAIM_TYPES, FLAGS, asserted, check_item, load_jsonl  # noqa: E402


def cohen(n11, n10, n01, n00):
    n = n11 + n10 + n01 + n00
    if n == 0:
        return {"cells": 0, "observed": None, "kappa": None}
    po = (n11 + n00) / n
    pe = ((n11 + n10) * (n11 + n01) + (n01 + n00) * (n10 + n00)) / (n * n)
    return {"cells": n, "both_present": n11, "only_first": n10, "only_second": n01, "both_absent": n00,
            "observed": po, "kappa": None if pe == 1 else (po - pe) / (1 - pe)}


def overlap(a, b):
    return a["start"] < b["end"] and b["start"] < a["end"]


def flags_of(s):
    return [k for k in FLAGS if s.get(k)]


def disagreements(item_id, sa, sb):
    out = []

    def row(kind, x=None, y=None):
        d = {"item": item_id, "kind": kind}
        if x is not None:
            d["first"] = {"type": x["claim_type"], "text": x["text"], "flags": flags_of(x)}
        if y is not None:
            d["second"] = {"type": y["claim_type"], "text": y["text"], "flags": flags_of(y)}
        out.append(d)

    for x in sa:
        near = [y for y in sb if overlap(x, y)]
        same = [y for y in near if y["claim_type"] == x["claim_type"]]
        if same:
            if not any(flags_of(y) == flags_of(x) for y in same):
                row("flags_differ", x, same[0])
        elif near:
            row("type_differs", x, near[0])
        else:
            row("only_first", x)
    for y in sb:
        if not any(overlap(x, y) for x in sa):
            row("only_second", None, y)
    return out


def compare(first, second):
    ids_a = {it["id"]: it for it in first}
    ids_b = {it["id"]: it for it in second}
    if len(ids_a) != len(first) or len(ids_b) != len(second):
        raise ValueError("an item id occurs twice in one file")
    common = sorted(set(ids_a) & set(ids_b))
    for i in common:
        if ids_a[i]["text"] != ids_b[i]["text"]:
            raise ValueError(f"item {i} has different text in the two files")
    counts = {t: [0, 0, 0, 0] for t in CLAIM_TYPES}
    rows = []
    for i in common:
        a, b = ids_a[i], ids_b[i]
        for t in CLAIM_TYPES:
            x = any(s["claim_type"] == t and asserted(s) for s in a["spans"])
            y = any(s["claim_type"] == t and asserted(s) for s in b["spans"])
            counts[t][0 if x and y else 1 if x else 2 if y else 3] += 1
        rows += disagreements(i, a["spans"], b["spans"])
    pooled = [sum(c[k] for c in counts.values()) for k in range(4)]
    return {
        "scope": {
            "tool": "tools/extract-eval/kappa.py",
            "annotators": [first[0]["annotator"] if first else None, second[0]["annotator"] if second else None],
            "items_compared": len(common),
            "items_only_in_first": len(set(ids_a) - set(ids_b)),
            "items_only_in_second": len(set(ids_b) - set(ids_a)),
            "origins": sorted({it.get("origin", "unstated") for it in first + second}),
        },
        "not_established": [
            "agreement does not show either annotator is correct",
            "kappa is computed per item and claim type, not per span boundary",
            "the figures describe these annotators on these items only",
        ],
        "per_type": {t: cohen(*counts[t]) for t in CLAIM_TYPES},
        "pooled": cohen(*pooled),
        "disagreements": rows,
    }


def load_labelled(path):
    items = load_jsonl(path)
    for it in items:
        bad = check_item(it)
        if bad:
            raise ValueError(f"{path}: item {it.get('id')}: {bad[0]}")
    who = {it["annotator"] for it in items}
    if len(who) != 1:
        raise ValueError(f"{path}: expected one annotator id, found {sorted(who)}")
    return items


def fmt(x):
    return "n/a" if x is None else f"{x:.3f}"


def render(rep):
    s = rep["scope"]
    lines = [f"annotators: {s['annotators'][0]} and {s['annotators'][1]}; items compared: {s['items_compared']}; "
             f"origin: {', '.join(s['origins'])}",
             f"{'claim type':<14}{'cells':>6}{'both':>6}{'first':>6}{'second':>7}{'observed':>10}{'kappa':>8}"]
    for t, r in list(rep["per_type"].items()) + [("pooled", rep["pooled"])]:
        lines.append(f"{t:<14}{r['cells']:>6}{r.get('both_present', 0):>6}{r.get('only_first', 0):>6}"
                     f"{r.get('only_second', 0):>7}{fmt(r['observed']):>10}{fmt(r['kappa']):>8}")
    lines.append(f"disagreements to adjudicate: {len(rep['disagreements'])}")
    for d in rep["disagreements"]:
        lines.append(f"  {d['item']}  {d['kind']}  first={json.dumps(d.get('first'), ensure_ascii=False)}  "
                     f"second={json.dumps(d.get('second'), ensure_ascii=False)}")
    lines.append("not established: " + "; ".join(rep["not_established"]))
    return "\n".join(lines)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("first")
    ap.add_argument("second")
    ap.add_argument("--json", help="also write the report as JSON to this path")
    a = ap.parse_args(argv)
    try:
        first, second = load_labelled(a.first), load_labelled(a.second)
        if first[0]["annotator"] == second[0]["annotator"]:
            raise ValueError("both files carry the same annotator id; agreement needs two annotators")
        rep = compare(first, second)
    except (ValueError, OSError, IndexError) as e:
        print(f"kappa.py: {e}", file=sys.stderr)
        return 2
    if a.json:
        with open(a.json, "w", encoding="utf-8") as f:
            json.dump(rep, f, indent=1, ensure_ascii=False)
            f.write("\n")
    print(render(rep))
    return 0


if __name__ == "__main__":
    sys.exit(main())
