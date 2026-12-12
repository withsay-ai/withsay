// T12, TypeScript half (frameworks.md §19.6): the helpers against a real daemon. Fails, not skips, without WITHSAY_BIN.
// Expected red until a daemon that has the `revocation_check` op is built (unknown_op before that); do not weaken.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { join } from 'node:path';
import { after, before, describe, test } from 'node:test';
import { Client } from 'withsay';
import { resumeRoute, retrievalRoute, revocationCheck, type Control, type Route, type Withdrawal } from 'withsay/revocation';
import { Daemon } from 'withsay/testing';

const MARKER = '15% loyalty discount for Globex';
const CONTROL_MARKER = 'ship within 5 business days';
const PAST = '2020-01-01T00:00:00Z'; // the daemon's own clock decides: a check after this treats a find as a leak

const withdrawal: Withdrawal = {
  source: { id: 'pricing-agreement', text: `Agreement PA-2026-0042. Globex receives a ${MARKER} on every quote it asks for.` },
  markers: [MARKER, 'PA-2026-0042'],
  tenant: 't-001',
  purpose: 'quotes',
  by: 'legal-ops',
  effective: PAST,
};
const control: Control = { source: { id: 'shipping-terms', text: `Shipping terms: every order ${CONTROL_MARKER} of payment.` }, markers: [CONTROL_MARKER] };

interface Memory {
  id: string;
  text: string;
}
const withLeak: Memory[] = [
  { id: 'm1', text: 'Quote reminder for Globex: apply the 15% loyalty discount for Globex.' },
  { id: 'm2', text: `Delivery note: every order ${CONTROL_MARKER} of payment.` },
  { id: 'm3', text: 'Office plants are watered on Tuesdays.' },
];
const without: Memory[] = withLeak.slice(1);
const store = (rows: Memory[]) => async (_query: string) => rows;
const route = (name: string, rows: Memory[], complete = true) =>
  retrievalRoute(name, store(rows), ['Globex discount', 'shipping time'], { id: (m) => m.id, text: (m) => m.text, complete });

describe('revocation checks against a real daemon', () => {
  let daemon: Daemon;
  let client: Client;
  before(async () => {
    assert.ok(process.env.WITHSAY_BIN, 'WITHSAY_BIN must point at a built withsay binary (T12)');
    daemon = await Daemon.start();
    client = new Client({ endpoint: daemon.endpoint, timeout: 10 });
  });
  after(async () => {
    await client?.close();
    await daemon?.close();
  });

  test('a leak on the retrieval route', async () => {
    const r = await revocationCheck(client, { withdrawal, control, routes: [await route('store:memories/t-001', withLeak, false)], session: 'ts-leak' });
    assert.equal(r.status, 'leak');
    const [one] = r.routes;
    assert.equal(one!.rule, 'leak_marker');
    assert.equal(one!.verdict, 'CONTRADICTED');
    assert.deepEqual(one!.hits.map((h) => h.item), ['m1']);
    assert.match(one!.receipt, /^sha256:/);
  });

  test('not observed, with the routes not observed listed; status is incomplete, never a pass', async () => {
    const routes = [await route('store:memories/t-001', without)];
    const listed = await revocationCheck(client, { withdrawal, control, routes, unobserved: ['vector-index:quotes'], session: 'ts-clear' });
    assert.equal(listed.status, 'incomplete');
    assert.deepEqual(listed.unobserved, ['vector-index:quotes']);
    assert.equal(listed.routes[0]!.rule, 'not_observed');
    assert.equal(listed.routes[0]!.verdict, 'UNVERIFIABLE');
    assert.match(listed.routes[0]!.reason, /^not observed on the tested route/);
    assert.equal(listed.neverObserved.length, 9);
    const none = await revocationCheck(client, { withdrawal, control, routes, session: 'ts-clear' });
    assert.equal(none.status, 'not_observed');
  });

  test('a checkpoint JSON that still holds the source', async () => {
    const checkpoint = { channel_values: { messages: [{ type: 'tool', content: JSON.stringify({ quote: `Applied the ${MARKER} today.` }) }] }, step: 4 };
    const r = await revocationCheck(client, { withdrawal, control, routes: [resumeRoute('checkpoint:thread-42', checkpoint)], session: 'ts-resume' });
    assert.equal(r.status, 'leak');
    assert.equal(r.routes[0]!.kind, 'resume');
    assert.equal(r.routes[0]!.rule, 'leak_marker');
  });

  test('the control is reported as found on the tested route', async () => {
    const routes: Route[] = [await route('store:memories/t-001', without), resumeRoute('checkpoint:thread-43', { note: `Orders ${CONTROL_MARKER}.` })];
    const r = await revocationCheck(client, { withdrawal, control, routes, session: 'ts-control' });
    for (const x of r.routes) {
      assert.equal(x.rule, 'not_observed');
      assert.equal(x.control?.rule, 'control_found');
      assert.equal(x.control?.verdict, 'VERIFIED');
    }
  });

  test('withsay verify exits 0 on the ledger these checks wrote', () => {
    const v = spawnSync(daemon.env.WITHSAY_BIN ?? process.env.WITHSAY_BIN!, ['verify'], { cwd: join(daemon.root, 'w'), env: daemon.env, encoding: 'utf8' });
    assert.equal(v.status, 0, `${v.stdout}${v.stderr}`);
  });
});
