//! The evidence bundle and `withsay lineage --check-bundle` (design `docs/design/lineage.md` §7.3).
//! Writing needs the log and `checkpoints.txt` as read once by the command. Checking is offline and
//! reads only the bundle directory: steps 1 to 3 call nothing of the lineage crates; step 4 calls `build`.

use crate::cmd::{Ctx, Out, usage};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use withsay_core::{Statement, exit, now_rfc3339};
use withsay_ledger::{
    Checkpoint, Hash, PAYLOAD_TYPE, PublicKey, inclusion_proof, leaf_hash, note_key_id, pae,
    receipt_hash, verify_inclusion, vkey,
};
use withsay_lineage as wl;

/// What `--check-bundle` takes from the bundle without checking it (§7.3), printed every time.
const CARRIED: &str = "input.entries, input.log_sha256, input.checkpoints_sha256, input.local_sha256, all of ledger, every evidence[].chain, nodes[].seq and nodes[].row, aggregate and boundary nodes, folded, the count of other versions of a source name";
const REDACTED_LINE: &str =
    "redacted bundle: receipts not present; signatures, citations and rebuild not checked";

pub(crate) struct In<'a> {
    /// The `.withsay` directory.
    pub dir: &'a Path,
    pub entries: &'a [wl::Entry],
    pub doc: &'a wl::Doc,
    pub local: Option<&'a wl::Local>,
    /// The trusted keys after rotations, as verification returned them.
    pub keys: &'a [PublicKey],
    pub redacted: bool,
}

