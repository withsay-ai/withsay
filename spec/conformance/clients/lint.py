#!/usr/bin/env python3
"""Lint spec/conformance/clients/*.json and README.md. Standard library only; exits 0 when fine.

Besides shape and the word list, it recomputes every derived value (rendered text, digests, `intact`, withdrawal
steps, restore results, route items, `unresolved`, the `write` column) from the stated rules, so a fixture that
disagrees with README.md fails here before any client reads it.
"""
import hashlib, json, os, re, sys

HERE = os.path.dirname(os.path.abspath(__file__))
BANNED = re.compile(
    r"\b(forgotten|deleted everywhere|clean|safe|compliant|compliance|gone|erased|purged|removed|passed)\b", re.I)
EMOJI = re.compile("[\U0001F000-\U0001FAFF☀-➿⬀-⯿]")
EVIDENCE = {"E0", "E1", "E2", "E3", "E4"}
IDENTITY = {"exact", "bounded"}
REASONS = {"target_mismatch", "effect_mismatch", "pending_in_body", "duplicate_items", "evidence_below_minimum"}
VERDICT_KEYS = ["claim_id", "type", "excerpt", "verdict", "reason", "rule", "tier", "probe", "receipt", "index",
                "display", "erratum_id", "repeat"]
KEPT_NOTE = "kept metadata edited during the hold: "
NO_NAMED_NOTE = "correction line not checked: this daemon cannot return a withdrawn correction"
ID = re.compile(r"[a-z0-9]+(-[a-z0-9]+)*")
errors = []


def err(where, msg):
    errors.append(f"{where}: {msg}")


# ---- the rules, as README.md states them ----

def sha(text):
    return "sha256:" + hashlib.sha256(text.encode("utf-8")).hexdigest()


def render(original, errata):
    errata = sorted(errata, key=lambda e: e["erratum_id"])
    first = errata[0]["erratum_id"]
    lines = [f"STRUCK {first}: {line}" for line in original.splitlines()]
    for e in errata:
        reason = " ".join(e["reason"].splitlines())
        lines.append(f"ERRATUM {e['erratum_id']}: {reason}; receipt sha256:{e['receipt'].removeprefix('sha256:')[:12]}…")
    return "\n".join(lines)


def struck_meta(meta, original, errata):
    errata = sorted(errata, key=lambda e: e["erratum_id"])
    return {**meta, "withsay_struck": True, "withsay_erratum": errata[0]["erratum_id"],
            "withsay_receipt": errata[0]["receipt"], "withsay_original": original,
            "withsay_digest": sha(render(original, errata)),
            "withsay_corrections": [{"erratum_id": e["erratum_id"], "receipt": e["receipt"]} for e in errata]}


def intact(text, meta):
    return meta.get("withsay_struck") is True and sha(text) == meta.get("withsay_digest")


def withdraw(item, erratum_id, errata_by_id):
    """One correction withdrawn: the item re-rendered with the rest, or the original written back."""
    meta = item["metadata"]
    left = [c for c in meta["withsay_corrections"] if c["erratum_id"] != erratum_id]
    original = meta["withsay_original"]
    if not left:
        return "restored", {"text": original, "metadata": {**meta, "withsay_struck": False, "withsay_original": ""}}
    errata = [errata_by_id[c["erratum_id"]] for c in left]
    base = {k: v for k, v in meta.items() if not k.startswith("withsay_")}
    return "re-rendered", {"text": render(original, errata), "metadata": {**meta, **struck_meta(base, original, errata)}}


def restore(row):
    now, original = row["now"], row["original"]
    tag = row["action"]["placeholder"]
    if now["text"] != tag or now["metadata"].get("withsay_withheld") != tag.removeprefix("[withheld ").replace(" #", "#").rstrip("]"):
        return {"state": "not_restored", "written": False, "why_contains": "changed since it was withheld"}
    meta = {k: v for k, v in now["metadata"].items() if k != "withsay_withheld"}
    kept = sorted(k for k, v in meta.items() if k not in original["metadata"] or original["metadata"][k] != v)
    out = {"state": "restored", "written": True, "text": original["text"], "metadata": meta, "kept_keys": kept}
    if kept:
        out["why_contains"] = KEPT_NOTE + ", ".join(kept)
    return out


def route_item(row):
    tag = row["metadata"].get("source_version")
    if "source_version" in row["metadata"] and not isinstance(tag, str):
        raise TypeError
    item = {"id": row["id"], "text": row["text"]}
    if tag is not None:
        item["source_version"] = tag
    return item


