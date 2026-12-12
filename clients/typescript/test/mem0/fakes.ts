// Fakes of `Memory` (mem0ai/oss) and `MemoryClient` (mem0ai) 3.3.1, as strict as the real classes
// (framework-apis/mem0-js.md, frameworks.md §15.8). No network, no API key, no `mem0ai` import. Every public call is
// recorded in `calls`; reads return deep copies, so a caller that mutates what it got back cannot change the store.

const IDENTITY = ['user_id', 'agent_id', 'run_id'] as const;
const CAMEL = ['userId', 'agentId', 'runId'] as const;

type Obj = Record<string, any>;
export interface Row {
  memory: string;
  metadata: Obj;
  user_id?: string;
  agent_id?: string;
  run_id?: string;
}
export interface HistoryRow {
  id: string;
  memoryId: string;
  previousValue: string | null;
  newValue: string;
  action: string;
}

const clone = <T>(v: T): T => structuredClone(v);
const isObj = (v: unknown): v is Obj => v !== null && typeof v === 'object' && !Array.isArray(v);

/** Memories in insertion order, a history log and a call log, shared by both fakes. */
class Store {
  readonly rows = new Map<string, Row>();
  readonly log: HistoryRow[] = [];
  readonly calls: { name: string; args: unknown[] }[] = [];
  #ids = 0;

  /** Plants a memory directly (not a recorded call). */
  seed(text: string, metadata: Obj = {}, identity: Obj = { user_id: 'u1' }): string {
    const id = `m-${String(++this.#ids).padStart(4, '0')}`;
    this.rows.set(id, { memory: text, metadata: clone(metadata), ...identity });
    this.history_(id, null, text, 'ADD');
    return id;
  }

  row(id: string): Row {
    const r = this.rows.get(id);
    if (!r) throw new Error(`no row ${id}`);
    return r;
  }

  callsTo(name: string): unknown[][] {
    return this.calls.filter((c) => c.name === name).map((c) => c.args);
  }

  async history(memoryId: string): Promise<HistoryRow[]> {
    this.calls.push({ name: 'history', args: [memoryId] });
    return clone(this.log.filter((h) => h.memoryId === memoryId));
  }

  async delete(..._: unknown[]): Promise<never> {
    throw new Error('AssertionError: withsay must never delete a memory');
  }

  async deleteAll(..._: unknown[]): Promise<never> {
    throw new Error('AssertionError: withsay must never delete a memory');
  }

  protected match(filters: unknown): [string, Row][] {
    if (!isObj(filters) || !IDENTITY.some((k) => filters[k])) {
      throw new Error('One of the filters: user_id, agent_id or run_id is required!');
    }
    return [...this.rows].filter(([, r]) => Object.entries(filters).every(([k, v]) => (r as Obj)[k] === v));
  }

  protected history_(memoryId: string, previousValue: string | null, newValue: string, action: string): void {
    this.log.push({ id: `h-${this.log.length + 1}`, memoryId, previousValue, newValue, action });
  }
}

/** `Memory` (OSS): `topK` defaults to 20, `metadata` always an object, `update` merges metadata flat. No `batchUpdate`. */
export class FakeMemory extends Store {
  async getAll(config: Obj): Promise<{ results: Obj[] }> {
    this.calls.push({ name: 'getAll', args: [clone(config)] });
    if (CAMEL.some((k) => k in (config ?? {}))) throw new Error('Top-level entity parameters are not supported; use filters');
    const topK = config.topK ?? 20;
    if (!Number.isInteger(topK) || topK < 0) throw new Error('topK must be a non-negative integer');
    const results = this.match(config.filters)
      .slice(0, topK)
      .map(([id, r]) => {
        const ids = Object.fromEntries(IDENTITY.filter((k) => r[k] !== undefined).map((k) => [k, r[k]]));
        return { id, memory: r.memory, hash: `hash-${id}`, createdAt: '2026-12-11T00:00:00Z', updatedAt: null, metadata: r.metadata, ...ids };
      });
    return clone({ results });
  }

