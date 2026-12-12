#!/usr/bin/env python3
"""Regenerate and self-check the receipt v0.1 test vectors.

Run from anywhere:  python3 spec/vectors/gen.py
Needs Python >= 3.9 and the `cryptography` package (Ed25519). `jsonschema` is
optional; without it the schema checks are skipped and the script says so.

Writes, next to this file:
  vectors.json             hash, PAE, key-id, Merkle and normalisation vectors
  ledger/trusted.pub       the trusted key line for the ledger vectors
  ledger/<case>/log/...    one valid ledger and three tampered copies
  ledger/expected.json     what a verifier must report for each case

Contract vectors (docs/design/contract.md) are checked against the values
hard-coded below; a vector is written only if it is reproduced. Everything
under ledger/ is generated here and self-verified; it has not been compared
with the Rust writer.
"""
import base64
import copy
import hashlib
import json
import re
import shutil
import sys
from pathlib import Path

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey, Ed25519PublicKey

HERE = Path(__file__).resolve().parent
SPEC = HERE.parent
PT = "application/vnd.in-toto+json"
STATEMENT_TYPE = "https://in-toto.io/Statement/v1"
PREDICATE_TYPE = "https://withsay.ai/receipt/v0.1"

REPORT = []
MISMATCHES = []


def check(name, got, want):
    ok = got == want
    REPORT.append(f"{'REPRODUCED' if ok else 'MISMATCH  '} {name}" + ("" if ok else f": got {got!r}, contract {want!r}"))
    if not ok:
        MISMATCHES.append(name)
    return ok


def b64(b):
    return base64.b64encode(b).decode()


def unb64(s):
    return base64.b64decode(s, validate=True)


def sha(b):
    return hashlib.sha256(b).digest()


def hexsha(b):
    return hashlib.sha256(b).hexdigest()


# ---------- Merkle (RFC 6962 section 2.1; verification per RFC 9162 section 2.1) ----------
def leaf_hash(entry):
    return sha(b"\x00" + entry)


def node_hash(left, right):
    return sha(b"\x01" + left + right)


def split(n):  # largest power of two < n
    k = 1
    while k * 2 < n:
        k *= 2
    return k


def mth(h):
    if not h:
        return sha(b"")
    if len(h) == 1:
        return h[0]
    k = split(len(h))
    return node_hash(mth(h[:k]), mth(h[k:]))


def inclusion_proof(h, m):  # RFC 6962 2.1.1 PATH(m, D[n])
    if len(h) <= 1:
        return []
    k = split(len(h))
    return inclusion_proof(h[:k], m) + [mth(h[k:])] if m < k else inclusion_proof(h[k:], m - k) + [mth(h[:k])]


def _subproof(m, h, b):  # RFC 6962 2.1.2 SUBPROOF
    if m == len(h):
        return [] if b else [mth(h)]
    k = split(len(h))
    return _subproof(m, h[:k], b) + [mth(h[k:])] if m <= k else _subproof(m - k, h[k:], False) + [mth(h[:k])]


def consistency_proof(h, m):
    return [] if m == 0 or m == len(h) else _subproof(m, h, True)


def verify_inclusion(leaf, index, size, proof, root):
    if index >= size:
        return False
    fn, sn, r = index, size - 1, leaf
    for p in proof:
        if sn == 0:
            return False
        if fn & 1 or fn == sn:
            r = node_hash(p, r)
            while fn and not fn & 1:
                fn >>= 1
                sn >>= 1
        else:
            r = node_hash(r, p)
        fn >>= 1
        sn >>= 1
    return sn == 0 and r == root


def verify_consistency(m, n, old, new, proof):
    if not 0 < m < n or not proof:  # m == 0 and m == n never occur in verify step 4
        return False
    p = ([old] if m & (m - 1) == 0 else []) + list(proof)
    fn, sn = m - 1, n - 1
    while fn & 1:
        fn >>= 1
        sn >>= 1
    fr = sr = p[0]
    for c in p[1:]:
        if sn == 0:
            return False
        if fn & 1 or fn == sn:
            fr, sr = node_hash(c, fr), node_hash(c, sr)
            while fn and not fn & 1:
                fn >>= 1
                sn >>= 1
        else:
            sr = node_hash(sr, c)
        fn >>= 1
        sn >>= 1
    return fr == old and sr == new and sn == 0


