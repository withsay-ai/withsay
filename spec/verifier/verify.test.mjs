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
// them. Steps 3 and 4 are skipped here. `result` is compared too; it agrees on every fixture.
const KNOWN_DIVERGENCE = {
  // Rust step 2 passes this bundle: it checks the proof's own leaf, not the hash of the receipts.jsonl line, which
  // differs here. This verifier hashes the line (spec section 9: the leaves are the envelope lines) and fails step 2.
  'changed-byte': { 2: { status: 'failed', detail: "receipt on line 1: leaf hash of the line differs from the proof's leaf" } },
};
const bdir = join(spec, 'lineage', 'bundles');
for (const name of readdirSync(bdir).filter((n) => !n.endsWith('.md'))) {
  test(`bundle ${name}`, () => {
    const want = json(join(bdir, name, 'expected.json'));
    const got = checkBundle(join(bdir, name, 'bundle'), lines(join(bdir, name, 'keys.txt')));
    for (const i of [0, 1]) assert.deepEqual(got.steps[i], { ...want.steps[i], ...KNOWN_DIVERGENCE[name]?.[i + 1] });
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