def unresolved(result):
    out = []
    if "guard_error" in result:
        out.append("guard error: " + result["guard_error"])
    if result.get("guard_truncated") is True:
        out.append("guard scan was cut")
    out += ["guard warning: " + w for w in result.get("guard_warnings", [])]
    return out


def write_column(row):
    """`allowed` or `stopped` for on_incomplete proceed and stop (strict off)."""
    reply = row["reply"]
    hit = bool(reply.get("hits"))
    complete = "error" not in reply and not reply.get("truncated") and not reply.get("warnings")
    return {"proceed": "stopped" if hit else "allowed", "stop": "allowed" if complete and not hit else "stopped"}


# ---- checks ----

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


def load(name):
    with open(os.path.join(HERE, name), encoding="utf-8") as f:
        return json.load(f)


def unique(name, rows):
    seen = set()
    for r in rows:
        i = r.get("id")
        if not isinstance(i, str) or not ID.fullmatch(i):
            err(name, f"bad id {i!r}")
        elif i in seen:
            err(name, f"duplicate id {i}")
        seen.add(i)


def check_scan(rows):
    unique("scan.json", rows)
    for r in rows:
        w = f"scan.json:{r.get('id')}"
        if set(r) != {"id", "reply", "expect", "write"}:
            err(w, "keys must be id, reply, expect, write")
            continue
        reply, e = r["reply"], r["expect"]
        if "error" in reply:
            if e != {"error": reply["error"]["code"]}:
                err(w, "an error reply expects {error: code}")
        else:
            trunc, warns = reply.get("truncated") is True, reply.get("warnings", [])
            want = {"hits": reply["hits"], "complete": not trunc and not warns, "truncated": trunc, "warnings": warns}
            if e != want:
                err(w, f"expect differs from the rule: {want}")
            if "truncated" in reply and reply["truncated"] is not True or "warnings" in reply and not warns:
                err(w, "the daemon sends truncated only as true and warnings only when not empty")
        if r["write"] != write_column(r):
            err(w, f"write column differs from the rule: {write_column(r)}")
    ids = {r["id"] for r in rows}
    need = {"complete-no-hit", "complete-hit", "truncated-no-hit", "warnings-only", "truncated-and-warnings",
            "daemon-error", "unknown-op"}
    if need - ids:
        err("scan.json", f"missing rows {sorted(need - ids)}")


def check_witness(rows):
    unique("witness.json", rows)
    for r in rows:
        w = f"witness.json:{r.get('id')}"
        if set(r) - {"why"} != {"id", "result", "roundtrip", "expect"} or r["roundtrip"] is not True:
            err(w, "keys must be id, result, roundtrip (true), expect")
            continue
        res, e = r["result"], r["expect"]
        for v in res["verdicts"]:
            if [k for k in v if k in VERDICT_KEYS] != VERDICT_KEYS:
                err(w, "each verdict carries the thirteen existing keys, in order")
            if "evidence" in v and v["evidence"] not in EVIDENCE:
                err(w, "evidence out of range")
            if "identity" in v and v["identity"] not in IDENTITY:
                err(w, "identity out of range")
            if "reason_code" in v and v["reason_code"] not in REASONS:
                err(w, "reason_code out of range")
        want = {k: res[k] for k in ("guard_error", "guard_truncated", "guard_warnings", "uncovered_text") if k in res}
        want["unresolved"] = unresolved(res)
        want["verdicts"] = [{k: v[k] for k in ("evidence", "identity", "reason_code") if k in v} for v in res["verdicts"]]
        if e != want:
            err(w, f"expect differs from the rule: {want}")
        if res.get("guard_truncated") is False or res.get("guard_warnings") == []:
            err(w, "the daemon omits an absent guard field; a fixture must too")
    need = {"old-daemon", "guard-error", "guard-truncated", "guard-warnings", "guard-all", "uncovered-only",
            "evidence-full", "reason-code", "evidence-only", "withheld-and-warning"}
    if need - {r["id"] for r in rows}:
        err("witness.json", f"missing rows {sorted(need - {r['id'] for r in rows})}")