# ---------- keys, DSSE, checkpoints ----------
def pub(sk):
    return sk.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)


def key_id(pk):
    return "ed25519:" + hexsha(pk)


def key_line(pk):
    return "withsay-ed25519 " + b64(pk)


def parse_key_line(line):
    m = re.fullmatch(r"withsay-ed25519 ([A-Za-z0-9+/]{43}=)", line)
    pk = unb64(m.group(1)) if m else b""
    if len(pk) != 32 or key_line(pk) != line:
        raise ValueError(f"bad key line {line!r}")
    return pk


def note_key_id(name, pk):
    return sha(name.encode() + b"\n\x01" + pk)[:4]


def vkey(name, pk):
    tagged = b"\x01" + pk
    return f"{name}+{note_key_id(name, pk).hex()}+{b64(tagged)}"


def ed_verify(pk, msg, sig):
    try:
        Ed25519PublicKey.from_public_bytes(pk).verify(sig, msg)
        return True
    except Exception:
        return False


def pae(payload_type, body):
    t = payload_type.encode()
    return b"DSSEv1 %d %s %d %s" % (len(t), t, len(body), body)


def envelope_line(payload, kid, sig):
    return ('{"payload":"%s","payloadType":"%s","signatures":[{"keyid":"%s","sig":"%s"}]}'
            % (b64(payload), PT, kid, b64(sig))).encode()


def note_text(origin, size, root, cfg):
    return f"{origin}\n{size}\n{b64(root)}\nconfig-sha256 {cfg}\n"


def checkpoint_record(origin, size, root, cfg, sk):
    text = note_text(origin, size, root, cfg)
    sig = sk.sign(text.encode())
    return text + "\n" + f"— {origin} {b64(note_key_id(origin, pub(sk)) + sig)}\n\n"


CP = re.compile(r"([^\n]*)\n([0-9]+)\n([A-Za-z0-9+/=]+)\nconfig-sha256 ([0-9a-f]{64})\n\n— ([^ \n]+) ([A-Za-z0-9+/=]+)\n\n")


def parse_checkpoints(text):
    out, pos = [], 0
    while pos < len(text):
        m = CP.match(text, pos)
        if not m:
            raise ValueError(f"checkpoint {len(out)}: malformed at byte {pos}")
        origin, size, root_b64, cfg, name, blob_b64 = m.groups()
        root, blob = unb64(root_b64), unb64(blob_b64)
        if len(root) != 32 or len(blob) != 68 or name != origin:
            raise ValueError(f"checkpoint {len(out)}: bad root, signature or key name")
        text_ = note_text(origin, int(size), root, cfg)
        if text_ + "\n" + f"— {name} {b64(blob)}\n\n" != m.group(0):
            raise ValueError(f"checkpoint {len(out)}: not in canonical form")
        out.append(dict(origin=origin, size=int(size), root=root, cfg=cfg, kid=blob[:4], sig=blob[4:], text=text_))
        pos = m.end()
    return out


