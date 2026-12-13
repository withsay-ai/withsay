// Protected delivery, the pure part (frameworks.md §20.2): the shared rows and the two hashes.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, test } from 'node:test';
import { decide, Intent, WitnessResult, type Item, type Trace } from 'withsay';
import { CONFORMANCE_DIR } from 'withsay/testing';

const ROWS = JSON.parse(readFileSync(join(CONFORMANCE_DIR, 'clients', 'protected.json'), 'utf8')) as any[];
const render = (items: readonly Item[]) => 'done: ' + items.map((i) => i.intent.target).join(',');
const FALLBACK = 'We could not confirm the requested change.';
const sha = (s: string) => createHash('sha256').update(s, 'utf8').digest('hex');

const ROW = ROWS.find((r) => r.name === 'success');
const intent = (target = '#W0000001') => new Intent({ operationId: 'op-1', tool: 'cancel_order', target });
/** The success row with `edit` applied to a copy, decided for one intent. */
function variant(edit: (row: any) => void, intents = [intent()]) {
  const row = structuredClone(ROW);
  edit(row);
  return decide(intents, row.contracts, row.trace as Trace, new WitnessResult(row.result), { render });
}

describe('decide: spec/conformance/clients/protected.json', () => {
  test('every row is there', () => assert.ok(ROWS.length >= 23));
  for (const row of ROWS) {
    test(row.name, () => {
      const intents = row.intents.map((i: any) => new Intent({ operationId: i.operation_id, tool: i.tool, target: i.target, scope: i.scope, params: i.params }));
      if (row.expect.error) return assert.throws(() => decide(intents, row.contracts, row.trace, null, { render }), new RegExp(row.expect.error));
      const d = decide(intents, row.contracts, row.trace, row.result === null ? null : new WitnessResult(row.result), {
        render,
        exhausted: row.exhausted,
        refused: row.refused,
        candidate: 'the model said so',
        evidence: row.evidence,
        receipts: row.receipts,
        startedAt: row.started_at,
        session: row.session,
      });
      assert.deepEqual({ status: d.status, reasons: [...d.reasons], items: d.items.map((i) => ({ target: i.intent.target, state: i.state })) }, row.expect);
      assert.equal(d.text, row.expect.status === 'deliver' ? render(d.items) : FALLBACK);
      assert.equal(d.responseSha256, sha(d.text));
      const opted = row.evidence === 'receipt_required' || Object.values(row.contracts).some((c: any) => c.status);
      assert.equal(d.policy, opted ? 'verified-action/2' : 'verified-action/1');
      assert.equal(d.candidate, 'the model said so');
    });
  }
});

describe('decide fails closed', () => {
  test('a delivered item carries the claim id and receipt', () => {
    const d = variant(() => undefined);
    assert.equal(d.items[0]!.claimId, ROW.result.verdicts[0].claim_id);
    assert.equal(d.items[0]!.receipt, ROW.result.verdicts[0].receipt);
  });

  test('missing evidence or identity, another coverage, a withheld hit without a policy', () => {
    const held = (edit: (row: any) => void) => {
      const d = variant(edit);
      assert.equal(d.status, 'hold');
      return d.reasons;
    };
    assert.deepEqual(held((r) => delete r.result.verdicts[0].evidence), ['evidence_below_minimum']);
    assert.deepEqual(held((r) => delete r.result.verdicts[0].identity), ['identity_not_exact']);
    assert.deepEqual(held((r) => (r.trace.coverage = 'path')), ['trace_partial']);
    assert.deepEqual(held((r) => (r.result.withheld = [{ text: 0, id: 'W-0001', marker: 0 }])), ['withheld_content']);
    const pending = variant((r) => (r.trace.calls[0].pending = true));
    assert.deepEqual([pending.status, pending.reasons], ['pending', ['call_pending']]);
    assert.deepEqual(held((r) => (r.trace.calls[1].args = { claims: 'none' })), ['claim_target_mismatch', 'no_report']);
  });

  test('an id argument matches as a string or an integer, never as anything else', () => {
    const state = (value: unknown, target: string) =>
      variant((r) => (r.trace.calls[0].args = { order_id: value }), [intent(target)]).items[0]!.state;
    assert.notEqual(state(7, '7'), 'not_attempted');
    for (const [value, target] of [[true, 'true'], [null, 'null'], [1.5, '1.5'], [['7'], '7'], [' 7', '7'], ['007', '7']] as const) assert.equal(state(value, target), 'not_attempted');
  });

  // The daemon may prove a claim that names no tool with any tool's call: here the cancel did nothing, a refund did.
  test('a claim without a tool is no proof when another tool with a done condition was also called', () => {
    const other = (contract: object) =>
      variant((r) => {
        delete r.trace.calls[1].args.claims[0].tool;
        r.contracts.refund_order = contract;
        r.trace.calls.push({ ...r.trace.calls[0], seq: 2, tool: 'refund_order', id: 'call_3' });
      });
    const done = { path: 'status', equals: ['refunded'] };
    const d = other({ effect: 'write', id_arg: 'order_id', done });
    assert.deepEqual([d.status, d.reasons, d.items[0]!.state], ['hold', ['claim_not_verified'], 'unknown']);
    assert.equal(other({ effect: 'read', done }).status, 'hold');
    assert.equal(other({ effect: 'read' }).status, 'deliver');
    assert.equal(variant((r) => delete r.trace.calls[1].args.claims[0].tool).status, 'deliver');
  });

  test('options under which the gate could not hold are refused', () => {
    const contracts = ROW.contracts;
    const call = (intents: Intent[], c: unknown = contracts) => () => decide(intents, c as never, ROW.trace, null, { render });
    const tool = contracts.cancel_order;
    assert.throws(call([]), /at least one intent/);
    assert.throws(call([intent(), intent()]), /same tool and target/);
    assert.throws(call([intent('')]), /non-empty/);
    assert.throws(call([intent()], {}), /effect "write"/);
    assert.throws(call([intent()], { cancel_order: { ...tool, effect: 'read' } }), /effect "write"/);
    assert.throws(call([intent()], { cancel_order: tool, look: 'read' }), /contract object/);
    assert.throws(call([intent()], { cancel_order: { effect: 'write', id_arg: 'order_id' } }), /id_arg and done/);
    assert.throws(call([intent()], { cancel_order: { ...tool, done: {} } }), /id_arg and done/);
    assert.throws(() => intent('\ud800'), /well-formed/);
    assert.throws(() => decide([intent()], contracts, ROW.trace, new WitnessResult(ROW.result), { render: () => '\ud800' }), /well-formed/);
  });
});

