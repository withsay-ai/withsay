#!/usr/bin/env node
// A second reader of a withsay ledger or evidence bundle. Written from spec/receipt-v1.0-rc1.md and
// spec/vectors/vectors.json; it shares no code with the Rust check. Dependency-free (node:crypto, node:fs).
// usage: node verify.mjs DIR [--key "withsay-ed25519 <b64>"]... [--require-key]
// DIR is a bundle (receipts.jsonl or proofs.json inside) or a ledger (log/ or .withsay/log/ inside).
// Output: one JSON object (steps 1 and 2 as in the W8 shape; 3 and 4 skipped). Exit 0 holds, 4 failed, 64 usage.
import { createHash, createPublicKey, verify } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const sha = (...bufs) => createHash('sha256').update(Buffer.concat(bufs.map((b) => Buffer.from(b)))).digest();
const hex = (b) => Buffer.from(b).toString('hex');
const b64 = (b) => Buffer.from(b).toString('base64');
const PT = 'application/vnd.in-toto+json';
const SPKI = Buffer.from('302a300506032b6570032100', 'hex');
const KEYLINE = /^withsay-ed25519 ([A-Za-z0-9+/]{43}=)$/;

const keyId = (pub) => 'ed25519:' + hex(sha(pub));
// note key id: first 4 bytes of SHA-256(name LF 0x01 pub)
const noteId = (name, pub) => sha(name, '\n', [1], pub).subarray(0, 4);
const edVerify = (pub, msg, sig) => {
  try { return verify(null, msg, createPublicKey({ key: Buffer.concat([SPKI, pub]), format: 'der', type: 'spki' }), sig); } catch { return false; }
};
const pae = (type, body) => Buffer.concat([Buffer.from(`DSSEv1 ${Buffer.byteLength(type)} ${type} ${body.length} `), body]);

// Merkle tree (RFC 6962), RFC 9162 inclusion check
const leafHash = (entry) => sha([0], entry);
const nodeHash = (l, r) => sha([1], l, r);
function mth(leaves) {
  if (leaves.length === 0) return sha('');
  if (leaves.length === 1) return leaves[0];
  let k = 1;
  while (k * 2 < leaves.length) k *= 2;
  return nodeHash(mth(leaves.slice(0, k)), mth(leaves.slice(k)));
}
function inclusionOk(leaf, index, size, proof, root) {
  let fn = index, sn = size - 1, r = leaf;
  if (index >= size) return false;
  for (const p of proof) {
    if (sn === 0) return false;
    if (fn & 1 || fn === sn) {
      r = nodeHash(p, r);
      while (!(fn & 1) && fn !== 0) { fn >>= 1; sn >>= 1; }
    } else r = nodeHash(r, p);
    fn >>= 1; sn >>= 1;
  }
  return sn === 0 && Buffer.compare(r, root) === 0;
}

// Parse "withsay-ed25519 <b64>" into {id, pub}; null when malformed.
function parseKeyLine(line) {
  const m = KEYLINE.exec(line.trim());
  const pub = m && Buffer.from(m[1], 'base64');
  return pub && pub.length === 32 ? { id: keyId(pub), pub } : null;
}
// Parse a verifier key string "<name>+<8 hex>+<b64(0x01 || pub)>".
function parseVkey(s) {
  if (typeof s !== 'string') return null;
  const [name, id, b, ...extra] = s.split('+');
  if (b === undefined || extra.length) return null;
  const raw = Buffer.from(b, 'base64');
  // The 8 hex digits must be the note key id of the name and the key (the Rust reader's rule).
  return raw.length === 33 && raw[0] === 1 && hex(noteId(name, raw.subarray(1))) === id ? { id: keyId(raw.subarray(1)), pub: raw.subarray(1) } : null;
}

