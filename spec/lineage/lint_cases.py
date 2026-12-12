#!/usr/bin/env python3
"""Lint the lineage conformance corpus (docs/design/lineage.md section 13, package CF).

  python3 spec/lineage/lint_cases.py

Checks spec/lineage/cases.json, withheld/*.json, xss.json and wording.json: shapes, unique ids, every kind, basis, standing,
status and red-team tag of crates/withsay-lineage/src/model.rs and design 14.2 covered (and each gap code,
edge kind, status and tag at least twice), keys consistent with the entries they name, no real name, email,
absolute path or URL, and no banned word outside the fields that may hold one. Standard library only.
Exit 0 when clean, 1 otherwise.
"""
import json
import os
import re
import sys
import unicodedata

HERE = os.path.dirname(os.path.abspath(__file__))
MODEL = os.path.join(HERE, "..", "..", "crates", "withsay-lineage", "src", "model.rs")
errs = []


def err(msg):
    errs.append(msg)


def load(name):
    with open(os.path.join(HERE, name), encoding="utf-8") as f:
        return json.load(f)


# ---- the closed vocabularies, read from model.rs (the authority) ----
def model_enums():
    src = open(MODEL, encoding="utf-8").read()
    out = {}
    for m in re.finditer(r"closed!\(\s*(?:///[^\n]*\n\s*)*(\w+)\s*\{(.*?)\}\s*\)\s*;", src, re.S):
        out[m.group(1)] = re.findall(r'=\s*"([^"]+)"', m.group(2))
    return out


ENUM = model_enums()
for need in ("NodeKind", "EdgeKind", "Basis", "Standing", "Status", "Chain", "TimeBasis"):
    if not ENUM.get(need):
        err(f"model.rs: enum {need} not found")
NODE_KINDS, EDGE_KINDS, BASES = set(ENUM["NodeKind"]), set(ENUM["EdgeKind"]), set(ENUM["Basis"])
STANDINGS, STATUSES = set(ENUM["Standing"]), set(ENUM["Status"])
# What the withholding drawing (unlearn design 12) added. cases.json predates it and does not use it; spec/lineage/withheld/ covers it.
WH_NODES, WH_EDGES = {"withholding", "channel", "sighting"}, {"found_in"}
WH_BASES = {"inputs.withholding.id", "inputs.channel.kind+inputs.channel.name", "inputs.withholding.subject.sha256", "inputs.withdrawal.ref", "inputs.delivery.sighting"}
WH_STATUSES = {"found_again", "unverifiable", "released", "restored_partly", "restored", "withheld_partly", "withheld", "declared"}
for _n, _have, _want in (("NodeKind", NODE_KINDS, WH_NODES), ("EdgeKind", EDGE_KINDS, WH_EDGES), ("Basis", BASES, WH_BASES), ("Status", STATUSES, WH_STATUSES)):
    if not _want <= _have:
        err(f"model.rs: {_n} lacks {sorted(_want - _have)}")
CHAINS, TIME_BASES = set(ENUM["Chain"]), set(ENUM["TimeBasis"])

# design 14.2: the 24 red-team tags
RED_TEAM = ["no-trace", "stale-index", "edited-after-strike", "undo-partial", "policy-inference", "store-strike", "leak-then-quiet", "cap-hides",
            "window-hides", "tamper", "edited-page", "same-hash", "same-id-other-version", "declared-as-fact", "derived-time", "xss", "bidi",
            "redact-id-leak", "two-meanings", "other-root", "exit-0", "story-overclaims", "recording-drift", "unreadable-entry"]
# design 4.4: which basis strings each edge kind may carry
BASIS_FOR = {
    "made_in": {"claim.source.session"}, "judged": {"claim.id"}, "corrected_by": {"erratum.receipt"}, "acted": {"erratum.erratum_id", "inputs.withholding.id", "inputs.channel.kind+inputs.channel.name", "inputs.delivery.sighting"},
    "struck_at": {"locations[]"}, "found_at": {"occurrence.claim_id", "inputs.withholding.id"}, "copied_from": {"occurrence.derived_from"},
    "same_place": {"path=locator+byte_range"}, "seen_again": {"claim.type+claim.text_sha256"}, "checked_against": {"inputs.sources[].sha256"},
    "uses_claim": {"claim.id"}, "declares": {"inputs.withdrawal.source.sha256", "inputs.withholding.subject.sha256"},
    "checked_on": {"withdrawal_sha256", "inputs.route.kind+inputs.route.name", "inputs.withdrawal.ref"}, "found_in": {"inputs.withholding.id"},
    "control_for": {"withdrawal_sha256+inputs.route.sha256+probe.started"}, "declared_untested": {"observed.unobserved[]"},
    "gap": {"none"}, "folds": {"members"}}