// ---------------------------------------------------------------- small codecs (no new dependency)

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Lower-case hex only (spec section 2); `from_str_radix` alone would also take upper case and a leading `+`.
fn unhex(s: &str) -> Option<Vec<u8>> {
    let lower = s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    (s.len().is_multiple_of(2) && lower).then_some(())?;
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

fn hash32(s: &str) -> Option<Hash> {
    unhex(s)?.try_into().ok()
}

/// Parses JSON text and refuses an object that repeats a key: `serde_json::Value` keeps the last value and says
/// nothing, so a reader that keeps the first would see a different bundle (found by tests/mutation_bundle.rs).
fn strict_json(text: &str) -> Result<Value, String> {
    use serde::Deserialize;
    use serde::de::{Deserializer, Error, MapAccess, SeqAccess, Visitor};
    struct Strict;
    struct Walk;
    impl<'de> Deserialize<'de> for Strict {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Strict, D::Error> {
            d.deserialize_any(Walk)
        }
    }
    impl<'de> Visitor<'de> for Walk {
        type Value = Strict;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("JSON")
        }
        fn visit_bool<E>(self, _: bool) -> Result<Strict, E> {
            Ok(Strict)
        }
        fn visit_i64<E>(self, _: i64) -> Result<Strict, E> {
            Ok(Strict)
        }
        fn visit_u64<E>(self, _: u64) -> Result<Strict, E> {
            Ok(Strict)
        }
        fn visit_f64<E>(self, _: f64) -> Result<Strict, E> {
            Ok(Strict)
        }
        fn visit_str<E>(self, _: &str) -> Result<Strict, E> {
            Ok(Strict)
        }
        fn visit_unit<E>(self) -> Result<Strict, E> {
            Ok(Strict)
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Strict, A::Error> {
            while a.next_element::<Strict>()?.is_some() {}
            Ok(Strict)
        }
        fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Strict, A::Error> {
            let mut seen = HashSet::new();
            while let Some(k) = a.next_key::<String>()? {
                if !seen.insert(k.clone()) {
                    return Err(A::Error::custom(format!("the key {k:?} occurs twice")));
                }
                a.next_value::<Strict>()?;
            }
            Ok(Strict)
        }
    }
    let mut de = serde_json::Deserializer::from_str(text);
    Strict::deserialize(&mut de)
        .and_then(|_| de.end())
        .map_err(|e| e.to_string())?;
    serde_json::from_str(text).map_err(|e| e.to_string())
}

/// Standard base64, padding optional.
pub(crate) fn b64(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0u32);
    for c in s.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn strip_nl(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\n").unwrap_or(line)
}

/// `name+<8 hex>+<base64(0x01 ‖ key)>`; the 8 hex digits must be the note key id of `name` and the key.
fn parse_vkey(s: &str) -> Option<(&str, PublicKey)> {
    let mut parts = s.splitn(3, '+');
    let (name, id, b64key) = (parts.next()?, parts.next()?, parts.next()?);
    let raw = b64(b64key)?;
    let [1, key @ ..] = raw.as_slice() else {
        return None;
    };
    let key = PublicKey(key.try_into().ok()?);
    (hex(&note_key_id(name, &key)) == id).then_some((name, key))
}

// ---------------------------------------------------------------- writing

/// The newest checkpoint record that does not cover more entries than were read, as its raw text.
fn newest_checkpoint(text: &str, entries: u64) -> Result<Option<(String, Checkpoint)>, String> {
    let parsed = Checkpoint::parse_all(text).map_err(|e| format!("log/checkpoints.txt: {e}"))?;
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    Ok(parsed
        .into_iter()
        .zip(lines.chunks(7))
        .rev()
        .find(|((c, _, _), _)| c.size <= entries)
        .map(|((c, _, _), rec)| (rec.concat(), c)))
}

/// `proofs.json` for the receipts at the positions in `cited` (positions are ledger indexes).
fn proofs(
    entries: &[wl::Entry],
    cited: &BTreeSet<usize>,
    cp_text: &str,
    origin: &str,
    keys: &[PublicKey],
) -> Result<Value, String> {
    // Unreadable checkpoints leave every receipt unanchored; the command's exit 4 reports the damage.
    let cp = newest_checkpoint(cp_text, entries.len() as u64).unwrap_or(None);
    let leaves: Vec<Hash> = entries
        .iter()
        .map(|e| leaf_hash(strip_nl(&e.line)))
        .collect();
    let (mut items, mut unanchored) = (Vec::new(), Vec::new());
    for &p in cited {
        match &cp {
            Some((_, c)) if (p as u64) < c.size => {
                let proof: Vec<String> = inclusion_proof(&leaves[..c.size as usize], p)
                    .iter()
                    .map(|h| hex(h))
                    .collect();
                items.push(json!({"index": p, "leaf": hex(&leaves[p]), "proof": proof}));
            }
            _ => unanchored.push(p),
        }
    }
    Ok(json!({
        "origin": origin,
        "checkpoint": cp.as_ref().map(|c| c.0.clone()),
        "size": cp.as_ref().map(|c| c.1.size),
        "root": cp.as_ref().map(|c| hex(&c.1.root)),
        "keys": keys.iter().map(|k| vkey(origin, k)).collect::<Vec<_>>(),
        "items": items,
        "unanchored": unanchored,
    }))
}

fn readme(redacted: bool) -> String {
    let mut s = format!("withsay lineage: evidence bundle\n\n{}\n\n", wl::HEADER);
    s += "lineage.json    the document (schema withsay-lineage/1).\n";
    s += "lineage.html    the same document as one offline page. It is an unsigned rendering.\n";
    if redacted {
        s += "                This bundle is redacted: it holds no receipts.jsonl and no local.json.\n";
    } else {
        s += "receipts.jsonl  the exact log line of every signed evidence item, in index order.\n";
    }
    s += "proofs.json     the newest checkpoint (a signed note), the trusted keys, and an inclusion proof\n";
    s += "                for each receipt the checkpoint covers; receipts after it are listed as unanchored.\n";
    s += "                The ledger index of each receipt and the ledger origin are in this file.\n";
    if !redacted {
        s += "local.json      the unsigned index rows the document used. They are not part of any receipt.\n";
    }
    s += "\nCheck it, offline:\n  withsay lineage --check-bundle <this directory> [--key <trusted public key>]\n";
    s += "Without --key the keys listed in proofs.json are used; that does not show they are the ledger's own.\n";
    s += &format!("The check carries, and does not re-check: {CARRIED}.\n");
    s
}

fn put(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    std::fs::write(dir.join(name), bytes).map_err(|e| format!("{}: {e}", dir.join(name).display()))
}

/// Writes the bundle into `out`, which must not exist. Built in a sibling directory, then renamed.
pub(crate) fn write(out: &Path, i: &In) -> Result<(), String> {
    let log = i.dir.join("log");
    let origin = std::fs::read_to_string(log.join("origin"))
        .map_err(|e| format!("log/origin: {e}"))?
        .trim()
        .to_string();
    let cp_text = std::fs::read_to_string(log.join("checkpoints.txt")).unwrap_or_default();
    let by_hash: HashMap<&str, usize> = i
        .entries
        .iter()
        .enumerate()
        .map(|(p, e)| (e.hash.as_str(), p))
        .collect();
    let mut cited = BTreeSet::new();
    for ev in &i.doc.evidence {
        if let Some(h) = &ev.receipt {
            let p = by_hash.get(h.as_str()).ok_or_else(|| {
                format!(
                    "evidence {} names a receipt the log read does not hold",
                    ev.n
                )
            })?;
            cited.insert(*p);
        }
    }
    let p = proofs(i.entries, &cited, &cp_text, &origin, i.keys)?;
    let name = out
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = out.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::create_dir(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let res = (|| -> Result<(), String> {
        put(&tmp, "lineage.json", wl::to_json(i.doc).as_bytes())?;
        put(
            &tmp,
            "lineage.html",
            withsay_lineage_view::to_html(i.doc).as_bytes(),
        )?;
        put(&tmp, "proofs.json", p.to_string().as_bytes())?;
        if !i.redacted {
            let mut lines = Vec::new();
            for &p in &cited {
                lines.extend_from_slice(strip_nl(&i.entries[p].line));
                lines.push(b'\n');
            }
            put(&tmp, "receipts.jsonl", &lines)?;
            if let Some(l) = i.local {
                let strikes: Vec<Value> = l
                    .strikes
                    .iter()
                    .map(|(e, o, s)| json!({"erratum_id": e, "occurrence_id": o, "state": s}))
                    .collect();
                let local =
                    json!({"unsigned": true, "occurrences": l.occurrences, "strikes": strikes});
                put(&tmp, "local.json", local.to_string().as_bytes())?;
            }
        }
        put(&tmp, "README.txt", readme(i.redacted).as_bytes())?;
        std::fs::rename(&tmp, out).map_err(|e| format!("{}: {e}", out.display()))
    })();
    if res.is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    res
}

// ---------------------------------------------------------------- checking

struct Receipt {
    index: u64,
    bytes: Vec<u8>,
    hash: String,
    st: Statement,
}

/// Step 1: one envelope per line, signed by a trusted key.
fn signatures(text: &str, trusted: &[PublicKey], origin: &str) -> Result<Vec<Receipt>, String> {
    // `str::lines` drops a CR before an LF, which would make a CRLF file read as the LF one.
    if text.contains('\r') {
        return Err("receipts.jsonl holds a carriage return".into());
    }
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let at = |m: &str| format!("receipt on line {}: {m}", n + 1);
        let v = strict_json(line).map_err(|_| at("not a DSSE envelope"))?;
        if v["payloadType"].as_str() != Some(PAYLOAD_TYPE) {
            return Err(at("wrong payloadType"));
        }
        let [sig] = v["signatures"].as_array().map_or(&[][..], |a| &a[..]) else {
            return Err(at("expected exactly one signature"));
        };
        let keyid = sig["keyid"].as_str().unwrap_or_default();
        let key = trusted
            .iter()
            .find(|k| k.key_id() == keyid)
            .ok_or_else(|| at(&format!("key {keyid} is not trusted")))?;
        let payload = v["payload"]
            .as_str()
            .and_then(b64)
            .ok_or_else(|| at("payload is not base64"))?;
        let sig_bytes: [u8; 64] = sig["sig"]
            .as_str()
            .and_then(b64)
            .and_then(|s| s.try_into().ok())
            .ok_or_else(|| at("signature is not 64 bytes of base64"))?;
        if !key.verify(&pae(PAYLOAD_TYPE, &payload), &sig_bytes) {
            return Err(at("signature does not verify"));
        }
        if std::str::from_utf8(&payload).is_err() {
            return Err(at("payload is not UTF-8"));
        }
        let st: Statement = serde_json::from_slice(&payload)
            .map_err(|e| at(&format!("payload is not a receipt: {e}")))?;
        if st.predicate.key_id != keyid {
            return Err(at("predicate.key_id differs from the signing key"));
        }
        if !origin.is_empty() && st.predicate.ledger.origin != origin {
            return Err(at("ledger.origin differs from proofs.json"));
        }
        let bytes = line.as_bytes().to_vec();
        out.push(Receipt {
            index: st.predicate.ledger.index,
            hash: receipt_hash(&bytes),
            bytes,
            st,
        });
    }
    Ok(out)
}

/// The index a receipts.jsonl line claims, read from its payload without checking the signature.
fn claimed_index(line: &str) -> Option<u64> {
    let v: Value = serde_json::from_str(line).ok()?;
    let payload: Value = serde_json::from_slice(&b64(v["payload"].as_str()?)?).ok()?;
    payload["predicate"]["ledger"]["index"].as_u64()
}

/// Step 2: the checkpoint's signature, and each listed leaf against its root. With the lines of
/// receipts.jsonl (spec section 9: the leaves are the hashes of those lines, whether or not step 1
/// accepted them), each leaf is recomputed from its line and every receipt must be proved or listed
/// as unanchored.
fn inclusion(p: &Value, lines: Option<&[&str]>, trusted: &[PublicKey]) -> Result<String, String> {
    // A value of the wrong shape is refused, not read as empty (found by tests/mutation_bundle.rs).
    if !p.is_object() {
        return Err("proofs.json is not a JSON object".into());
    }
    if p["origin"].as_str().is_none_or(str::is_empty) {
        return Err("proofs.json has no origin".into());
    }
    let unanchored: Vec<u64> = match &p["unanchored"] {
        Value::Array(a) => a
            .iter()
            .map(|x| {
                x.as_u64()
                    .ok_or("unanchored holds a value that is not an index")
            })
            .collect::<Result<_, _>>()?,
        _ => return Err("unanchored is not a list".into()),
    };
    let Value::Array(items) = &p["items"] else {
        return Err("items is not a list".into());
    };
    // (line number, index, line). A line with an unreadable payload takes the index at its position among
    // the cited indexes, since receipts.jsonl is in index order.
    let mut order: Vec<u64> = items
        .iter()
        .filter_map(|it| it["index"].as_u64())
        .chain(unanchored.iter().copied())
        .collect();
    order.sort_unstable();
    let ents: Option<Vec<(usize, u64, &str)>> = lines.map(|ls| {
        ls.iter()
            .enumerate()
            .filter_map(|(i, l)| {
                claimed_index(l)
                    .or_else(|| order.get(i).copied())
                    .map(|x| (i + 1, x, *l))
            })
            .collect()
    });
    // Every line must take an index, and no two lines may take the same one: a second line for an index is
    // hashed against no proof. (A line whose index nothing cites is refused by the loop at the end.)
    if let (Some(ls), Some(es)) = (lines, ents.as_ref()) {
        if es.len() != ls.len() {
            return Err("receipts.jsonl has a line with no index to place it at".into());
        }
        let mut seen = HashSet::new();
        for &(n, x, _) in es {
            if !seen.insert(x) {
                return Err(format!("receipt on line {n}: a second line claims #{x}"));
            }
        }
        // receipts.jsonl is in index order.
        if let Some(w) = es.windows(2).find(|w| w[1].1 < w[0].1) {
            return Err(format!("receipt on line {}: out of index order", w[1].0));
        }
    }
    let Some(text) = p["checkpoint"].as_str() else {
        if !items.is_empty() {
            return Err("proofs are listed but no checkpoint is present".into());
        }
        // Without a checkpoint nothing is anchored: every receipt must say so, and a redacted bundle
        // (no receipts) has nothing left to check.
        return match &ents {
            None => Err("no checkpoint and no receipts in the bundle: nothing to check".into()),
            Some(es) => match es.iter().find(|e| !unanchored.contains(&e.1)) {
                Some(&(n, x, _)) => Err(format!(
                    "receipt on line {n}: #{x} is not anchored and not listed as unanchored"
                )),
                None => Ok(format!(
                    "no checkpoint in the bundle; {} receipts not anchored",
                    unanchored.len()
                )),
            },
        };
    };
    let cps = Checkpoint::parse_all(text).map_err(|e| format!("checkpoint: {e}"))?;
    let [(cp, kid, sig)] = cps.as_slice() else {
        return Err("checkpoint: expected one signed note".into());
    };
    if p["origin"].as_str() != Some(cp.origin.as_str()) {
        return Err("checkpoint origin differs from proofs.json".into());
    }
    if !trusted
        .iter()
        .any(|k| note_key_id(&cp.origin, k) == *kid && k.verify(cp.note_text().as_bytes(), sig))
    {
        return Err("checkpoint signature does not verify under a trusted key".into());
    }
    if p["size"].as_u64() != Some(cp.size) || p["root"].as_str() != Some(hex(&cp.root).as_str()) {
        return Err("size or root in proofs.json differs from the signed checkpoint".into());
    }
    let mut proved = HashSet::new();
    for it in items {
        let index = it["index"].as_u64().ok_or("an item has no index")?;
        let given = it["leaf"]
            .as_str()
            .and_then(hash32)
            .ok_or("an item has no leaf")?;
        let leaf = match ents.as_ref().map(|e| e.iter().find(|e| e.1 == index)) {
            Some(Some(&(n, _, l))) if leaf_hash(l.as_bytes()) != given => {
                return Err(format!(
                    "receipt on line {n}: leaf hash of the line differs from the proof's leaf"
                ));
            }
            Some(Some(_)) => given,
            Some(None) => {
                return Err(format!("a proof for #{index} has no receipt in the bundle"));
            }
            None => given,
        };
        let path: Vec<Hash> = it["proof"]
            .as_array()
            .map_or(&[][..], |a| &a[..])
            .iter()
            .map(|h| {
                h.as_str()
                    .and_then(hash32)
                    .ok_or("a proof hash is not 32 bytes of hex")
            })
            .collect::<Result<_, _>>()?;
        if !verify_inclusion(&leaf, index, cp.size, &path, &cp.root) {
            return Err(format!(
                "the proof for #{index} does not reach the checkpoint root"
            ));
        }
        proved.insert(index);
    }
    if let Some(es) = &ents {
        for &(_, index, _) in es {
            let covered = index < cp.size;
            if covered && !proved.contains(&index) {
                return Err(format!("no proof for receipt #{index}"));
            }
            if !covered && !unanchored.contains(&index) {
                return Err(format!(
                    "receipt #{index} is after the checkpoint and not listed as unanchored"
                ));
            }
        }
    }
    Ok(format!(
        "{} receipts included in the checkpoint of size {}; {} after it, not anchored; checkpoint signature ok",
        proved.len(),
        cp.size,
        unanchored.len()
    ))
}

/// A finer evidence kind than the receipt's own can only be checked by hash and index.
fn kind_matches(ev_kind: &str, st: &Statement) -> bool {
    let own = serde_json::to_value(st.predicate.kind)
        .ok()
        .and_then(|v| v.as_str().map(String::from))
        .unwrap_or_default();
    !matches!(ev_kind, "verdict" | "erratum" | "key_rotation") || ev_kind == own
}

/// Step 3: every signed evidence item of the document is a receipt of the bundle.
fn citations(doc: &wl::Doc, receipts: &[Receipt]) -> Result<String, String> {
    let by_hash: HashMap<&str, &Receipt> = receipts.iter().map(|r| (r.hash.as_str(), r)).collect();
    let mut n = 0;
    for ev in &doc.evidence {
        let Some(h) = &ev.receipt else { continue };
        let r = by_hash.get(h.as_str()).ok_or_else(|| {
            format!(
                "evidence {} cites {h}, which receipts.jsonl does not hold",
                ev.n
            )
        })?;
        if ev.index != Some(r.index) {
            return Err(format!(
                "evidence {}: index {:?} is #{} in the receipt",
                ev.n, ev.index, r.index
            ));
        }
        if !kind_matches(&ev.kind, &r.st) {
            return Err(format!(
                "evidence {}: kind {} differs from the receipt's",
                ev.n, ev.kind
            ));
        }
        n += 1;
    }
    Ok(format!(
        "{n} evidence items found in receipts.jsonl with the same hash and index (kind: against the receipt for verdict, erratum and key_rotation; against the rebuild in step 4)"
    ))
}

/// The part of a document step 4 compares (§7.3): everything but aggregate and boundary nodes and their folds edges,
/// and the count of other versions of a source name (it reads receipts a bundle does not hold).
fn projection(d: &wl::Doc) -> Value {
    let skip: HashSet<&str> = d
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, wl::NodeKind::Aggregate | wl::NodeKind::Boundary))
        .map(|n| n.id.as_str())
        .collect();
    let mut nodes: Vec<Value> = d
        .nodes
        .iter()
        .filter(|n| !skip.contains(n.id.as_str()))
        .map(|n| {
            let receipts: Vec<Option<&str>> = n
                .evidence
                .iter()
                .map(|k| {
                    d.evidence
                        .iter()
                        .find(|e| e.n == *k)
                        .and_then(|e| e.receipt.as_deref())
                })
                .collect();
            json!({"id": n.id, "kind": n.kind, "stage": n.stage, "standing": n.standing,
                   "label": n.label, "tags": n.tags, "evidence": receipts,
                   "fields": n.fields.iter().filter(|(k, _)| k != wl::OTHER_VERSIONS_FIELD).collect::<Vec<_>>()})
        })
        .collect();
    nodes.sort_by_key(|v| v["id"].as_str().unwrap_or_default().to_string());
    let mut edges: Vec<Value> = d
        .edges
        .iter()
        .filter(|e| {
            e.kind != wl::EdgeKind::Folds && !skip.contains(e.from.as_str()) && !skip.contains(e.to.as_str())
        })
        .map(|e| json!({"kind": e.kind, "from": e.from, "to": e.to, "basis": e.basis, "class": e.class}))
        .collect();
    edges.sort_by_key(Value::to_string);
    json!({"subject": d.subject, "status": d.status, "statement": d.statement, "story": d.story,
           "nodes": nodes, "edges": edges})
}

