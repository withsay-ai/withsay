#!/usr/bin/env python3
"""Hold out whole projects. Every item of a project goes to the same side, chosen by a fixed seed.

  split.py items.jsonl --seed 20261212 --heldout 0.3 --out-dir DIR

writes DIR/dev.jsonl and DIR/heldout.jsonl and prints the counts. The same input and seed always give the same files.
"""
import argparse
import os
import random
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from evalfmt import dump_jsonl, load_jsonl  # noqa: E402


def split(items, seed, heldout):
    """Return (dev, held). Projects are shuffled by seed, then taken for the held-out side until it holds
    at least `heldout` of the items. A project is never cut."""
    if not 0 < heldout < 1:
        raise ValueError("heldout must be between 0 and 1")
    by_project = {}
    for it in items:
        by_project.setdefault(it["project"], []).append(it)
    if len(by_project) < 2:
        raise ValueError("need at least two projects to hold one out")
    names = sorted(by_project)
    random.Random(seed).shuffle(names)
    want = heldout * len(items)
    held_names, n = [], 0
    for name in names[:-1]:  # the last name always stays in dev, so neither side is empty
        if n >= want:
            break
        held_names.append(name)
        n += len(by_project[name])
    held_set = set(held_names)
    dev = [it for it in items if it["project"] not in held_set]
    held = [it for it in items if it["project"] in held_set]
    return dev, held


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("items")
    ap.add_argument("--seed", type=int, required=True, help="fixed integer; record it with the results")
    ap.add_argument("--heldout", type=float, default=0.3, help="share of items to hold out (default 0.3)")
    ap.add_argument("--out-dir", required=True)
    a = ap.parse_args(argv)
    dev, held = split(load_jsonl(a.items), a.seed, a.heldout)
    os.makedirs(a.out_dir, exist_ok=True)
    dump_jsonl(os.path.join(a.out_dir, "dev.jsonl"), dev)
    dump_jsonl(os.path.join(a.out_dir, "heldout.jsonl"), held)
    print(f"seed {a.seed}: dev {len(dev)} items in {len({i['project'] for i in dev})} projects, "
          f"heldout {len(held)} items in {len({i['project'] for i in held})} projects")


if __name__ == "__main__":
    main()
