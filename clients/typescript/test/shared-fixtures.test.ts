// spec/conformance/clients/{scan,witness}.json: the TypeScript client decodes them as the fixtures say, and as the Python client does.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { describe, test } from 'node:test';
import { Client, WithsayError, WitnessResult } from 'withsay';
import { CONFORMANCE_DIR, StubServer } from 'withsay/testing';
import { deliveryReport, type DeliveryOutcome } from 'withsay/unlearn';

type Wire = Record<string, any>;
const load = (name: string): Wire[] => JSON.parse(readFileSync(`${CONFORMANCE_DIR}clients/${name}`, 'utf8'));

describe('scan.json', () => {
  for (const row of load('scan.json')) {
    test(`scanDetailed decodes ${row.id}`, async () => {
      const stub = await StubServer.start({
        handlers: {
          unlearn_scan: () => {
            if (row.reply.error) throw new WithsayError(row.reply.error.code, row.reply.error.message);
            return row.reply;
          },
        },
      });
      const client = new Client({ endpoint: stub.endpoint });
      try {
        if (row.expect.error) {
          await assert.rejects(client.scanDetailed(['t']), (e) => e instanceof WithsayError && e.code === row.expect.error);
          return;
        }
        const r = await client.scanDetailed(['t']);
        assert.deepEqual(
          { hits: r.hits, truncated: r.truncated, warnings: r.warnings, complete: r.complete },
          { hits: row.expect.hits, truncated: row.expect.truncated, warnings: row.expect.warnings, complete: row.expect.complete },
        );
        assert.deepEqual(r.reply, row.reply);
        assert.deepEqual(await client.scan(['t']), row.expect.hits, 'scan still returns hits only');
      } finally {
        await client.close();
        await stub.close();
      }
    });
  }
});

describe('witness.json', () => {
  for (const row of load('witness.json')) {
    test(`decodes and round-trips ${row.id}`, () => {
      const r = new WitnessResult(row.result);
      assert.deepEqual(r.toDict(), row.result);
      const ex = row.expect;
      assert.equal(r.guardError, ex.guard_error);
      assert.equal(r.guardTruncated, ex.guard_truncated);
      assert.deepEqual(r.guardWarnings, ex.guard_warnings ?? []);
      assert.deepEqual(r.uncoveredText, ex.uncovered_text ?? []);
      assert.deepEqual(r.unresolved, ex.unresolved);
      assert.equal(r.verdicts.length, ex.verdicts.length);
      ex.verdicts.forEach((want: Wire, i: number) => {
        const got = r.verdicts[i] as unknown as Wire;
        // a member the fixture does not list is absent, not null
        assert.equal(got.evidence, want.evidence, `${row.id} verdict ${i} evidence`);
        assert.equal(got.identity, want.identity, `${row.id} verdict ${i} identity`);
        assert.equal(got.reasonCode, want.reason_code, `${row.id} verdict ${i} reasonCode`);
        assert.deepEqual(['evidence', 'identity', 'reasonCode'].filter((k) => k in got).length, ['evidence', 'identity', 'reason_code'].filter((k) => k in want).length);
      });
    });
  }
});

describe('delivery.json', () => {
  for (const row of load('delivery.json')) {
    test(`deliveryReport decodes ${row.id}`, async () => {
      const stub = await StubServer.start({
        handlers: {
          delivery_report: () => {
            if (row.reply.error) throw new WithsayError(row.reply.error.code, row.reply.error.message);
            return row.reply;
          },
        },
      });
      const client = new Client({ endpoint: stub.endpoint });
      try {
        const sighting = `sha256:${'0'.repeat(64)}`;
        if (row.expect.error) {
          await assert.rejects(deliveryReport(client, 'W-0042', sighting, 'acted_on'), (e) => e instanceof WithsayError && e.code === row.expect.error);
          return;
        }
        const r = await deliveryReport(client, 'W-0042', sighting, row.expect.outcome as DeliveryOutcome);
        assert.deepEqual(
          { receipt: r.receipt, index: r.index, reply: r.reply, outcome: r.outcome, replayed: r.replayed, recorded_as: r.recordedAs },
          row.expect,
        );
        assert.deepEqual(r.raw, row.reply);
      } finally {
        await client.close();
        await stub.close();
      }
    });
  }
});