/// The verification state the document carried, handed back to `build` so the rebuild sees it.
/// (The position of the last checkpoint cannot be recomputed from a subset of receipts.)
fn carried_verification(doc: &wl::Doc) -> wl::Verified {
    let l = &doc.ledger;
    // The state is read from the evidence chains the document carries, so `ledger.verify` (carried,
    // not re-checked) cannot make the rebuild differ; the chains are what the nodes were drawn from.
    let chains: Vec<wl::Chain> = doc
        .evidence
        .iter()
        .map(|e| e.chain)
        .filter(|c| *c != wl::Chain::Unsigned)
        .collect();
    let state = if chains.contains(&wl::Chain::Failed) {
        wl::VerifyState::Failed
    } else if !chains.is_empty() && chains.iter().all(|c| *c == wl::Chain::NotRun) {
        wl::VerifyState::NotRun
    } else {
        wl::VerifyState::Ok
    };
    wl::Verified {
        state,
        failures: l
            .failures
            .iter()
            .map(|f| withsay_ledger::VerifyFailure {
                step: f.step,
                at: f.at.clone(),
                message: f.message.clone(),
            })
            .collect(),
        checkpoints: l.checkpoints,
        unchecked_tail: l.unchecked_tail,
        first_failed_index: doc
            .evidence
            .iter()
            .filter(|e| e.chain == wl::Chain::Failed)
            .filter_map(|e| e.index)
            .min(),
        rekor: l.anchor.rekor,
        git_remote: l.anchor.git_remote == wl::GitRemote::NotChecked,
    }
}

