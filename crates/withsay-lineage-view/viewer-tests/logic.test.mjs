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
const { reduce, visible, chain, parseFragment, formatFragment, initState, seqList, vis } = ctx;

const fx = (name) =>
  JSON.parse(fs.readFileSync(path.join(here, '..', '..', '..', 'spec', 'lineage', 'fixtures', name + '.json'), 'utf8'));
const j = (v) => JSON.parse(JSON.stringify(v)); // strip the foreign-realm prototypes of vm objects

const claim = fx('claim-struck');
const source = fx('source-found');
const idx = (doc, id) => doc.nodes.findIndex((n) => n.id === id);

test('the file loads with no DOM and exports the pure functions', () => {
  for (const f of [reduce, visible, chain, parseFragment, formatFragment, initState]) assert.equal(typeof f, 'function');
});

test('reduce: every action', () => {
  const s0 = j(initState());
  assert.deepEqual(j(reduce(s0, { t: 'select', k: 3 }, claim)).sel, 3);
  assert.equal(reduce(s0, { t: 'select', k: 9999 }, claim).sel, null, 'out of range is ignored');
  assert.equal(reduce(s0, { t: 'select', k: -1 }, claim).sel, null);
  assert.equal(reduce(reduce(s0, { t: 'select', k: 3 }, claim), { t: 'clear' }, claim).sel, null);
  // move: from nothing, down selects the first, up selects the last; both clamp
  assert.equal(reduce(s0, { t: 'move', d: 1 }, claim).sel, 0);
  assert.equal(reduce(s0, { t: 'move', d: -1 }, claim).sel, claim.nodes.length - 1);
  const last = { ...s0, sel: claim.nodes.length - 1 };
  assert.equal(reduce(last, { t: 'move', d: 1 }, claim).sel, claim.nodes.length - 1);
  assert.equal(reduce(s0, { t: 'mode', mode: 'story' }, claim).mode, 'story');
  assert.equal(reduce(s0, { t: 'mode', mode: 'bogus' }, claim).mode, 'graph');
  assert.equal(reduce(s0, { t: 'at', at: 5 }, claim).at, 5);
  assert.equal(reduce({ ...s0, at: 5 }, { t: 'at', at: null }, claim).at, null);
  assert.equal(reduce(s0, { t: 'theme', v: 'dark' }, claim).theme, 'dark');
  assert.equal(reduce({ ...s0, theme: 'dark' }, { t: 'theme', v: 'purple' }, claim).theme, null);
  const toggled = reduce(s0, { t: 'toggle', group: 'stage', value: 'found' }, claim);
  assert.deepEqual(j(toggled.hide.stage), ['found']);
  assert.deepEqual(j(reduce(toggled, { t: 'toggle', group: 'stage', value: 'found' }, claim).hide.stage), []);
  assert.equal(reduce(s0, { t: 'toggle', group: 'nope', value: 'x' }, claim).hide.nope, undefined);
  assert.equal(reduce(s0, { t: 'text', v: 'abc' }, claim).text, 'abc');
  assert.equal(reduce(s0, { t: 'text', v: 'x'.repeat(1000) }, claim).text.length, 200);
  assert.equal(reduce(s0, { t: 'only', v: true }, claim).only, true);
  assert.equal(reduce(s0, { t: 'zoom', v: '100' }, claim).zoom, '100');
  assert.equal(reduce(s0, { t: 'zoom', v: 'huge' }, claim).zoom, 'fit');
  assert.equal(reduce(s0, { t: 'step', d: 1 }, claim).step, 1);
  assert.equal(reduce(s0, { t: 'step', d: -1 }, claim).step, 0, 'clamped at the first step');
  assert.equal(reduce(s0, { t: 'step', n: 99 }, claim).step, claim.story.length - 1);
  assert.equal(reduce(s0, { t: 'play', v: true }, claim).playing, true);
  const dirty = { ...s0, text: 'q', only: true, at: 4, playing: true, hide: { stage: ['now'], cls: [], standing: [] } };
  const reset = reduce(dirty, { t: 'reset' }, claim);
  assert.deepEqual(j({ t: reset.text, o: reset.only, a: reset.at, p: reset.playing, h: reset.hide }), {
    t: '', o: false, a: null, p: false, h: { stage: [], cls: [], standing: [] },
  });
  assert.equal(reduce(s0, { t: 'unknown' }, claim), s0, 'an unknown action returns the same state');
});