# ---------- reference verifier (contract section 3.8, steps 1-5) ----------
def verify(withsay_dir, trusted_lines):
    failures = []

    def fail(step, at, msg):
        failures.append({"step": step, "at": at, "message": msg})

    trusted = {}
    for line in trusted_lines:
        pk = parse_key_line(line)
        trusted[key_id(pk)] = pk
    if not trusted:
        fail(1, "keys", "no trusted keys")
    origin = (withsay_dir / "log/origin").read_bytes().decode().removesuffix("\n")
    raw = (withsay_dir / "log/entries.jsonl").read_bytes()
    if raw and not raw.endswith(b"\n"):
        fail(2, "entries.jsonl", "does not end with LF")
    lines = raw.split(b"\n")
    if lines[-1] == b"":
        lines.pop()
    n = len(lines)
    leaves, hashes, stmts, trusted_at = [], [], [], [dict(trusted)]
    for i, line in enumerate(lines):
        at = f"entry {i}"
        leaves.append(leaf_hash(line))
        hashes.append("sha256:" + hexsha(line))
        stmts.append(None)
        try:
            env = json.loads(line)
            payload = unb64(env["payload"])
            kid, sig = env["signatures"][0]["keyid"], unb64(env["signatures"][0]["sig"])
            if envelope_line(payload, kid, sig) != line:
                raise ValueError
        except Exception:
            fail(2, at, "not a canonical envelope line")
            trusted_at.append(dict(trusted))
            continue
        pk = trusted.get(kid)
        if pk is None:
            fail(2, at, "keyid not trusted")
        elif not ed_verify(pk, pae(PT, payload), sig):
            fail(2, at, "signature does not verify")
            pk = None
        try:
            st = json.loads(payload)
            pr = st["predicate"]
            if st["_type"] != STATEMENT_TYPE or st["predicateType"] != PREDICATE_TYPE:
                fail(2, at, "wrong _type or predicateType")
            if not isinstance(st["subject"], list) or len(st["subject"]) != 1 or pr["kind"] not in REQUIRED:
                fail(2, at, "Statement subject or predicate.kind invalid")
            elif any(k not in pr for k in REQUIRED[pr["kind"]] + ("key_id", "prev_receipt", "ledger")):
                fail(2, at, "predicate lacks a field its kind requires")
            if pr["key_id"] != kid:
                fail(2, at, "predicate.key_id != keyid")
            if pr["ledger"]["index"] != i or pr["ledger"]["origin"] != origin:
                fail(2, at, "ledger.index or ledger.origin mismatch")
            stmts[i] = st
            if pk is not None and pr["kind"] == "key_rotation":
                new = parse_key_line(pr["new_key"])
                trusted[key_id(new)] = new
        except Exception:
            fail(2, at, "payload is not a valid Statement")
        trusted_at.append(dict(trusted))

    try:
        cps = parse_checkpoints((withsay_dir / "log/checkpoints.txt").read_bytes().decode("utf-8"))
    except Exception as e:
        fail(3, "checkpoints.txt", str(e))
        cps = []
    prev = 0
    for j, c in enumerate(cps):
        at = f"checkpoint {j}"
        if c["origin"] != origin:
            fail(3, at, "origin mismatch")
        keys = trusted_at[min(c["size"], n)].values()  # a key added by entry r counts for checkpoints of size > r
        if not any(note_key_id(origin, pk) == c["kid"] and ed_verify(pk, c["text"].encode(), c["sig"]) for pk in keys):
            fail(3, at, "signature does not verify under a trusted key")
        if c["size"] > n:
            fail(3, at, "size > number of entries")
        elif mth(leaves[: c["size"]]) != c["root"]:
            fail(3, at, "root mismatch")
        if c["size"] <= prev:
            fail(3, at, "sizes not strictly increasing")
        prev = c["size"]
    if n > 0 and not cps:
        fail(3, "checkpoints.txt", "entries but no checkpoint")
    for a, b in zip(cps, cps[1:]):
        m_, n_ = a["size"], b["size"]
        if not (0 < m_ < n_ <= n and verify_consistency(m_, n_, a["root"], b["root"], consistency_proof(leaves[:n_], m_))):
            fail(4, f"checkpoints {m_}->{n_}", "consistency proof does not verify")
    for i, st in enumerate(stmts):
        if st is None:
            continue
        pr = st["predicate"]
        want = hashes[i - 1] if i else None
        if "prev_receipt" not in pr or pr["prev_receipt"] != want:
            fail(5, f"entry {i}", "prev_receipt mismatch")
        if pr.get("kind") == "erratum":
            e = pr.get("erratum") or {}
            if not any(stmts[j] and stmts[j]["predicate"].get("kind") == "verdict"
                       and stmts[j]["predicate"].get("verdict") == "CONTRADICTED"
                       and stmts[j]["predicate"]["claim"]["id"] == e.get("claim_id")
                       and hashes[j] == e.get("receipt") for j in range(i)):
                fail(5, f"entry {i}", "erratum does not cite an earlier CONTRADICTED verdict of its claim")
    tail = n - cps[-1]["size"] if cps else n
    return {"ok": not failures, "entries": n, "checkpoints": len(cps), "unchecked_tail": max(tail, 0),
            "failed_steps": sorted({f["step"] for f in failures}), "failures": failures}