/// The repository roots the document may have been drawn relative to, recovered from the bundle alone (it holds no
/// root): for an absolute path in a receipt or a row that the document does not print as it is, the shortest
/// directory above it that leaves a remainder the document does print.
fn root_candidates(doc: &wl::Doc, receipts: &[Receipt], local: Option<&Value>) -> Vec<PathBuf> {
    let text = wl::to_json(doc);
    let mut paths: BTreeSet<&str> = receipts
        .iter()
        .filter_map(|r| r.st.predicate.erratum.as_ref())
        .flat_map(|e| e.locations.iter().map(|l| l.path.as_str()))
        .collect();
    let rows = local.and_then(|l| l["occurrences"].as_array());
    paths.extend(
        rows.into_iter()
            .flatten()
            .filter_map(|o| o["locator"].as_str()),
    );
    let roots: BTreeSet<&str> = paths
        .into_iter()
        .filter(|p| p.starts_with('/') && !text.contains(p))
        .filter_map(|p| {
            let (i, _) = p
                .match_indices('/')
                .find(|(i, _)| *i > 0 && text.contains(&p[i + 1..]))?;
            Some(&p[..i])
        })
        .collect();
    roots.into_iter().map(PathBuf::from).collect()
}

/// Step 4: build again from the bundle's receipts and rows, compare on the projection. A wrong root only fails.
fn rebuild(doc: &wl::Doc, receipts: &[Receipt], local: Option<&Value>) -> Result<String, String> {
    let mut roots: Vec<Option<PathBuf>> = root_candidates(doc, receipts, local)
        .into_iter()
        .map(Some)
        .collect();
    if roots.is_empty() {
        roots.push(None);
    }
    let mut first = None;
    for r in roots {
        match rebuild_at(doc, receipts, local, r) {
            Ok(done) => return Ok(done),
            Err(e) => first = first.or(Some(e)),
        }
    }
    Err(first.unwrap_or_default())
}

