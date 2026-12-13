// The adapters' per-session registries (frameworks.md §20.4): least recently used first out.
import { createHash } from 'node:crypto';

export const MAX_SESSIONS = 1024;
const BITS = 1 << 20;

/** The four bit positions of a label. */
const positions = (key: string): number[] => {
  const h = createHash('sha256').update(key).digest();
  return [0, 4, 8, 12].map((i) => h.readUInt32LE(i) % BITS);
};

export class Sessions<V> extends Map<string, V> {
  /** A Bloom filter of the evicted labels: fixed size, no false negatives. */
  #evicted: Uint8Array | undefined;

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
    super.delete(key);
    super.set(key, value);
    if (this.size > MAX_SESSIONS) {
      const oldest = this.keys().next().value!;
      super.delete(oldest);
      this.#evicted ??= new Uint8Array(BITS / 8);
      for (const n of positions(oldest)) this.#evicted[n >> 3]! |= 1 << (n & 7);
    }
    return this;
  }
}