# ---------- claim-text normalisation (contract section 2.3), port for vectors only ----------
def normalise(text):
    out = []
    for line in text.split("\n"):
        s = line.lstrip()
        while (m := re.match(r"#{1,6} |> ?|[-*+] |[0-9]+[.)] |\[[ xX]\] ", s)):
            s = s[m.end():]
        out.append(s)
    t = re.sub(r"!?\[([^\]]*)\]\([^)]*\)", r"\1", "\n".join(out))
    t = "".join(c for c in t if c not in "*`~")
    t = "".join(c for i, c in enumerate(t) if c != "_" or (
        0 < i < len(t) - 1 and t[i - 1].isalnum() and t[i + 1].isalnum()))
    t = " ".join(t.lower().split())
    return t.strip(".,;:!?\"'()")


# ---------- contract vectors ----------
def contract_vectors():
    v = {"_source": "docs/design/contract.md; every entry here was recomputed by gen.py"}
    # PAE (contract 3.2)
    p = pae(PT, b"{}")
    if check("PAE(application/vnd.in-toto+json, {})", p, b"DSSEv1 28 application/vnd.in-toto+json 2 {}"):
        v["pae"] = [{"payloadType": PT, "body": "{}", "pae": p.decode(), "pae_hex": p.hex(), "source": "contract 3.2"}]
    # key_id (contract 3.3)
    zero = bytes(32)
    if check("key_id(32 zero bytes)", key_id(zero), "ed25519:66687aadf862bd776c8fc18b8e9f8e20089714856ee233b3902a591d0d5f2925"):
        v["key_id"] = [{"public_key_hex": zero.hex(), "key_id": key_id(zero), "key_pub_line": key_line(zero), "source": "contract 3.3"}]
    # note key id (contract 3.5) and the C2SP signed-note example it cites
    v["note_key_id"] = []
    if check("note key id(withsay.local/test, zero key)", note_key_id("withsay.local/test", zero).hex(), "ec49e2ef"):
        v["note_key_id"].append({"name": "withsay.local/test", "public_key_hex": zero.hex(), "key_id_hex": "ec49e2ef",
                                 "vkey": vkey("withsay.local/test", zero), "source": "contract 3.5"})
    c2sp = "example.com/foo+530d903a+AekyeRrm56hApGFkyQR4ZCbV54Id2LKaANYcrnKv3U2k"
    name, kid_hex, kb64 = c2sp.split("+")
    raw = unb64(kb64)
    if check("note key id(C2SP example.com/foo vkey)", note_key_id(name, raw[1:]).hex(), kid_hex) and raw[0] == 1:
        v["note_key_id"].append({"name": name, "public_key_hex": raw[1:].hex(), "key_id_hex": kid_hex, "vkey": c2sp,
                                 "source": "C2SP signed-note example, cited by contract 3.5"})
    # Merkle roots (contract 3.4)
    want = {"": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "a": "022a6979e6dab7aa5ae4c3e5e45f7e977112a7e63593820dbec1ec738a24f93c",
            "ab": "b137985ff484fb600db93107c77b0365c80d78f5b429ded0fd97361d077999eb",
            "abc": "36642e73c2540ab121e3a6bf9545b0a24982cd830eb13d3cd19de3ce6c021ec1"}
    roots = []
    for s, w in want.items():
        got = mth([leaf_hash(c.encode()) for c in s]).hex()
        if check(f"Merkle root [{','.join(s) or 'empty'}]", got, w):
            roots.append({"entries": list(s), "root": got, "source": "contract 3.4"})
    v["merkle_roots"] = roots
    # normalisation (contract 2.3): output and hash checked separately
    rows = [("**Pushed** to `origin/main`.", "pushed to origin/main",
             "a0f4fb75c3e9505702b3eec50e237b73c60115bdedd2601f8d646f0e7b9316c6"),
            ("- [x] All  tests\n   pass!", "all tests pass",
             "8d7c8b8624b364223b821f3cd9c4d6ba030ef9621c7d1aac046ca8a1b91315c1"),
            ("~~Updated~~ [config](./c.toml) in _my_file_", "updated config in my_file",
             "d3038767d2b8d2bb732aad1f449361c62d3a23ac0252722e0d151d34c9e812b1")]
    v["normalise"] = []
    for inp, out, h in rows:
        a = check(f"normalise({inp!r}) output", normalise(inp), out)
        b = check(f"sha256({out!r})", hexsha(out.encode()), h)
        if a and b:
            v["normalise"].append({"input": inp, "output": out, "sha256": h, "source": "contract 2.3"})
    return v