test('reduce does not mutate its input', () => {
  const s0 = initState();
  const before = JSON.stringify(s0);
  reduce(s0, { t: 'toggle', group: 'stage', value: 'now' }, claim);
  reduce(s0, { t: 'select', k: 1 }, claim);
  assert.equal(JSON.stringify(s0), before);
});

test('atstep walks the distinct seq values and ends at "all recorded"', () => {
  const seqs = j(seqList(claim));
  assert.deepEqual(seqs, [...new Set(claim.nodes.map((n) => n.seq))].sort((a, b) => a - b));
  let s = initState();
  s = reduce(s, { t: 'atstep', d: -1 }, claim);
  assert.equal(s.at, seqs[seqs.length - 2]);
  for (let i = 0; i < 20; i++) s = reduce(s, { t: 'atstep', d: -1 }, claim);
  assert.equal(s.at, seqs[0]);
  for (let i = 0; i < 20; i++) s = reduce(s, { t: 'atstep', d: 1 }, claim);
  assert.equal(s.at, null);
});

test('visible never hides a gap node of a visible owner', () => {
  for (const doc of [claim, source]) {
    const ids = new Map(doc.nodes.map((n, k) => [n.id, k]));
    // hide everything the filters can hide, then keep one owner
    const hideAll = { ...initState(), hide: { stage: ['origin', 'found', 'action'], cls: [], standing: [] } };
    const lit = visible(doc, hideAll);
    doc.nodes.forEach((n, k) => {
      if (n.kind !== 'gap') return;
      const owners = doc.edges.filter((e) => e.kind === 'gap' && e.to === n.id).map((e) => ids.get(e.from));
      const ownerLit = owners.some((o) => lit[o] === true);
      assert.equal(lit[k], owners.length === 0 || ownerLit, n.id);
    });
    // no filter at all: everything is lit
    assert.ok(visible(doc, initState()).every((x) => x === true));
    // a text filter that matches nothing dims every non-gap node, and so every owned gap node
    const none = visible(doc, { ...initState(), text: 'zzzz-no-such-text' });
    doc.nodes.forEach((n, k) => {
      if (n.kind !== 'gap') assert.equal(none[k], false);
    });
  }
  // a gap whose owner is lit stays lit even when the gap's own stage is hidden
  const k = idx(claim, 'gap:block_not_recorded:claim:01JF3M8Q2T5V7W9X1Y2Z3A4B5D');
  const lit = visible(claim, { ...initState(), hide: { stage: ['output'], cls: [], standing: [] } });
  assert.equal(lit[k], true);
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

test('fragment: parse and format round-trip, and bad input is dropped', () => {
  const s = { ...initState(), sel: 7, mode: 'story', at: 12, theme: 'dark' };
  assert.equal(formatFragment(s), 'n=7&mode=story&at=12&theme=dark');
  const p = j(parseFragment('#' + formatFragment(s)));
  assert.deepEqual(p, { sel: 7, mode: 'story', at: 12, theme: 'dark' });
  assert.equal(formatFragment(initState()), '');
  assert.deepEqual(j(parseFragment('')), {});
  assert.deepEqual(j(parseFragment('#n=abc&mode=<script>&at=-1&theme=green&x=1&n=')), {});
  assert.deepEqual(j(parseFragment('#n=3&n=4')), { sel: 4 }, 'the last valid value wins');
  assert.deepEqual(j(parseFragment('#mode=audit')), { mode: 'audit' });
});

test('vis makes invisible characters visible', () => {
  assert.equal(vis('a‮b​c\u0000d'), 'a\\u{202E}b\\u{200B}c\\u{0}d');
  assert.equal(vis('plain <b>'), 'plain <b>');
});
