// A test double of a store, as strict as the real search it stands for (frameworks.md §15.8, §19.6 T10/T11).
export interface Stored {
  key: string;
  value: Record<string, unknown>;
  updatedAt: number;
}

export interface SearchOptions {
  query?: string | null;
  filter?: Record<string, unknown> | null;
  limit?: number;
  offset?: number;
}

export class FakeStore {
  readonly calls: { prefix: readonly string[]; query: string | null; limit: number; offset: number }[] = [];
  constructor(private readonly items: readonly Stored[]) {}

  /** `search(prefix, {query, filter, limit = 10, offset = 0})`: newest first, copies, throws on anything unknown. */
  search(prefix: readonly string[], opts: SearchOptions = {}): Stored[] {
    if (!Array.isArray(prefix) || prefix.length === 0 || prefix.some((p) => typeof p !== 'string' || p === '' || p.includes('.'))) {
      throw new TypeError('namespace prefix must be a non-empty array of labels without dots');
    }
    for (const k of Object.keys(opts)) if (!['query', 'filter', 'limit', 'offset'].includes(k)) throw new TypeError(`unexpected option ${k}`);
    const { query = null, limit = 10, offset = 0 } = opts;
    if (!Number.isInteger(limit) || limit < 1 || !Number.isInteger(offset) || offset < 0) throw new RangeError('limit and offset must be integers');
    this.calls.push({ prefix, query, limit, offset });
    // A store may rank by query; this one ignores it and orders by update time, as the real one's scan does.
    return [...this.items]
      .sort((a, b) => b.updatedAt - a.updatedAt)
      .slice(offset, offset + limit)
      .map((i) => structuredClone(i));
  }
}

/** `n` notes, newest first as `m0 .. m<n-1>`; the text at position `at` (0-based) is `marked`, the others are filler. */
export function notes(n: number, at: number, marked: string): Stored[] {
  return Array.from({ length: n }, (_, i) => ({
    key: `m${i}`,
    value: { text: i === at ? marked : `meeting note ${i} about office plants and parking` },
    updatedAt: n - i,
  }));
}