KEY_PREFIX = {"session": "session:", "claim": "claim:", "source": "source:", "declaration": "decl:", "use": "use:", "occurrence": "occ:", "route": "route:",
              "verdict": "verdict:", "erratum": "erratum:", "act": "act:", "check": "check:", "location": "loc:", "gap": "gap:", "summary": "now:",
              "aggregate": "agg:", "boundary": "boundary:since", "withholding": "withholding:", "channel": "chan:", "sighting": "sight:"}
GAP_CODES = ["block_not_recorded", "inject_not_recorded", "refusal_not_recorded", "store_strike_not_recorded", "undo_result_not_recorded",
             "no_occurrences", "files_not_reread", "no_check", "never_observed", "other_ledgers"]
WH_GAP_CODES = ["receipt_not_recorded", "never_reached", "reply_not_honoured_not_recorded"]
CLAIM_TYPES = {"git.commit", "git.push", "git.clean", "file.write", "test.pass", "pr.open", "pr.merge", "ci.pass", "pkg.publish", "deploy.live", "task.done",
               "action.write", "action.read", "action.other", "fact.value", "source.withdrawn", "source.control", "subject.withheld", "subject.restored"}
VERDICTS = {"VERIFIED", "CONTRADICTED", "UNVERIFIABLE", "STALE"}
HARNESS = {"claude-code", "codex", "opencode", "cli", "claude-agent-sdk", "langchain", "openai-agents", "adk", "mcp", "sdk"}
RULES = {"leak_tagged", "leak_marker", "not_observed", "truncated", "route_unproven", "unreadable", "empty", "echo", "not_effective", "control_found", "control_not_observed"}
ARTIFACT_KINDS = {"memory", "instructions", "transcript", "commit", "pr", "code"}  # withsay-core ArtifactKind
ULID = re.compile(r"^[0-9A-HJKMNP-TV-Z]{26}$")
HEX64 = re.compile(r"^[0-9a-f]{64}$")
RFC3339 = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$")
OPT_KEYS = {"since", "session", "redact", "max_nodes"}
EXPECT_KEYS = {"status", "statement", "nodes", "edges", "absent", "absent_edges", "exact", "exit", "error", "folded", "counts", "order", "evidence", "ledger",
               "subjects", "forbid_text", "forbid_chars", "forbid_substrings", "story_contains", "max_label", "same_shape_as", "same_doc_as",
               "same_doc_except", "redacted_by", "query_absent"}

# ---- wording authority (copied from design 3, 4.3, 4.7; wording.json must equal it) ----
HEADER = "Withsay changes no model and deletes nothing. This page draws what one ledger recorded. An empty space is not evidence of absence."
SENT = "not observed on the tested routes; this does not show the source is gone"
STATEMENTS = {
    "struck": "struck at {n} signed locations; erratum active", "erratum_active": "erratum active; no strike recorded",
    "correction_taken_back": "correction taken back at #{n}; the receipt gives the reason",
    "strike_undone": "strike undone; whether each file was restored is not recorded", "contradicted": "contradicted; no erratum recorded",
    "no_contradiction": "no CONTRADICTED verdict is recorded for this claim", "found": "found on a tested route at the newest check",
    "not_observed": SENT, "incomplete": "at least one route was not tested or could not be checked",
    "no_check": "no revocation check is recorded for this source version", "listed": "{n} claims have a receipt or index row naming this path"}
GAP_TEXT = {
    "block_not_recorded": "Whether a hook or adapter sent this answer back is not recorded in the ledger.",
    "inject_not_recorded": "Whether this erratum was shown to a later session is not recorded in the ledger.",
    "refusal_not_recorded": "Whether a write-back of this text was refused is not recorded in the ledger.",
    "store_strike_not_recorded": "Strikes inside a memory store are kept in the store's own metadata, not in this ledger.",
    "undo_result_not_recorded": "Whether each file was restored is not recorded.",
    "no_occurrences": "No occurrences in the local index; this does not show the text is nowhere else.",
    "no_occurrences_signed_only": "The local index was not read.",
    "files_not_reread": "Files were not re-read; they may have changed since.",
    "no_check": "No revocation check is recorded for this source version.",
    "other_ledgers": "Other ledger roots, machines and tenants are not part of this picture."}

T12_WORDS = {"clean", "deleted", "erased", "purged", "removed", "compliant", "compliance", "safe", "passed", "blocked", "resolved", "fixed", "gone"}
BANNED_WORDS = T12_WORDS | {"cleaned", "enforced", "breach", "violation"}  # T12 plus the design 3 "never say" words
BANNED_STEMS = ("unlearn", "forgot")
BANNED_PHRASES = ("kept out", "revoked by withsay", "no copies", "still in")
ALLOWED_STRINGS = [SENT, "this does not show the source is gone", "declared withdrawn", "source.withdrawn"]


def banned_in(text):
    t = text
    for a in ALLOWED_STRINGS:
        t = t.replace(a, " ")
    low = t.lower()
    hits = [w for w in re.findall(r"[a-z]+", low) if w in BANNED_WORDS or w.startswith(BANNED_STEMS) or w == "withdrawn"]
    hits += [p for p in BANNED_PHRASES if p in low]
    return hits