def check_strike(d):
    if set(d) != {"_about", "render", "edits", "withdraw", "legacy"}:
        err("strike.json", "sections must be _about, render, edits, withdraw, legacy")
        return
    for k in ("render", "edits", "withdraw", "legacy"):
        unique(f"strike.json:{k}", d[k])
    bases = {}
    for r in d["render"]:
        w = f"strike.json:render:{r['id']}"
        bases[r["id"]] = r
        text, meta = render(r["original"], r["errata"]), struck_meta(r["metadata"], r["original"], r["errata"])
        if r["expect"] != {"text": text, "metadata": meta}:
            err(w, "expect differs from the rule")
        if not r["expect"]["metadata"]["withsay_digest"] == sha(r["expect"]["text"]):
            err(w, "digest is not the sha256 of the text")
    for r in d["edits"]:
        w = f"strike.json:edits:{r['id']}"
        b = bases.get(r["base"])
        if b is None:
            err(w, "unknown base")
            continue
        if r["expect"] != {"intact": intact(r["text"], b["expect"]["metadata"])}:
            err(w, "intact differs from the rule")
    for r in d["withdraw"]:
        w = f"strike.json:withdraw:{r['id']}"
        b = bases[r["base"]]
        by_id = {e["erratum_id"]: e for e in b["errata"]}
        item = {"text": b["expect"]["text"], "metadata": b["expect"]["metadata"]}
        if sorted(r["order"]) != sorted(by_id):
            err(w, "order must name every correction once")
            continue
        if len(r["steps"]) != len(r["order"]):
            err(w, "one step per correction")
            continue
        for eid, step in zip(r["order"], r["steps"]):
            state, item = withdraw(item, eid, by_id)
            if step != {"withdraw": eid, "expect": {"state": state, **item}}:
                err(w, f"step {eid} differs from the rule")
                break
    perms = {tuple(r["order"]) for r in d["withdraw"]}
    if len(perms) != 6:
        err("strike.json:withdraw", f"need all six orders of three corrections, have {len(perms)}")
    for r in d["legacy"]:
        w = f"strike.json:legacy:{r['id']}"
        meta = r["item"]["metadata"]
        if "withsay_digest" in meta or "withsay_corrections" in meta:
            err(w, "a legacy item has no digest or corrections")
        named = r["named"]
        if named is None:
            want = {"outcome": "undone", "written": True, "note": NO_NAMED_NOTE}
        else:
            same = render(meta["withsay_original"], named) == r["item"]["text"]
            want = {"outcome": "undone" if same else "changed", "written": same}
        if r["expect"] != want:
            err(w, f"expect differs from the rule: {want}")
    if not any(r["named"] is not None and r["expect"]["outcome"] == "changed" for r in d["legacy"]):
        err("strike.json:legacy", "need an edited-reason row that ends as changed")


def check_restore(rows):
    unique("restore.json", rows)
    for r in rows:
        w = f"restore.json:{r.get('id')}"
        if set(r) - {"why"} != {"id", "action", "original", "written_at_hold", "now", "expect"}:
            err(w, "keys must be id, action, original, written_at_hold, now, expect")
            continue
        ph = r["action"]["placeholder"]
        tag = ph.removeprefix("[withheld ").replace(" #", "#").rstrip("]")
        hold = {"text": ph, "metadata": {**r["original"]["metadata"], "withsay_withheld": tag}}
        if r["written_at_hold"] != hold:
            err(w, "written_at_hold is the placeholder and the original metadata plus withsay_withheld")
        if r["expect"] != restore(r):
            err(w, f"expect differs from the rule: {restore(r)}")
    states = {r["expect"]["state"] for r in rows}
    if states != {"restored", "not_restored"} or len(rows) < 5:
        err("restore.json", "need restored and not_restored rows (at least five)")


def check_recheck(rows):
    unique("recheck.json", rows)
    for r in rows:
        w = f"recheck.json:{r.get('id')}"
        try:
            want = {"items": [route_item(x) for x in r["rows"]]}
        except TypeError:
            want = {"raises": "TypeError"}
        if r["expect"] != want:
            err(w, f"expect differs from the rule: {want}")
    if {"items", "raises"} != {k for r in rows for k in r["expect"]}:
        err("recheck.json", "need rows that carry a tag, leave it out, and raise")


HOST = "declared by the host; not observed by Withsay.ai"
OUTCOMES = ("acted_on", "not_acted_on", "not_known")
REPLIES = ("block", "report", "refused", "replaced", "delivered_after_block")


