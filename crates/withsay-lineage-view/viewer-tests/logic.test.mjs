// T14: the pure logic of viewer.js, loaded with no DOM (node --test, no dependency).
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const src = fs.readFileSync(path.join(here, '..', 'viewer', 'viewer.js'), 'utf8');
const ctx = vm.createContext({});
vm.runInContext(src, ctx);
const { reduce, chain, parseFragment, formatFragment, initState, vis, stampOf, when, field } = ctx;

const fx = (name) =>
  JSON.parse(fs.readFileSync(path.join(here, '..', '..', '..', 'spec', 'lineage', 'fixtures', name + '.json'), 'utf8'));
const j = (v) => JSON.parse(JSON.stringify(v)); // strip the foreign-realm prototypes of vm objects

const claim = fx('claim-struck');
const source = fx('source-found');
const idx = (doc, id) => doc.nodes.findIndex((n) => n.id === id);

test('the file loads with no DOM and exports the pure functions', () => {
  for (const f of [reduce, chain, parseFragment, formatFragment, initState, vis, stampOf, when]) assert.equal(typeof f, 'function');
});

test('reduce: select toggles, ignores out-of-range numbers, and yields to the walkthrough', () => {
  const s0 = initState();
  assert.equal(reduce(s0, { t: 'select', k: 3 }, claim).sel, 3);
  assert.equal(reduce(reduce(s0, { t: 'select', k: 3 }, claim), { t: 'select', k: 3 }, claim).sel, null, 'the same item twice clears it');
  assert.equal(reduce(s0, { t: 'select', k: 9999 }, claim).sel, null, 'out of range is ignored');
  assert.equal(reduce(s0, { t: 'select', k: -1 }, claim).sel, null);
  assert.equal(reduce(s0, { t: 'select', k: 1.5 }, claim).sel, null);
  assert.equal(reduce(reduce(s0, { t: 'select', k: 3 }, claim), { t: 'clear' }, claim).sel, null);
  // inside the walkthrough the walkthrough owns the highlight
  const walking = reduce(s0, { t: 'go', n: 1 }, claim);
  assert.equal(reduce(walking, { t: 'select', k: 3 }, claim).sel, null);
});

test('reduce: views, steps, play, theme and reset', () => {
  const s0 = initState();
  assert.equal(s0.view, 'trail');
  assert.equal(reduce(s0, { t: 'view', v: 'outline' }, claim).view, 'outline');
  assert.equal(reduce(s0, { t: 'view', v: 'bogus' }, claim).view, 'trail');
  // go: into the walkthrough, clamped, and out
  assert.equal(reduce(s0, { t: 'go', n: 0 }, claim).step, 0);
  assert.equal(reduce(s0, { t: 'go', n: 999 }, claim).step, claim.story.length - 1);
  assert.equal(reduce(reduce(s0, { t: 'go', n: 2 }, claim), { t: 'go', n: -1 }, claim).step, -1);
  assert.equal(reduce(s0, { t: 'go', n: NaN }, claim).step, -1);
  // step: Back stops at the first step, Next at the last; selecting is cleared on entry
  const at0 = reduce(s0, { t: 'go', n: 0 }, claim);
  assert.equal(reduce(at0, { t: 'step', d: -1 }, claim).step, 0);
  const last = reduce(s0, { t: 'go', n: 999 }, claim);
  assert.equal(reduce(last, { t: 'step', d: 1 }, claim).step, claim.story.length - 1);
  assert.equal(reduce({ ...s0, sel: 4 }, { t: 'go', n: 1 }, claim).sel, null);
  // a document with no story has no walkthrough
  assert.equal(reduce(s0, { t: 'go', n: 0 }, { nodes: [], story: [] }).step, -1);
  // play only exists inside the walkthrough and stops at the last step
  assert.equal(reduce(s0, { t: 'play', v: true }, claim).playing, false);
  assert.equal(reduce(at0, { t: 'play', v: true }, claim).playing, true);
  assert.equal(reduce(last, { t: 'play', v: true }, claim).playing, false);
  assert.equal(reduce({ ...at0, playing: true }, { t: 'go', n: -1 }, claim).playing, false, 'leaving stops auto-play');
  assert.equal(reduce(s0, { t: 'theme', v: 'dark' }, claim).theme, 'dark');
  assert.equal(reduce({ ...s0, theme: 'dark' }, { t: 'theme', v: 'purple' }, claim).theme, null);
  const dirty = { ...s0, view: 'evidence', sel: 3, step: 2, playing: true, theme: 'dark' };
  assert.deepEqual(j(reduce(dirty, { t: 'reset' }, claim)), j(initState()));
  assert.equal(reduce(s0, { t: 'unknown' }, claim), s0, 'an unknown action returns the same state');
});

test('reduce does not mutate its input', () => {
  const s0 = initState();
  const before = JSON.stringify(s0);
  reduce(s0, { t: 'select', k: 1 }, claim);
  reduce(s0, { t: 'go', n: 2 }, claim);
  reduce(s0, { t: 'view', v: 'evidence' }, claim);
  assert.equal(JSON.stringify(s0), before);
});

