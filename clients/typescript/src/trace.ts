// Normalised tool trace (frameworks.md §4.1) and the recorder every adapter feeds.

import { REPORT_COMPLETION_NAME } from './claims.js';
import { daemonName } from './protected.js';

export type Coverage = 'full' | 'path' | 'partial';
export type Effect = 'read' | 'write';

export interface Call {
  seq: number;
  tool: string;
  args: unknown;
  result: unknown;
  error: string | null;
  effect: Effect | null;
  pending: boolean;
  truncated: boolean;
  agent: string | null;
  id: string | null;
  /** The call got no reply: whether it happened is not known (frameworks.md §21.3). Present only when true. */
  ambiguous?: boolean;
}

export interface Trace {
  coverage: Coverage;
  calls: Call[];
}

const MAX_STRING = 4096;
const MAX_CALLS = 5000;
/** Trace byte budget, under the 8 MiB request line with room for text and claims. */
const MAX_BYTES = 6 * 1024 * 1024;

/** Parses a JSON-object/array string; anything else is returned unchanged. */
function parseArgs(v: unknown): unknown {
  if (typeof v !== 'string') return v;
  try {
    const p = JSON.parse(v);
    return p && typeof p === 'object' ? p : v;
  } catch {
    return v;
  }
}

/** `s` with lone surrogates replaced by U+FFFD: the daemon rejects them as invalid JSON. */
const wellFormed = (s: string): string => s.replace(/[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/g, '\ufffd');

/** Copies `v` as JSON, cutting every string longer than 4096 chars; `cut.hit` reports whether any was cut. */
function cut(v: unknown, hit: { hit: boolean }): unknown {
  if (typeof v === 'string') {
    if (v.length <= MAX_STRING) return wellFormed(v);
    hit.hit = true;
    return wellFormed(v.slice(0, MAX_STRING));
  }
  if (typeof v === 'bigint') return v.toString(); // JSON.stringify throws on a BigInt
  if (v === undefined) return null;
  if (!v || typeof v !== 'object') return v;
  if (Array.isArray(v)) return v.map((x) => cut(x, hit));
  if (typeof (v as { toJSON?: unknown }).toJSON === 'function') return cut((v as { toJSON(): unknown }).toJSON(), hit);
  return Object.fromEntries(Object.entries(v).filter(([, x]) => x !== undefined).map(([k, x]) => [wellFormed(k), cut(x, hit)]));
}

/** Records one session's tool calls in start order. Calls never ended are reported as pending. */
export class TraceRecorder {
  readonly #calls = new Map<string, Call>();
  /** Framework call id → recorded ids, oldest first. */
  readonly #keys = new Map<string, string[]>();
  #seq = 0;
  #partial = false;
  /** Recorded id → the framework call id and its JSON length in bytes. */
  readonly #held = new Map<string, [string, number]>();
  #bytes = 0;
  readonly #maxCalls: number;
  readonly #maxBytes: number;

  /** Set by the session map that counts these bytes (§21.4). */
  resized?: () => void;
  /** The runs under way that record here. */
  readonly #runs = new Set<unknown>();

  /** The JSON bytes of the calls held. */
  get bytes(): number {
    return this.#bytes;
  }

  get inFlight(): boolean {
    return this.#runs.size > 0;
  }

  /** While a run is marked here, a session map does not evict this recorder to stay within its limits. */
  beginRun(run: unknown): void {
    this.#runs.add(run);
  }

  endRun(run: unknown): void {
    this.#runs.delete(run);
  }

  /** Drops the oldest calls until at most `maxBytes` are held. */
  shed(maxBytes: number): void {
    while (this.#calls.size > 0 && this.#bytes > maxBytes) this.#dropOne();
  }

  /** Over either bound the oldest call that is not pending is dropped as calls arrive (§20.4). */
  constructor(maxCalls: number = MAX_CALLS, maxBytes: number = MAX_BYTES) {
    this.#maxCalls = maxCalls;
    this.#maxBytes = maxBytes;
  }

  /** Records a started call. A repeated `callId` is kept as `<id>#<n>` and makes the trace partial. */
  start(callId: string, tool: string, args: unknown, opts: { agent?: string | null; effect?: Effect | null } = {}): void {
    const key = this.#newKey(callId);
    const hit = { hit: false };
    const call: Call = {
      seq: this.#seq++,
      tool,
      args: cut(parseArgs(args), hit), // cut on arrival, so a huge value is not held
      result: null,
      error: null,
      effect: opts.effect ?? null,
      pending: true,
      truncated: hit.hit,
      agent: opts.agent ?? null,
      id: key,
    };
    this.#calls.set(key, call);
    this.#account(key, callId, call);
    this.resized?.();
  }

  /** The id a new call with `callId` is recorded under. */
  #newKey(callId: string): string {
    let key = callId;
    for (let n = 2; this.#calls.has(key); n++) key = `${callId}#${n}`;
    if (key !== callId) this.#partial = true; // a reused id: which call an outcome belongs to is a guess
    this.#keys.set(callId, [...(this.#keys.get(callId) ?? []), key]);
    return key;
  }

  /**
   * Appends `other`'s calls after this recorder's, in their order, and takes on its partial state. Its reports stay
   * out: the user never saw them, and a later turn without a report would be checked against them.
   */
  absorb(other: TraceRecorder): void {
    for (const [key, call] of other.#calls) {
      if (daemonName(call.tool) === REPORT_COMPLETION_NAME) continue; // as `decide` finds the report
      const callId = other.#held.get(key)![0];
      const id = this.#newKey(callId);
      const copy: Call = { ...call, seq: this.#seq++, id };
      this.#calls.set(id, copy);
      this.#account(id, callId, copy);
    }
    this.#partial ||= other.#partial;
    this.resized?.();
  }

  #account(key: string, callId: string, call: Call): void {
    const bytes = Buffer.byteLength(JSON.stringify(call)) + 1;
    this.#bytes += bytes - (this.#held.get(key)?.[1] ?? 0);
    this.#held.set(key, [callId, bytes]);
    while (this.#calls.size > this.#maxCalls || this.#bytes > this.#maxBytes) this.#dropOne();
  }

  #dropOne(): void {
    let victim: string | undefined;
    for (const [k, c] of this.#calls) {
      if (!c.pending) {
        victim = k;
        break;
      }
    }
    victim ??= this.#calls.keys().next().value!;
    const [callId, bytes] = this.#held.get(victim)!;
    this.#bytes -= bytes;
    this.#held.delete(victim);
    this.#calls.delete(victim);
    const rest = this.#keys.get(callId)!.filter((k) => k !== victim);
    if (rest.length > 0) this.#keys.set(callId, rest);
    else this.#keys.delete(callId);
    this.#partial = true;
  }

  /** Ends the oldest still-pending call with this id, else its latest one. An end without a start means calls were missed: partial. */
  end(callId: string, opts: { result?: unknown; error?: string | null; pending?: boolean } = {}): void {
    const keys = (this.#keys.get(callId) ?? []).map((k) => this.#calls.get(k)!);
    const c = keys.find((k) => k.pending) ?? keys.at(-1);
    if (!c) {
      this.#partial = true;
      return;
    }
    const hit = { hit: c.truncated };
    c.result = cut(opts.result, hit);
    c.error = cut(opts.error, hit) as string | null;
    c.truncated = hit.hit;
    c.pending = opts.pending ?? false;
    this.#account(c.id!, callId, c);
    this.resized?.();
  }

  markPartial(): void {
    this.#partial = true;
  }

  /** The latest call with `callId` got no reply (§21.3). */
  markAmbiguous(callId: string): void {
    const key = this.#keys.get(callId)?.at(-1);
    const c = key === undefined ? undefined : this.#calls.get(key);
    if (c === undefined) {
      this.#partial = true;
      return;
    }
    c.ambiguous = true;
    this.#account(key!, callId, c);
    this.resized?.();
  }

  get size(): number {
    return this.#calls.size;
  }

  /** The §4.1 trace. Keeps the newest calls within 5000 calls and 6 MiB; dropping any makes coverage `partial`. */
  snapshot(): Trace {
    const all = [...this.#calls.values()].sort((a, b) => b.seq - a.seq);
    const calls: Call[] = [];
    let bytes = 0;
    for (const c of all) {
      const hit = { hit: false };
      const call = { ...c, tool: wellFormed(c.tool), agent: c.agent && wellFormed(c.agent), id: c.id && wellFormed(c.id), args: cut(c.args, hit), result: cut(c.result, hit), error: cut(c.error, hit) as string | null, truncated: c.truncated || hit.hit };
      bytes += Buffer.byteLength(JSON.stringify(call)) + 1;
      if (calls.length === MAX_CALLS || bytes > MAX_BYTES) break;
      calls.push(call);
    }
    return { coverage: this.#partial || calls.length < all.length ? 'partial' : 'full', calls: calls.reverse() };
  }
}
