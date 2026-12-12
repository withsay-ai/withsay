import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync, mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { readback, verifyInclusion } from './anchor.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const vectors = JSON.parse(readFileSync(join(here, '..', 'anchor', 'vectors.json'), 'utf8'));

// The cases the Rust unit test in crates/withsay-ledger/src/readback.rs reads too.
for (const c of vectors.cases) {
  test(`readback vector ${c.name}`, () => {
    const got = readback(c);
    assert.deepEqual(got.checks.filter((k) => k.status === 'fail').map((k) => k.name), c.expect.failed);
    assert.equal(got.result, c.expect.result);
  });
}

test('the vectors are labelled synthetic-seed and cover each lie', () => {
  assert.equal(vectors.label, 'synthetic-seed');
  const names = vectors.cases.map((c) => c.name);
  for (const n of ['wrong_proof', 'wrong_key', 'other_content', 'stale_head', 'truncated_response', 'truncated_body_field']) assert.ok(names.includes(n), n);
});

// RFC 6962 trees of 1 to 9 leaves: every proof holds at its index and at no other.
const H = (...b) => createHash('sha256').update(Buffer.concat(b.map((x) => Buffer.from(x)))).digest();
const split = (n) => { let k = 1; while (k * 2 < n) k *= 2; return k; };
const root = (l) => (l.length === 1 ? l[0] : H([1], root(l.slice(0, split(l.length))), root(l.slice(split(l.length)))));
const path = (l, i) => {
  if (l.length === 1) return [];
  const k = split(l.length);
  return i < k ? [...path(l.slice(0, k), i), root(l.slice(k))] : [...path(l.slice(k), i - k), root(l.slice(0, k))];
};
test('inclusion proofs of trees of 1 to 9 leaves', () => {
  for (let n = 1; n <= 9; n++) {
    const leaves = [...Array(n).keys()].map((i) => H([0], [i]));
    const r = root(leaves);
    for (let i = 0; i < n; i++) {
      assert.ok(verifyInclusion(leaves[i], i, n, path(leaves, i), r), `n=${n} i=${i}`);
      if (n > 1) assert.ok(!verifyInclusion(leaves[i], (i + 1) % n, n, path(leaves, i), r), `wrong index n=${n} i=${i}`);
      assert.ok(!verifyInclusion(leaves[i], i, n, path(leaves, i), H('x')), `wrong root n=${n} i=${i}`);
    }
    assert.ok(!verifyInclusion(leaves[0], n, n, [], r));
  }
});

test('the command line exits 0 for a verified record, 4 for a refused one, 64 without an argument', () => {
  const run = (...a) => spawnSync(process.execPath, [join(here, 'anchor.mjs'), ...a], { encoding: 'utf8' });
  assert.equal(run().status, 64);
  const dir = mkdtempSync(join(tmpdir(), 'anchor-'));
  for (const [name, code] of [['honest', 0], ['wrong_proof', 4]]) {
    const f = join(dir, `${name}.json`);
    writeFileSync(f, JSON.stringify(vectors.cases.find((c) => c.name === name)));
    assert.equal(run(f).status, code, name);
  }
});
