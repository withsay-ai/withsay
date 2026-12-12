// Recordings check (docs/design/lineage.md 11.5):  node scripts/check-recordings.mjs [recordings-dir]
// Every recording passes the build-time guard and the JSON schema; every step's lines and receipts exist; index.json
// matches the files; the set of recordings is the set of directories in examples/. Without data/recordings/index.json
// the hand-written fixtures of spec/recording/fixtures/ are checked instead (fixture mode: each must name an example on disk).
// Keys and artifacts (docs/design/enterprise-demo.md section 6, tests D2 to D4): step keys are well formed and unique, a
// closed-list example (DEMO_KEYS, as in examples/record.py) holds exactly its list, its story and the recording name the same
// keys in the same order and every keyed step resolved something; every artifact has a unique key, a path under public/, the
// sha256 and size of the file on disk, and a pack holds what section 4 lists, its SHA256SUMS hold, and no absolute path,
// user name or email.
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import zlib from 'node:zlib';
import { isDeepStrictEqual } from 'node:util';
import { indexEntry, parseRecording } from '../components/recording.ts';

const site = path.resolve(import.meta.dirname, '..');
const repo = path.resolve(site, '..', '..');
const arg = process.argv[2] ?? process.env.RECORDINGS_DIR;
const dataDir = path.join(site, 'data', 'recordings');
const fixtureDir = path.join(repo, 'spec', 'recording', 'fixtures');
const dir = arg ? path.resolve(arg) : fs.existsSync(path.join(dataDir, 'index.json')) ? dataDir : fixtureDir;
const fixture = !fs.existsSync(path.join(dir, 'index.json'));
const schemaFile = path.join(repo, 'spec', 'recording', 'recording.schema.json');
const examplesDir = process.env.EXAMPLES_DIR ?? path.join(repo, 'examples'); // EXAMPLES_DIR: for tests only

// zero verdict counts carry no information; ignore them on both sides
const norm = (e) => ({ ...e, verdicts: Object.fromEntries(Object.entries(e.verdicts ?? {}).filter(([, n]) => n > 0)) });
const errors = [];
const bad = (where, msg) => errors.push(`${where}: ${msg}`);

const STEP_KEY = /^[a-z0-9][a-z0-9.-]{0,47}$/;
const AGENTS = ['support', 'sales', 'finance', 'desk'];
// section 5's closed list (kept in step with DEMO_KEYS in examples/record.py); the optional keys may be absent
const DEMO_KEYS = {
  'source-withdrawal-python': {
    need: [
      'all.header', 'all.model', 's1.source', ...AGENTS.map((a) => `s2.use.${a}`), 's3.lineage', 's3.trace', 's4.plan', 's5.affected',
      's6.approve', ...AGENTS.slice(0, 3).map((a) => `s6.apply.${a}`), 's6.channels', 's7.check1', ...AGENTS.map((a) => `s7.ask.r1.${a}`),
      's7.sighting', 's7.check2', 's7.plan2', ...AGENTS.map((a) => `s7.ask.r2.${a}`), 's7.check3', 'b.plan', 'b.apply',
      ...AGENTS.map((a) => `b.ask.${a}`), 'b.check', 's8.verify', 's8.bundle', 's8.bundle.nokey', 's8.tamper', 's8.restore',
    ],
    optional: ['s7.sighting.grounding'],
    artifacts: ['lineage.source', 'pack'],
  },
};
const PACK_FILES = ['ledger/log/entries.jsonl', 'key.pub', 'bundle-source/receipts.jsonl', 'README.txt', 'SHA256SUMS'];

