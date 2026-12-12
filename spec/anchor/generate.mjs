// Writes spec/anchor/vectors.json: readback records built from fixed seeds, from the public
// description of the Rekor v1 read API and RFC 6962. Nothing here calls a log. Every key,
// timestamp and signature is synthetic-seed data. Ed25519 signatures are deterministic, so the
// file is byte-stable apart from the one ECDSA case, whose signature is fresh on each run.
//
//   node spec/anchor/generate.mjs > spec/anchor/vectors.json
import { createHash, createPrivateKey, createPublicKey, generateKeyPairSync, sign } from 'node:crypto';

const H = (algo, ...b) => createHash(algo).update(Buffer.concat(b.map((x) => Buffer.from(x)))).digest();
const b64 = (b) => Buffer.from(b).toString('base64');
const hex = (b) => Buffer.from(b).toString('hex');
const leaf = (body) => H('sha256', [0], body);
const node = (l, r) => H('sha256', [1], l, r);

const ed = (seed) => {
  const priv = createPrivateKey({ key: Buffer.concat([Buffer.from('302e020100300506032b657004220420', 'hex'), Buffer.alloc(32, seed)]), format: 'der', type: 'pkcs8' });
  const pub = createPublicKey(priv);
  return { priv, pub, spki: pub.export({ format: 'der', type: 'spki' }) };
};
const log = ed(0x2a), other = ed(0x63), client = ed(0x07);

// RFC 6962 tree hash and audit path.
const split = (n) => { let k = 1; while (k * 2 < n) k *= 2; return k; };
const root = (l) => (l.length === 1 ? l[0] : node(root(l.slice(0, split(l.length))), root(l.slice(split(l.length)))));
const path = (l, i) => {
  if (l.length === 1) return [];
  const k = split(l.length);
  return i < k ? [...path(l.slice(0, k), i), root(l.slice(k))] : [...path(l.slice(k), i - k), root(l.slice(0, k))];
};

const ORIGIN = 'rekor.test - 1';
const noteBody = (size, r) => `${ORIGIN}\n${size}\n${b64(r)}\n`;
const signNote = (k, size, r) => {
  const text = noteBody(size, r);
  const rawPub = k.spki.subarray(-32);
  const blob = Buffer.concat([H('sha256', ORIGIN, '\n', [1], rawPub).subarray(0, 4), sign(null, Buffer.from(text), k.priv)]);
  return `${text}\n— ${ORIGIN} ${b64(blob)}\n`;
};

// What was sent. The signature content is 64 synthetic bytes: node:crypto has no Ed25519ph, and the
// readback compares the stored signature with the one sent rather than checking it.
const noteText = 'rekor.test-note\n6\nsynthetic\n';
const digest = H('sha512', noteText);
const request = { hashedRekordRequestV002: { digest: b64(digest), signature: { content: b64(Buffer.alloc(64, 0x5a)),
  verifier: { publicKey: { rawBytes: b64(client.spki) }, keyDetails: 'PKIX_ED25519_PH' } } } };
const canon = (req) => {
  const r = req.hashedRekordRequestV002;
  return JSON.stringify({ apiVersion: '0.0.2', kind: 'hashedrekord', spec: { hashedRekordV002: {
    data: { algorithm: 'SHA2_512', digest: r.digest },
    signature: { content: r.signature.content, verifier: { keyDetails: r.signature.verifier.keyDetails, publicKey: { rawBytes: r.signature.verifier.publicKey.rawBytes } } } } } });
};

const tree = (own, size = 6, at = 3) => {
  const leaves = [...Array(size).keys()].map((i) => leaf(Buffer.from([i])));
  leaves[at] = leaf(own);
  return leaves;
};
const mk = (seedKey, body, size = 6, at = 3, k = log) => {
  const leaves = tree(body, size, at);
  const r = root(leaves);
  const bodyB64 = b64(body);
  const e = { body: bodyB64, integratedTime: 1700000000, logID: hex(H('sha256', k.spki)), logIndex: at };
  const msg = `{"body":"${bodyB64}","integratedTime":${e.integratedTime},"logID":"${e.logID}","logIndex":${at}}`;
  const sig = sign(null, Buffer.from(msg), seedKey.priv);
  e.verification = { signedEntryTimestamp: b64(sig), inclusionProof: { checkpoint: signNote(seedKey, size, r), hashes: path(leaves, at).map(hex), logIndex: at, rootHash: hex(r), treeSize: size } };
  return { uuid: '0123456789abcdef' + hex(leaf(body)), entry: e, root: r };
};

const body = Buffer.from(canon(request));
const good = mk(log, body);
const posted = { logIndex: '3', logId: { keyId: b64(H('sha256', log.spki)) }, kindVersion: { kind: 'hashedrekord', version: '0.0.2' }, integratedTime: '0',
  inclusionProof: { logIndex: '3', rootHash: b64(good.root), treeSize: '6', hashes: good.entry.verification.inclusionProof.hashes.map((h) => b64(Buffer.from(h, 'hex'))), checkpoint: { envelope: good.entry.verification.inclusionProof.checkpoint } },
  canonicalizedBody: b64(body) };
const headOf = (k, size, r) => JSON.stringify({ rootHash: hex(r), signedTreeHead: signNote(k, size, r), treeID: '0123456789abcdef', treeSize: size, inactiveShards: [] });
const asUuid = (g) => JSON.stringify({ [g.uuid]: g.entry });
const asIndex = (g) => JSON.stringify([{ [g.uuid]: g.entry }]);
const wantUuid = hex(leaf(body));

