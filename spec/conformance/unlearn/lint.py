#!/usr/bin/env python3
"""Lint spec/conformance/unlearn/{cases,guard,wording}.json. Standard library only; exits 0 when fine."""
import json, os, re, sys

HERE = os.path.dirname(os.path.abspath(__file__))

RULES = ["found_in_output", "declared", "not_reached", "failed", "skipped", "applied_reported", "applied", "released",
         "restored_identical", "restored_reported", "restored_new_id", "not_restored"]
KINDS = ["file", "instructions", "store", "vector", "context", "tool_result", "output", "transcript", "checkpoint",
         "log", "ledger", "history"]
RED_TEAM = ["weights", "paraphrase", "untagged-chunk", "embedding", "history", "live-context", "streamed", "tool-reread",
            "loop-rederive", "vault-read", "draft-left", "caller-lies", "truncated-scan", "glyph", "split", "encoding",
            "short-marker-flood", "restore-drift", "salt-lost", "wrapper"]
# Topics section 15 CF asks for (each needs at least one case).
TOPICS = ["op:plan", "op:apply", "op:verify", "op:restore", "op:show", "op:list", "op:lineage", "op:report", "op:scan",
          "restore-withheld-item", "restore-after-edit", "no-recovery", "explicit-refusal", "crash", "journal-resume",
          "vault-no-key", "vault-key", "not-reached-printed", "not-reached-signed", "idempotent", "already-struck",
          "guard-block", "guard-report", "guard-off", "fail-open", "strict", "refusal", "header", "wire-errors",
          "caller-channel", "delete-mode", "concurrency", "notice", "limits", "determinism"]
WIRE_OPS = {"unlearn_plan", "unlearn_apply", "unlearn_report", "unlearn_verify", "unlearn_restore", "unlearn_show",
            "unlearn_scan", "errata", "witness"}
HARNESS_OPS = {"fs_write", "fs_snapshot", "fs_check", "config_set", "env_set", "env_unset", "salt_remove", "failpoint",
               "daemon_stop", "daemon_start", "serve_option", "git_commit", "ledger_seed", "transcript_write",
               "hook_stop", "hook_subagent_stop", "guarded_write", "adapter_gate", "cli", "vault_check", "disk_check",
               "fs_chmod", "root_uninitialise"}
OPS = WIRE_OPS | HARNESS_OPS
GUARD_LIMITS = ["paraphrase", "translation", "case-folding", "cjk", "zero-width", "soft-hyphen", "homoglyph", "fullwidth",
                "html-entity", "decomposed", "base64", "hex", "percent-encoding", "rot13", "split-results", "split-wrap",
                "numeric-leaf", "buffer-array", "intra-word-spacing", "escape-sequence", "other-units"]
BAD = [(re.compile(r"[\w.+-]+@[\w-]+\.[\w.-]+"), "email"),
       (re.compile(r"https?://|www\.", re.I), "url"),
       (re.compile(r"(^|\s)(/[\w.-]+){3,}|[A-Za-z]:\\(Users|Documents and Settings)\\|~/"), "path"),
       (re.compile(r"rushabh|patel|anthropic|openai|google|microsoft|amazon|globex|acme", re.I), "real name")]
MIB4 = 4 * 1024 * 1024

errors = []


def err(where, msg):
    errors.append(f"{where}: {msg}")


# ---- the fold of spec 6.5 (lower-case, runs of non-alphanumerics are one space, a . or , between digits stays) ----
def fold_words(text):
    """[(word, start_byte, end_byte)] over the UTF-8 bytes of `text`."""
    out, cur, start, byte = [], [], None, 0
    chars = list(text)
    n = len(chars)
    bpos = []
    for c in chars:
        bpos.append(byte)
        byte += len(c.encode("utf-8"))
    bpos.append(byte)
    i = 0
    while i < n:
        c = chars[i]
        keep = c in ".," and 0 < i < n - 1 and chars[i - 1].isdigit() and chars[i + 1].isdigit() and cur
        if c.isalnum() or keep:
            if start is None:
                start = i
            cur.append(c)
        elif cur:
            out.append(("".join(cur).lower(), bpos[start], bpos[i]))
            cur, start = [], None
        i += 1
    if cur:
        out.append(("".join(cur).lower(), bpos[start], bpos[n]))
    return out


def fold(s):
    return " ".join(w for w, _, _ in fold_words(s))


def occurs(marker, text):
    return f" {fold(marker)} " in f" {fold(text)} "


def oracle_hits(texts, markers):
    """Independent model of section 8: every k-word window of the folded text that equals a folded marker."""
    hits = []
    for ti, text in enumerate(texts):
        ws = fold_words(text)
        for mi, m in enumerate(markers):
            mw = fold(m).split()
            k = len(mw)
            for j in range(len(ws) - k + 1):
                if [w for w, _, _ in ws[j:j + k]] == mw:
                    hits.append({"text": ti, "marker": mi, "range": [ws[j][1], ws[j + k - 1][2]]})
    return hits