// Envelope check (spec 5, 11 step 2.1 to 2.3). Returns {err} or {env, payload, stmt, keyid}.
function readEnvelope(line, trusted) {
  let env;
  try { env = JSON.parse(line); } catch { return { err: 'not JSON' }; }
  if (typeof env?.payload !== 'string' || typeof env?.signatures?.[0]?.sig !== 'string' || typeof env.signatures[0].keyid !== 'string') return { err: 'not an envelope' };
  const payload = Buffer.from(env.payload, 'base64'), sig = Buffer.from(env.signatures[0].sig, 'base64'), keyid = env.signatures[0].keyid;
  const canon = `{"payload":"${b64(payload)}","payloadType":"${PT}","signatures":[{"keyid":${JSON.stringify(keyid)},"sig":"${b64(sig)}"}]}`;
  if (canon !== line) return { err: 'envelope is not in the exact line form' };
  const key = trusted.get(keyid);
  if (!key) return { err: `key ${keyid} is not trusted` };
  if (!edVerify(key, pae(PT, payload), sig)) return { err: 'signature does not verify' };
  let stmt;
  try { stmt = JSON.parse(payload.toString('utf8')); } catch { return { err: 'payload is not JSON' }; }
  const p = stmt?.predicate;
  if (stmt?._type !== 'https://in-toto.io/Statement/v1' || stmt.predicateType !== 'https://withsay.ai/receipt/v0.1' || !Array.isArray(stmt.subject)
      || !['verdict', 'erratum', 'key_rotation'].includes(p?.kind)) return { err: 'payload is not a receipt statement' };
  if (p.key_id !== keyid) return { err: 'predicate.key_id differs from the envelope keyid' };
  return { env, payload, stmt, keyid };
}

// Split one note (7 lines of a checkpoint record, or the bundle's note text) into fields; null when malformed.
function parseNote(lines) {
  const [origin, size, root, cfg, blank, sigline, end] = lines;
  const m = /^— (\S+) ([A-Za-z0-9+/]+=*)$/.exec(sigline ?? '');
  const sig = m && Buffer.from(m[2], 'base64');
  if (!/^\d+$/.test(size ?? '') || !/^config-sha256 [0-9a-f]{64}$/.test(cfg ?? '') || blank !== '' || end !== '' || !sig || sig.length !== 68 || m[1] !== origin) return null;
  return { origin, size: Number(size), root: Buffer.from(root, 'base64'), text: lines.slice(0, 4).join('\n') + '\n', id: sig.subarray(0, 4), sig: sig.subarray(4) };
}
const noteSigOk = (note, trusted) => [...trusted.values()].some((pub) => noteId(note.origin, pub).equals(note.id) && edVerify(pub, Buffer.from(note.text), note.sig));
const splitRecords = (text) => {
  const lines = text.split('\n');
  if (lines.pop() !== '' || lines.length % 7) return null;
  return Array.from({ length: lines.length / 7 }, (_, i) => lines.slice(i * 7, i * 7 + 7));
};

const steps = (s1, s2, why = 'the graph rebuild is not implemented in this verifier') => [
  { n: 1, name: 'signatures', ...s1 }, { n: 2, name: 'inclusion', ...s2 },
  { n: 3, name: 'citations', status: 'skipped', detail: why }, { n: 4, name: 'rebuild', status: 'skipped', detail: why }];
const step = (fails, okDetail) => (fails.length ? { status: 'failed', detail: fails[0] } : { status: 'ok', detail: okDetail });

// JSON.parse that refuses a repeated key in any object (JSON.parse keeps the last one silently).
export function strictJson(text) {
  const v = JSON.parse(text);
  let i = 0;
  const ws = () => { while (' \t\n\r'.includes(text[i])) i++; };
  const str = () => { const a = i++; while (text[i] !== '"') i += text[i] === '\\' ? 2 : 1; i++; return JSON.parse(text.slice(a, i)); };
  const val = () => {
    ws();
    const c = text[i];
    if (c === '{') {
      const seen = new Set();
      i++; ws();
      if (text[i] === '}') { i++; return; }
      for (;;) {
        ws();
        const k = str();
        if (seen.has(k)) throw new Error(`the key "${k}" is repeated`);
        seen.add(k); ws(); i++; val(); ws();
        if (text[i++] === '}') return;
      }
    } else if (c === '[') {
      i++; ws();
      if (text[i] === ']') { i++; return; }
      for (;;) { val(); ws(); if (text[i++] === ']') return; }
    } else if (c === '"') str();
    else while (i < text.length && !',]} \t\n\r'.includes(text[i])) i++;
  };
  val();
  return v;
}