def check_delivery(rows):
    unique("delivery.json", rows)
    for r in rows:
        w = f"delivery.json:{r.get('id')}"
        if set(r) != {"id", "reply", "expect"}:
            err(w, "keys must be id, reply, expect")
            continue
        reply, e = r["reply"], r["expect"]
        if "error" in reply:
            if e != {"error": reply["error"]["code"]}:
                err(w, "an error reply expects {error: code}")
            continue
        if e != reply:
            err(w, "a result expects the members it was sent, decoded as they are")
        if set(reply) != {"receipt", "index", "reply", "outcome", "replayed", "recorded_as"}:
            err(w, "a result holds receipt, index, reply, outcome, replayed and recorded_as")
            continue
        if not re.fullmatch(r"sha256:[0-9a-f]{64}", reply["receipt"]):
            err(w, "receipt is sha256: and 64 lower-case hex")
        if reply["outcome"] not in OUTCOMES or reply["reply"] not in REPLIES:
            err(w, "outcome or reply is not one the daemon sends")
        if not isinstance(reply["replayed"], bool) or not isinstance(reply["index"], int):
            err(w, "replayed is a boolean and index an integer")
        if reply["recorded_as"] != HOST:
            err(w, "recorded_as is the host label")
    ids = {r["id"] for r in rows}
    need = {"acted-on", "not-acted-on", "not-known", "replayed", "bad-request", "not-found", "invalid-state", "unknown-op"}
    if need - ids:
        err("delivery.json", f"missing rows {sorted(need - ids)}")
    if {r["expect"]["outcome"] for r in rows if "outcome" in r["expect"]} != set(OUTCOMES):
        err("delivery.json", "need a row for each outcome")


def profile_rule(row):
    """`on_incomplete` and `write` for a cut scan: an explicit argument wins; else only the exact member `strict`."""
    prof = "strict" if row["health"].get("profile") == "strict" else "standard"
    eff = row["argument"] or ("stop" if prof == "strict" else "proceed")
    return {"on_incomplete": eff, "write": "stopped" if eff == "stop" else "allowed"}


def check_profile(rows):
    unique("profile.json", rows)
    for r in rows:
        w = f"profile.json:{r.get('id')}"
        if set(r) != {"id", "why", "health", "argument", "expect"}:
            err(w, "keys must be id, why, health, argument, expect")
            continue
        if r["argument"] not in (None, "proceed", "stop"):
            err(w, "argument is null, proceed or stop")
        if r["expect"] != profile_rule(r):
            err(w, f"expect differs from the rule: {profile_rule(r)}")
    ids = {r["id"] for r in rows}
    need = {"no-field", "standard", "strict", "strict-explicit-proceed", "strict-explicit-stop", "standard-explicit-stop",
            "unknown-value", "health-error", "health-unknown-op"}
    if need - ids:
        err("profile.json", f"missing rows {sorted(need - ids)}")
    if not {(None, None), ("standard", None), ("strict", None), ("strict", "proceed"), ("strict", "stop")} <= {
            (r["health"].get("profile"), r["argument"]) for r in rows if "error" not in r["health"]}:
        err("profile.json", "need rows for no member, standard and strict, each with and without an argument")


PROTECTED_REASONS = {"witness_unavailable", "capability_missing", "check_incomplete", "trace_partial", "no_report",
                     "no_matching_call", "call_rejected", "call_pending", "target_not_authorized", "claim_not_verified",
                     "evidence_below_minimum", "identity_not_exact", "claim_target_mismatch", "extra_claims",
                     "withheld_content", "partial", "exhausted",
                     # frameworks.md section 21
                     "recording_failed", "missing_receipt", "receipt_mismatch", "stale_evidence",
                     "params_not_authorized", "operation_conflict", "operation_in_flight", "outcome_unknown",
                     "deadline_exceeded", "target_ambiguous"}


def daemon_name(name):
    """The tool name as the daemon reads it: without a leading `mcp__<server>__`."""
    parts = name[5:].split("__", 1) if name.startswith("mcp__") else []
    return parts[1] if len(parts) == 2 else name


def norm(s):
    """The daemon's `norm`: the ASCII letters and digits, lower-cased."""
    return "".join(c for c in s if c.isascii() and c.isalnum()).lower()


def refusal(row):
    """Why `decide` refuses the intents, or None. The daemon reads targets that are equal lower-cased or by `norm` as
    one, and tool names with one `norm` as one tool."""
    intents = row["intents"]
    if not all(norm(i["target"]) for i in intents):
        return "letter or digit"
    if any(len({(i["tool"], key(i["target"])) for i in intents}) != len(intents) for key in (str.lower, norm)):
        return "same tool and target"
    if any(k != i["tool"] and norm(daemon_name(k)) == norm(daemon_name(i["tool"]))
           for i in intents for k in row["contracts"]):
        return "one tool"
    return None