def walk_strings(o, path=""):
    if isinstance(o, str):
        yield path, o
    elif isinstance(o, dict):
        for k, v in o.items():
            yield from walk_strings(v, f"{path}.{k}")
    elif isinstance(o, list):
        for i, v in enumerate(o):
            yield from walk_strings(v, f"{path}[{i}]")


URL = re.compile(r"[A-Za-z][A-Za-z0-9+.\-]*://")
EMAIL = re.compile(r"[\w.+\-]+@[\w\-]+\.[\w.\-]+")
ABSPATH = re.compile(r"(^|[\s'\"(=])(/(Users|home|tmp|var|etc|private|opt|usr)/|[A-Za-z]:\\\\)")
NAMES = ("/users/", "/home/")  # home directories; a person's name cannot be listed here without committing it


def hygiene_scan(label, o, allow_url=False):
    for p, s in walk_strings(o):
        if not allow_url and URL.search(s):
            err(f"{label}{p}: URL in text")
        if EMAIL.search(s):
            err(f"{label}{p}: email-like text")
        if not allow_url and ABSPATH.search(s):
            err(f"{label}{p}: absolute path")
        if any(n in s.lower() for n in NAMES):
            err(f"{label}{p}: home path")


# ---------------------------------------------------------------- cases
def check_entry(cid, i, e, n, tags):
    where = f"{cid}.entries[{i}]"
    if not isinstance(e, dict):
        return err(f"{where}: not an object")
    if "unreadable" in e:
        if set(e) != {"unreadable"} or not isinstance(e["unreadable"], str):
            err(f"{where}: unreadable entry is {{'unreadable': <text>}}")
        return
    kind = e.get("kind")
    if kind == "verdict":
        c = e.get("claim")
        if not isinstance(c, dict):
            return err(f"{where}: claim missing")
        if not (isinstance(c.get("id"), str) and ULID.match(c["id"])):
            err(f"{where}: claim.id is not a 26-character Crockford id")
        if not (isinstance(c.get("text_sha256"), str) and HEX64.match(c["text_sha256"])):
            err(f"{where}: claim.text_sha256")
        if c.get("type") not in CLAIM_TYPES and "unreadable-entry" not in tags:
            err(f"{where}: unknown claim type {c.get('type')!r}")
        for k in ("excerpt", "object", "source"):
            if k not in c:
                err(f"{where}: claim.{k} missing")
        s = c.get("source", {})
        if s.get("harness") not in HARNESS or not (isinstance(s.get("session"), str) or (s.get("session") is None and str(c.get("type")).startswith("subject."))):
            err(f"{where}: claim.source")
        if e.get("verdict") not in VERDICTS or not isinstance(e.get("reason"), str):
            err(f"{where}: verdict/reason")
        p = e.get("probe")
        if p is not None and not (isinstance(p, dict) and isinstance(p.get("kind"), str) and RFC3339.match(str(p.get("started"))) and "observed" in p and "inputs" in p):
            err(f"{where}: probe needs kind, inputs, observed, started")
        if p and p.get("kind") == "source.revocation":
            ob, wd = p["observed"], p["inputs"].get("withdrawal", {})
            if ob.get("rule") not in RULES:
                err(f"{where}: observed.rule")
            if not HEX64.match(str(wd.get("withdrawal_sha256"))) or not isinstance(p["inputs"].get("route", {}).get("name"), str):
                err(f"{where}: withdrawal_sha256 / route")
            if c.get("type") not in ("source.withdrawn", "source.control"):
                err(f"{where}: revocation probe needs a source.* claim")
        if p and p.get("kind") == "source.grounding" and not p["inputs"].get("sources"):
            err(f"{where}: grounding probe needs inputs.sources")
    elif kind == "erratum":
        er = e.get("erratum", {})
        if e.get("action") not in ("create", "strike", "undo", "withdraw") or not isinstance(e.get("reason"), str):
            err(f"{where}: action/reason")
        if not re.match(r"^E-\d{4}$", str(er.get("erratum_id"))) or er.get("status") not in ("active", "withdrawn") or not ULID.match(str(er.get("claim_id"))):
            err(f"{where}: erratum record")
        m = re.match(r"^@(\d+)$", str(er.get("receipt")))
        if not m or int(m.group(1)) >= i:
            err(f"{where}: erratum.receipt must be '@N' with N < this index")
        for loc in er.get("locations", []):
            if not (isinstance(loc.get("path"), str) and len(loc.get("byte_range", [])) == 2 and HEX64.match(str(loc.get("pre_sha256"))) and HEX64.match(str(loc.get("post_sha256")))):
                err(f"{where}: location")
        if er.get("status") != ("withdrawn" if e.get("action") in ("undo", "withdraw") else "active"):
            err(f"{where}: the erratum record is the state after the action (create and strike active, undo and withdraw withdrawn)")
        if e["action"] == "strike" and not er.get("locations"):
            err(f"{where}: a strike needs locations")
    else:
        err(f"{where}: kind must be verdict or erratum")