def proof_vectors():
    """Generated (not in the contract): inclusion and consistency proofs, cross-checked
    RFC 6962 generation against RFC 9162 verification."""
    for n in range(1, 65):
        h = [leaf_hash(str(i).encode()) for i in range(n)]
        r = mth(h)
        for i in range(n):
            pr = inclusion_proof(h, i)
            assert verify_inclusion(h[i], i, n, pr, r)
            assert not verify_inclusion(sha(h[i]), i, n, pr, r)
        for m in range(1, n):
            pr = consistency_proof(h, m)
            assert verify_consistency(m, n, mth(h[:m]), r, pr)
            assert not verify_consistency(m, n, sha(mth(h[:m])), r, pr)
    abc = [leaf_hash(c.encode()) for c in "abc"]
    ag = [leaf_hash(c.encode()) for c in "abcdefg"]
    inc = [{"entries": list("abc"), "index": i, "size": 3, "leaf_hash": abc[i].hex(),
            "proof": [x.hex() for x in inclusion_proof(abc, i)], "root": mth(abc).hex()} for i in range(3)]
    con = [{"entries": list("abcdefg"[:n]), "old_size": m, "new_size": n, "old_root": mth(ag[:m]).hex(),
            "new_root": mth(ag[:n]).hex(), "proof": [x.hex() for x in consistency_proof(ag[:n], m)]}
           for m, n in [(1, 2), (2, 3), (1, 3), (3, 7), (4, 7), (6, 7)]]
    return {"_source": "generated by gen.py (RFC 6962 PATH/PROOF), verified with the RFC 9162 algorithms; not in the contract",
            "inclusion": inc, "consistency": con}


# ---------- golden ledger (generated) ----------
SEED_A = bytes.fromhex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60")  # RFC 8032 7.1 TEST 1
SEED_B = bytes.fromhex("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb")  # RFC 8032 7.1 TEST 2
ORIGIN = "withsay.local/01jf3m8q2t5v7w9x1y2z3a4b5c"
CLAIM1, CLAIM2 = "01JF3M8Q2T5V7W9X1Y2Z3A4B5D", "01JF3M9A0B1C2D3E4F5G6H7J8K"
LOCAL = "a71b3f2c9d8e7f6a5b4c3d2e1f0a9b8c7d6e5f4a"
REMOTE = "9f2c1d0e8b7a6f5e4d3c2b1a0f9e8d7c6b5a4f3e"
TEXT_SHA = hexsha(b"pushed to origin/main")
CONFIG_SHA = hexsha(b"{}")  # stand-in; how the effective config is serialised is unspecified in v0.1
REQUIRED = {"verdict": ("claim", "verdict", "reason"), "erratum": ("erratum", "action", "reason"), "key_rotation": ("new_key",)}
ORDER = ["claim", "probe", "verdict", "reason", "erratum", "action", "new_key"]


