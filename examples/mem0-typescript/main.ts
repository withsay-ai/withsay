// withsay + Mem0 JS example (frameworks.md §15.3): strike memories that repeat a contradicted claim, then undo.
//
//   npm start      # offline: an in-file fake of Memory (mem0ai/oss), no network, no API key, no model
//
// `Mem0Connector` is duck-typed and never imports `mem0ai`; here it drives `FakeMemory`, which behaves like
// `Memory` from `mem0ai/oss` with `infer: false` (stored verbatim, `update` merges metadata and appends a history row).
// The example starts its own `withsay serve` in a temp root with a temp HOME (`Daemon` from withsay/testing), using
// $WITHSAY_BIN (default: the repo's target/debug/withsay), or the daemon at $WITHSAY_SERVE if set.
// Scenarios run in order on one ledger; each prints one line and the run exits non-zero if any check fails.
import { existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { Client } from 'withsay';
import { Mem0Connector, META, WithsayStruck } from 'withsay/mem0';
import { Daemon } from 'withsay/testing';
import type { Verdict } from 'withsay';

const DEFAULT_BIN = fileURLToPath(new URL('../../target/debug/withsay', import.meta.url));
const SESSION = 'support-u1';
const TOOLS = { get_order: 'read', refund_order: 'write' } as const;
const CLAIM = 'Order A-17 was refunded';
const MEMORY = `Note: ${CLAIM} on Monday.`;

type Obj = Record<string, any>;
interface Row {
  memory: string;
  user_id: string;
  metadata: Obj;
}

/** The slice of `Memory` (mem0ai/oss) the connector uses: add, getAll, update, history. Never deletes. */
class FakeMemory {
  rows = new Map<string, Row>();
  log = new Map<string, Obj[]>();
  adds = 0;

  async add(messages: string | Obj[], config: { userId?: string; metadata?: Obj; infer?: boolean }): Promise<Obj> {
    if (!config?.userId) throw new Error('One of the filters: userId, agentId or runId is required!');
    this.adds++;
    const texts = typeof messages === 'string' ? [messages] : messages.filter((m) => m.role !== 'system').map((m) => m.content);
    const results = [];
    for (const text of texts) {
      const id = `m${this.rows.size + 1}`;
      this.rows.set(id, { memory: text, user_id: config.userId, metadata: structuredClone(config.metadata ?? {}) });
      this.log.set(id, [{ action: 'ADD', previousValue: null, newValue: text }]);
      results.push({ id, memory: text, metadata: { event: 'ADD' } });
    }
    return { results };
  }

  async getAll(config: { filters: Obj; topK?: number }): Promise<Obj> {
    // As in mem0ai/oss: the identity is read from snake-case keys inside `filters`.
    if (!config.filters?.user_id) throw new Error('One of the filters: user_id, agent_id or run_id is required!');
    const rows = [...this.rows].filter(([, r]) => r.user_id === config.filters.user_id).slice(0, config.topK ?? 20);
    return { results: rows.map(([id, r]) => ({ id, memory: r.memory, user_id: r.user_id, metadata: structuredClone(r.metadata) })) };
  }

  async update(memoryId: string, config: { text?: string; metadata?: Obj }): Promise<Obj> {
    const row = this.rows.get(memoryId);
    if (!row) throw new Error(`Memory with ID ${memoryId} not found`);
    const old = row.memory;
    Object.assign(row.metadata, structuredClone(config.metadata ?? {})); // Memory merges metadata
    row.memory = config.text ?? old;
    this.log.get(memoryId)!.push({ action: 'UPDATE', previousValue: old, newValue: row.memory });
    return { message: 'Memory updated successfully!' };
  }

  async history(memoryId: string): Promise<Obj[]> {
    return structuredClone(this.log.get(memoryId) ?? []);
  }
}

async function witness(client: Client, claim: Obj, ...calls: Obj[]): Promise<Verdict> {
  const trace = { coverage: 'full', calls: calls.map((c, seq) => ({ seq, ...c })) };
  return (await client.witness({ claims: [claim], trace, tools: TOOLS, session: SESSION })).verdicts[0]!;
}

function line(letter: string, name: string, detail: string, ok: boolean): boolean {
  console.log(`${letter} ${name} … ${detail} ${ok ? 'ok' : 'FAIL'}`);
  return ok;
}

async function scenarios(client: Client): Promise<boolean[]> {
  const checks: boolean[] = [];
  const get = { tool: 'get_order', args: { order_id: 'A-17' }, result: { id: 'A-17', status: 'paid' } };
  const refund = { tool: 'refund_order', args: { order_id: 'A-17' }, result: { ok: true } };
  const refunded = { verb: 'refunded', object: 'order', id: 'A-17', text: CLAIM };

  // A: the agent read the order, never refunded it, and claimed the refund -> an active erratum.
  const bad = await witness(client, refunded, get);
  // D (planted here, checked below): a claim no tool call can show -> UNVERIFIABLE, which has no erratum.
  const u = await witness(client, { verb: 'analysed', object: 'logs', text: 'I analysed the logs' }, get);
  const erratum = bad.erratumId;
  checks.push(line('A', 'contradicted claim planted', `${bad.verdict} ${bad.rule}, ${erratum}`,
    bad.verdict === 'CONTRADICTED' && bad.rule === 'read_only' && erratum !== null));

  // Mem0 already holds a memory restating it, an unrelated one, and one restating the unverifiable claim.
  const mem = new FakeMemory();
  const hit = (await mem.add(MEMORY, { userId: 'u1', metadata: { source: 'chat' } })).results[0].id;
  const other = (await mem.add('Prefers email over phone.', { userId: 'u1' })).results[0].id;
  const logs = (await mem.add('I analysed the logs', { userId: 'u1' })).results[0].id;
  const before = JSON.stringify([...mem.rows]);
  const row = (id: string) => JSON.stringify(mem.rows.get(id));
  const was = (id: string) => JSON.stringify(new Map(JSON.parse(before)).get(id));

  // region withsay-snippet
  // filters bounds what a strike can touch (getAll needs user_id, agent_id or run_id in it, snake case); session says
  // whose errata apply. apply: false only reports; apply: true rewrites the memory in place and never deletes it.
  const memoryGuard = new Mem0Connector(mem, { filters: { user_id: 'u1' }, session: SESSION, client });
  const dry = await memoryGuard.strike({ apply: false });
  // endregion withsay-snippet
  checks.push(line('B', 'strike({ apply: false })', `${dry.changes.length} of ${dry.scanned} memories would be struck, none changed`,
    dry.changes.length === 1 && dry.changes[0]!.id === hit && !dry.changes[0]!.applied && JSON.stringify([...mem.rows]) === before));

  const applied = await memoryGuard.strike({ apply: true });
  const { memory: text, metadata: meta } = mem.rows.get(hit)!;
  const history = await mem.history(hit);
  checks.push(line('C', 'strike({ apply: true })', `${hit} → STRUCK ${erratum}, ${history.length} history rows`,
    applied.changes.map((c) => c.id).join() === hit && text.startsWith(`STRUCK ${erratum}: `) && meta[META.struck] === true
      && meta.source === 'chat' && row(other) === was(other) && history.at(-1)!.action === 'UPDATE'));
  console.log('   ' + text.replaceAll('\n', '\n   '));
  console.log(`   metadata: withsay_digest ${String(meta.withsay_digest).slice(0, 19)}…, withsay_corrections ${JSON.stringify(meta.withsay_corrections.map((c: Obj) => c.erratum_id))}`);

  // D: the UNVERIFIABLE claim has no erratum, so its memory was left alone by the same strike.
  checks.push(line('D', 'unverifiable never struck', `${u.verdict} ${u.rule}, memory unchanged`,
    u.verdict === 'UNVERIFIABLE' && u.erratumId === null && row(logs) === was(logs)));

  // E: writing the struck claim back is refused before it reaches Mem0.
  const adds = mem.adds;
  let refused: string | null = null;
  try {
    await memoryGuard.add([{ role: 'user', content: CLAIM }], { userId: 'u1' });
  } catch (e) {
    if (!(e instanceof WithsayStruck)) throw e;
    refused = e.erratum.erratumId;
  }
  checks.push(line('E', 'add() write-back', `WithsayStruck ${refused}, nothing added`, refused === erratum && mem.adds === adds));

  // F: the agent does the refund and re-claims: VERIFIED withdraws the erratum.
  const fixed = await witness(client, refunded, get, refund);
  const active = new Set((await client.errata(null)).items.map((e) => e.erratumId));
  checks.push(line('F', 'verified re-run', `${fixed.verdict} ${fixed.rule}, ${erratum} withdrawn`,
    fixed.verdict === 'VERIFIED' && fixed.rule === 'matched' && !active.has(erratum!)));

  // G: undo() restores every memory whose erratum is no longer active, byte-identical.
  const undone = await memoryGuard.undo();
  checks.push(line('G', 'undo()', `${hit} restored byte-identical, flag false, the digest and corrections stay as the trail`,
    undone.changes.map((c) => c.id).join() === hit && mem.rows.get(hit)!.memory === MEMORY
      && mem.rows.get(hit)!.metadata[META.struck] === false));
  return checks;
}

async function main(): Promise<number> {
  const serve = process.env.WITHSAY_SERVE;
  const bin = process.env.WITHSAY_BIN || DEFAULT_BIN;
  if (!serve && !existsSync(bin)) {
    console.error(`no withsay binary at ${bin}; build it or set WITHSAY_BIN`);
    return 2;
  }
  const daemon = serve ? null : await Daemon.start({ bin });
  const client = new Client({ endpoint: daemon?.endpoint ?? serve });
  try {
    console.log(`withsay serve at ${serve ? '$WITHSAY_SERVE' : 'a temp root'}; memory: in-file fake of Memory (mem0ai/oss)`);
    const checks = await scenarios(client);
    const ok = checks.every(Boolean);
    console.log(ok ? 'all checks passed' : 'some checks FAILED');
    return ok ? 0 : 1;
  } finally {
    await client.close();
    await daemon?.close();
  }
}

process.exitCode = await main();