// the entries of a zip file by name, read from its central directory (stored or deflated; no other method is used)
function readZip(buf) {
  let e = buf.length - 22;
  while (e >= 0 && buf.readUInt32LE(e) !== 0x06054b50) e--;
  if (e < 0) throw new Error('not a zip file');
  const files = new Map();
  let at = buf.readUInt32LE(e + 16);
  for (let i = buf.readUInt16LE(e + 10); i > 0; i--) {
    if (buf.readUInt32LE(at) !== 0x02014b50) throw new Error('bad central directory');
    const method = buf.readUInt16LE(at + 10), size = buf.readUInt32LE(at + 20), local = buf.readUInt32LE(at + 42);
    const nameLen = buf.readUInt16LE(at + 28), skip = buf.readUInt16LE(at + 30) + buf.readUInt16LE(at + 32);
    const name = buf.toString('utf8', at + 46, at + 46 + nameLen);
    const start = local + 30 + buf.readUInt16LE(local + 26) + buf.readUInt16LE(local + 28);
    const raw = buf.subarray(start, start + size);
    if (method !== 0 && method !== 8) throw new Error(`${name}: compression method ${method}`);
    files.set(name, method === 8 ? zlib.inflateRawSync(raw) : raw);
    at += 46 + nameLen + skip;
  }
  return files;
}

function checkPack(where, file) {
  let z;
  try {
    z = readZip(fs.readFileSync(file));
  } catch (e) {
    return bad(where, `pack is not readable (${e.message})`);
  }
  const names = [...z.keys()];
  for (const n of PACK_FILES) if (!z.has(n)) bad(where, `pack lacks ${n}`);
  if (!names.some((n) => /^lineage-[\w.-]+\.html$/.test(n))) bad(where, 'pack lacks its lineage-*.html viewer file');
  const sums = z.get('SHA256SUMS')?.toString('utf8') ?? '';
  const listed = new Set();
  for (const line of sums.split('\n').filter(Boolean)) {
    const m = line.match(/^([0-9a-f]{64}) {2}(\S.*)$/);
    const body = m && z.get(m[2]);
    if (!m) bad(where, `SHA256SUMS line is not "<sha256>  <path>": ${line}`);
    else if (!body) bad(where, `SHA256SUMS names ${m[2]}, which the pack lacks`);
    else if (crypto.createHash('sha256').update(body).digest('hex') !== m[1]) bad(where, `SHA256SUMS does not match ${m[2]}`);
    if (m) listed.add(m[2]);
  }
  for (const n of names) if (n !== 'SHA256SUMS' && !n.endsWith('/') && !listed.has(n)) bad(where, `SHA256SUMS does not list ${n}`);
  const user = os.userInfo().username;
  for (const [n, body] of z) {
    if (/^(\/|[A-Za-z]:|.*\.\.)/.test(n)) bad(where, `pack entry name ${n} is not a relative path`);
    const text = body.toString('utf8');
    for (const re of PRIVATE) {
      const m = text.match(re);
      if (m) bad(where, `pack file ${n} holds ${re.source.startsWith('[') ? 'an email' : 'an absolute path'}: ${m[0]}`);
    }
    if (user.length >= 4 && new RegExp(`\\b${user.replace(/[^\w]/g, '\\$&')}\\b`).test(text)) bad(where, `pack file ${n} holds the user name`);
  }
}