const base = () => ({ by_uuid: asUuid(good), by_index: asIndex(good), tree_head: headOf(log, 6, good.root) });
const clone = (g) => structuredClone(g);
const cases = [];
const add = (name, what, fetched, failed, result, extra = {}) => cases.push({ name, what, log_key_spki_b64: b64(log.spki), uuid: wantUuid, request, posted, fetched, expect: { failed, result }, ...extra });

add('honest', 'every read agrees with what was sent', base(), [], 'verified');

{ const g = clone(good); const h = g.entry.verification.inclusionProof.hashes; h[0] = hex(Buffer.alloc(32, 9));
  add('wrong_proof', 'an inclusion proof whose first hash is not the sibling', { ...base(), by_uuid: asUuid(g), by_index: asIndex(g) }, ['inclusion_proof'], 'refused'); }

{ const g = mk(other, body);
  add('wrong_key', 'the checkpoint, timestamp and tree head signed by a key that is not the one given', { by_uuid: asUuid(g), by_index: asIndex(g), tree_head: headOf(other, 6, g.root) },
    ['entry_checkpoint_signature', 'signed_entry_timestamp', 'tree_head_signature'], 'refused'); }

{ const otherBody = Buffer.from(canon({ hashedRekordRequestV002: { ...request.hashedRekordRequestV002, digest: b64(H('sha512', 'another note')) } }));
  const g = mk(log, otherBody, 6, 5);
  add('other_content', 'a valid entry for a different digest, answered for this uuid', { by_uuid: asUuid(g), by_index: asIndex(g), tree_head: headOf(log, 6, g.root) },
    ['by_uuid_answers_the_request', 'body_matches_submitted', 'agrees_with_post'], 'refused'); }

{ const leaves = tree(body, 3, 1); const r = root(leaves);
  add('stale_head', 'a signed tree head of 3 entries for an entry whose tree has 6', { ...base(), tree_head: headOf(log, 3, r) }, ['tree_head_not_stale'], 'refused'); }

add('truncated_response', 'the response by uuid ended before its declared length', { by_index: asIndex(good), tree_head: base().tree_head, by_uuid_error: 'response ended before its declared length' }, ['by_uuid_fetched'], 'refused');

{ const g = clone(good); g.entry.body = g.entry.body.slice(0, Math.floor(g.entry.body.length / 2 / 4) * 4);
  add('truncated_body_field', 'the stored body cut to half its length in both reads', { ...base(), by_uuid: asUuid(g), by_index: asIndex(g) },
    ['by_uuid_key_is_leaf_hash', 'body_matches_submitted', 'agrees_with_post', 'inclusion_proof', 'signed_entry_timestamp'], 'refused'); }

{ const g = clone(good); const s = Buffer.from(g.entry.verification.signedEntryTimestamp, 'base64'); s[0] ^= 1; g.entry.verification.signedEntryTimestamp = b64(s);
  add('timestamp_tampered', 'one bit changed in the signed entry timestamp', { ...base(), by_uuid: asUuid(g), by_index: asIndex(g) }, ['signed_entry_timestamp'], 'refused'); }

{ const g2 = mk(log, Buffer.from('{"other":"entry"}'), 6, 2);
  add('index_disagrees', 'lookup by index returns a different valid entry', { ...base(), by_index: asIndex(g2) }, ['by_index_same_entry'], 'refused'); }

{ const forked = H('sha256', 'a different tree');
  add('head_root_forked', 'a signed tree head of the same size with another root', { ...base(), tree_head: headOf(log, 6, forked) }, ['tree_head_root'], 'refused'); }

{ const l8 = tree(body, 8, 3);
  add('head_larger_than_proof', 'a signed tree head of 8 entries; no consistency proof, so not all checks run', { ...base(), tree_head: headOf(log, 8, root(l8)) }, [], 'incomplete'); }

{ const ec = generateKeyPairSync('ec', { namedCurve: 'P-256' });
  const spki = ec.publicKey.export({ format: 'der', type: 'spki' });
  const e = { ...good.entry, logID: hex(H('sha256', spki)) };
  const msg = `{"body":"${e.body}","integratedTime":${e.integratedTime},"logID":"${e.logID}","logIndex":${e.logIndex}}`;
  e.verification = { ...good.entry.verification, signedEntryTimestamp: b64(sign('sha256', Buffer.from(msg), { key: ec.privateKey, dsaEncoding: 'der' })) };
  const g = { uuid: good.uuid, entry: e };
  cases.push({ name: 'ecdsa_timestamp', what: 'a signed entry timestamp under an ECDSA P-256 key; the note signatures are not read for that key type',
    key_type: 'ecdsa-p256', implementations: ['node'], log_key_spki_b64: b64(spki), uuid: wantUuid, request, posted,
    fetched: { by_uuid: asUuid(g), by_index: asIndex(g), tree_head: base().tree_head }, expect: { failed: [], result: 'incomplete' } }); }

console.log(JSON.stringify({ label: 'synthetic-seed', source: 'the public description of the Rekor v1 read API and RFC 6962; no call to any log',
  not_established: ['that a live log serves these shapes', 'that the public instance accepts the posted entry'], cases }, null, 2));