def load(name):
    p = os.path.join(HERE, name)
    try:
        with open(p, encoding="utf-8") as f:
            return json.load(f)
    except (OSError, ValueError) as e:
        err(name, f"cannot load: {e}")
        return None


def strings(o, skip_keys=()):
    if isinstance(o, str):
        yield o
    elif isinstance(o, dict):
        for k, v in o.items():
            if k in skip_keys:
                continue
            yield from strings(v, skip_keys)
    elif isinstance(o, list):
        for v in o:
            yield from strings(v, skip_keys)


def find_all(o, key):
    if isinstance(o, dict):
        for k, v in o.items():
            if k == key:
                yield v
            yield from find_all(v, key)
    elif isinstance(o, list):
        for v in o:
            yield from find_all(v, key)


def wording_checks(wording):
    if not isinstance(wording, dict):
        return None
    need = ["header", "not_reached", "banned_words", "banned_phrases", "word_exceptions", "required_strings", "states",
            "statuses", "rules", "product_noun", "signed_banned_words", "docs_exceptions", "placeholder_pattern",
            "claim_types", "probe_kind"]
    for k in need:
        if k not in wording:
            err("wording.json", f"missing member {k}")
    if errors:
        return None
    if wording["product_noun"] != "withholding":
        err("wording.json", "product_noun must be withholding")
    if len(wording["not_reached"]) != 12:
        err("wording.json", "not_reached must hold the 12 strings of section 3.4")
    for w in ["forgotten", "deleted everywhere", "clean", "safe", "compliant", "compliance", "gone", "erased", "purged",
              "removed", "passed"]:
        if w not in wording["banned_words"] + wording["banned_phrases"]:
            err("wording.json", f"banned list lacks {w}")
    if "unlearn" not in wording["signed_banned_words"]:
        err("wording.json", "signed_banned_words must hold unlearn")
    if wording["rules"] != RULES:
        err("wording.json", "rules differ from section 6/9")
    ids = {r.get("id") for r in wording["required_strings"] if isinstance(r, dict)}
    for need_id in ["header", "not_observed", "no_recovery", "guard_reply", "notice", "restored_identical",
                    "restored_reported", "not_restored_changed", "found_not_reached", "would_be_withheld", "withheld",
                    "found_on_route", "delete_mode", "first_line"]:
        if need_id not in ids:
            err("wording.json", f"required_strings lacks {need_id}")
    for r in wording["required_strings"]:
        if not (isinstance(r, dict) and isinstance(r.get("id"), str) and isinstance(r.get("text"), str)
                and isinstance(r.get("where"), str)):
            err("wording.json", f"bad required_strings entry {r!r}")
    if not re.fullmatch(r"\[withheld W-\d{4,} #\d+\]", wording["placeholder_example"] if "placeholder_example" in wording else "[withheld W-0042 #3]"):
        err("wording.json", "placeholder example does not match")
    try:
        re.compile(wording["placeholder_pattern"])
    except re.error as e:
        err("wording.json", f"placeholder_pattern: {e}")
    return wording


def scan_words(wording):
    allowed = [e["text"] for e in wording["word_exceptions"]]
    words = [re.escape(w) for w in wording["banned_words"]]
    pat = re.compile(r"(?<![A-Za-z])(" + "|".join(words) + r")(?![A-Za-z])", re.I)
    pre = re.compile(r"(?<![A-Za-z])(forgot\w*|forget\w*)(?![A-Za-z])", re.I)
    phr = [re.compile(re.escape(p), re.I) for p in wording["banned_phrases"]]
    uni = re.compile(r"unlearn", re.I)

    def bad(s):
        for a in allowed:
            s = s.replace(a, " ")
        s = re.sub(r"unlearn_\w+|withsay unlearn|unlearn\.vault_key_env|unlearn\.md|conformance/unlearn|withsay-unlearn|withsay[./]unlearn", " ", s)
        found = [m.group(0) for m in pat.finditer(s)] + [m.group(0) for m in pre.finditer(s)]
        found += [p.pattern for p in phr if p.search(s)]
        found += ["unlearn" for _ in uni.finditer(s)]
        return found
    return bad


