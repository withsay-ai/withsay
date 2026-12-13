// The adapters' per-session registries (frameworks.md §20.4, §21.4): least recently used first out.
import { createHash } from 'node:crypto';
import { TraceRecorder } from './trace.js';

export const MAX_SESSIONS = 1024;
// The Bloom filter of evicted labels: 512 KiB for each registry, 4 positions each. It is never emptied, so an evicted
// label always starts partial.
// shortcut: a new label starts partial more often as evictions grow: under 1% up to 200,000, about 14% at 1,000,000.
const BITS = 1 << 22;

let maxSessions = MAX_SESSIONS;
let maxBytes: number | null = null;

/**
 * Sets how many session labels a registry keeps and, with `maxBytes`, how much trace JSON (`TraceRecorder.bytes`) its
 * recorders hold together. Over a limit the least recently used label whose run is not under way is forgotten; with only
 * running ones left, the largest trace drops its oldest calls. A forgotten or cut trace is partial from then on. It
 * applies from the next stored or recorded call. Without arguments: the defaults.
 */
export function configureSessions(opts: { maxSessions?: number; maxBytes?: number | null } = {}): void {
  const { maxSessions: n = MAX_SESSIONS, maxBytes: b = null } = opts;
  if (!(Number.isInteger(n) && n >= 1) || !(b === null || b >= 1)) throw new Error('withsay: maxSessions and maxBytes must be at least 1');
  maxSessions = n;
  maxBytes = b;
}

/**
 * The map key of `session` inside the application's `scope`: one label in two scopes is two sessions. A scope keys as
 * `scope + "\x1f" + session`; no unscoped label can read as that.
 */
export function sessionKey(scope: string | null | undefined, session: string): string {
  if (scope === undefined || scope === null) return session.includes('\x1f') ? `\x1f${session}` : session;
  if (typeof scope !== 'string' || scope === '' || scope.includes('\x1f')) throw new Error('withsay: scope must be a non-empty string without \\x1f');
  return `${scope}\x1f${session}`;
}

/** The four bit positions of a label. */
const positions = (key: string): number[] => {
  const h = createHash('sha256').update(key).digest();
  return [0, 4, 8, 12].map((i) => h.readUInt32LE(i) % BITS);
};

export class Sessions<V> extends Map<string, V> {
  /** A Bloom filter of the evicted labels: fixed size, no false negatives. */
  #evicted: Uint8Array | undefined;
  /** Label -> its recorder's bytes when last measured. */
  readonly #sizes = new Map<string, number>();
  #total = 0;
  readonly #recorderOf: (value: V) => TraceRecorder | undefined;

  /** `recorderOf` finds the trace a value holds, for the byte limit and so that a running one is kept. */
  constructor(recorderOf: (value: V) => TraceRecorder | undefined = (v) => (v instanceof TraceRecorder ? v : undefined)) {
    super();
    this.#recorderOf = recorderOf;
  }

  /** Whether `key` may have been evicted: a new recorder for it may then stand in for one whose calls are gone. */
  dropped(key: string): boolean {
    const bits = this.#evicted;
    return bits !== undefined && positions(key).every((n) => (bits[n >> 3]! & (1 << (n & 7))) !== 0);
  }

  override get(key: string): V | undefined {
    const v = super.get(key);
    if (super.delete(key)) super.set(key, v as V);
    return v;
  }

  override set(key: string, value: V): this {
    this.#remove(key);
    super.set(key, value);
    const rec = this.#recorderOf(value);
    if (rec) {
      rec.resized = () => this.#grown(key, rec);
      this.#measure(key, rec);
    }
    this.#fit(key);
    return this;
  }

  /** A recorder deleted while its run is under way leaves a partial one in its place: that run goes on unseen. */
  override delete(key: string): boolean {
    const v = super.get(key);
    if (!this.#remove(key)) return false;
    if (v instanceof TraceRecorder && v.inFlight) {
      const cut = new TraceRecorder();
      cut.markPartial();
      this.set(key, cut as V); // deleting this one forgets the label
    }
    return true;
  }

  override clear(): void {
    for (const key of [...this.keys()]) this.delete(key);
  }

  #remove(key: string): boolean {
    const v = super.get(key);
    if (!super.delete(key)) return false;
    const rec = this.#recorderOf(v as V);
    if (rec) rec.resized = undefined;
    this.#total -= this.#sizes.get(key) ?? 0;
    this.#sizes.delete(key);
    return true;
  }

  #measure(key: string, rec: TraceRecorder): void {
    this.#total += rec.bytes - (this.#sizes.get(key) ?? 0);
    this.#sizes.set(key, rec.bytes);
  }

  #grown(key: string, rec: TraceRecorder): void {
    const v = super.get(key);
    if (v === undefined || this.#recorderOf(v) !== rec) return;
    this.#measure(key, rec);
    this.#fit(key);
  }

  #evict(key: string): void {
    this.#remove(key);
    this.#evicted ??= new Uint8Array(BITS / 8);
    for (const n of positions(key)) this.#evicted[n >> 3]! |= 1 << (n & 7);
  }

  /** The least recently used label other than `keep` whose run is not under way and that `pick` takes. */
  #idle(keep: string, pick: (key: string) => boolean = () => true): string | undefined {
    for (const key of this.keys()) if (key !== keep && pick(key) && !this.#recorderOf(super.get(key)!)?.inFlight) return key;
    return undefined;
  }

  #fit(keep: string): void {
    while (this.size > maxSessions) this.#evict(this.#idle(keep) ?? this.keys().next().value!);
    if (maxBytes === null) return;
    while (this.#total > maxBytes) {
      const old = this.#idle(keep, (k) => (this.#sizes.get(k) ?? 0) > 0);
      if (old === undefined) break;
      this.#evict(old);
    }
    while (this.#total > maxBytes) {
      const [key] = [...this.#sizes].reduce((a, b) => (b[1] > a[1] ? b : a));
      const rec = this.#recorderOf(super.get(key)!)!;
      rec.shed(Math.max(0, rec.bytes - (this.#total - maxBytes)));
      this.#measure(key, rec);
    }
  }
}