// step keys, then artifacts, of one recording (r is parsed, file is its name)
function checkKeysAndArtifacts(file, r) {
  const keys = r.steps.map((s) => s.key);
  const keyed = keys.filter((k) => k !== undefined);
  const demo = DEMO_KEYS[r.example];
  if (keyed.length && keyed.length !== keys.length) bad(file, `${keys.length - keyed.length} of ${keys.length} steps have no key`);
  for (const k of new Set(keyed)) {
    if (!STEP_KEY.test(k)) bad(file, `step key "${k}" does not match ${STEP_KEY}`);
    if (keyed.filter((x) => x === k).length > 1) bad(file, `step key "${k}" is used twice`);
  }
  if (demo) {
    if (!keyed.length) bad(file, 'has no step keys; the page needs them');
    for (const k of demo.need) if (!keyed.includes(k)) bad(file, `step key "${k}" is missing`);
    for (const k of keyed) if (!demo.need.includes(k) && !demo.optional.includes(k)) bad(file, `step key "${k}" is not in the design's list`);
  }
  const arts = r.artifacts ?? [];
  if (demo) for (const k of demo.artifacts) if (!arts.some((a) => a.key === k)) bad(file, `artifact "${k}" is missing`);
  for (const a of arts) {
    const at = `${file} artifact "${a.key}"`;
    if (!STEP_KEY.test(a.key)) bad(at, `key does not match ${STEP_KEY}`);
    if (arts.filter((x) => x.key === a.key).length > 1) bad(at, 'key is used twice');
    if (a.kind === 'pack' && a.subject !== null) bad(at, 'a pack has no subject');
    if (a.kind === 'lineage' && !a.subject) bad(at, 'a lineage page names its subject');
    if (!/^[0-9a-f]{64}$/.test(a.sha256)) bad(at, 'sha256 is not 64 lower-case hex digits');
    if (/^\/|\.\./.test(a.path)) bad(at, `path ${a.path} is not relative to public/`);
    if (fixture) continue; // the fixtures name files that are not on disk
    const p = path.join(site, 'public', a.path);
    if (!fs.existsSync(p)) {
      bad(at, `file public/${a.path} is missing`);
      continue;
    }
    const data = fs.readFileSync(p);
    if (data.length !== a.bytes) bad(at, `public/${a.path} is ${data.length} bytes, the recording says ${a.bytes}`);
    if (crypto.createHash('sha256').update(data).digest('hex') !== a.sha256) bad(at, `public/${a.path} does not match the recorded sha256`);
    if (a.kind === 'pack') checkPack(at, p);
  }
  // the story: same keys, same order; a keyed step whose selectors matched something
  const sf = path.join(examplesDir, 'stories', `${r.example}.json`);
  if (!fs.existsSync(sf)) return;
  const story = JSON.parse(fs.readFileSync(sf, 'utf8'));
  if (!keyed.length && !story.steps.some((s) => s.key)) return;
  const sk = story.steps.map((s) => s.key);
  if (sk.length !== keys.length || sk.some((k, i) => k !== keys[i])) bad(file, `step keys differ from examples/stories/${r.example}.json (same keys, same order)`);
  story.steps.forEach((s, i) => {
    const got = r.steps[i];
    if (got && (s.line || s.receipt) && !got.lines.length && !got.receipts.length) bad(file, `step "${got.key}" resolved no line and no receipt`);
  });
  const ak = (story.artifacts ?? []).map((a) => a.key);
  if (ak.length !== arts.length || ak.some((k, i) => k !== arts[i].key)) bad(file, `artifacts differ from examples/stories/${r.example}.json`);
}

// the subset of JSON Schema the recording schema uses: type, enum, required, properties, items, additionalProperties
function validate(schema, v, at) {
  const kind = v === null ? 'null' : Array.isArray(v) ? 'array' : Number.isInteger(v) ? 'integer' : typeof v;
  if (schema.type) {
    const ok = [schema.type].flat().some((t) => t === kind || (t === 'number' && kind === 'integer'));
    if (!ok) return bad(at, `expected ${[schema.type].flat().join(' or ')}, got ${kind}`);
  }
  if (schema.enum && !schema.enum.includes(v)) bad(at, `${JSON.stringify(v)} is not one of ${schema.enum.join(', ')}`);
  if (kind === 'object') {
    for (const k of schema.required ?? []) if (!(k in v)) bad(at, `missing "${k}"`);
    for (const [k, x] of Object.entries(v)) {
      if (schema.properties?.[k]) validate(schema.properties[k], x, `${at}.${k}`);
      else if (schema.additionalProperties === false) bad(at, `unexpected "${k}"`);
    }
  }
  if (kind === 'array' && schema.items) v.forEach((x, i) => validate(schema.items, x, `${at}[${i}]`));
}