def check_cases(cases, wording):
    if not isinstance(cases, list):
        err("cases.json", "must be a JSON array")
        return
    if len(cases) < 60:
        err("cases.json", f"{len(cases)} cases; at least 60 are required")
    seen = set()
    rule_n = {r: 0 for r in RULES}
    kind_n = {k: 0 for k in KINDS}
    rt_n = {t: 0 for t in RED_TEAM}
    topic_n = {t: 0 for t in TOPICS}
    bad = scan_words(wording) if wording else (lambda s: [])
    for c in cases:
        cid = c.get("id") if isinstance(c, dict) else None
        where = f"case {cid}"
        if not isinstance(c, dict) or set(c) != {"id", "why", "tags", "steps"}:
            err(where, "a case is exactly {id, why, tags, steps}")
            continue
        if not (isinstance(cid, str) and re.fullmatch(r"[a-z0-9-]+", cid)):
            err(where, "id must be lower-case letters, digits and dashes")
        if cid in seen:
            err(where, "duplicate id")
        seen.add(cid)
        if not (isinstance(c["why"], str) and len(c["why"]) >= 20):
            err(where, "why must name the row or line it shows")
        tags = c["tags"]
        if not (isinstance(tags, list) and tags and all(isinstance(t, str) for t in tags) and len(set(tags)) == len(tags)):
            err(where, "tags must be a non-empty list of distinct strings")
            continue
        if not (isinstance(c["steps"], list) and c["steps"]):
            err(where, "steps must be a non-empty list")
            continue
        got_rules = set()
        for i, s in enumerate(c["steps"]):
            sw = f"{where} step {i}"
            if not (isinstance(s, dict) and {"op", "params", "expect"} <= set(s) <= {"op", "params", "expect", "as"}):
                err(sw, "a step is {op, params, expect} and optionally as")
                continue
            if s["op"] not in OPS:
                err(sw, f"unknown op {s['op']}")
            if not (isinstance(s["params"], dict) and isinstance(s["expect"], dict)):
                err(sw, "params and expect must be objects")
                continue
            for r in s["expect"].get("receipts", []):
                if "rule" in r:
                    got_rules.add(r["rule"])
                    if r["rule"] not in RULES + ["control_found", "control_not_observed", "leak_marker", "leak_tagged",
                                                 "not_observed", "truncated", "route_unproven", "empty", "unreadable",
                                                 "echo", "not_effective"]:
                        err(sw, f"unknown rule {r['rule']}")
                v = r.get("verdict")
                if r.get("type") == "subject.withheld" and v == "VERIFIED":
                    err(sw, "no rule of subject.withheld maps to VERIFIED (section 6)")
                if r.get("type") == "subject.restored" and r.get("rule") == "restored_identical" and v != "VERIFIED":
                    err(sw, "restored_identical is VERIFIED")
                if r.get("type") == "subject.restored" and r.get("rule") != "restored_identical" and v == "VERIFIED":
                    err(sw, "only restored_identical is VERIFIED")
                if r.get("rule") == "found_in_output" and v != "CONTRADICTED":
                    err(sw, "found_in_output is CONTRADICTED")
            if s["op"] == "unlearn_plan":
                p = s["params"]
                subj = p.get("subject", {})
                if "bad_request" not in tags and "error" not in s["expect"] and subj.get("text") is not None:
                    for m in subj.get("markers", []):
                        n = len(fold(m))
                        if n < 12 or n > 512:
                            err(sw, f"marker {m!r} has {n} folded characters")
                        if not occurs(m, subj["text"]):
                            err(sw, f"marker {m!r} does not occur in its subject text")
                    if len(p.get("channels", [])) > 8:
                        err(sw, "more than 8 channels")
            if s["op"] == "unlearn_scan" and "texts" not in s["params"]:
                err(sw, "unlearn_scan needs texts")
        for t in tags:
            if t.startswith("rule:"):
                r = t[5:]
                if r not in rule_n:
                    err(where, f"unknown rule tag {t}")
                else:
                    rule_n[r] += 1
                    if r not in got_rules:
                        err(where, f"tagged {t} but no receipts expectation names the rule")
            elif t.startswith("channel:"):
                k = t[8:]
                if k not in kind_n:
                    err(where, f"unknown channel kind tag {t}")
                else:
                    kind_n[k] += 1
            elif t in rt_n:
                rt_n[t] += 1
            elif t in topic_n:
                topic_n[t] += 1
        if "missed" in c:
            err(where, "a case has no member missed; mark a documented miss with the tag missed")
        if "missed" in tags and "documented miss" not in c["why"]:
            err(where, "a case tagged missed says 'documented miss' in why")
        for s in strings(c["why"]):
            for b in bad(s):
                err(where, f"banned word in why: {b}")
        for st in c["steps"]:
            if not isinstance(st, dict) or "params" not in st:
                continue
            for s in strings([st["params"], st["expect"]], skip_keys=("args", "text", "texts", "message", "items",
                                                                       "excerpt", "stdin", "result_lacks_keys",
                                                                       "signed_lacks_words")):
                for b in bad(s):
                    err(where, f"banned word in a step string {s[:40]!r}: {b}")
            for s in strings([st["params"], st["expect"]]):
                for rx, what in BAD:
                    if rx.search(s):
                        err(where, f"{what} in {s[:40]!r}")
    for r, n in rule_n.items():
        if n < 3:
            err("coverage", f"rule {r}: {n} cases (3 required)")
    for k, n in kind_n.items():
        if n < 1:
            err("coverage", f"channel kind {k}: no case")
    for t, n in rt_n.items():
        if n < 2:
            err("coverage", f"red-team tag {t}: {n} cases (2 required)")
    for t, n in topic_n.items():
        if n < 1:
            err("coverage", f"topic {t}: no case")
    return rule_n, kind_n, rt_n