def check_case(c, seen_ids):
    cid = c.get("id", "?")
    need = {"id", "why", "tags", "entries", "local", "verified", "subject", "options", "expect"}
    if set(c) != need:
        err(f"{cid}: keys {sorted(set(c) ^ need)}")
        return
    if not re.match(r"^[a-z0-9][a-z0-9-]*$", cid) or cid in seen_ids:
        err(f"{cid}: id not unique or not kebab-case")
    seen_ids.add(cid)
    if not isinstance(c["why"], str) or len(c["why"]) < 20:
        err(f"{cid}: why")
    tags = c["tags"]
    for t in tags:
        if t not in RED_TEAM:
            err(f"{cid}: tag {t!r} is not a design 14.2 tag")
    ents = c["entries"]
    for i, e in enumerate(ents):
        check_entry(cid, i, e, len(ents), tags)
    o = c["options"]
    if set(o) != OPT_KEYS or not (isinstance(o["max_nodes"], int) and 50 <= o["max_nodes"] <= 2000) \
            or o["redact"] not in (None, "flag", "config") or not (o["since"] is None or re.match(r"^\d{4}-\d{2}-\d{2}$", o["since"])):
        err(f"{cid}: options")
    loc = c["local"]
    if loc is not None:  # null means the index was not read (--signed-only)
        if set(loc) != {"occurrences", "strikes"}:
            err(f"{cid}: local keys")
        for r in loc.get("occurrences", []):
            if set(r) != {"id", "claim_id", "artifact_kind", "locator", "byte_start", "byte_end", "stage", "similarity", "first_seen", "derived_from"} \
                    or not RFC3339.match(r["first_seen"]) or not isinstance(r["id"], int) or r["artifact_kind"] not in ARTIFACT_KINDS or r["stage"] not in ("exact", "minhash", "embedding") \
                    or not (isinstance(r["byte_start"], int) and isinstance(r["byte_end"], int)) or not ULID.match(r["claim_id"]):
                err(f"{cid}: occurrence row {r.get('id')}")
        ids = {r["id"] for r in loc.get("occurrences", [])}
        if len(ids) != len(loc.get("occurrences", [])):
            err(f"{cid}: duplicate occurrence ids")
        for r in loc.get("occurrences", []):
            if r["derived_from"] is not None and r["derived_from"] not in ids:
                err(f"{cid}: derived_from {r['derived_from']} not a row")
        for r in loc.get("strikes", []):
            if not (isinstance(r, list) and len(r) == 3 and isinstance(r[0], str) and isinstance(r[1], int) and r[2] in ("PROPOSED", "APPLIED", "DECLINED", "WITHDRAWN")):
                err(f"{cid}: strike row {r}")
    v = c["verified"]
    if set(v) != {"state", "checkpoints", "unchecked_tail", "first_failed_index", "failures"} or v.get("state") not in ("ok", "failed", "not_run") \
            or not isinstance(v.get("checkpoints"), int) or not isinstance(v.get("unchecked_tail"), int) or v["unchecked_tail"] > len(ents) or not isinstance(v.get("failures"), list):
        err(f"{cid}: verified")
    elif v["state"] == "failed":
        f0 = v["failures"][:1]
        if not f0 or v["first_failed_index"] != int(f0[0]["at"]) or not 0 <= v["first_failed_index"] < len(ents):
            err(f"{cid}: failed verification needs a failure whose at is first_failed_index")
    elif v["first_failed_index"] is not None or v["failures"]:
        err(f"{cid}: only a failed verification has failures")
    for f in v.get("failures", []):
        if set(f) != {"step", "at", "message"}:
            err(f"{cid}: failure shape")
    s = c["subject"]
    ex = c["expect"]
    if not (s is None or isinstance(s, str)) or (s is None) != (ex.get("status") == "overview"):
        err(f"{cid}: subject None exactly when status is overview")
    check_expect(cid, c, ex, ents, s)
    return