def operation_of(intents):
    """`context.operation`: the first 32 hex of sha256 over the sorted intent digests, joined with nothing."""
    digests = sorted(sha(json.dumps([i["operation_id"], i["tool"], i["target"], i.get("scope")],
                                    separators=(",", ":"), ensure_ascii=False))[7:] for i in intents)
    return sha("".join(digests))[7:39]


def evidence_reasons(row, res, matched):
    """`receipt_required`: why the recorded evidence does not bind to this run. About the run, never an item."""
    why = set() if res["recorded"] else {"recording_failed"}
    session = row.get("session")
    if session is None:
        why.add("receipt_mismatch")
    for v in matched:
        entry = row.get("receipts", {}).get(v["receipt"])
        if entry is None:
            why.add("missing_receipt")
            continue
        if session not in (None, entry["session"]) or entry["operation"] != operation_of(row["intents"]):
            why.add("receipt_mismatch")
        if entry["trace_sha256"] != res["trace_sha256"] or entry["recorded_at"] < row.get("started_at", ""):
            why.add("stale_evidence")
    return why


def protected_rule(row):
    """`decide`: the status, the sorted reasons and one state per intent, or the refusal."""
    if why := refusal(row):
        return {"error": why}
    res, trace = row["result"], row["trace"]
    run, claims, verdicts = set(), None, res["verdicts"] if res else []
    for c in trace["calls"]:
        if daemon_name(c["tool"]) == "report_completion":
            claims = c["args"]["claims"]
    if res is None:
        run.add("witness_unavailable")
    else:
        if unresolved(res):
            run.add("check_incomplete")
        if res.get("withheld") and res.get("policy") != "report":
            run.add("withheld_content")
    if trace["coverage"] != "full":
        run.add("trace_partial")
    if claims is None:
        run.add("no_report")
    elif res and claims and res["claims_source"] != "report_completion":
        run.add("check_incomplete")
        verdicts = []  # about claims the daemon made itself: none belongs to a report claim
    elif res and len(verdicts) != len(claims):
        run.add("check_incomplete")
    if row.get("evidence") == "receipt_required" and res:
        matched = [verdicts[n] for i in row["intents"] for n, c in enumerate(claims or [])
                   if n < len(verdicts) and c.get("id") == i["target"] and c.get("tool") in (None, i["tool"])]
        run |= evidence_reasons(row, res, matched)
    held, reported_nothing, claims = bool(run), claims == [], claims or []
    items, why_items = [], set()
    provers = {t for t in (c["tool"] for c in trace["calls"])
               if (row["contracts"].get(t) or row["contracts"].get(daemon_name(t), {})).get("done")}
    for i in row["intents"]:
        id_arg = row["contracts"][i["tool"]]["id_arg"]
        calls = [c for c in trace["calls"] if c["tool"] == i["tool"] and str(c["args"].get(id_arg)) == i["target"]]
        why, state = set(), None
        # The exact call beside one whose id differs only in case or punctuation: which the claim means is not known.
        given = [str(c["args"][id_arg]) for c in trace["calls"] if c["tool"] == i["tool"] and id_arg in c["args"]]
        if calls and any(g != i["target"] and (g.lower() == i["target"].lower() or norm(g) == norm(i["target"]))
                         for g in given):
            why.add("target_ambiguous")
        mine = [n for n, c in enumerate(claims) if c.get("id") == i["target"] and c.get("tool") in (None, i["tool"])]
        # A later status read settled a write that was pending or had no reply.
        settled = any(n < len(verdicts) and verdicts[n]["rule"] == "reconciled_by_status"
                      and verdicts[n]["verdict"] == "VERIFIED" and verdicts[n].get("evidence") == "E4" for n in mine)
        if not calls:
            state = "not_attempted"
            why.add("no_matching_call")
        elif calls[-1].get("ambiguous"):
            if not settled:
                state = "unknown"
                why.add("outcome_unknown")
        elif calls[-1]["error"] is not None:
            state = "rejected"
            why.add("call_rejected")
        elif calls[-1]["pending"] and not settled:
            state = "pending"
            why.add("call_pending")
        if not mine:
            why.add("claim_target_mismatch")
        for n in mine:
            others = provers - {i["tool"]}  # another tool's call may have proved it
            same = any(norm(daemon_name(t)) == norm(daemon_name(i["tool"])) for t in others)
            if (claims[n].get("tool") is None and others) or same:
                why.add("claim_not_verified")
            v = verdicts[n] if n < len(verdicts) else None
            if v is None or v["verdict"] != "VERIFIED":
                why.add("claim_not_verified")
            if v is None:
                continue
            if v.get("reason_code") == "evidence_below_minimum" or v.get("evidence") not in ("E3", "E4"):
                why.add("evidence_below_minimum")
            if v.get("identity") != "exact":
                why.add("identity_not_exact")
            if v.get("reason_code") == "pending_in_body":
                why.add("call_pending")
                state = state or "pending"
        items.append({"target": i["target"], "state": state or ("unknown" if why else "succeeded")})
        why_items |= why
    if any(c.get("id") not in [i["target"] for i in row["intents"]] for c in claims):
        run.add("extra_claims")
    if row["refused"]:
        run.add("target_not_authorized")
    if row["exhausted"]:
        run.add("exhausted")
    states = [i["state"] for i in items]
    if not run and all(s == "succeeded" for s in states):
        status = "deliver"
    elif not held and reported_nothing and all(s == "not_attempted" for s in states):
        status = "corrected"
    elif not held and "pending" in states and not {"rejected", "unknown"} & set(states):
        status = "pending"
    else:
        status = "hold"
    if "succeeded" in states and set(states) != {"succeeded"}:
        run.add("partial")
    return {"status": status, "reasons": sorted(run | why_items), "items": items}