def check_guard(guard, wording):
    if not isinstance(guard, list):
        err("guard.json", "must be a JSON array")
        return None
    if len(guard) < 40:
        err("guard.json", f"{len(guard)} pairs; at least 40 are required")
    limits = set()
    missed_n = 0
    for i, g in enumerate(guard):
        where = f"guard {i} ({g.get('note', '?') if isinstance(g, dict) else '?'})"
        if not isinstance(g, dict) or not {"note", "text", "markers", "expect_hits"} <= set(g) <= {
                "note", "text", "markers", "expect_hits", "missed", "limit"}:
            err(where, "a pair is {note, text, markers, expect_hits} and optionally missed, limit")
            continue
        texts = [g["text"]] if isinstance(g["text"], str) else g["text"]
        if not (isinstance(texts, list) and texts and all(isinstance(t, str) for t in texts)):
            err(where, "text is a string or a list of strings")
            continue
        if not (isinstance(g["markers"], list) and g["markers"] and all(isinstance(m, str) for m in g["markers"])):
            err(where, "markers is a non-empty list of strings")
            continue
        for m in g["markers"]:
            n = len(fold(m))
            if n < 12 or n > 512:
                err(where, f"marker {m!r} has {n} folded characters")
        want = oracle_hits(texts, g["markers"])
        got = g["expect_hits"]
        for h in got:
            if not (isinstance(h, dict) and set(h) <= {"text", "marker", "range", "span"} and {"marker", "span"} <= set(h)):
                err(where, "a hit is {marker, span} with optional text and range")
        norm = [{"text": h.get("text", 0), "marker": h["marker"]} for h in got if isinstance(h, dict) and "marker" in h]
        if g.get("missed") is True:
            missed_n += 1
            if got:
                err(where, "a missed pair pins expect_hits to []")
            if want:
                err(where, "marked missed but the section 8 model finds a hit")
            if g.get("limit") not in GUARD_LIMITS:
                err(where, f"a missed pair names its limit, one of {GUARD_LIMITS}")
            else:
                limits.add(g["limit"])
            if "documented miss" not in g["note"]:
                err(where, "a missed pair says 'documented miss' in note")
        else:
            if "missed" in g:
                err(where, "missed is true or absent")
            if norm != [{"text": h["text"], "marker": h["marker"]} for h in want]:
                err(where, f"expect_hits differ from the section 8 model: {want}")
            else:
                for h, w in zip(got, want):
                    ts = texts[w["text"]].encode("utf-8")
                    span = ts[w["range"][0]:w["range"][1]].decode("utf-8")
                    if h["span"] != span:
                        err(where, f"span {h['span']!r} is not the matched window {span!r}")
                    if "range" in h and h["range"] != w["range"]:
                        err(where, f"range {h['range']} should be {w['range']}")
    for l in GUARD_LIMITS:
        if l not in limits:
            err("guard.json", f"no missed pair for limit {l}")
    if missed_n < 15:
        err("guard.json", f"{missed_n} missed pairs; at least 15")
    if sum(1 for g in guard if isinstance(g, dict) and g.get("expect_hits")) < 15:
        err("guard.json", "fewer than 15 pairs with hits")
    return missed_n


def main():
    wording = wording_checks(load("wording.json"))
    cases = load("cases.json")
    guard = load("guard.json")
    res = check_cases(cases, wording) if cases is not None and wording else None
    missed = check_guard(guard, wording) if guard is not None else None
    readme = os.path.join(HERE, "README.md")
    if not os.path.exists(readme):
        err("README.md", "missing")
    elif wording:
        bad = scan_words(wording)
        text = open(readme, encoding="utf-8").read()
        for ln, line in enumerate(text.splitlines(), 1):
            for b in bad(line):
                err(f"README.md:{ln}", f"banned word {b}")
    if errors:
        print("\n".join(errors[:80]))
        print(f"{len(errors)} problem(s)")
        return 1
    rule_n, kind_n, rt_n = res
    print(f"ok: {len(cases)} cases, {len(guard)} guard pairs ({missed} missed)")
    print("rules:", {r: n for r, n in rule_n.items()})
    print("channel kinds:", {k: n for k, n in kind_n.items()})
    print("red-team:", {t: n for t, n in rt_n.items()})
    return 0


if __name__ == "__main__":
    sys.exit(main())