test('chain: ancestors and descendants over edges, plus the node, ascending', () => {
  const occ = idx(claim, 'occ:c3d1b09031a88d40');
  const ids = (doc, list) => list.map((k) => doc.nodes[k].id);
  const c = j(chain(claim, occ));
  assert.deepEqual(c, [...c].sort((a, b) => a - b));
  assert.deepEqual(new Set(ids(claim, c)), new Set([
    'occ:c3d1b09031a88d40',
    'claim:01JF3M8Q2T5V7W9X1Y2Z3A4B5D', // ancestor (found_at); its other children are not in occ's chain
    'gap:files_not_reread', // descendant (gap)
    'loc:5708607b240ce201', // descendant (same_place)
  ]));
  // a leaf with no edges to anything else is its own chain; a missing endpoint is ignored
  const lone = { nodes: [{ id: 'a' }, { id: 'b' }], edges: [{ from: 'a', to: 'zzz' }] };
  assert.deepEqual(j(chain(lone, 0)), [0]);
  // the whole claim reaches its descendants: verdict, erratum, act, locations, gaps
  const all = new Set(ids(claim, j(chain(claim, idx(claim, 'claim:01JF3M8Q2T5V7W9X1Y2Z3A4B5D')))));
  for (const want of ['verdict:2', 'erratum:E-0001', 'act:5', 'loc:5708607b240ce201', 'verdict:9', 'gap:files_not_reread'])
    assert.ok(all.has(want), want);
  // a source document: the check, its route and the declaration are in one chain
  const decl = source.nodes.findIndex((n) => n.kind === 'declaration');
  const reach = new Set(ids(source, j(chain(source, decl))));
  assert.ok([...reach].some((id) => id.startsWith('source:')));
  assert.ok([...reach].some((id) => id.startsWith('check:')));
});

test('stampOf follows the page: a strike, a find, a verification, an unwitnessed route', () => {
  assert.deepEqual(j(stampOf({ tags: ['CONTRADICTED'], standing: 'recorded' })), ['CONTRADICTED', 'c']);
  assert.deepEqual(j(stampOf({ tags: ['leak_marker'], standing: 'recorded' })), ['FOUND', 'c']);
  assert.deepEqual(j(stampOf({ tags: ['leak_tagged'], standing: 'recorded' })), ['FOUND', 'c']);
  assert.deepEqual(j(stampOf({ tags: ['VERIFIED'], standing: 'recorded' })), ['VERIFIED', 'v']);
  assert.deepEqual(j(stampOf({ tags: ['control_found'], standing: 'recorded' })), ['VERIFIED', 'v']);
  assert.deepEqual(j(stampOf({ tags: [], standing: 'not_observed' })), ['UNWITNESSED', 's']);
  assert.equal(stampOf({ tags: ['git.push'], standing: 'recorded' }), null);
  assert.equal(stampOf({ standing: 'local' }), null);
});

test('when: a time is shown only when the ledger gave one, as written unless it has the exact shape', () => {
  const doc = { nodes: [{ seq: 2, evidence: [0] }], evidence: [{ n: 0, time: '2026-12-10T09:20:11Z', time_basis: 'probe' }] };
  assert.equal(when(doc, doc.nodes[0]), '2026-12-10 09:20 UTC');
  doc.evidence[0].time = 'not a time <b>';
  assert.equal(when(doc, doc.nodes[0]), 'not a time <b>');
  doc.evidence[0].time = '1970-01-01T00:00:00Z';
  assert.equal(when(doc, doc.nodes[0]), null);
  doc.evidence[0].time = '2026-12-10T09:20:11Z';
  doc.evidence[0].time_basis = 'none';
  assert.equal(when(doc, doc.nodes[0]), null);
  assert.equal(when({ nodes: [{ seq: 3, evidence: [] }], evidence: [] }, { seq: 3 }), null);
  assert.equal(field({ fields: [['code', 'x']] }, 'code'), 'x');
  assert.equal(field({ fields: [] }, 'code'), null);
});

test('fragment: parse and format round-trip, and bad input is dropped', () => {
  const s = { ...initState(), sel: 7, view: 'outline', step: 3, theme: 'dark' };
  assert.equal(formatFragment(s), 'n=7&view=outline&step=3&theme=dark');
  const p = j(parseFragment('#' + formatFragment(s)));
  assert.deepEqual(p, { sel: 7, view: 'outline', step: 3, theme: 'dark' });
  assert.equal(formatFragment(initState()), '');
  assert.deepEqual(j(parseFragment('')), {});
  assert.deepEqual(j(parseFragment('#n=abc&view=<script>&step=-1&theme=green&x=1&n=')), {});
  assert.deepEqual(j(parseFragment('#n=3&n=4')), { sel: 4 }, 'the last valid value wins');
  assert.deepEqual(j(parseFragment('#view=evidence')), { view: 'evidence' });
  assert.deepEqual(j(parseFragment('#view=graph')), {}, 'the old modes are not views');
});

test('vis makes invisible characters visible', () => {
  assert.equal(vis('a‮b​c\u0000d'), 'a\\u{202E}b\\u{200B}c\\u{0}d');
  assert.equal(vis('plain <b>'), 'plain <b>');
});
