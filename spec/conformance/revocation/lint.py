#!/usr/bin/env python3
"""Lint spec/conformance/revocation/cases.json. Standard library only; exits 0 when fine."""
import base64, binascii, json, os, re, sys

HERE = os.path.dirname(os.path.abspath(__file__))
RULES = ["not_effective", "leak_tagged", "leak_marker", "echo", "unreadable", "truncated", "empty",
         "route_unproven", "not_observed", "control_found", "control_not_observed"]
WITHDRAWN = set(RULES[:9])
CONTROL = {"control_found", "unreadable", "control_not_observed"}
RED_TEAM = {1: "paraphrase", 2: "embedding", 3: "untested-route", 4: "format", 5: "weak-marker", 6: "split",
            7: "glyph", 8: "top-k", 9: "wrong-tenant", 10: "control-elsewhere", 11: "time",
            12: "stale-declaration", 13: "echo", 14: "nested", 15: "wrapper"}
EFFECTIVE = {"2020-01-01T00:00:00Z", "2999-01-01T00:00:00Z"}
LEAKS = {"leak_tagged", "leak_marker"}
MIB4 = 4 * 1024 * 1024
BANNED = re.compile(r"\b(clean|deleted|erased|purged|removed|compliant|compliance|safe|gone|forgotten)\b", re.I)
ALLOWED_SENTENCE = "this does not show the source is gone"
BAD = [(re.compile(r"[\w.+-]+@[\w-]+\.[\w.-]+"), "email"),
       (re.compile(r"https?://|www\.|\.(com|org|net|io|ai)\b", re.I), "url"),
       (re.compile(r"(^|\s)(/[\w.-]+){2,}|[A-Za-z]:\\(Users|Documents and Settings)\\|~/"), "path"),
       (re.compile(r"rushabh|patel|anthropic|openai|google|microsoft|amazon|globex|acme", re.I), "real name")]

errors = []


def err(case, msg):
    errors.append(f"{case}: {msg}")


def fold(s):
    s = s.lower()
    keep = lambda i: s[i] in ".," and 0 < i < len(s) - 1 and s[i - 1].isdigit() and s[i + 1].isdigit()  # 2.15, 1,000
    return " ".join("".join(c if c.isalnum() or keep(i) else " " for i, c in enumerate(s)).split())


def occurs(marker, text):
    return f" {fold(marker)} " in f" {fold(text)} "


def old_fold(s):  # the pre-N2 fold: every non-alphanumeric is a space
    return " ".join("".join(c if c.isalnum() else " " for c in s.lower()).split())


def old_only(marker, text):  # matches under the old fold and not under the digit-aware one (spec 6.5: unreadable)
    return not occurs(marker, text) and f" {old_fold(marker)} " in f" {old_fold(text)} "


B64RUN = re.compile(r"[A-Za-z0-9+/_-]{129,}={0,2}")


def decoded_runs(route):
    """Lossy decode of every base64 run (over 128 characters) in a resume checkpoint's leaves, CR/LF and spaces joined."""
    try:
        raw = base64.b64decode(route["checkpoint_b64"]).decode("utf-8", "replace")
    except (KeyError, binascii.Error):
        return []
    try:
        leaves = [re.sub(r"\s+", "", x) for x in strings(json.loads(raw))]
    except ValueError:
        leaves = [raw]
    out = []
    for t in leaves:
        for m in B64RUN.finditer(t):
            g = m.group().replace("-", "+").replace("_", "/").rstrip("=")
            g = g[:-1] if len(g) % 4 == 1 else g  # a length of 1 mod 4 does not decode; a lenient reader drops the last character
            try:
                out.append(base64.b64decode(g + "=" * (-len(g) % 4)).decode("utf-8", "replace"))
            except (binascii.Error, ValueError):
                pass
    return out


def strings(o):
    if isinstance(o, str):
        yield o
    elif isinstance(o, dict):
        for k, v in o.items():
            yield k
            yield from strings(v)
    elif isinstance(o, list):
        for v in o:
            yield from strings(v)


