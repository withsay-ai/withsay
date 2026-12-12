import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { checkBundle, checkLedger } from './verify.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const spec = join(here, '..');
const json = (p) => JSON.parse(readFileSync(p, 'utf8'));
const lines = (p) => readFileSync(p, 'utf8').split('\n').filter(Boolean);

// The ledger vectors: `ok` is normative; a failing case must fail at a step the file names.
const led = join(spec, 'vectors', 'ledger');
const exp = json(join(led, 'expected.json'));
for (const [name, want] of Object.entries(exp.cases)) {
  test(`ledger ${name}`, () => {
    const got = checkLedger(join(led, name), exp.trusted);
    assert.equal(got.result === 'holds', want.ok);
    assert.equal(got.uncovered_tail.length, want.unchecked_tail);
    if (!want.ok) {
      const steps = new Set(got.failures.map((f) => f.step));
      assert.ok(want.failed_steps.some((s) => steps.has(s)), `failed at ${[...steps]}, file names ${want.failed_steps}`);
    }
  });
}
test('ledger valid with only key B fails at step 2 (entries 0 to 2 untrusted)', () => {
  const b = 'withsay-ed25519 ' + Buffer.from(exp.vkeys.b.split('+')[2], 'base64').subarray(1).toString('base64');
  const got = checkLedger(join(led, 'valid'), [b]);
  assert.equal(got.result, 'failed');
  assert.ok(got.failures.some((f) => f.step === 2));
});

// The bundle fixtures (WP3): steps 1 and 2, trust, checkpoint and tail equal the Rust --json output committed beside
// them, detail strings included. Steps 3 and 4 are skipped here. `result` is compared too; it agrees on every fixture.
const bdir = join(spec, 'lineage', 'bundles');
for (const name of readdirSync(bdir).filter((n) => !n.endsWith('.md'))) {
  test(`bundle ${name}`, () => {
    const want = json(join(bdir, name, 'expected.json'));
    const got = checkBundle(join(bdir, name, 'bundle'), lines(join(bdir, name, 'keys.txt')));
    for (const i of [0, 1]) assert.deepEqual(got.steps[i], want.steps[i]);
    assert.deepEqual(got.steps.slice(2).map((s) => s.status), ['skipped', 'skipped']);
    assert.deepEqual(got.trust, want.trust);
    assert.deepEqual(got.checkpoint, want.checkpoint);
    assert.deepEqual(got.uncovered_tail, want.uncovered_tail);
    assert.equal(got.result, want.result);
  });
}

test('cli: exit codes and usage', () => {
  const run = (...a) => spawnSync('node', [join(here, 'verify.mjs'), ...a], { encoding: 'utf8' });
  const b = join(bdir, 'own-key', 'bundle');
  assert.equal(run(b).status, 0);
  assert.equal(JSON.parse(run(b).stdout).result, 'signer_unconfirmed');
  assert.equal(run(b, '--require-key').status, 64);
  assert.equal(run().status, 64);
  assert.equal(run(join(bdir, 'changed-byte', 'bundle'), '--key', lines(join(bdir, 'changed-byte', 'keys.txt'))[0]).status, 4);
});

// Hardening (P-O5): the reader refuses what the Rust reader refuses. Each case edits a copy of a fixture bundle.
import { cpSync, mkdtempSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { strictJson } from './verify.mjs';

const mutated = (edit) => {
  const d = mkdtempSync(join(tmpdir(), 'wsv-'));
  cpSync(join(bdir, 'own-key', 'bundle'), d, { recursive: true });
  edit(d);
  try { return checkBundle(d, lines(join(bdir, 'own-key', 'keys.txt'))); } finally { rmSync(d, { recursive: true, force: true }); }
};
const failsAt2 = (got, re) => { assert.equal(got.result, 'failed'); assert.equal(got.steps[1].status, 'failed'); assert.match(got.steps[1].detail, re); };

test('strictJson refuses a repeated key, at any depth', () => {
  assert.deepEqual(strictJson('{"a":[{"b":1},{"b":2}],"c":"x\\"y"}'), { a: [{ b: 1 }, { b: 2 }], c: 'x"y' });
  assert.throws(() => strictJson('{"a":1,"a":2}'), /repeated/);
  assert.throws(() => strictJson('{"a":[{"b":1,"b":1}]}'), /repeated/);
});
for (const [name, text, re] of [
  ['empty object', '{}', /no origin/],
  ['null', 'null', /not a JSON object/],
  ['an array', '[]', /not a JSON object/],
  ['not JSON', '{', /proofs.json/],
]) {
  test(`bundle proofs.json ${name} fails at step 2 without a crash`, () => {
    failsAt2(mutated((d) => writeFileSync(join(d, 'proofs.json'), text)), re);
  });
}
test('bundle proofs.json with a repeated key fails', () => {
  failsAt2(mutated((d) => { const t = readFileSync(join(d, 'proofs.json'), 'utf8'); writeFileSync(join(d, 'proofs.json'), t.replace(/^\{/, '{"size":0,')); }), /repeated/);
});
test('bundle proofs.json with an upper-case hash fails', () => {
  failsAt2(mutated((d) => { const p = json(join(d, 'proofs.json')); p.root = p.root.toUpperCase(); writeFileSync(join(d, 'proofs.json'), JSON.stringify(p)); }), /root/);
});
test('bundle with receipts.jsonl lines swapped fails', () => {
  const got = mutated((d) => { const l = lines(join(d, 'receipts.jsonl')); assert.ok(l.length > 1); [l[0], l[1]] = [l[1], l[0]]; writeFileSync(join(d, 'receipts.jsonl'), l.join('\n') + '\n'); });
  assert.equal(got.result, 'failed');
  assert.ok(got.steps[1].status === 'failed' || got.steps[0].status === 'failed');
});
test('bundle with a key whose id does not match its name is not trusted', () => {
  const got = mutated((d) => { const p = json(join(d, 'proofs.json')); p.keys = p.keys.map((k) => k.replace(/\+[0-9a-f]{8}\+/, '+00000000+')); writeFileSync(join(d, 'proofs.json'), JSON.stringify(p)); });
  assert.equal(got.result, 'failed');
});