  async update(memoryId: string, config: string | Obj): Promise<{ message: string }> {
    this.calls.push({ name: 'update', args: [memoryId, clone(config)] });
    const opts: Obj = typeof config === 'string' ? { text: config } : config ?? {};
    if (opts.text === undefined && opts.metadata === undefined && opts.expirationDate === undefined) {
      throw new Error('At least one of text, metadata or expirationDate must be provided');
    }
    const row = this.rows.get(memoryId);
    if (!row) throw new Error(`Memory with ID ${memoryId} not found`);
    const old = row.memory;
    const meta = Object.fromEntries(Object.entries(clone(opts.metadata ?? {})).filter(([k]) => !(IDENTITY as readonly string[]).includes(k)));
    Object.assign(row.metadata, meta);
    if (opts.text !== undefined) row.memory = opts.text;
    this.history_(memoryId, old, row.memory, 'UPDATE');
    return { message: 'Memory updated successfully!' };
  }

  async add(messages: unknown, config: Obj): Promise<{ results: Obj[] }> {
    this.calls.push({ name: 'add', args: [clone(messages), clone(config)] });
    const ids = Object.fromEntries(CAMEL.map((k, i) => [IDENTITY[i], config?.[k]]).filter(([, v]) => v));
    if (Object.keys(ids).length === 0) throw new Error('One of the filters: userId, agentId or runId is required!');
    let list: unknown[];
    if (typeof messages === 'string' && messages.trim()) list = [{ role: 'user', content: messages }];
    else if (Array.isArray(messages) && messages.length) list = messages;
    else throw new Error('messages must be a non-blank string or a non-empty array');
    const results = [];
    for (const m of list as Obj[]) {
      // stored verbatim, as with infer: false
      if (m.role !== 'system' && typeof m.content === 'string') {
        const id = this.seed(m.content, config.metadata ?? {}, ids);
        results.push({ id, memory: m.content, metadata: { event: 'ADD' } });
      }
    }
    return { results };
  }
}

/** `MemoryClient` (platform): paginated `getAll`, `update` replaces metadata, `metadata` null when empty. */
export class FakePlatform extends Store {
  readonly immutable = new Set<string>();

  async batchUpdate(..._: unknown[]): Promise<never> {
    throw new Error('AssertionError: the connector updates one memory at a time');
  }

  async getAll(options: Obj = {}): Promise<Obj> {
    this.calls.push({ name: 'getAll', args: [clone(options)] });
    if ([...IDENTITY, ...CAMEL].some((k) => k in options)) {
      throw new Error('Top-level entity parameters are not supported in getAll(). Use filters');
    }
    const page = options.page ?? 1;
    const size = options.pageSize ?? 100;
    const rows = this.match(options.filters);
    const more = page * size < rows.length;
    const results = rows.slice((page - 1) * size, page * size).map(([id, r]) => {
      const ids = Object.fromEntries(CAMEL.map((k, i) => [k, r[IDENTITY[i]!]]).filter(([, v]) => v !== undefined));
      return { id, memory: r.memory, metadata: Object.keys(r.metadata).length ? r.metadata : null, ...ids };
    });
    return clone({
      count: rows.length,
      next: more ? `https://api.mem0.invalid/v3/memories/?page=${page + 1}` : null,
      previous: page > 1 ? `https://api.mem0.invalid/v3/memories/?page=${page - 1}` : null,
      results,
    });
  }

  async update(memoryId: string, fields: Obj): Promise<Obj[]> {
    this.calls.push({ name: 'update', args: [memoryId, clone(fields)] });
    if (!isObj(fields)) throw new Error('update takes an options object');
    const { text, metadata, timestamp, expirationDate } = fields;
    if (text === undefined && metadata === undefined && timestamp === undefined && expirationDate === undefined) {
      throw new Error('At least one of text, metadata, timestamp, or expirationDate must be provided');
    }
    const row = this.rows.get(memoryId);
    if (!row) throw new Error('The requested resource was not found');
    if (this.immutable.has(memoryId)) throw new Error('Immutable memories must be deleted and re-added instead of updated.');
    const old = row.memory;
    if (metadata !== undefined) row.metadata = clone(metadata ?? {});
    if (text !== undefined) row.memory = text;
    this.history_(memoryId, old, row.memory, 'UPDATE');
    return [{ id: memoryId, memory: row.memory, event: 'UPDATE' }];
  }

  async add(messages: unknown, options: Obj = {}): Promise<Obj[]> {
    this.calls.push({ name: 'add', args: [clone(messages), clone(options)] });
    if (!Array.isArray(messages)) throw new Error('messages must be an array');
    return [];
  }
}