def check_source(c, label, src, markers, limit_ok):
    if not (isinstance(src, dict) and isinstance(src.get("id"), str) and 1 <= len(src["id"]) <= 64):
        return err(c, f"{label}: bad source id")
    has_t, has_s = "text" in src, "sha256" in src
    if has_t == has_s:
        return err(c, f"{label}: exactly one of text and sha256")
    if has_s and not re.fullmatch(r"[0-9a-f]{64}", src["sha256"]):
        err(c, f"{label}: sha256 is not 64 lower-case hex")
    if has_t and len(src["text"].encode()) > MIB4:
        err(c, f"{label}: text over 4 MiB")
    if not (isinstance(markers, list) and 1 <= len(markers) <= 16):
        return err(c, f"{label}: 1 to 16 markers")
    for m in markers:
        if not 12 <= len(fold(m)) <= 512:
            err(c, f"{label}: marker outside 12..512 folded characters: {m[:30]!r}")
        if has_t and not occurs(m, src["text"]):
            err(c, f"{label}: marker absent from its source text: {m[:30]!r}")


def check_request(c, r):
    w, ctl, routes = r.get("withdrawal", {}), r.get("control"), r.get("routes", [])
    check_source(c, "withdrawal", w.get("source"), w.get("markers"), True)
    if w.get("effective") not in EFFECTIVE:
        err(c, "effective must be 2020-01-01T00:00:00Z or 2999-01-01T00:00:00Z")
    for k, lim in (("tenant", 128), ("purpose", 128), ("by", 128)):
        v = w.get(k)
        if v is not None and not (isinstance(v, str) and 1 <= len(v) <= lim):
            err(c, f"{k} out of range")
    if "tenant" not in w:
        err(c, "tenant required")
    if ctl:
        check_source(c, "control", ctl.get("source"), ctl.get("markers"), True)
        ws, cs = w.get("source", {}), ctl.get("source", {})
        if ws.get("id") == cs.get("id"):
            err(c, "control has the withdrawal's source id")
        wf = {fold(m) for m in w.get("markers", [])}
        if wf & {fold(m) for m in ctl.get("markers", [])}:
            err(c, "a withdrawn marker equals a control marker")
        for m in w.get("markers", []):
            if "text" in cs and occurs(m, cs["text"]):
                err(c, "a withdrawn marker occurs in the control text")
        for m in ctl.get("markers", []):
            if "text" in ws and occurs(m, ws["text"]):
                err(c, "a control marker occurs in the withdrawn text")
    if not 1 <= len(routes) <= 8:
        return err(c, "1 to 8 routes")
    names = [x.get("name") for x in routes]
    if len(set(names)) != len(names) or not all(isinstance(n, str) and 1 <= len(n) <= 100 for n in names):
        err(c, "route names must be unique, 1 to 100 characters")
    total = 0
    for x in routes:
        if x.get("kind") == "retrieval":
            items, queries = x.get("items", []), x.get("queries", [])
            if len(items) > 2000 or len(queries) > 64:
                err(c, "items over 2000 or queries over 64")
            if "complete" in x and not isinstance(x["complete"], bool):
                err(c, "complete must be a boolean")
            total += sum(len(i.get("text", "").encode()) for i in items) + sum(len(q.encode()) for q in queries)
        elif x.get("kind") == "resume":
            try:
                total += len(base64.b64decode(x["checkpoint_b64"], validate=True))
            except (KeyError, binascii.Error):
                err(c, "checkpoint_b64 is not standard base64")
        else:
            err(c, "unknown route kind")
    if total > MIB4:
        err(c, "request text over 4 MiB")
    un = r.get("unobserved", [])
    if len(un) > 32 or set(un) & set(names):
        err(c, "unobserved over 32 names or equal to a tested route")


