// A second implementation of the Rekor readback checks of crates/withsay-ledger/src/readback.rs.
// Dependency-free Node (node:crypto, node:fs). No network: it reads a readback record that a run
// already stored, or a case of spec/anchor/vectors.json, and says what each check found.
//
//   node spec/verifier/anchor.mjs RECORD.json
//
// Written from the public description of the Rekor v1 read API and RFC 9162 section 2.1.3.2, not
// from a call to a live log. It checks the Merkle inclusion proof, the signed entry timestamp
// (Ed25519 or ECDSA P-256 over SHA-256) and the checkpoint notes. It does not check the entry's own
// Ed25519ph signature: node:crypto has no prehashed Ed25519.
import { createHash, createPublicKey, verify } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

const sha256 = (...b) => createHash('sha256').update(Buffer.concat(b.map((x) => Buffer.from(x)))).digest();
const hex = (b) => Buffer.from(b).toString('hex');
const fromB64 = (s) => (typeof s === 'string' && /^[A-Za-z0-9+/]*={0,2}$/.test(s) ? Buffer.from(s, 'base64') : null);
const fromHash = (s) => (typeof s === 'string' && /^[0-9a-f]{64}$/.test(s) ? Buffer.from(s, 'hex') : null);
const int = (v) => (Number.isInteger(v) ? v : typeof v === 'string' && /^\d+$/.test(v) ? Number(v) : null);

const leafHash = (body) => sha256([0], body);
const nodeHash = (l, r) => sha256([1], l, r);

// RFC 9162 section 2.1.3.2.
export function verifyInclusion(leaf, index, size, path, root) {
  if (index >= size) return false;
  let fn = index;
  let sn = size - 1;
  let r = leaf;
  for (const p of path) {
    if (sn === 0) return false;
    if (fn & 1 || fn === sn) {
      r = nodeHash(p, r);
      if (!(fn & 1)) while (!(fn & 1) && fn !== 0) { fn = Math.floor(fn / 2); sn = Math.floor(sn / 2); }
    } else {
      r = nodeHash(r, p);
    }
    fn = Math.floor(fn / 2);
    sn = Math.floor(sn / 2);
  }
  return sn === 0 && r.equals(root);
}

// A C2SP signed note: "origin\nsize\nroot-b64\n" then a blank line, then "— name b64(keyid4 + sig)" lines.
function noteHead(note) {
  if (typeof note !== 'string') return null;
  const i = note.indexOf('\n\n');
  if (i < 0) return null;
  const [origin, size, root] = note.slice(0, i).split('\n');
  const rootBytes = fromB64(root);
  if (!/^\d+$/.test(size ?? '') || !rootBytes || rootBytes.length !== 32) return null;
  return { origin, size: Number(size), root: rootBytes, text: note.slice(0, i + 1), sigs: note.slice(i + 2).split('\n').filter(Boolean) };
}

function rawEd25519(key) {
  if (key.asymmetricKeyType !== 'ed25519') return null;
  return key.export({ format: 'der', type: 'spki' }).subarray(-32);
}

// Throws a string when the note does not hold; returns a string when it does.
function checkNote(note, key, wantSize, wantRoot) {
  const h = noteHead(note);
  if (!h) throw 'the note is malformed';
  if (wantSize !== undefined && (h.size !== wantSize || !h.root.equals(wantRoot))) throw 'the note names a different tree than the proof';
  const raw = rawEd25519(key);
  if (!raw) return null; // not checked: this key type is not read for notes here
  const signed = h.sigs.some((l) => {
    const m = /^— (.+) ([A-Za-z0-9+/=]+)$/.exec(l);
    const blob = m && fromB64(m[2]);
    if (!blob || blob.length !== 68) return false;
    if (!sha256(m[1], '\n', [1], raw).subarray(0, 4).equals(blob.subarray(0, 4))) return false;
    return verify(null, Buffer.from(h.text), key, blob.subarray(4));
  });
  if (!signed) throw 'the note signature does not verify under the log key';
  return `the note of size ${h.size} is signed by the log key`;
}

function oneEntry(text) {
  let v;
  try { v = JSON.parse(text); } catch (e) { throw `not JSON: ${e.message}`; }
  const m = Array.isArray(v) && v.length === 1 ? v[0] : v;
  const keys = m && typeof m === 'object' && !Array.isArray(m) ? Object.keys(m) : [];
  if (keys.length !== 1) throw 'expected exactly one entry';
  return [keys[0], m[keys[0]]];
}