const HEX64 = /^[0-9a-f]{64}$/;
const isIdx = (x) => Number.isSafeInteger(x) && x >= 0;
// Why proofs.json cannot be read as a proofs document, or null. A value of the wrong shape is refused, not read as empty.
function proofsShape(p) {
  if (p === null || typeof p !== 'object' || Array.isArray(p)) return 'proofs.json is not a JSON object';
  if (typeof p.origin !== 'string' || !p.origin) return 'proofs.json has no origin';
  if (!Array.isArray(p.unanchored) || !p.unanchored.every(isIdx)) return 'unanchored is not a list of indexes';
  if (!Array.isArray(p.items)) return 'items is not a list';
  for (const it of p.items) {
    if (it === null || typeof it !== 'object' || !isIdx(it.index) || !HEX64.test(it.leaf) || !Array.isArray(it.proof) || !it.proof.every((h) => HEX64.test(h))) return 'an item is not {index, leaf, proof} with lower-case hex hashes';
  }
  if (typeof p.checkpoint !== 'string') return 'no checkpoint is present';
  if (!isIdx(p.size) || typeof p.root !== 'string' || !HEX64.test(p.root)) return 'size or root is missing or malformed';
  if (!Array.isArray(p.keys)) return 'keys is not a list';
  return null;
}

export function checkBundle(dir, keyLines) {
  const read = (f) => existsSync(join(dir, f)) ? readFileSync(join(dir, f), 'utf8') : null;
  let proofs, bad;
  try { proofs = strictJson(read('proofs.json')); bad = proofsShape(proofs); } catch (e) { bad = `proofs.json: ${e.message}`; }
  if (bad) {
    const why = 'proofs.json could not be read';
    return {
      bundle: dir, verified_at: new Date().toISOString().replace(/\.\d+Z$/, 'Z'),
      trust: { source: keyLines.length ? 'caller' : 'bundle', independent: keyLines.length > 0, key_ids: [] },
      checkpoint: null, steps: steps({ status: 'skipped', detail: why }, { status: 'failed', detail: bad }), uncovered_tail: [],
      carried: 'lineage.json and local.json are not read by this verifier', result: 'failed',
    };
  }
  const rtext = read('receipts.jsonl');
  const fromBundle = keyLines.length === 0;
  const trusted = new Map();
  for (const k of fromBundle ? proofs.keys.map(parseVkey) : keyLines.map(parseKeyLine)) if (k) trusted.set(k.id, k.pub);
  const lines = rtext === null ? null : rtext.split('\n').filter((l) => l !== '');
  const f1 = [], f2 = [];
  const ents = [];
  const order = [...proofs.items.map((it) => it.index), ...proofs.unanchored].sort((x, y) => x - y);
  if (lines) lines.forEach((l, i) => {
    const r = readEnvelope(l, trusted);
    if (r.err) f1.push(`receipt on line ${i + 1}: ${r.err}`);
    else if (r.stmt.predicate.ledger?.origin !== proofs.origin) f1.push(`receipt on line ${i + 1}: ledger origin differs from the checkpoint`);
    // A line that failed step 1 still has its leaf checked in step 2, at the index its payload claims.
    let index = r.stmt?.predicate.ledger?.index;
    try { index ??= JSON.parse(Buffer.from(JSON.parse(l).payload, 'base64')).predicate.ledger.index; } catch { /* payload unreadable */ }
    index ??= order[i]; // receipts.jsonl is in index order, so the i-th line is the i-th cited index
    if (Number.isInteger(index)) ents.push({ line: i + 1, index, leaf: leafHash(l) });
  });
  // Every line must take an index, no two take the same one, and receipts.jsonl is in index order.
  if (lines && ents.length !== lines.length) f2.push('receipts.jsonl has a line with no index to place it at');
  const seen = new Set();
  for (const e of ents) if (seen.has(e.index)) f2.push(`receipt on line ${e.line}: a second line claims #${e.index}`); else seen.add(e.index);
  const back = ents.findIndex((e, i) => i && e.index < ents[i - 1].index);
  if (back > 0) f2.push(`receipt on line ${ents[back].line}: out of index order`);
  // Step 2: the checkpoint note, then one inclusion proof per receipt (per listed item when the bundle holds no receipts).
  const note = parseNote(proofs.checkpoint.split('\n').slice(0, 7));
  if (!note || note.origin !== proofs.origin || note.size !== proofs.size || hex(note.root) !== proofs.root) f2.push('checkpoint note is malformed or differs from proofs.json');
  else if (!noteSigOk(note, trusted)) f2.push('checkpoint signature does not verify');
  const root = Buffer.from(proofs.root, 'hex');
  const subjects = lines ? ents : proofs.items.map((i) => ({ index: i.index, leaf: Buffer.from(i.leaf, 'hex') }));
  let included = 0;
  for (const s of subjects) {
    const item = proofs.items.find((i) => i.index === s.index);
    if (!item) { if (!proofs.unanchored.includes(s.index)) f2.push(`no proof for receipt #${s.index}`); continue; }
    if (hex(s.leaf) !== item.leaf) f2.push(`receipt on line ${s.line}: leaf hash of the line differs from the proof's leaf`);
    else if (!inclusionOk(s.leaf, s.index, proofs.size, item.proof.map((h) => Buffer.from(h, 'hex')), root)) f2.push(`inclusion proof for receipt #${s.index} does not reach the checkpoint root`);
    else included++;
  }
  const s1 = lines ? step(f1, `${lines.length} receipts signed by a trusted key`) : { status: 'skipped', detail: 'receipts are not in a redacted bundle' };
  const s2 = step(f2, `${included} receipts included in the checkpoint of size ${proofs.size}; ${proofs.unanchored.length} after it, not anchored; checkpoint signature ok`);
  const st = steps(s1, s2, lines ? undefined : 'receipts are not in a redacted bundle');
  const failed = st.some((s) => s.status === 'failed');
  return {
    bundle: dir, verified_at: new Date().toISOString().replace(/\.\d+Z$/, 'Z'),
    trust: { source: fromBundle ? 'bundle' : 'caller', independent: !fromBundle, key_ids: [...trusted.keys()] },
    checkpoint: { origin: proofs.origin, size: proofs.size, root: proofs.root }, steps: st, uncovered_tail: proofs.unanchored,
    carried: 'lineage.json and local.json are not read by this verifier',
    result: failed ? 'failed' : fromBundle ? 'signer_unconfirmed' : 'holds',
  };
}