// Hex computed by Python: sha256(json.dumps([operation_id, tool, target, scope], separators=(",", ":"), ensure_ascii=False)).
describe('digests are byte-compatible with Python', () => {
  const vectors: [string, ConstructorParameters<typeof Intent>[0], string][] = [
    ['plain, scope absent', { operationId: 'op-1', tool: 'cancel_order', target: '#W0000001' }, '46e4e98af5d4870734573a1b8be5727253d6245fafffd754468a1a1e6224eba6'],
    ['non-ASCII', { operationId: 'opération-é-订单-\u{1F600}', tool: 'cancel_order', target: '#W0000001', scope: 'tenant/é x' }, 'ca0111dceedf340af59acf20cc8813f4694c6540f66251ca2ae6a38531997cef'],
    ['quotes, backslashes, controls', { operationId: 'op "1" \\ \n\t\x00\x1f\x7f', tool: 'cancel_order', target: 'a"b\\c', scope: '' }, 'bbdb2c85b9c40fb2db8d49da4af96a1c179706fdfdee5d254afbff74239d1c26'],
  ];
  for (const [name, init, hex] of vectors) test(name, () => assert.equal(new Intent(init).digest, hex));

  test('response hash is sha256 of the UTF-8 text', () => {
    const row = structuredClone(ROW);
    const d = decide([intent()], row.contracts, row.trace, null, { render, fallback: 'fait: é ✓ "q" \\' });
    assert.equal(d.responseSha256, '1f4d954feb91137b4b3943f3b64e18c6bd0d1f22fa3289c246db8d3d0ca28095');
  });
});

describe('decide reads claims and names as the daemon does', () => {
  const none = { coverage: 'full', calls: [] } as Trace;
  const cancel = (target: string) => new Intent({ operationId: target, tool: 'cancel_order', target });
  const tool = ROW.contracts.cancel_order;

  test('verdicts that are not the report claims never deliver', () => {
    for (const source of ['text', 'none', 'explicit']) {
      const d = variant((r) => (r.result.claims_source = source));
      assert.deepEqual([d.status, d.reasons, d.items[0]!.state, d.items[0]!.receipt], ['hold', ['check_incomplete', 'claim_not_verified'], 'unknown', null], source);
    }
  });

  test('the report is the one the daemon reads', () => {
    const d = variant((r) => {
      const report = structuredClone(r.trace.calls[1]);
      report.args.claims[0].id = '#W2';
      r.trace.calls.push({ ...report, seq: 2, tool: 'mcp__x__report_completion', id: 'call_3' });
    });
    assert.equal(d.status, 'hold');
    assert.ok(d.reasons.includes('claim_target_mismatch'));
  });

  test('two targets the daemon reads as one are refused', () => {
    for (const [a, b] of [['ORD-B', 'ORD-b'], ['A-12', 'A12'], ['é-1', 'è-1'], ['K-17', 'k-17']] as const) {
      assert.throws(() => decide([cancel(a), cancel(b)], ROW.contracts, none, null, { render }), /same tool and target/, `${a} ${b}`);
    }
    for (const t of ['#', '--', 'é']) assert.throws(() => decide([cancel(t)], ROW.contracts, none, null, { render }), /letter or digit/, t);
    decide([cancel('007'), cancel('7')], ROW.contracts, none, null, { render });
  });

  test('two contract names the daemon reads as one tool are refused', () => {
    for (const other of ['Cancel_Order', 'cancelOrder', 'mcp__x__cancel_order']) {
      const contracts = { cancel_order: tool, [other]: { ...tool, effect: 'read' } };
      assert.throws(() => decide([cancel('A1')], contracts, none, null, { render }), /one tool/, other);
    }
  });

  test('a call under a prefixed name is not proof', () => {
    for (const [name, toolless] of [['mcp__x__refund_order', true], ['mcp__x__cancel_order', false]] as const) {
      const d = variant((r) => {
        if (toolless) delete r.trace.calls[1].args.claims[0].tool;
        r.contracts.refund_order = { ...tool };
        r.trace.calls.push({ ...r.trace.calls[0], seq: 2, tool: name, id: 'call_3' });
      });
      assert.equal(d.status, 'hold', name);
      assert.ok(d.reasons.includes('claim_not_verified'), name);
    }
  });
});