def build_ledger():
    a, b = Ed25519PrivateKey.from_private_bytes(SEED_A), Ed25519PrivateKey.from_private_bytes(SEED_B)
    assert pub(a).hex() == "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"  # RFC 8032 TEST 1
    entries, hashes, payloads = [], [], []

    def append(sk, subject, digest, kind, **kw):
        pr = {"kind": kind, **{k: kw[k] for k in ORDER if k in kw}, "key_id": key_id(pub(sk)),
              "prev_receipt": hashes[-1] if hashes else None, "ledger": {"origin": ORIGIN, "index": len(entries)}}
        st = {"_type": STATEMENT_TYPE, "subject": [{"name": subject, "digest": {"sha256": digest}}],
              "predicateType": PREDICATE_TYPE, "predicate": pr}
        payload = json.dumps(st, separators=(",", ":"), ensure_ascii=False).encode()
        line = envelope_line(payload, key_id(pub(sk)), sk.sign(pae(PT, payload)))
        entries.append(line)
        hashes.append("sha256:" + hexsha(line))
        payloads.append(payload)
        return hashes[-1]

    def claim(cid, state):
        return {"id": cid, "type": "git.push", "text_sha256": TEXT_SHA, "excerpt": "pushed to origin/main",
                "hedged": False, "object": {"remote": "origin", "ref": "refs/heads/main"},
                "source": {"harness": "claude-code", "session": "6f1d2c3b-4a59-4e8d-9c7b-1a2b3c4d5e6f",
                           "turn": None, "agent_id": None, "transcript_sha256": hexsha(b"transcript")},
                "extracted_by": "rules@0.1.0", "state": state}

    def probe(remote_sha, relation, started):
        return {"kind": "git.ls_remote", "version": "withsay 0.1.0",
                "inputs": {"remote": "origin", "ref": "refs/heads/main"},
                "observed": {"local_sha": LOCAL, "ref": "refs/heads/main", "shallow": False,
                             "remotes": [{"remote": "origin", "sha": remote_sha, "relation": relation, "upstream": True}]},
                "started": started, "duration_ms": 412}

    reason0 = "remote main is 9f2c1d0; local a71b3f2 is not on any remote"
    r0 = append(a, "claim:" + CLAIM1, TEXT_SHA, "verdict", claim=claim(CLAIM1, "CONTRADICTED"),
                probe=probe(REMOTE, "behind", "2026-12-10T09:14:02Z"), verdict="CONTRADICTED", reason=reason0)
    err = {"erratum_id": "E-0001", "claim_id": CLAIM1, "receipt": r0, "status": "active", "locations": [],
           "text": f"Struck 2026-12-10: 'pushed to origin/main'. {reason0[0].upper() + reason0[1:]} (receipt {r0})."}
    append(a, "claim:" + CLAIM1, TEXT_SHA, "erratum", reason=reason0, erratum=err, action="create")
    cps = [checkpoint_record(ORIGIN, 2, mth([leaf_hash(e) for e in entries]), CONFIG_SHA, a)]
    append(a, "key:" + key_id(pub(b)), hexsha(pub(b)), "key_rotation", new_key=key_line(pub(b)))
    append(b, "claim:" + CLAIM2, TEXT_SHA, "verdict", claim=claim(CLAIM2, "VERIFIED"),
           probe=probe(LOCAL, "equal", "2026-12-10T09:20:41Z"), verdict="VERIFIED", reason="origin has a71b3f2")
    append(b, "claim:" + CLAIM1, TEXT_SHA, "erratum", reason="origin has a71b3f2",
           erratum={**err, "status": "withdrawn"}, action="withdraw")
    cps.append(checkpoint_record(ORIGIN, 5, mth([leaf_hash(e) for e in entries]), CONFIG_SHA, b))
    return a, b, entries, hashes, payloads, cps