// `--expect-head INDEX:ROOT` (frameworks.md §21.5): the index of the last entry of a head the caller kept and the
// Merkle root over the entries up to it, 64 hex digits or base64.
export function parseHead(text) {
  const m = /^(\d{1,8}):([0-9a-f]{64}|[A-Za-z0-9+/]{43}=?)$/.exec(text);
  return m && { index: Number(m[1]), root: Buffer.from(m[2], m[2].length === 64 ? 'hex' : 'base64') };
}
// The log against that head. It compares hashes only; signatures are the checks above.
function history(leaves, { index, root }) {
  const n = leaves.length;
  const from = (a, b) => Array.from({ length: Math.max(0, b - a) }, (_, i) => a + i);
  return {
    expected_head: { index, root: hex(root) },
    observed_head: n ? { index: n - 1, root: hex(mth(leaves)) } : null,
    consistent: index < n && mth(leaves.slice(0, index + 1)).equals(root),
    unchecked_suffix: from(index + 1, n),
    missing: from(n, index + 1),
  };
}

export function checkLedger(dir, keyLines, expect) {
  const logDir = [join(dir, 'log'), join(dir, '.withsay', 'log'), dir].find((d) => existsSync(join(d, 'entries.jsonl')));
  const origin = readFileSync(join(logDir, 'origin'), 'utf8').replace(/\n$/, '');
  const etext = readFileSync(join(logDir, 'entries.jsonl'), 'utf8');
  const ctext = readFileSync(join(logDir, 'checkpoints.txt'), 'utf8');
  const failures = [];
  const fail = (step, at, message) => failures.push({ step, at, message });
  const trusted = new Map();
  for (const k of keyLines.map(parseKeyLine)) if (k) trusted.set(k.id, k.pub);
  if (!trusted.size) fail(1, 'ledger', 'the trusted set is empty');
  if (etext !== '' && !etext.endsWith('\n')) fail(2, 'ledger', 'entries.jsonl does not end with LF');
  const lines = etext === '' ? [] : etext.replace(/\n$/, '').split('\n');
  const leaves = lines.map(leafHash);
  const receiptHash = lines.map((l) => 'sha256:' + hex(sha(l)));
  const trustedAfter = []; // trusted keys once entries 0..i are read, for the checkpoint of size i+1
  const verdicts = new Map(); // receipt hash -> claim id of a CONTRADICTED verdict
  lines.forEach((l, i) => {
    const at = `entry ${i}`;
    const r = readEnvelope(l, trusted);
    if (r.err) fail(2, at, r.err);
    else {
      const p = r.stmt.predicate;
      if (p.ledger?.index !== i || p.ledger?.origin !== origin) fail(2, at, 'predicate.ledger differs from the line number or origin');
      if (p.kind === 'key_rotation') { const k = parseKeyLine(p.new_key ?? ''); if (k) trusted.set(k.id, k.pub); else fail(2, at, 'new_key is malformed'); }
      if (p.kind === 'verdict' && p.verdict === 'CONTRADICTED') verdicts.set(receiptHash[i], p.claim?.id);
      if (p.kind === 'erratum' && verdicts.get(p.erratum?.receipt) !== p.erratum?.claim_id) fail(5, at, 'erratum does not name an earlier CONTRADICTED verdict of its claim');
      if (p.prev_receipt !== (i === 0 ? null : receiptHash[i - 1])) fail(5, at, 'prev_receipt differs from the previous receipt hash');
    }
    trustedAfter.push(new Map(trusted));
  });
  const recs = splitRecords(ctext);
  let last = 0, cps = 0, prevSize = 0;
  if (!recs) fail(3, 'checkpoints.txt', 'does not parse as 7-line records');
  (recs ?? []).forEach((r, j) => {
    const at = `checkpoint ${j}`, note = parseNote(r);
    if (!note) return fail(3, at, 'malformed record');
    cps++;
    last = Math.max(last, Math.min(note.size, lines.length));
    if (note.origin !== origin) fail(3, at, 'origin differs from log/origin');
    if (note.size > lines.length) return fail(3, at, 'size exceeds the number of entries');
    if (!noteSigOk(note, note.size ? trustedAfter[note.size - 1] : trusted)) fail(3, at, 'signature does not verify under a trusted key');
    if (!mth(leaves.slice(0, note.size)).equals(note.root)) fail(3, at, 'root differs from the root of the entries');
    if (j > 0 && note.size <= prevSize) fail(3, at, 'size does not increase');
    prevSize = note.size;
  });
  if (lines.length && !cps) fail(3, 'checkpoints.txt', 'entries but no checkpoint');
  const tail = Array.from({ length: lines.length - last }, (_, i) => last + i);
  // A torn last line is not an entry of the history.
  const kept = expect && history(etext.endsWith('\n') ? leaves : leaves.slice(0, -1), expect);
  const extra = kept ? { signatures: failures.length ? 'invalid' : 'valid', history: kept, current_state: 'not_established' } : {};
  const m = (set) => failures.filter((f) => set.includes(f.step)).map((f) => `${f.at}: ${f.message}`);
  const st = steps(step(m([1, 2]), `${lines.length} entries signed by a trusted key`),
    step(m([3, 4]), `${lines.length} entries; ${cps} checkpoints, each root recomputed from the entries and its signature ok; ${tail.length} after the newest, not anchored`));
  return {
    ledger: dir, verified_at: new Date().toISOString().replace(/\.\d+Z$/, 'Z'),
    trust: { source: 'caller', independent: true, key_ids: keyLines.map(parseKeyLine).filter(Boolean).map((k) => k.id) },
    checkpoint: null, steps: st, uncovered_tail: tail, failures, carried: 'nothing read beyond the three log files',
    result: failures.length || kept?.consistent === false ? 'failed' : 'holds', ...extra,
  };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const a = process.argv.slice(2), keys = [];
  let dir = null, require = false, head;
  for (let i = 0; i < a.length; i++) {
    if (a[i] === '--key') keys.push(a[++i] ?? '');
    else if (a[i] === '--require-key') require = true;
    else if (a[i] === '--expect-head') head = parseHead(a[++i] ?? '');
    else if (!dir && !a[i].startsWith('--')) dir = a[i];
    else dir = '';
  }
  const bundle = dir && existsSync(join(dir, 'proofs.json'));
  // `head` is null when --expect-head could not be read; a bundle holds no log to compare.
  if (!dir || (require && !keys.length) || keys.some((k) => !parseKeyLine(k)) || head === null || (head && bundle)) {
    process.stderr.write('usage: verify.mjs DIR [--key "withsay-ed25519 <base64>"]... [--require-key] [--expect-head INDEX:ROOT (ledger only)]\n');
    process.exit(64);
  }
  const out = bundle ? checkBundle(dir, keys) : checkLedger(dir, keys, head);
  process.stdout.write(JSON.stringify(out, null, 2) + '\n');
  process.exit(out.result === 'failed' ? 4 : 0);
}