const schema = fs.existsSync(schemaFile) ? JSON.parse(fs.readFileSync(schemaFile, 'utf8')) : null;
if (!schema) console.warn(`note: ${schemaFile} not found; the schema check is skipped, the guard still runs`);

if (!fs.existsSync(dir)) {
  console.error(`check-recordings: ${dir} does not exist`);
  process.exit(1);
}
const files = fs.readdirSync(dir).filter((f) => f.endsWith('.json') && f !== 'index.json').sort();
const recs = new Map();
// no absolute path outside <root>, no user name, no email (the recorder checks the same)
const PRIVATE = [/(?<![\w<.])\/(?:Users|home|private|tmp|var|root)\//, /[\w.+-]+@[\w-]+\.[\w.-]+/];

for (const f of files) {
  const file = path.join(dir, f);
  const text = fs.readFileSync(file, 'utf8');
  let json;
  try {
    json = JSON.parse(text);
  } catch (e) {
    bad(f, `not JSON (${e.message})`);
    continue;
  }
  if (schema) validate(schema, json, f);
  try {
    const r = parseRecording(json);
    if (f !== `${r.example}.json`) bad(f, `names example "${r.example}"`);
    recs.set(r.example, r);
    if (r.steps.length === 0) bad(f, 'has no steps');
    checkKeysAndArtifacts(f, r);
    if (r.output.length > 400) bad(f, `${r.output.length} output lines, over 400`);
    if (r.lineage) for (const rel of [r.lineage.html, r.lineage.json]) if (!fixture && !fs.existsSync(path.join(site, 'public', rel))) bad(f, `lineage file public/${rel} is missing`);
  } catch (e) {
    bad(f, e.message);
  }
  if (Buffer.byteLength(text) > 200 * 1024) bad(f, 'larger than 200 KB');
  for (const re of PRIVATE) {
    const m = text.match(re);
    if (m) bad(f, `holds ${re.source.startsWith('[') ? 'an email' : 'an absolute path'}: ${m[0]}`);
  }
}

const onDisk = fs.existsSync(examplesDir)
  ? fs.readdirSync(examplesDir, { withFileTypes: true }).filter((e) => e.isDirectory() && e.name !== 'stories' && !/^[._]/.test(e.name)).map((e) => e.name)
  : [];

if (fixture) {
  for (const name of recs.keys()) if (!onDisk.includes(name)) bad(name, `no examples/${name} directory`);
  console.log(`fixture mode (${dir} has no index.json): ${recs.size} recordings checked`);
} else {
  let index = [];
  try {
    index = JSON.parse(fs.readFileSync(path.join(dir, 'index.json'), 'utf8'));
  } catch (e) {
    bad('index.json', `not JSON (${e.message})`);
  }
  const names = new Set(index.map((e) => e.example));
  if (names.size !== index.length) bad('index.json', 'lists an example twice');
  for (const e of index) {
    const r = recs.get(e.example);
    if (!r) bad('index.json', `lists "${e.example}", which has no recording file`);
    else if (!isDeepStrictEqual(norm(e), norm(indexEntry(r))))
      bad('index.json', `entry "${e.example}" does not match its recording (stale: regenerate with examples/record.py --write)`);
  }
  for (const name of recs.keys()) if (!names.has(name)) bad(name, 'is missing from index.json');
  for (const name of onDisk) if (!recs.has(name)) bad(name, `examples/${name} has no recording (stale: run examples/record.py --write --only ${name})`);
  for (const name of recs.keys()) if (!onDisk.includes(name)) bad(name, `has a recording but no examples/${name} directory`);
  console.log(`${recs.size} recordings, ${index.length} index entries, ${onDisk.length} examples on disk`);
}

if (errors.length) {
  for (const e of errors) console.error(`FAIL ${e}`);
  process.exit(1);
}
console.log('check-recordings: ok');