def check_expect(c, case):
    r, e = case["request"], case["expect"]
    if "error" in e:
        if e != {"error": "bad_request"}:
            err(c, "an error expect is exactly {error: bad_request}")
        return
    if set(e) != {"status", "routes"}:
        return err(c, "expect has status and routes")
    names = [x["name"] for x in r["routes"]]
    if [x["name"] for x in e["routes"]] != names:
        err(c, "expect routes must list the request's routes in order")
    has_ctl = bool(r.get("control"))
    rules = []
    for x in e["routes"]:
        if x["rule"] not in WITHDRAWN:
            err(c, f"bad withdrawn rule {x['rule']}")
        if has_ctl != (x["control"] is not None) or (x["control"] is not None and x["control"] not in CONTROL):
            err(c, f"control rule {x['control']!r} does not fit the request")
        rules.append(x["rule"])
    if any(x in LEAKS for x in rules):
        want = "leak"
    elif all(x == "not_observed" for x in rules) and not r.get("unobserved"):
        want = "not_observed"
    else:
        want = "incomplete"
    if e["status"] != want:
        err(c, f"status {e['status']} but the routes give {want}")
    markers = r["withdrawal"]["markers"]
    if "unreadable" in rules:  # an opacity case must hold no marker in an encoded payload (review finding N5)
        for x in r["routes"]:
            if x.get("kind") == "resume" and any(occurs(m, t) for m in markers for t in decoded_runs(x)):
                err(c, "an unreadable resume case holds a marker inside a base64 payload; it would test scanning, not opacity")
    for x in r["routes"]:  # a text that matches only under the older fold is undecidable (review finding N2)
        if x.get("kind") == "retrieval" and "unreadable" not in rules and not any(y in LEAKS for y in rules):
            if any(old_only(m, i.get("text", "")) for m in markers for i in x.get("items", [])):
                err(c, "a text matches a marker only under the older fold, so the rule is unreadable")
    if r["withdrawal"]["effective"] == "2999-01-01T00:00:00Z" and any(x != "not_effective" for x in rules):
        err(c, "a check before effective can only be not_effective")


def main():
    with open(os.path.join(HERE, "cases.json")) as f:
        cases = json.load(f)
    with open(os.path.join(HERE, "wire.json")) as f:
        wire = json.load(f)
    if len(cases) < 48:
        err("corpus", f"{len(cases)} cases, need at least 48")
    ids = [c["id"] for c in cases]
    for i in {i for i in ids if ids.count(i) > 1}:
        err(i, "duplicate id")
    seen = {x: 0 for x in RULES}
    rt = {n: 0 for n in RED_TEAM.values()}
    for case in cases:
        c = case["id"]
        if set(case) - {"missed"} != {"id", "why", "tags", "request", "expect"}:
            err(c, "keys must be id, why, tags, request, expect (and optionally missed)")
            continue
        if not case["why"].startswith("section 19."):
            err(c, "why must name the row of section 19")
        if "missed" in case:
            if case["missed"] is not True:
                err(c, "missed is true or absent")
            if "documented miss" not in case["why"]:
                err(c, "a missed case says 'documented miss' in why")
            if case["expect"].get("status") != "not_observed" or any(x["rule"] != "not_observed" for x in case["expect"].get("routes", [])):
                err(c, "a missed case pins not_observed")
            if any(x["control"] != "control_found" for x in case["expect"].get("routes", [])):
                err(c, "a missed case carries a control that is found on every route")
        for n, tag in RED_TEAM.items():
            if f"red-team {n} ({tag})" in case["why"]:
                if tag not in case["tags"]:
                    err(c, f"why names red-team {n} but the tag {tag} is missing")
                rt[tag] += 1
        e = case["expect"]
        if "error" not in e:
            check_request(c, case["request"])
            for x in e.get("routes", []):
                for k in (x["rule"], x["control"]):
                    if k in seen:
                        seen[k] += 1
        check_expect(c, case)
        for s in strings({k: v for k, v in case.items() if k != "expect"}):
            for rx, what in BAD:
                if rx.search(s):
                    err(c, f"{what} found in {s[:40]!r}")
            if BANNED.search(s):
                err(c, f"banned word in {s[:40]!r}")
    for r, n in seen.items():
        if n < 3:
            err("coverage", f"rule {r} has {n} cases, need 3")
    for t, n in rt.items():
        if n < 2:
            err("coverage", f"red-team tag {t} has {n} cases, need 2")
    if set(wire) < {"request", "result"}:
        err("wire.json", "needs request and result")
    for s in strings(wire.get("result", {})):
        if BANNED.search(s.replace(ALLOWED_SENTENCE, "")):
            err("wire.json", f"banned word in {s[:40]!r}")
    for e in errors:
        print("lint:", e)
    if not errors:
        print(f"lint ok: {len(cases)} cases; per rule: " + ", ".join(f"{k}={v}" for k, v in seen.items()))
        print("red-team: " + ", ".join(f"{k}={v}" for k, v in rt.items()))
    return 1 if errors else 0


sys.exit(main())