def check_expect(cid, c, ex, ents, subject):
    extra = set(ex) - EXPECT_KEYS
    if extra:
        err(f"{cid}: unknown expect keys {sorted(extra)}")
    st = ex.get("status", "<missing>")
    if st is None:
        e = ex.get("error")
        if not (isinstance(e, dict) and e.get("exit") == 64):
            err(f"{cid}: a refused case needs error.exit 64")
        return
    if st not in STATUSES:
        err(f"{cid}: status {st!r}")
    if "statement" in ex:
        if st in STATEMENTS:
            rx = re.escape(STATEMENTS[st]).replace(r"\{n\}", r"\d+")
            if not re.fullmatch(rx, ex["statement"]):
                err(f"{cid}: statement {ex['statement']!r} is not design 4.7's for {st}")
        elif st == "overview" and not re.match(r"^\d+ subjects?: ", ex["statement"]):
            err(f"{cid}: overview statement shape")
    elif st in STATEMENTS and ex.get("nodes") is not None and st != "overview":
        pass
    keys, kinds = set(), {}
    for n in ex.get("nodes", []):
        k = n.get("key")
        if n.get("kind") not in NODE_KINDS or n.get("standing") not in STANDINGS or not isinstance(k, str):
            err(f"{cid}: node {n}")
            continue
        pre = KEY_PREFIX[n["kind"]]
        if k != "*" and not k.startswith(pre):
            err(f"{cid}: key {k!r} does not start with {pre!r} for kind {n['kind']}")
        keys.add(k)
        kinds[k] = n["kind"]
        for t in n.get("tags", []) + n.get("contains", []):
            if not isinstance(t, str):
                err(f"{cid}: node tags/contains must be strings")
        if k != "*" and not k.endswith("*"):
            check_key(cid, n["kind"], k, ents)
    for e in ex.get("edges", []):
        if e.get("kind") not in EDGE_KINDS or e.get("basis") not in BASES:
            err(f"{cid}: edge {e}")
            continue
        if e["basis"] not in BASIS_FOR[e["kind"]]:
            err(f"{cid}: edge {e['kind']} cannot carry basis {e['basis']!r}")
        for end in ("from", "to"):
            if e[end] != "*" and e[end] not in keys:
                err(f"{cid}: edge {e['kind']} {end} {e[end]!r} is not one of the expected node keys")
    for a in ex.get("absent", []):
        if a.get("kind") not in NODE_KINDS or not isinstance(a.get("key"), str) or set(a) != {"kind", "key"}:
            err(f"{cid}: absent {a}")
        elif a["key"] in keys:
            err(f"{cid}: {a['key']!r} is both expected and absent")
        elif a["key"] != "*" and not a["key"].endswith("*") and not a["key"].startswith(KEY_PREFIX[a["kind"]]):
            err(f"{cid}: absent key {a['key']!r} for kind {a['kind']}")
    for e in ex.get("absent_edges", []):
        if e.get("kind") not in EDGE_KINDS or set(e) != {"kind", "from", "to"}:
            err(f"{cid}: absent_edges {e}")
    for k in ex.get("order", []):
        if k not in keys:
            err(f"{cid}: order key {k!r} not an expected node")
    for k, n in ex.get("counts", {}).items():
        if k not in NODE_KINDS or not isinstance(n, int):
            err(f"{cid}: counts {k}")
    if "folded" in ex and not (set(ex["folded"]) <= {"nodes", "evidence"} and all(isinstance(v, int) for v in ex["folded"].values())):
        err(f"{cid}: folded")
    for ev in ex.get("evidence", []):
        if not set(ev) <= {"index", "kind", "chain", "time_basis", "time"} or ev.get("chain", "ok") not in CHAINS or ev.get("time_basis", "probe") not in TIME_BASES:
            err(f"{cid}: evidence expectation {ev}")
        if "index" in ev and not (isinstance(ev["index"], int) and ev["index"] < len(ents)):
            err(f"{cid}: evidence index out of range")
    if ex.get("exit", 0) not in (0, 4):
        err(f"{cid}: exit")
    if "ledger" in ex and ex["ledger"].get("verify") not in ("ok", "failed", "not_run"):
        err(f"{cid}: ledger.verify")
    if st == "overview":
        if ex.get("nodes") != [] or ex.get("edges") != [] or not isinstance(ex.get("subjects"), list):
            err(f"{cid}: overview has no nodes or edges and lists subjects")
        for r in ex.get("subjects", []):
            if set(r) != {"kind", "id", "status"} or r["status"] not in STATUSES:
                err(f"{cid}: subject row {r}")
    for fld in ("forbid_text", "forbid_chars", "forbid_substrings", "story_contains"):
        if fld in ex and not (isinstance(ex[fld], list) and all(isinstance(x, str) and x for x in ex[fld])):
            err(f"{cid}: {fld}")
    if ex.get("redacted_by") not in (None, "flag", "config"):
        err(f"{cid}: redacted_by")
    if ex.get("redacted_by") and ex["redacted_by"] != c["options"]["redact"]:
        err(f"{cid}: redacted_by must equal options.redact")
    if c["options"]["redact"] and not ex.get("forbid_substrings"):
        err(f"{cid}: a redacted case must list forbid_substrings")