fn rebuild_at(
    doc: &wl::Doc,
    receipts: &[Receipt],
    local: Option<&Value>,
    repo_root: Option<PathBuf>,
) -> Result<String, String> {
    let mut sorted: Vec<&Receipt> = receipts.iter().collect();
    sorted.sort_by_key(|r| r.index);
    let entries: Vec<wl::Entry> = sorted
        .iter()
        .map(|r| wl::Entry {
            index: r.index,
            hash: r.hash.clone(),
            line: r.bytes.clone(),
            statement: Some(r.st.clone()),
        })
        .collect();
    let local = if doc.input.signed_only {
        None
    } else {
        let v = local.ok_or("local.json is missing")?;
        let occurrences = serde_json::from_value(v["occurrences"].clone())
            .map_err(|e| format!("local.json occurrences: {e}"))?;
        let strikes = v["strikes"]
            .as_array()
            .map_or(&[][..], |a| &a[..])
            .iter()
            .map(|s| {
                Ok((
                    s["erratum_id"]
                        .as_str()
                        .ok_or("a strike row has no erratum_id")?
                        .to_string(),
                    s["occurrence_id"]
                        .as_i64()
                        .ok_or("a strike row has no occurrence_id")?,
                    serde_json::from_value(s["state"].clone())
                        .map_err(|e| format!("strike state: {e}"))?,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        Some(wl::Local {
            occurrences,
            strikes,
        })
    };
    let o = wl::Options {
        since: doc.input.since.clone(),
        session: None,
        redact: None,
        max_nodes: doc.input.max_nodes,
        bundle: true,
        repo_root,
        generator: doc.generator.clone(),
    };
    let rebuilt = wl::build(
        &entries,
        local.as_ref(),
        &carried_verification(doc),
        &doc.subject,
        &o,
    )
    .map_err(|e| format!("the rebuild failed: {e}"))?;
    let (a, b) = (projection(doc), projection(&rebuilt));
    if a != b {
        for k in ["subject", "status", "statement", "story"] {
            if a[k] != b[k] {
                return Err(format!("{k} differs from the rebuild"));
            }
        }
        for k in ["nodes", "edges"] {
            let (x, y) = (a[k].as_array().unwrap(), b[k].as_array().unwrap());
            if let Some(i) = (0..x.len().max(y.len())).find(|&i| x.get(i) != y.get(i)) {
                let id = |v: Option<&Value>| {
                    v.map_or("(none)".to_string(), |v| {
                        v["id"].as_str().unwrap_or(&v.to_string()).to_string()
                    })
                };
                return Err(format!(
                    "{k} differ from the rebuild at {} / {}",
                    id(x.get(i)),
                    id(y.get(i))
                ));
            }
        }
    }
    // Each evidence kind equals the rebuild's, by receipt hash.
    let kinds = |d: &wl::Doc| -> std::collections::BTreeMap<String, String> {
        d.evidence
            .iter()
            .filter_map(|e| Some((e.receipt.clone()?, e.kind.clone())))
            .collect()
    };
    let theirs = kinds(&rebuilt);
    for (h, k) in kinds(doc) {
        if theirs.get(&h).is_some_and(|t| *t != k) {
            return Err(format!("the evidence kind of {h} differs from the rebuild"));
        }
    }
    Ok(format!(
        "{} nodes and {} edges equal the rebuild (receipts and rows of the bundle only)",
        a["nodes"].as_array().map_or(0, Vec::len),
        a["edges"].as_array().map_or(0, Vec::len)
    ))
}

struct Step {
    n: u8,
    name: &'static str,
    /// `ok`, `failed` or `skipped`.
    status: &'static str,
    detail: String,
}

pub(crate) fn check(ctx: &Ctx, shown: &Path, key_args: &[String], require_key: bool) -> Out {
    if require_key && key_args.is_empty() {
        return Err(usage(
            "--require-key needs at least one --key; the bundle's own keys are not a trust root",
        ));
    }
    let dir = ctx.cwd.join(shown);
    let dir = dir.as_path();
    if !dir.is_dir() {
        return Err(usage(format!("{} is not a directory", dir.display())));
    }
    let read = |n: &str| std::fs::read_to_string(dir.join(n)).map_err(|e| format!("{n}: {e}"));
    let proofs_v: Result<Value, String> =
        read("proofs.json").and_then(|t| strict_json(&t).map_err(|e| format!("proofs.json: {e}")));
    let doc: Result<wl::Doc, String> = read("lineage.json").and_then(|t| {
        let d: wl::Doc = serde_json::from_str(&t).map_err(|e| format!("lineage.json: {e}"))?;
        (d.schema == wl::SCHEMA)
            .then_some(d)
            .ok_or_else(|| "lineage.json: unknown schema".to_string())
    });
    let redacted = doc.as_ref().is_ok_and(|d| d.input.redacted);

    // Trusted keys: the caller's, else the bundle's own (and the output says so).
    let from_bundle = key_args.is_empty();
    let mut trusted = Vec::new();
    for k in key_args {
        let key = PublicKey::parse_line(k.trim()).or_else(|_| PublicKey::load(Path::new(k)));
        trusted.push(key.map_err(|e| usage(format!("cannot read key {k}: {e}")))?);
    }
    if from_bundle && let Ok(p) = &proofs_v {
        let origin = p["origin"].as_str().unwrap_or_default();
        trusted = p["keys"]
            .as_array()
            .map_or(&[][..], |a| &a[..])
            .iter()
            .filter_map(|k| k.as_str().and_then(parse_vkey))
            .filter(|(name, _)| *name == origin)
            .map(|(_, key)| key)
            .collect();
    }

    let mut steps: Vec<Step> = Vec::new();
    let mut step = |n: u8, name: &'static str, r: Result<String, String>| {
        let (status, detail) = match r {
            Ok(m) => ("ok", m),
            Err(m) => ("failed", m),
        };
        steps.push(Step {
            n,
            name,
            status,
            detail,
        });
    };
    let skip = |n: u8, name: &'static str, why: &str| Step {
        n,
        name,
        status: "skipped",
        detail: why.to_string(),
    };

    let origin = proofs_v
        .as_ref()
        .ok()
        .and_then(|p| p["origin"].as_str())
        .unwrap_or_default()
        .to_string();
    let receipts: Option<Result<Vec<Receipt>, String>> = if redacted {
        None
    } else {
        Some(read("receipts.jsonl").and_then(|t| signatures(&t, &trusted, &origin)))
    };
    let mut skipped = Vec::new();
    match &receipts {
        Some(Ok(r)) => step(
            1,
            "signatures",
            Ok(format!("{} receipts signed by a trusted key", r.len())),
        ),
        Some(Err(e)) => step(1, "signatures", Err(e.clone())),
        None => skipped.push(skip(
            1,
            "signatures",
            "receipts are not in a redacted bundle",
        )),
    }
    let rs: Option<&[Receipt]> = match &receipts {
        Some(Ok(r)) => Some(r),
        _ => None,
    };
    // Step 2 hashes the lines as they are, including lines step 1 did not accept.
    let text = if redacted {
        None
    } else {
        read("receipts.jsonl").ok()
    };
    let lines: Option<Vec<&str>> = text
        .as_deref()
        .map(|t| t.lines().filter(|l| !l.is_empty()).collect());
    let step2 = match &proofs_v {
        Err(e) => Err(e.clone()),
        Ok(p) => inclusion(p, lines.as_deref(), &trusted),
    };
    step(2, "inclusion", step2);
    if let Some(rs) = rs {
        match &doc {
            Ok(d) => step(3, "citations", citations(d, rs)),
            Err(e) => step(3, "citations", Err(e.clone())),
        }
        match &doc {
            Ok(d) => {
                let local: Option<Value> = read("local.json")
                    .ok()
                    .and_then(|t| serde_json::from_str(&t).ok());
                step(4, "rebuild", rebuild(d, rs, local.as_ref()));
            }
            Err(e) => step(4, "rebuild", Err(e.clone())),
        }
    } else if !redacted {
        let why = "receipts did not check";
        step(3, "citations", Err(why.into()));
        step(4, "rebuild", Err(why.into()));
    } else {
        let why = "receipts are not in a redacted bundle";
        skipped.push(skip(3, "citations", why));
        skipped.push(skip(4, "rebuild", why));
    }
    steps.extend(skipped);
    steps.sort_by_key(|s| s.n);
    let failed = steps.iter().filter(|s| s.status == "failed").count();

    let p = proofs_v.as_ref().ok();
    let key_ids: Vec<String> = trusted.iter().map(PublicKey::key_id).collect();
    let tail: Vec<u64> = p
        .and_then(|p| p["unanchored"].as_array())
        .map(|a| a.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default();
    let cp = p.and_then(|p| {
        Some(json!({"origin": p["origin"].as_str()?, "size": p["size"].as_u64()?, "root": p["root"].as_str()?}))
    });
    let result = match (failed, from_bundle) {
        (0, false) => "holds",
        (0, true) => "signer_unconfirmed",
        _ => "failed",
    };
    let code = if failed == 0 {
        exit::OK
    } else {
        exit::VERIFY_FAILED
    };

    if ctx.g.json {
        let out = json!({
            "bundle": shown.display().to_string(), "verified_at": now_rfc3339(),
            "trust": {"source": if from_bundle { "bundle" } else { "caller" }, "independent": !from_bundle, "key_ids": key_ids},
            "checkpoint": cp,
            "steps": steps.iter().map(|s| json!({"n": s.n, "name": s.name, "status": s.status, "detail": s.detail})).collect::<Vec<_>>(),
            "uncovered_tail": tail, "carried": CARRIED, "result": result,
        });
        println!("{out}");
        return Ok(code);
    }
    if from_bundle {
        ctx.say("keys taken from the bundle: not independently trusted");
    }
    ctx.say(&format!(
        "trusted keys ({}): {}",
        if from_bundle {
            "from the bundle"
        } else {
            "from the caller"
        },
        if key_ids.is_empty() {
            "none".to_string()
        } else {
            key_ids.join(", ")
        }
    ));
    if redacted {
        ctx.say(REDACTED_LINE);
    }
    for s in &steps {
        match s.status {
            "ok" => ctx.say(&format!("step {} {}: ok, {}", s.n, s.name, s.detail)),
            "failed" => ctx.say(&format!("step {} {}: FAILED, {}", s.n, s.name, s.detail)),
            _ => ctx.say(&format!("step {} {}: skipped, {}", s.n, s.name, s.detail)),
        }
    }
    ctx.say(&match &cp {
        Some(c) => format!(
            "checkpoint named by the bundle: origin {}, size {}, root {}",
            c["origin"].as_str().unwrap_or_default(),
            c["size"],
            c["root"].as_str().unwrap_or_default()
        ),
        None => "checkpoint: none in the bundle".to_string(),
    });
    ctx.say(&format!(
        "uncovered tail: {} receipts after the checkpoint, not anchored{}",
        tail.len(),
        if tail.is_empty() {
            String::new()
        } else {
            let first: Vec<String> = tail.iter().take(5).map(u64::to_string).collect();
            format!(" (first: {})", first.join(", "))
        }
    ));
    ctx.say(&format!("carried, not re-checked: {CARRIED}"));
    ctx.say(&match (failed, from_bundle) {
        (0, false) => "bundle: every step that ran holds".to_string(),
        (0, true) => "bundle: every step that ran holds; the signer is unconfirmed (keys came from the bundle)".to_string(),
        _ => format!("bundle: {failed} step(s) failed"),
    });
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use withsay_core::ReceiptBody;
    use withsay_ledger::{Ledger, Signer};

    /// A real signed ledger of `n` key-rotation receipts with one checkpoint over the first `n - 1`.
    struct Fx {
        _tmp: tempfile::TempDir,
        entries: Vec<wl::Entry>,
        cp_text: String,
        origin: String,
        key: PublicKey,
    }

    fn fixture(n: usize) -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(".withsay");
        Ledger::init(&dir).unwrap();
        let signer = Signer::generate();
        let mut ledger = Ledger::open(&dir).unwrap();
        {
            let mut w = ledger.writer(&signer, Duration::from_secs(5)).unwrap();
            for i in 0..n {
                w.append(&ReceiptBody::KeyRotation {
                    new_key: Signer::generate().public().to_line(),
                })
                .unwrap();
                if i + 2 == n {
                    w.checkpoint(&"0".repeat(64)).unwrap();
                }
            }
        }
        let log = std::fs::read(dir.join("log/entries.jsonl")).unwrap();
        let entries = log
            .strip_suffix(b"\n")
            .unwrap()
            .split(|&b| b == b'\n')
            .enumerate()
            .map(|(i, l)| wl::Entry {
                index: i as u64,
                hash: receipt_hash(l),
                line: l.to_vec(),
                statement: None,
            })
            .collect();
        Fx {
            entries,
            cp_text: std::fs::read_to_string(dir.join("log/checkpoints.txt")).unwrap(),
            origin: std::fs::read_to_string(dir.join("log/origin"))
                .unwrap()
                .trim()
                .into(),
            key: signer.public(),
            _tmp: tmp,
        }
    }

    fn text(f: &Fx, idx: &[usize]) -> String {
        idx.iter()
            .map(|&i| String::from_utf8(f.entries[i].line.clone()).unwrap() + "\n")
            .collect()
    }

    #[test]
    fn codecs_round_trip() {
        assert_eq!(unhex(&hex(&[0, 1, 254, 255])), Some(vec![0, 1, 254, 255]));
        assert_eq!(unhex("abc"), None);
        assert_eq!(b64("aGVsbG8="), Some(b"hello".to_vec()));
        assert_eq!(b64("aGVsbG8"), Some(b"hello".to_vec()));
        assert_eq!(b64("a*"), None);
        let k = Signer::generate().public();
        assert_eq!(
            parse_vkey(&vkey("withsay.local/x", &k)),
            Some(("withsay.local/x", k))
        );
        assert!(strict_json(r#"{"a":1,"b":[{"c":null}]}"#).is_ok());
        assert!(strict_json(r#"{"a":1,"a":2}"#).is_err());
        assert!(strict_json(r#"{"a":{"b":1,"b":1}}"#).is_err());
        assert!(strict_json(r#"[{"a":1},{"a":1}]"#).is_ok());
        assert_eq!(unhex("0A"), None);
        assert_eq!(unhex("+f"), None);
    }

    #[test]
    fn receipts_check_and_a_changed_byte_does_not() {
        let f = fixture(5);
        let ok = signatures(&text(&f, &[0, 2, 4]), &[f.key], &f.origin).unwrap();
        assert_eq!(ok.iter().map(|r| r.index).collect::<Vec<_>>(), [0, 2, 4]);
        // The same envelope with one payload character changed to another base64 character.
        let t = text(&f, &[1]);
        let at = t.find("\"payload\":\"").unwrap() + 20;
        let mut bad = t.clone().into_bytes();
        bad[at] = if bad[at] == b'A' { b'B' } else { b'A' };
        let err = signatures(&String::from_utf8(bad).unwrap(), &[f.key], &f.origin)
            .err()
            .unwrap();
        assert!(err.contains("line 1"), "{err}");
        // Another key is not trusted.
        let other = Signer::generate().public();
        assert!(signatures(&t, &[other], &f.origin).is_err());
    }

    #[test]
    fn proofs_check_and_a_changed_proof_does_not() {
        let f = fixture(5);
        let cited: BTreeSet<usize> = [0, 3, 4].into();
        let p = proofs(&f.entries, &cited, &f.cp_text, &f.origin, &[f.key]).unwrap();
        // The checkpoint covers entries 0..4; receipt 4 is after it.
        assert_eq!(p["unanchored"], json!([4]));
        let t = text(&f, &[0, 3, 4]);
        let rs: Vec<&str> = t.lines().collect();
        let msg = inclusion(&p, Some(&rs), &[f.key]).unwrap();
        assert!(
            msg.contains("2 receipts included") && msg.contains("1 after it"),
            "{msg}"
        );
        // A changed proof hash.
        let mut bad = p.clone();
        let h = bad["items"][0]["proof"][0].as_str().unwrap().to_string();
        bad["items"][0]["proof"][0] = json!(format!(
            "{}{}",
            if h.starts_with('0') { "1" } else { "0" },
            &h[1..]
        ));
        assert!(inclusion(&bad, Some(&rs), &[f.key]).is_err());
        // A proof dropped, a receipt moved out of the unanchored list, another key.
        let mut bad = p.clone();
        bad["items"].as_array_mut().unwrap().pop();
        assert!(inclusion(&bad, Some(&rs), &[f.key]).is_err());
        let mut bad = p.clone();
        bad["unanchored"] = json!([]);
        assert!(inclusion(&bad, Some(&rs), &[f.key]).is_err());
        assert!(inclusion(&p, Some(&rs), &[Signer::generate().public()]).is_err());
        // One changed payload character: the line no longer hashes to the proof's leaf, whatever step 1 said.
        let at = rs[0].find("\"payload\":\"").unwrap() + 20;
        let mut line = rs[0].to_string().into_bytes();
        line[at] = if line[at] == b'A' { b'B' } else { b'A' };
        let line = String::from_utf8(line).unwrap();
        let err = inclusion(&p, Some(&[&line, rs[1], rs[2]]), &[f.key]).unwrap_err();
        assert_eq!(
            err,
            "receipt on line 1: leaf hash of the line differs from the proof's leaf"
        );
        // Without receipts (redacted) the leaves are taken as given.
        assert!(inclusion(&p, None, &[f.key]).is_ok());
    }
}
