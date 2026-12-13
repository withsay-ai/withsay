// The adapters' per-session registries (frameworks.md §20.4): least recently used first out.
export const MAX_SESSIONS = 1024;

export class Sessions<V> extends Map<string, V> {
  /** True once a session was dropped: a new recorder may then stand in for one whose calls are gone. */
  evicted = false;

  override get(key: string): V | undefined {
    const v = super.get(key);
    if (super.delete(key)) super.set(key, v as V);
    return v;
  }

  override set(key: string, value: V): this {
    super.delete(key);
    super.set(key, value);
    if (this.size > MAX_SESSIONS) {
      super.delete(this.keys().next().value!);
      this.evicted = true;
    }
    return this;
  }
}