def check_key(cid, kind, k, ents):
    def entry(i, pred, what):
        if not (i.isdigit() and int(i) < len(ents) and pred(ents[int(i)])):
            err(f"{cid}: key {k!r}: entry {i} is not {what}")

    is_rev = lambda e: e.get("probe", {}).get("kind") == "source.revocation"
    is_gr = lambda e: e.get("probe", {}).get("kind") == "source.grounding"
    claim_ids = {e["claim"]["id"] for e in ents if e.get("kind") == "verdict"} | {e["erratum"]["claim_id"] for e in ents if e.get("kind") == "erratum"}
    shas = set()
    wsh = set()
    for e in ents:
        p = e.get("probe") or {}
        if p.get("kind") == "source.grounding":
            shas |= {s["sha256"] for s in p["inputs"]["sources"]}
        if p.get("kind") == "subject.withholding" and p["inputs"].get("withholding", {}).get("subject", {}).get("sha256"):
            shas.add(p["inputs"]["withholding"]["subject"]["sha256"])
        if p.get("kind") == "source.revocation":
            shas.add(p["inputs"]["withdrawal"]["source"]["sha256"])
            wsh.add(p["inputs"]["withdrawal"]["withdrawal_sha256"])
    body = k.split(":", 1)[1] if ":" in k else ""
    if kind == "verdict":
        entry(body, lambda e: e.get("kind") == "verdict" and not is_rev(e), "a verdict receipt")
    elif kind == "use":
        entry(body, is_gr, "a grounding receipt")
    elif kind == "check":
        entry(body, is_rev, "a revocation receipt")
    elif kind == "act":
        entry(body, lambda e: (e.get("kind") == "erratum" and e["action"] != "create") or (e.get("probe") or {}).get("kind") == "subject.withholding",
              "a strike, undo, withdraw or withholding receipt")
    elif kind == "location":
        i = body.split(":")[0]
        entry(i, lambda e: e.get("kind") == "erratum" and e["action"] == "strike", "a strike receipt")
    elif kind == "claim":
        if body not in claim_ids:
            err(f"{cid}: key {k!r}: no entry holds that claim id")
    elif kind == "erratum":
        if not any(e.get("kind") == "erratum" and e["erratum"]["erratum_id"] == body for e in ents):
            err(f"{cid}: key {k!r}: no such erratum")
    elif kind == "source":
        if body not in shas:
            err(f"{cid}: key {k!r}: no entry holds that source hash")
    elif kind == "declaration":
        if body not in wsh:
            err(f"{cid}: key {k!r}: no such withdrawal_sha256")
    elif kind == "gap":
        code = body.split(":")[0]
        if code not in GAP_CODES + WH_GAP_CODES:
            err(f"{cid}: key {k!r}: unknown gap code")
    elif kind == "withholding":
        if not any((e.get("probe") or {}).get("inputs", {}).get("withholding", {}).get("id") == body
                   or (e.get("probe") or {}).get("inputs", {}).get("withdrawal", {}).get("ref") == body for e in ents):
            err(f"{cid}: key {k!r}: no entry names that withholding")
    elif kind == "channel" and not re.match(r"^chan:[a-z_]+:.+", k):
        err(f"{cid}: key {k!r}: chan:<kind>:<name>")
    elif kind == "sighting":
        entry(body, lambda e: (e.get("probe") or {}).get("kind") == "subject.withholding", "a withholding receipt")
    elif kind == "route" and not re.match(r"^route:(retrieval|resume|untested):.+", k):
        err(f"{cid}: key {k!r}: route:<kind>:<name>")
    elif kind == "occurrence" and not re.match(r"^occ:[a-z]+:.+@\d+-\d+$", k):
        err(f"{cid}: key {k!r}: occ:<artifact kind>:<locator>@<start>-<end>")


def withheld():
    """spec/lineage/withheld/*.json: the same case shape, the withholding vocabulary covered at least once each."""
    files = sorted(f for f in os.listdir(os.path.join(HERE, "withheld")) if f.endswith(".json"))
    cs, seen = [], set()
    for f in files:
        part = load(os.path.join("withheld", f))
        if not isinstance(part, list) or not part:
            err(f"withheld/{f}: need a non-empty list of cases")
            continue
        cs += part
    for need in ("two-channels", "restored", "contradicted-sighting", "nothing-found", "missing-receipt"):
        if need + ".json" not in files:
            err(f"withheld: {need}.json missing")
    if len(cs) < 12:
        err(f"withheld: need at least 12 cases, got {len(cs)}")
    for c in cs:
        check_case(c, seen)
    nk, ek, bs, status, gaps = ({} for _ in range(5))
    for c in cs:
        ex, cid = c["expect"], c["id"]
        status.setdefault(ex.get("status"), set()).add(cid)
        for n in ex.get("nodes", []):
            nk.setdefault(n["kind"], set()).add(cid)
            if n["kind"] == "gap" and ":" in n["key"]:
                gaps.setdefault(n["key"].split(":")[1], set()).add(cid)
        for e in ex.get("edges", []):
            ek.setdefault(e["kind"], set()).add(cid)
            bs.setdefault(e["basis"], set()).add(cid)
    for name, have, want in [("node kind", nk, WH_NODES), ("edge kind", ek, WH_EDGES), ("basis", bs, WH_BASES), ("status", status, WH_STATUSES), ("gap code", gaps, set(WH_GAP_CODES))]:
        for w in sorted(want):
            if not have.get(w):
                err(f"withheld coverage: {name} {w!r} appears in no case")
    for c in cs:
        hygiene_scan(c["id"], c)
        ex = c["expect"]
        scan = {"why": c["why"], "subject": c["subject"], "id": c["id"],
                "expect": {k: v for k, v in ex.items() if k not in ("forbid_text", "forbid_substrings", "forbid_chars")}}
        for p, s in walk_strings(scan):
            h = banned_in(s)
            if h:
                err(f"{c['id']}{p}: banned word {h} outside entries and forbid lists")
    return cs


