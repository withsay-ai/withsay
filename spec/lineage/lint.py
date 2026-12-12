#!/usr/bin/env python3
"""Subset JSON Schema validator for withsay-lineage/1 documents (docs/design/lineage.md section 13).

Checks only: type (name or list), required, enum, properties, items, additionalProperties (false or a schema).
Any other keyword is ignored. Standard library only.

  python3 spec/lineage/lint.py                      # the fixtures in spec/lineage/fixtures
  python3 spec/lineage/lint.py FILE...              # given documents
  python3 spec/lineage/lint.py --schema S FILE...   # against another schema
Exit 0 when every document validates, 1 otherwise.
"""
import glob
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))


def type_ok(v, t):
    if t == "object":
        return isinstance(v, dict)
    if t == "array":
        return isinstance(v, list)
    if t == "string":
        return isinstance(v, str)
    if t == "boolean":
        return isinstance(v, bool)
    if t == "null":
        return v is None
    if t == "integer":
        return isinstance(v, int) and not isinstance(v, bool)
    if t == "number":
        return isinstance(v, (int, float)) and not isinstance(v, bool)
    return False


def check(v, s, path, errs):
    if "type" in s:
        ts = s["type"] if isinstance(s["type"], list) else [s["type"]]
        if not any(type_ok(v, t) for t in ts):
            errs.append(f"{path}: expected {'|'.join(ts)}, got {type(v).__name__}")
            return
    if "enum" in s and not any(v == e and type(v) is type(e) for e in s["enum"]):
        errs.append(f"{path}: {v!r} not in enum {s['enum']!r}")
    if isinstance(v, dict):
        for k in s.get("required", []):
            if k not in v:
                errs.append(f"{path}: missing required '{k}'")
        props = s.get("properties", {})
        extra = s.get("additionalProperties", True)
        for k, x in v.items():
            if k in props:
                check(x, props[k], f"{path}.{k}", errs)
            elif extra is False:
                errs.append(f"{path}: unexpected property '{k}'")
            elif isinstance(extra, dict):
                check(x, extra, f"{path}.{k}", errs)
    if isinstance(v, list) and "items" in s:
        for i, x in enumerate(v):
            check(x, s["items"], f"{path}[{i}]", errs)


def main(argv):
    schema_path = os.path.join(HERE, "graph.schema.json")
    if argv[:1] == ["--schema"]:
        schema_path, argv = argv[1], argv[2:]
    files = argv or sorted(glob.glob(os.path.join(HERE, "fixtures", "*.json")))
    if not files:
        print("lint: no documents given or found", file=sys.stderr)
        return 1
    with open(schema_path, encoding="utf-8") as f:
        schema = json.load(f)
    bad = 0
    for p in files:
        errs = []
        try:
            with open(p, encoding="utf-8") as f:
                check(json.load(f), schema, "$", errs)
        except (OSError, ValueError) as e:
            errs.append(f"unreadable: {e}")
        print(f"{'FAIL' if errs else 'ok  '} {p}")
        for e in errs[:20]:
            print(f"     {e}")
        bad += bool(errs)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
