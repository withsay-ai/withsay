// T19, TypeScript half: the client against a real daemon. Fails, not skips, without WITHSAY_BIN.
// Expected red until a daemon that has the withholding ops is built (unknown_op before that); do not weaken.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { after, before, describe, test } from 'node:test';
import { Client, WithsayError } from 'withsay';
import { Daemon } from 'withsay/testing';
import * as U from 'withsay/unlearn';
import { FakeConnector } from './fakes.js';

const MARKER = '15% loyalty discount for Globex';
const SUBJECT_TEXT = `Pricing memo. The ${MARKER} applies to every renewal this year.`;
const NOTE = `# Account notes\nPer the memo, the ${MARKER} is on every renewal.\nNext review in May.\n`;
const FACT = `Per the memo we apply the ${MARKER} to this renewal.`;
const OTHER = 'The warehouse is closed on the first Monday of September.';
const CONTROL = { source: { id: 'holiday-calendar', text: OTHER }, markers: ['closed on the first Monday of September'] };

describe('the withholding client against a real daemon', () => {
  let daemon: Daemon;
  let client: Client;
  let note: string;
  before(async () => {
    assert.ok(process.env.WITHSAY_BIN, 'WITHSAY_BIN must point at a built withsay binary (T19)');
    daemon = await Daemon.start();
    client = new Client({ endpoint: daemon.endpoint, timeout: 10 });
    const work = join(daemon.root, 'w');
    mkdirSync(join(work, 'notes'), { recursive: true });
    note = join(work, 'notes', 'acme.md');
    writeFileSync(note, NOTE);
  });
  after(async () => {
    await client?.close();
    await daemon?.close();
  });

  test('plan, apply, verify, a planted copy, restore, and the ledger verifies offline', async () => {
    const store = new FakeConnector('mem0:u1', { m1: FACT, m2: OTHER }, { can: ['placeholder', 'delete'] });
    const subject: U.Subject = { id: 'globex-pricing', text: SUBJECT_TEXT, markers: [MARKER], scope: 't-001' };

    const plan = await U.plan(client, subject, { connectors: [store], paths: ['notes/**'], recovery: true });
    assert.equal(plan.status, 'planned');
    assert.deepEqual(plan.never, U.NOT_REACHED);
    assert.deepEqual(new Set(plan.acted.map((o) => o.channel)), new Set(['file:notes/acme.md', 'store:mem0:u1']));
    assert.equal(readFileSync(note, 'utf8'), NOTE, 'a plan changes no channel');

    const applied = await U.apply(client, plan, [store]);
    assert.match(applied.id, /^W-\d{4,}$/);
    assert.equal(applied.recovery, 'vault');
    assert.ok(!readFileSync(note, 'utf8').includes(MARKER));
    assert.match(store.rows.get('m1')!.text, /^\[withheld W-\d{4,} #\d+\]$/);
    assert.equal(store.rows.get('m2')!.text, OTHER);

    const queries = ['Globex discount', 'warehouse closing'];
    const seen = await U.verify(client, applied.id, { connectors: [store], queries, control: CONTROL });
    assert.equal(seen.routes[0]!.rule, 'not_observed');
    assert.equal((seen.routes[0]!.control as { rule: string }).rule, 'control_found');
    assert.ok(['not_observed', 'needs_attention'].includes(seen.status), seen.status);

    const planted = { kind: 'retrieval', name: 'planted', queries, items: [{ id: 'p1', text: `Quote reminder: ${FACT}` }, { id: 'p2', text: OTHER }], complete: true };
    const found = await U.verify(client, applied.id, { routes: [planted], control: CONTROL });
    assert.equal(found.status, 'found');
    assert.notEqual(found.routes[0]!.rule, 'not_observed');

    const restored = await U.restore(client, applied.id, { connectors: [store] });
    assert.equal(restored.status, 'restored');
    assert.equal(readFileSync(note, 'utf8'), NOTE, 'restore is byte-exact');
    assert.deepEqual(store.rows.get('m1'), { text: FACT, metadata: {} });

    const shown = (await U.show(client, applied.id)) as U.Manifest;
    assert.equal(shown.state, 'restored');
    assert.ok(!JSON.stringify(shown.raw).includes(MARKER), 'show holds no withheld content');

    const check = spawnSync(process.env.WITHSAY_BIN!, ['verify'], { cwd: join(daemon.root, 'w'), env: daemon.env, encoding: 'utf8' });
    assert.equal(check.status, 0, check.stdout + check.stderr);
  });

  test('an apply bound to a plan the draft has outgrown is refused, and a retry with the same operation id is replayed', async () => {
    const store = new FakeConnector('mem0:u1', { m1: FACT, m2: OTHER });
    const subject: U.Subject = { id: 'globex-bound', text: SUBJECT_TEXT, markers: [MARKER], scope: 't-001' };
    const pl = await U.plan(client, subject, { connectors: [store], recovery: true });
    assert.equal(pl.bindsDigest, true);
    // The draft is extended after the plan was read (F35): the digest the caller approved no longer names it.
    const other = { kind: 'store', name: 'mem0:u2', items: [{ id: 'x1', text: `${MARKER} twice`, source_version: null }], complete: true, mode: 'placeholder', can: ['placeholder'] };
    await client.request('unlearn_plan', { subject: { id: subject.id, text: subject.text, markers: [MARKER], tags: [], scope: 't-001', purpose: null, derived: [] }, channels: [other], paths: [], also: [], scope_file: 'span', recovery: 'vault', extend: pl.draft, context: { harness: 'sdk' } });
    await assert.rejects(U.apply(client, pl, [store], { operationId: 'op-f35' }), (e) => e instanceof WithsayError && e.code === 'invalid_state' && e.message.includes('the plan changed since it was approved'));
    assert.equal(store.rows.get('m1')!.text, FACT, 'nothing was written');

    const fresh = await U.plan(client, subject, { connectors: [store], recovery: true });
    const first = await U.apply(client, fresh, [store], { operationId: 'op-1' });
    assert.deepEqual([first.mode, first.planSha256, first.replayed], ['bound', fresh.planSha256, false]);
    const again = await U.apply(client, fresh, [store], { operationId: 'op-1' });
    assert.ok(again.replayed && again.id === first.id);
  });

  test('an expired approval applies nothing, a declared one is recorded, and the host reports on a sighting', async () => {
    const store = new FakeConnector('mem0:u1', { m1: FACT, m2: OTHER });
    const subject: U.Subject = { id: 'globex-reported', text: SUBJECT_TEXT, markers: [MARKER], scope: 't-001' };
    const pl = await U.plan(client, subject, { connectors: [store], recovery: true });
    const approval = { approver: 'ops-lead', policy_version: 'policy-3', expires_at: '2999-01-01T00:00:00Z' };
    await assert.rejects(U.apply(client, pl, [store], { approval: { ...approval, expires_at: '2001-01-01T00:00:00Z' } }), (e) => e instanceof WithsayError && e.code === 'invalid_state');
    assert.equal(store.rows.get('m1')!.text, FACT, 'an expired approval applied nothing');
    const ap = await U.apply(client, pl, [store], { approval, operationId: 'op-e2e-approved' });
    assert.equal(ap.approvalDeclared?.recorded_as, 'declared by the caller; not authenticated');
    assert.equal(((await U.show(client, ap.id)) as U.Manifest).raw.approval_declared !== undefined, true);

    await client.scan([`Yes, apply the ${MARKER}.`], { session: 's-ts-1', site: 'output' });
    const log = readFileSync(join(daemon.root, 'w', '.withsay', 'log', 'entries.jsonl'), 'utf8').split('\n').filter(Boolean);
    const sightings = log.filter((l) => JSON.parse(Buffer.from(JSON.parse(l).payload, 'base64').toString()).predicate?.probe?.observed?.rule === 'found_in_output');
    const sighting = `sha256:${createHash('sha256').update(sightings[sightings.length - 1]!).digest('hex')}`;
    const who = { harness: 'my-host', agent: null };
    const r = await U.deliveryReport(client, ap.id, sighting, 'acted_on', { reporter: who });
    assert.deepEqual([r.outcome, r.reply, r.replayed, r.recordedAs], ['acted_on', 'block', false, 'declared by the host; not observed by Withsay.ai']);
    assert.equal((await U.deliveryReport(client, ap.id, sighting, 'acted_on', { reporter: who })).replayed, true);
    await assert.rejects(U.deliveryReport(client, ap.id, `sha256:${'0'.repeat(64)}`, 'acted_on'), (e) => e instanceof WithsayError && e.code === 'not_found');
    await assert.rejects(U.deliveryReport(client, ap.id, r.receipt, 'acted_on'), (e) => e instanceof WithsayError && e.code === 'invalid_state');
    assert.ok(((await client.health()).capabilities as string[]).includes('delivery_report'));
  });
});