def cases():
    cs = load("cases.json")
    if not isinstance(cs, list) or len(cs) < 40:
        err(f"cases.json: need a list of at least 40 cases, got {len(cs) if isinstance(cs, list) else type(cs).__name__}")
        return []
    seen = set()
    for c in cs:
        check_case(c, seen)
    by = {c["id"]: c for c in cs if "id" in c}
    for c in cs:
        for ref in ("same_shape_as", "same_doc_as"):
            r = c.get("expect", {}).get(ref)
            if r and r not in by:
                err(f"{c['id']}: {ref} {r!r} is not a case")
    # coverage
    nk, st, ek, bs, status, gaps, tags, chains, tbs = ({} for _ in range(9))

    def bump(d, k, cid):
        d.setdefault(k, set()).add(cid)

    for c in cs:
        ex, cid = c["expect"], c["id"]
        bump(status, ex.get("status"), cid)
        for n in ex.get("nodes", []):
            bump(nk, n["kind"], cid)
            bump(st, n["standing"], cid)
            if n["kind"] == "gap" and ":" in n["key"]:
                bump(gaps, n["key"].split(":")[1], cid)
        for e in ex.get("edges", []):
            bump(ek, e["kind"], cid)
            bump(bs, e["basis"], cid)
        for t in c["tags"]:
            bump(tags, t, cid)
        for ev in ex.get("evidence", []):
            bump(chains, ev.get("chain"), cid)
            bump(tbs, ev.get("time_basis"), cid)
        if c["local"] is None and any(n["key"].startswith("gap:no_occurrences") for n in ex.get("nodes", [])):
            bump(gaps, "no_occurrences_signed_only", cid)
        if c["options"]["since"] and any(n["kind"] == "boundary" for n in ex.get("nodes", [])):
            bump(nk, "boundary_window", cid)
    for name, have, want, mn in [("node kind", nk, NODE_KINDS - WH_NODES, 1), ("standing", st, STANDINGS, 1), ("edge kind", ek, EDGE_KINDS - WH_EDGES, 2),
                                 ("basis", bs, BASES - WH_BASES, 1), ("status", status, STATUSES - WH_STATUSES, 2), ("gap code", gaps, set(GAP_CODES), 2), ("red-team tag", tags, set(RED_TEAM), 2),
                                 ("chain state", chains, CHAINS, 1), ("time basis", tbs, TIME_BASES, 1)]:
        for w in sorted(want):
            if len(have.get(w, ())) < mn:
                err(f"coverage: {name} {w!r} appears in {len(have.get(w, ()))} case(s), need {mn}")
    if len(gaps.get("no_occurrences_signed_only", ())) < 1:
        err("coverage: no signed-only no_occurrences case")
    for s in STATEMENTS:
        if not any(c["expect"].get("status") == s and "statement" in c["expect"] for c in cs):
            err(f"coverage: no case states the {s} statement")
    # text scans
    for c in cs:
        hygiene_scan(c["id"], {k: v for k, v in c.items()})
        scan = {"why": c["why"], "subject": c["subject"], "id": c["id"]}
        ex = c["expect"]
        scan["expect"] = {k: v for k, v in ex.items() if k not in ("forbid_text", "forbid_substrings", "forbid_chars")}
        for p, s in walk_strings(scan):
            h = banned_in(s)
            if h:
                err(f"{c['id']}{p}: banned word {h} outside entries and forbid lists")
    return cs


# ---------------------------------------------------------------- wording.json
def wording():
    w = load("wording.json")
    if w.get("header") != HEADER:
        err("wording.json: header differs from design 3")
    for k, v in GAP_TEXT.items():
        if w.get("gap_text", {}).get(k) != v:
            err(f"wording.json: gap_text.{k} differs from design 4.3")
    if not w.get("gap_text", {}).get("never_observed"):
        err("wording.json: gap_text.never_observed missing")
    if w.get("statements") != STATEMENTS:
        err("wording.json: statements differ from design 4.7")
    if len(w.get("never_observed_list", [])) != 9:
        err("wording.json: never_observed_list must hold the nine fixed strings")
    b = w.get("banned", {})
    if set(b.get("words", [])) != T12_WORDS or set(b.get("stems", [])) != set(BANNED_STEMS):
        err("wording.json: banned.words and banned.stems must be design T12's list verbatim; additions go under extra_*")
    if not set(b.get("extra_words", [])) >= BANNED_WORDS - T12_WORDS:
        err("wording.json: extra_words")
    texts = [w["header"]] + list(w["gap_text"].values()) + list(w["statements"].values()) + list(w["sentences"].values())
    for t in texts:
        h = banned_in(t)
        # the sentences that quote the allowed phrases are checked with those phrases removed
        if h:
            err(f"wording.json: banned word {h} in the product wording {t!r}")
    if not w.get("allowed_context"):
        err("wording.json: allowed_context missing")
    hygiene_scan("wording.json", w)