function proofOf(e) {
  const p = e?.verification?.inclusionProof ?? {};
  const hashes = Array.isArray(p.hashes) ? p.hashes.map(fromHash) : null;
  const index = int(p.logIndex), size = int(p.treeSize), root = fromHash(p.rootHash);
  if (index === null || size === null || !root || !hashes || hashes.includes(null) || typeof p.checkpoint !== 'string') throw 'the inclusion proof is incomplete';
  return { index, size, root, hashes, checkpoint: p.checkpoint };
}

const sameJson = (a, b) => JSON.stringify(a) === JSON.stringify(b);

// `rec` is a readback record: request, posted, uuid, log_key_spki_b64, fetched{by_uuid, by_index, tree_head,
// and <name>_error for a fetch that gave no text}. Returns {checks, result}.
export function readback(rec) {
  const checks = [];
  const step = (name, f) => {
    try { const d = f(); checks.push(d === null ? { name, status: 'not_checked', detail: 'this key type is not read for notes here' } : { name, status: 'ok', detail: d }); }
    catch (e) { checks.push({ name, status: 'fail', detail: String(e?.message ?? e) }); }
  };
  const skip = (name, why) => checks.push({ name, status: 'not_checked', detail: why });
  const key = createPublicKey({ key: Buffer.from(rec.log_key_spki_b64, 'base64'), format: 'der', type: 'spki' });
  const f = rec.fetched ?? {};
  const text = (k) => { if (typeof f[k] === 'string') return f[k]; throw f[`${k}_error`] ?? 'no response'; };

  let byUuid = null, byIndex = null;
  step('by_uuid_fetched', () => { byUuid = oneEntry(text('by_uuid')); return `one entry, uuid ${byUuid[0]}`; });
  step('by_index_fetched', () => { byIndex = oneEntry(text('by_index')); return `one entry, uuid ${byIndex[0]}`; });
  const rest = ['by_uuid_answers_the_request', 'by_uuid_key_is_leaf_hash', 'body_matches_submitted', 'agrees_with_post', 'inclusion_proof',
    'entry_checkpoint_signature', 'signed_entry_timestamp', 'log_id', 'by_index_same_entry', 'tree_head_signature', 'tree_head_not_stale', 'tree_head_root'];
  if (!byUuid) {
    for (const n of rest) skip(n, 'no entry was read back by uuid');
    return finish(checks);
  }
  const [uuid, e] = byUuid;
  const body = fromB64(e.body);
  let proof = null;
  try { proof = proofOf(e); } catch { /* each check that needs it reports it */ }
  const needProof = () => { if (!proof) throw 'the inclusion proof is incomplete'; return proof; };
  const needBody = () => { if (!body) throw 'body is missing or not base64'; return body; };

  step('by_uuid_answers_the_request', () => {
    if (!uuid.endsWith(rec.uuid)) throw `asked for ${rec.uuid}, the log answered ${uuid}`;
    return 'the uuid returned is the uuid asked for';
  });
  step('by_uuid_key_is_leaf_hash', () => {
    const want = hex(leafHash(needBody()));
    if (!uuid.endsWith(want)) throw `uuid ${uuid} does not end in the leaf hash ${want}`;
    return 'the uuid ends in the leaf hash of the returned body';
  });
  step('body_matches_submitted', () => {
    let b;
    try { b = JSON.parse(needBody().toString()); } catch { throw 'the body is not JSON'; }
    const s = b?.spec?.hashedRekordV002 ?? {}, r = rec.request.hashedRekordRequestV002;
    const pairs = [['digest', s.data?.digest, r.digest], ['signature', s.signature?.content, r.signature.content],
      ['public key', s.signature?.verifier?.publicKey?.rawBytes, r.signature.verifier.publicKey.rawBytes],
      ['keyDetails', s.signature?.verifier?.keyDetails, r.signature.verifier.keyDetails]];
    for (const [n, got, want] of pairs) if (got === undefined || got !== want) throw `the stored ${n} differs from the one sent`;
    return 'digest, signature, public key and keyDetails equal the request';
  });
  step('agrees_with_post', () => {
    const posted = fromB64(rec.posted.canonicalizedBody);
    if (!posted || !needBody().equals(posted)) throw 'the returned body differs from the body the submission returned';
    const at = int(rec.posted.inclusionProof?.logIndex);
    if (at !== needProof().index) throw `posted at log index ${at}, read back at ${proof.index}`;
    return `body and log index ${at} equal the submission's`;
  });
  step('inclusion_proof', () => {
    const p = needProof();
    if (!verifyInclusion(leafHash(needBody()), p.index, p.size, p.hashes, p.root)) throw 'the inclusion proof does not hash the body to rootHash';
    return `the leaf hashes to the root at index ${p.index} in a tree of ${p.size}`;
  });
  step('entry_checkpoint_signature', () => { const p = needProof(); return checkNote(p.checkpoint, key, p.size, p.root); });
  step('signed_entry_timestamp', () => {
    const sig = fromB64(e.verification?.signedEntryTimestamp);
    if (!sig) throw 'signedEntryTimestamp is missing or not base64';
    const t = int(e.integratedTime), idx = int(e.logIndex);
    if (t === null || idx === null || typeof e.logID !== 'string') throw 'integratedTime, logIndex or logID is missing';
    const msg = `{"body":"${e.body}","integratedTime":${t},"logID":"${e.logID}","logIndex":${idx}}`;
    const opts = key.asymmetricKeyType === 'ec' ? { key, dsaEncoding: 'der' } : key;
    const algo = key.asymmetricKeyType === 'ec' ? 'sha256' : null;
    if (!verify(algo, Buffer.from(msg), opts, sig)) throw 'the signed entry timestamp does not verify under the log key';
    return 'the timestamp signature verifies under the log key';
  });
  step('log_id', () => {
    const want = hex(sha256(key.export({ format: 'der', type: 'spki' })));
    if (e.logID !== want) throw `logID is not the SHA-256 of the log key (${want})`;
    return 'logID is the SHA-256 of the log key';
  });
  step('by_index_same_entry', () => {
    if (!byIndex) throw f.by_index_error ?? 'no entry by index';
    const [k2, e2] = byIndex;
    if (!(k2 === uuid && e2.body === e.body && sameJson(e2.logIndex, e.logIndex) && sameJson(e2.verification, e.verification))) throw `lookup by index returned ${k2}, not the entry read by uuid`;
    return 'lookup by index returns the same entry as lookup by uuid';
  });

  let head = null;
  try {
    const v = JSON.parse(text('tree_head'));
    head = noteHead(v.signedTreeHead);
    if (!head) throw 'signedTreeHead is missing or malformed';
    head.note = v.signedTreeHead;
  } catch (err) {
    step('tree_head_signature', () => { throw String(err?.message ?? err); });
  }
  if (!head) {
    skip('tree_head_not_stale', 'no tree head');
    skip('tree_head_root', 'no tree head');
    return finish(checks);
  }
  step('tree_head_signature', () => checkNote(head.note, key));
  if (!proof) {
    skip('tree_head_not_stale', 'no inclusion proof');
    skip('tree_head_root', 'no inclusion proof');
  } else if (head.size < proof.size) {
    step('tree_head_not_stale', () => { throw `the tree head covers ${head.size} entries, older than the entry's tree of ${proof.size}`; });
    skip('tree_head_root', 'the tree head is older than the proof');
  } else {
    step('tree_head_not_stale', () => `the tree head covers ${head.size} entries, the entry's tree ${proof.size}`);
    if (head.size === proof.size) step('tree_head_root', () => { if (!head.root.equals(proof.root)) throw 'the signed tree head has the same size and a different root'; return 'the signed root equals the proof\'s root'; });
    else skip('tree_head_root', "the head is larger than the proof's tree; no consistency proof was requested");
  }
  return finish(checks);
}

function finish(checks) {
  const result = checks.some((c) => c.status === 'fail') ? 'refused' : checks.some((c) => c.status === 'not_checked') ? 'incomplete' : 'verified';
  return { checks, result };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  if (process.argv.length !== 3) {
    console.error('usage: node anchor.mjs RECORD.json');
    process.exit(64);
  }
  const out = readback(JSON.parse(readFileSync(process.argv[2], 'utf8')));
  console.log(JSON.stringify(out, null, 2));
  process.exit(out.result === 'verified' ? 0 : 4);
}