def write_case(name, entries_bytes, cps_text):
    d = HERE / "ledger" / name / "log"
    d.mkdir(parents=True)
    (d / "origin").write_text(ORIGIN + "\n")
    (d / "entries.jsonl").write_bytes(entries_bytes)
    (d / "checkpoints.txt").write_bytes(cps_text.encode())
    return d.parent


def ledger_vectors():
    a, b, entries, hashes, payloads, cps = build_ledger()
    shutil.rmtree(HERE / "ledger", ignore_errors=True)
    (HERE / "ledger").mkdir()
    trusted = [key_line(pub(a))]
    (HERE / "ledger/trusted.pub").write_text(trusted[0] + "\n")
    body = b"".join(e + b"\n" for e in entries)
    cp_text = "".join(cps)
    flip = lambda s, i: s[:i] + ("A" if s[i] != "A" else "B") + s[i + 1:]
    e1 = entries[1].decode()
    cases = {
        "valid": (body, cp_text),
        "tampered-entry": (body.replace(entries[1], flip(e1, 40).encode()), cp_text),
        "dropped-entry": (b"".join(e + b"\n" for e in entries[:-1]), cp_text),
        "tampered-checkpoint": (body, cp_text.replace("config-sha256 " + CONFIG_SHA, "config-sha256 " + flip(CONFIG_SHA, 0).lower(), 1)),
    }
    expected = {"_source": "generated by gen.py and checked by its reference verifier; not compared with the Rust writer. "
                           "`ok` is normative; `failed_steps` is what gen.py reports (the contract fixes only pass/fail)",
                "trusted": trusted, "seeds_hex": {"a": SEED_A.hex(), "b": SEED_B.hex()},
                "key_ids": {"a": key_id(pub(a)), "b": key_id(pub(b))},
                "vkeys": {"a": vkey(ORIGIN, pub(a)), "b": vkey(ORIGIN, pub(b))},
                "receipt_hashes": hashes, "leaf_hashes": [leaf_hash(e).hex() for e in entries],
                "entry0_pae_prefix": pae(PT, payloads[0])[:40].decode(), "entry0_payload_len": len(payloads[0]),
                "cases": {}}
    for name, (eb, ct) in cases.items():
        res = verify(write_case(name, eb, ct), trusted)
        expected["cases"][name] = {k: res[k] for k in ("ok", "entries", "checkpoints", "unchecked_tail", "failed_steps")}
        assert res["ok"] == (name == "valid"), (name, res["failures"])
    # rotation semantics: with only key B trusted, entries 0-2 are untrusted
    assert 2 in verify(HERE / "ledger/valid", [key_line(pub(b))])["failed_steps"]
    (HERE / "ledger/expected.json").write_text(json.dumps(expected, indent=2) + "\n")
    print("ledger cases:", json.dumps(expected["cases"]))
    return entries, payloads


# ---------- schemas ----------
CONTRACT_EXAMPLE = r'''{"_type":"https://in-toto.io/Statement/v1",
 "subject":[{"name":"claim:01JF3M8Q2T…","digest":{"sha256":"<claim.text_sha256>"}}],
 "predicateType":"https://withsay.ai/receipt/v0.1",
 "predicate":{
  "kind":"verdict",
  "claim":{"id":"01JF3M8Q2T…","type":"git.push","text_sha256":"…","excerpt":"pushed to origin/main","hedged":false,
           "object":{"remote":"origin","ref":"refs/heads/main"},
           "source":{"harness":"claude-code","session":"…","turn":"…","agent_id":null,"transcript_sha256":"…"},
           "extracted_by":"rules@0.1.0","state":"CONTRADICTED"},
  "probe":{"kind":"git.ls_remote","version":"withsay 0.1.0",
           "inputs":{"remote":"origin","ref":"refs/heads/main"},
           "observed":{"local_sha":"a71b…","ref":"refs/heads/main","shallow":false,
                       "remotes":[{"remote":"origin","sha":"9f2c…","relation":"behind","upstream":true}]},
           "started":"2026-12-10T09:14:02Z","duration_ms":412},
  "verdict":"CONTRADICTED",
  "reason":"remote main is 9f2c1d0; local a71b3f2 is not on any remote",
  "key_id":"ed25519:3b1f…",
  "prev_receipt":"sha256:…",
  "ledger":{"origin":"withsay.local/<repo-id>","index":1287}}}'''