# ---------------------------------------------------------------- xss.json
BIDI = set(range(0x202A, 0x202F)) | set(range(0x2066, 0x206A))
ZW = {0x200B, 0x200C, 0x200D, 0x2060, 0xFEFF}


def hygiene(s):
    return "".join("\\u{%04X}" % ord(ch) if unicodedata.category(ch) == "Cc" or ord(ch) in BIDI | ZW | {0x2028, 0x2029} else ch for ch in s)


def xss():
    x = load("xss.json")
    ps = x.get("payloads", [])
    if len(ps) < 60:
        err(f"xss.json: need at least 60 payloads, got {len(ps)}")
    ids = [p.get("id") for p in ps]
    if len(ids) != len(set(ids)):
        err("xss.json: duplicate payload ids")
    slots = {s["slot"] for s in x.get("slots", [])}
    for s in ("excerpt", "reason", "erratum_text", "path", "locator", "session", "tenant", "purpose", "by", "source_id", "route_name", "verify_message", "subject_arg"):
        if s not in slots:
            err(f"xss.json: slot {s} missing")
    classes = {p.get("class") for p in ps}
    for c in ("markup", "container-breaker", "url", "attribute-breaker", "entity-or-special", "template", "css", "svg-dot-json", "control-or-bidi", "path", "unicode", "size"):
        if c not in classes:
            err(f"xss.json: class {c} missing")
    vals = [p["value"] for p in ps if "value" in p]
    blob = "\n".join(vals)
    for needle in ("</script", "<!--", "-->", "]]>", "javascript:", "data:", " ", " ", "\u0000", "‮", "onerror=", "onload=", "&lt;", "a\"b\n'c.md", "﻿"):
        if needle not in blob:
            err(f"xss.json: no payload holds {needle!r}")
    if not any("repeat" in p and len(p["repeat"]["unit"]) * p["repeat"]["count"] >= 100000 for p in ps):
        err("xss.json: no payload of 100 KB")
    for p in ps:
        pid = p.get("id")
        if ("value" in p) == ("repeat" in p):
            err(f"xss.json {pid}: exactly one of value and repeat")
        if "value" in p:
            h = hygiene(p["value"])
            if p.get("hygiene") != h:
                err(f"xss.json {pid}: hygiene differs from design 6.5")
            for ch in "<>&\"'":
                if (ch in h) != (ch in p.get("raw_forbidden", [])):
                    err(f"xss.json {pid}: raw_forbidden is wrong for {ch!r}")
            for k in ("html_text", "html_attr", "svg_text", "json_island", "dot_label", "url_fragment", "filename_slug"):
                if k not in p:
                    err(f"xss.json {pid}: {k} missing")
            if any(c in p["html_text"] for c in "<>\"'"):
                err(f"xss.json {pid}: reference html escape leaves a raw character")
            if any(c in p["json_island"] for c in "<>&"):
                err(f"xss.json {pid}: reference json island leaves a raw character")
            if not re.fullmatch(r"[A-Za-z0-9-]{0,48}", p["filename_slug"]):
                err(f"xss.json {pid}: slug")
        elif not isinstance(p["repeat"].get("unit"), str) or not isinstance(p["repeat"].get("count"), int):
            err(f"xss.json {pid}: repeat shape")
    for p, s in walk_strings({k: v for k, v in x.items() if k != "payloads"}):
        if EMAIL.search(s):
            err(f"xss.json{p}: email-like text")
    hygiene_scan("xss.json", [v for v in vals if True][:0])  # payload values are hostile on purpose and are not scanned for URLs
    for v in vals:
        if EMAIL.search(v):
            err("xss.json: a payload holds an email")


def main():
    cases()
    withheld()
    wording()
    xss()
    if errs:
        for e in errs[:60]:
            print("FAIL", e)
        if len(errs) > 60:
            print(f"... and {len(errs) - 60} more")
        return 1
    n = len(load("cases.json"))
    w = sum(len(load(os.path.join("withheld", f))) for f in os.listdir(os.path.join(HERE, "withheld")) if f.endswith(".json"))
    print(f"ok   cases.json ({n} cases), withheld/ ({w} cases), xss.json ({len(load('xss.json')['payloads'])} payloads), wording.json")
    return 0


if __name__ == "__main__":
    sys.exit(main())
