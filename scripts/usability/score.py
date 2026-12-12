#!/usr/bin/env python3
"""Score the usability sheet (docs/usability/SHEET.csv) against docs/usability/PROTOCOL.md.

    python3 scripts/usability/score.py [--sheet FILE] [--questions FILE] [--limit SECONDS] [--json]

Study 1: how many participants reached a first receipt within the limit (default 300 seconds, the protocol's
threshold), and the median time of those who completed. Study 2: the share of comprehension items answered with the
key in QUESTIONS.md. Every figure is printed with the count behind it, and the participant count n is stated. Shares
are cut to one decimal, never rounded up. A sheet with no rows prints n=0 and no rate.

Exit 0 when the sheet was scored (including an empty one), 2 when a row is invalid (each problem is printed with its
line number and nothing is scored), 64 for a usage error.
"""
import argparse
import csv
import json
import re
import statistics
import sys
from datetime import datetime, timezone
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
FIELDS = ["participant", "study", "task", "start", "end", "completed", "errors", "help_asked", "answer", "quote"]
TASKS = {"1": {"first_receipt"}, "2": {"receipt_page", "lineage_page"}}
YESNO = {"yes", "no"}


def read_key(text):
    """The answer key: lines `Q01 A` inside the fenced block tagged answer-key."""
    m = re.search(r"```answer-key\n(.*?)```", text, re.S)
    if not m:
        raise ValueError("no answer-key block in the questions file")
    return {k: v for k, v in (ln.split() for ln in m.group(1).splitlines() if ln.strip())}


def when(s):
    d = datetime.fromisoformat(s.replace("Z", "+00:00"))
    return d if d.tzinfo else d.replace(tzinfo=timezone.utc)


def load(path, key):
    """Rows of the sheet and the problems found in them (line numbers count the header as line 1)."""
    with open(path, newline="") as f:
        rd = csv.DictReader(f)
        if rd.fieldnames != FIELDS:
            return [], [f"line 1: header must be {','.join(FIELDS)}"]
        rows, bad, seen = [], [], set()
        for ln, r in enumerate(rd, 2):
            p = lambda m: bad.append(f"line {ln}: {m}")
            if None in r or None in r.values():
                p("wrong number of fields")
                continue
            if not r["participant"].strip():
                p("participant is empty")
            if r["study"] not in TASKS:
                p("study must be 1 or 2")
                continue
            if r["task"] not in TASKS[r["study"]] | (set(key) if r["study"] == "2" else set()):
                p(f"task {r['task']!r} is not a task of study {r['study']}")
                continue
            if (r["participant"], r["study"], r["task"]) in seen:
                p("a second row for the same participant, study and task")
            seen.add((r["participant"], r["study"], r["task"]))
            if r["task"] in key:
                if r["answer"] and r["answer"] not in set("ABCD"):
                    p("answer must be A, B, C or D, or empty")
            else:
                if r["completed"] not in YESNO:
                    p("completed must be yes or no")
                if r["help_asked"] not in YESNO:
                    p("help_asked must be yes or no")
                if not r["errors"].isdigit():
                    p("errors must be a whole number")
                try:
                    s = when(r["start"]) if r["start"] else None
                    e = when(r["end"]) if r["end"] else None
                except ValueError:
                    p("start and end must be ISO 8601, for example 2026-01-01T10:00:00Z")
                    continue
                if r["completed"] == "yes" and not (s and e):
                    p("a completed row needs start and end")
                if s and e and e < s:
                    p("end is before start")
                r["_seconds"] = (e - s).total_seconds() if s and e else None
            rows.append(r)
    return rows, bad


def share(k, n):
    return None if n == 0 else {"count": k, "of": n, "percent": (1000 * k // n) / 10}


def score(rows, key, limit):
    s1 = [r for r in rows if r["study"] == "1"]
    done = [r for r in s1 if r["completed"] == "yes"]
    within = [r for r in done if r["_seconds"] <= limit]
    secs = [r["_seconds"] for r in done]
    s2 = [r for r in rows if r["study"] == "2" and r["task"] in key]
    right = [r for r in s2 if r["answer"] == key[r["task"]]]
    per_q = {q: [sum(1 for r in s2 if r["task"] == q and r["answer"] == key[q]), sum(1 for r in s2 if r["task"] == q)]
             for q in sorted(key)}
    return {
        "scope": "computed from the rows in the sheet and nothing else",
        "study1": {
            "n": len({r["participant"] for r in s1}), "limit_seconds": limit, "completed": share(len(done), len(s1)),
            "within_limit": share(len(within), len(s1)),
            "within_limit_no_help": share(sum(1 for r in within if r["help_asked"] == "no"), len(s1)),
            "median_seconds_of_completed": statistics.median(secs) if secs else None, "n_completed": len(done),
            "participants_with_errors": sum(1 for r in s1 if int(r["errors"]) > 0),
        },
        "study2": {
            "n": len({r["participant"] for r in s2}), "items_scored": len(s2),
            "unanswered": sum(1 for r in s2 if not r["answer"]), "correct": share(len(right), len(s2)),
            "per_item": {q: share(k, n) for q, (k, n) in per_q.items()},
        },
        "not_established": [
            "that these participants represent any wider group",
            "anything about a participant who is not in the sheet",
            "a blank answer counts as not correct",
        ],
    }


def fmt(sh):
    return "no rows, no rate" if sh is None else f"{sh['count']} of {sh['of']} ({sh['percent']:.1f}%)"


def render(d):
    a, b = d["study1"], d["study2"]
    med = a["median_seconds_of_completed"]
    out = [
        f"study 1, first receipt   n = {a['n']} participants",
        f"  completed                       {fmt(a['completed'])}",
        f"  within {a['limit_seconds']} seconds             {fmt(a['within_limit'])}",
        f"  within, and asked for no help   {fmt(a['within_limit_no_help'])}",
        "  median seconds of those who completed (n = %d)   %s" % (a["n_completed"], "none" if med is None else (str(int(med)) if med == int(med) else str(med))),
        f"  participants with one or more errors   {a['participants_with_errors']}",
        f"study 2, comprehension   n = {b['n']} participants, {b['items_scored']} items scored, {b['unanswered']} unanswered",
        f"  correct                         {fmt(b['correct'])}",
    ]
    out += [f"    {q}  {fmt(v)}" for q, v in b["per_item"].items() if v]
    out += ["not established: " + "; ".join(d["not_established"])]
    return "\n".join(out)


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--sheet", default=str(REPO / "docs/usability/SHEET.csv"))
    ap.add_argument("--questions", default=str(REPO / "docs/usability/QUESTIONS.md"))
    ap.add_argument("--limit", type=float, default=300)
    ap.add_argument("--json", action="store_true")
    a = ap.parse_args(argv)
    try:
        key = read_key(Path(a.questions).read_text())
        rows, bad = load(a.sheet, key)
    except (OSError, ValueError) as e:
        print(f"score: {e}", file=sys.stderr)
        return 64
    if bad:
        print("\n".join(bad), file=sys.stderr)
        return 2
    d = score(rows, key, a.limit)
    print(json.dumps(d, indent=2) if a.json else render(d))
    return 0


if __name__ == "__main__":
    sys.exit(main())