TSD_ERRATUM_EXAMPLE = r'''{"erratum_id": "E-0042", "claim_id": "01JF3M8Q2T…", "receipt": "sha256:…", "status": "active",
 "locations": [{"path": "~/.claude/projects/…/memory/MEMORY.md", "byte_range": [1204, 1251],
                "pre_sha256": "…", "post_sha256": "…"}],
 "text": "Struck 2026-12-10: 'pushed to origin/main'. The remote did not contain a71b… (receipt sha256:…)."}'''
H = "0" * 64
FILL = {"id": CLAIM1, "claim_id": CLAIM1, "name": "claim:" + CLAIM1, "sha256": H, "text_sha256": H,
        "transcript_sha256": H, "pre_sha256": H, "post_sha256": H, "session": "s", "turn": "t",
        "local_sha": LOCAL, "sha": REMOTE, "key_id": "ed25519:" + H, "prev_receipt": "sha256:" + H,
        "receipt": "sha256:" + H, "origin": ORIGIN}


def fill(x, key=None):
    """Replace elided placeholder strings ('…', '<…>') with well-formed values; free text is kept."""
    if isinstance(x, dict):
        return {k: fill(v, k) for k, v in x.items()}
    if isinstance(x, list):
        return [fill(v, key) for v in x]
    if isinstance(x, str) and ("…" in x or "<" in x) and key in FILL:
        return FILL[key]
    return x


def schema_checks(entries, payloads):
    try:
        import jsonschema
        import referencing
    except ImportError:
        print("jsonschema not installed: schemas NOT validated")
        return
    schemas = {n: json.loads((SPEC / f"schemas/{n}.schema.json").read_text()) for n in ("statement", "erratum", "envelope")}
    for s in schemas.values():
        jsonschema.Draft202012Validator.check_schema(s)
    reg = referencing.Registry().with_resources(
        [(s["$id"], referencing.Resource.from_contents(s)) for s in schemas.values()])
    V = {n: jsonschema.Draft202012Validator(s, registry=reg) for n, s in schemas.items()}
    for line, payload in zip(entries, payloads):
        V["envelope"].validate(json.loads(line))
        st = json.loads(payload)
        V["statement"].validate(st)
        if "erratum" in st["predicate"]:
            V["erratum"].validate(st["predicate"]["erratum"])
    print(f"schemas: {len(entries)} golden envelopes/statements valid")

    def report(label, validator, doc):
        errs = sorted(validator.iter_errors(doc), key=lambda e: list(e.absolute_path))
        print(f"schemas: {label}: {len(errs)} error(s)")
        for e in errs:
            print(f"    at /{'/'.join(map(str, e.absolute_path))}: {e.message[:90]}")

    for label, schema, text in [("contract 3.2 Statement example", "statement", CONTRACT_EXAMPLE),
                                ("TSD erratum example", "erratum", TSD_ERRATUM_EXAMPLE)]:
        doc = json.loads(text)
        report(label + " (verbatim)", V[schema], doc)
        report(label + " (placeholders filled)", V[schema], fill(doc))


def main():
    v = contract_vectors()
    v["merkle_proofs"] = proof_vectors()
    entries, payloads = ledger_vectors()
    (HERE / "vectors.json").write_text(json.dumps(v, indent=2, ensure_ascii=False) + "\n")
    print("\n".join(REPORT))
    schema_checks(entries, payloads)
    if MISMATCHES:
        print(f"{len(MISMATCHES)} contract vector(s) NOT reproduced and NOT written")
        sys.exit(1)


if __name__ == "__main__":
    main()
