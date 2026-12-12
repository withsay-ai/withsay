// Recordings check (docs/design/lineage.md 11.5):  node scripts/check-recordings.mjs [recordings-dir]
// Every recording passes the build-time guard and the JSON schema; every step's lines and receipts exist; index.json
// matches the files; the set of recordings is the set of directories in examples/. Without data/recordings/index.json
// the hand-written fixtures of spec/recording/fixtures/ are checked instead (fixture mode: each must name an example on disk).
import fs from 'node:fs';
import path from 'node:path';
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
