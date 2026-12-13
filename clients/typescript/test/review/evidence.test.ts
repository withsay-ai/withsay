// F05, framework review p.10 (frameworks.md §21.2): the three recording fixtures through `decide`, each a copy of the
// shared `success` row with only the recording result changed.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, test } from 'node:test';
import { decide, Intent, WitnessResult, type DecideOptions, type Item } from 'withsay';
import { CONFORMANCE_DIR } from 'withsay/testing';
import { failsToday } from './fails-today.js';

const ROW = (JSON.parse(readFileSync(join(CONFORMANCE_DIR, 'clients', 'protected.json'), 'utf8')) as any[]).find((r) => r.name === 'success');
const FALLBACK = 'We could not confirm the requested change.';
const render = (items: readonly Item[]) => 'done: ' + items.map((i) => i.intent.target).join(',');

function decided(edit: (result: any) => void, evidence?: 'receipt_required') {
  const row = structuredClone(ROW);
  edit(row.result);
  const intents = row.intents.map((i: any) => new Intent({ operationId: i.operation_id, tool: i.tool, target: i.target }));
  return decide(intents, row.contracts, row.trace, new WitnessResult(row.result), { render, evidence } as DecideOptions);
}
const noReceipt = (result: any) => Object.assign(result.verdicts[0], { receipt: null, index: null, display: null });
const unrecorded = (result: any) => {
  noReceipt(result);
  result.recorded = false;
};

function held(d: ReturnType<typeof decided>, reason: string) {
  assert.equal(d.status, 'hold');
  assert.equal(d.text, FALLBACK);
  assert.ok((d.reasons as readonly string[]).includes(reason), d.reasons.join());
}

describe('F05: a receipt when the policy demands one', () => {
  test('control: recorded, receipt present: deliver', () => {
    const d = decided(() => {});
    assert.equal(d.status, 'deliver');
    assert.equal(d.items[0]!.receipt, 'sha256:ab');
  });

  test('control: the default stays observational, so an unrecorded result still delivers', () => {
    assert.equal(decided(unrecorded).status, 'deliver');
  });

  test('receipt_required: unrecorded holds with recording_failed', failsToday('F05, framework review p.10', () => held(decided(unrecorded, 'receipt_required'), 'recording_failed')));

  test('receipt_required: recorded flag without a receipt holds with missing_receipt', failsToday('F05, framework review p.10', () => held(decided(noReceipt, 'receipt_required'), 'missing_receipt')));
});
