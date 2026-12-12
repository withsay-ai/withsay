// A fake connector and the wire fixture of the withholding ops (spec/conformance/unlearn/wire.json). No store package.
// `FakeConnector` is compare-and-set like a real connector: `remove` writes only if the item still equals what `locate`
// returned, `restore` only if it still equals the placeholder it wrote.
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { retrievalRoute } from 'withsay/revocation';
import { CONFORMANCE_DIR, StubServer, type Handler } from 'withsay/testing';
import type { Connector, Original, Outcome, Pending, Scan } from 'withsay/unlearn';

export type Wire = Record<string, any>;

export const WIRE = JSON.parse(readFileSync(join(CONFORMANCE_DIR, 'unlearn', 'wire.json'), 'utf8')) as { exchanges: Wire[]; not_reached_strings: string[] };

/** Positions in the story of wire.json. */
export const PLAN = 0, EXTEND = 1, APPLY = 2, REPORT_APPLY = 3, VERIFY = 4, RESTORE = 5, REPORT_RESTORE = 6, SHOW = 7, SHOW_LIST = 8, SCAN = 9, WITNESS = 10, ERRATA = 11;

export const ex = (i: number): Wire => structuredClone(WIRE.exchanges[i]!);

export class FakeConnector implements Connector {
  readonly channel: string;
  rows = new Map<string, { text: string; metadata: Record<string, unknown> }>();
  located = new Map<string, string>();
  placed = new Map<string, string>();
  calls: string[] = [];
  restoredWith: Original[] = [];
  constructor(
    name: string,
    items: Record<string, string>,
    readonly opts: { can?: ('placeholder' | 'delete')[]; complete?: boolean; probe?: boolean; fail?: string } = {},
  ) {
    this.channel = `store:${name}`;
    for (const [k, v] of Object.entries(items)) this.rows.set(k, { text: v, metadata: {} });
  }
  get can(): readonly ('placeholder' | 'delete')[] {
    return this.opts.can ?? ['placeholder'];
  }
  async locate(): Promise<Scan> {
    this.calls.push('locate');
    this.located = new Map([...this.rows].map(([k, r]) => [k, r.text]));
    return { items: [...this.rows].map(([id, r]) => ({ id, text: r.text, sourceVersion: null, metadata: r.metadata })), complete: this.opts.complete ?? true };
  }
  async remove(a: Pending): Promise<Outcome> {
    this.calls.push('remove');
    if (this.opts.fail) throw new Error(this.opts.fail);
    const row = this.rows.get(a.locator)!;
    if (row.text !== this.located.get(a.locator)) return { state: 'skipped', why: 'changed since it was read' };
    row.text = a.placeholder!;
    this.placed.set(a.locator, a.placeholder!);
    return { state: 'applied', readback: row.text };
  }
  async restore(a: Pending, o: Original): Promise<Outcome> {
    this.calls.push('restore');
    this.restoredWith.push(o);
    const row = this.rows.get(a.locator)!;
    if (row.text !== this.placed.get(a.locator)) return { state: 'not_restored', why: 'changed since it was withheld' };
    this.rows.set(a.locator, { text: o.text, metadata: { ...o.metadata } });
    return { state: 'restored', readback: o.text };
  }
  async reprobe(queries: readonly string[]): Promise<Record<string, unknown>> {
    this.calls.push('reprobe');
    if (this.opts.probe === false) return {};
    const rows = [...this.rows].map(([id, r]) => ({ id, text: r.text }));
    return { ...(await retrievalRoute(this.channel, () => rows, queries, { id: (r) => r.id, text: (r) => r.text, complete: this.opts.complete ?? true })) };
  }
}

/** The two store channels of the wire story: mem0 (two items, complete) and langgraph (one item, cut by a limit). */
export function story(): [FakeConnector, FakeConnector] {
  const a = ex(PLAN).request.channels[0].items as Wire[];
  const b = ex(EXTEND).request.channels[0].items as Wire[];
  return [
    new FakeConnector('mem0:u1', Object.fromEntries(a.map((i) => [i.id, i.text])), { can: ['placeholder', 'delete'] }),
    new FakeConnector('langgraph:memories', Object.fromEntries(b.map((i) => [i.id, i.text])), { complete: false, probe: false }),
  ];
}

/** A handler that answers its results in turn (the last one repeats). */
export const seq = (...results: unknown[]): Handler => {
  let i = 0;
  return () => results[Math.min(i++, results.length - 1)];
};

/** The params of every request to `op`, in arrival order. */
export const ops = (stub: StubServer, op: string): Wire[] => stub.requests.filter((r) => r.op === op).map((r) => r.params);