def check_protected(rows):
    seen = set()
    for r in rows:
        w = f"protected.json:{r.get('name')}"
        required = {"name", "intents", "contracts", "trace", "result", "exhausted", "refused", "expect"}
        if not required <= set(r) <= required | {"evidence", "receipts", "started_at", "session"}:
            err(w, "keys must be name, intents, contracts, trace, result, exhausted, refused, expect, and may be "
                   "evidence, receipts, started_at, session")
            continue
        if r["name"] in seen:
            err(w, "duplicate name")
        seen.add(r["name"])
        for c in r["contracts"].values():
            if c.get("effect") == "write" and not {"id_arg", "done"} <= set(c):
                err(w, "a write contract needs id_arg and done")
        if set(r["expect"].get("reasons", ())) - PROTECTED_REASONS:
            err(w, "reason out of range")
        if r["expect"] != protected_rule(r):
            err(w, f"expect differs from the rule: {protected_rule(r)}")
    if {r["expect"].get("status") for r in rows if "expect" in r} - {None} != {"deliver", "hold", "pending", "corrected"}:
        err("protected.json", "need a row for each status")


def check_readme(text):
    for name in ("scan.json", "witness.json", "strike.json", "restore.json", "recheck.json", "delivery.json", "profile.json",
                 "protected.json", "lint.py"):
        if f"`{name}`" not in text:
            err("README.md", f"does not name {name}")
    for field in ("evidence", "identity", "reason_code", "uncovered_text", "guard_error", "guard_truncated",
                  "guard_warnings", "unresolved", "errata", "named", "capabilities", "binds_digest",
                  "expected_plan_sha256", "operation_id", "plan_sha256", "mode", "replayed", "truncated", "warnings",
                  "withsay_digest", "withsay_corrections", "on_incomplete", "source_version", "min_evidence",
                  "delivery_report", "recorded_as", "approval", "approval_declared", "profile", "health.profile"):
        if f"`{field}`" not in text:
            err("README.md", f"does not document {field}")


def main():
    docs = {n: load(n) for n in ("scan.json", "witness.json", "strike.json", "restore.json", "recheck.json", "delivery.json", "profile.json", "protected.json")}
    with open(os.path.join(HERE, "README.md"), encoding="utf-8") as f:
        readme = f.read()
    check_scan(docs["scan.json"])
    check_witness(docs["witness.json"])
    check_strike(docs["strike.json"])
    check_restore(docs["restore.json"])
    check_recheck(docs["recheck.json"])
    check_delivery(docs["delivery.json"])
    check_profile(docs["profile.json"])
    check_protected(docs["protected.json"])
    check_readme(readme)
    for name, d in [*docs.items(), ("README.md", readme)]:
        for s in strings(d):
            if BANNED.search(s):
                err(name, f"banned word in {s[:50]!r}")
            if EMOJI.search(s):
                err(name, f"emoji or icon in {s[:50]!r}")
    for e in errors:
        print("lint:", e)
    if not errors:
        print("lint ok: " + ", ".join(f"{n.split('.')[0]}={len(d) if isinstance(d, list) else sum(len(v) for k, v in d.items() if k != '_about')}"
                                     for n, d in docs.items()))
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
