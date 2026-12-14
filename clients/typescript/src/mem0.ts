// Mem0 connector (frameworks.md §14.5, §15.3): strike memories that repeat an active erratum, undo, refuse write-back.
//
// Duck-typed: works with `Memory` (`mem0ai/oss`) and `MemoryClient` (`mem0ai`); tested against fakes of mem0ai 3.3.1
// (read from source), never the real package. Never imports `mem0ai` (its instances write `~/.mem0`, and telemetry is
// on by default). A memory matches when the daemon's `reasserts` finds an active erratum in its text. Every method
// is async, as the SDK is.
//
// Limits:
// 1. The match is `reasserts` (exact or near-exact). With `infer: true` Mem0's LLM rewrites facts before storing them,
//    so a paraphrase is caught neither by `add` nor by `strike`.
// 2. Mem0's own consolidation may rewrite a struck memory. Re-run `strike`; it is idempotent.
// 3. Struck memories stay retrievable on purpose: the model sees the marker next to the erratum.
// 4. `memory.update(...)` called directly is not guarded; only `Mem0Connector.add` is.
// 5. A strike here is not a ledger receipt (F32). The trail is Mem0's own `history()` plus the `withsay_*` metadata
//    keys; `policy.strike` is not consulted, and `apply: true` is the caller's consent.
// 6. Errata whose excerpt is stored hashed (a hashing privacy setting) are never matched by `reasserts`.
// 7. A memory restating several errata is struck under all of them, in one text. `undo` takes back the named one (or every
//    one no longer active) and renders what still applies; a daemon that sends no `errata` returns one correction per item.
//    An item struck by an older client has no `withsay_digest`; `undo` then compares its correction line with the one the
//    daemon names, and says so in the report when the daemon cannot name it.
//
// As a withholding connector (unlearn.md §10.2): `locate`, `remove`, `restore`, `reprobe`.
// 8. Mem0's `history` rows keep the replaced text (`old_memory`), and consolidation may rewrite a placeholder: both stay
//    outside this connector and are listed by the plan as not reached. An immutable platform memory is `failed`.
// 9. `restore` writes the original text and the item's current metadata without `withsay_withheld`: a key edited or added
//    during the hold is kept, and `why` names it. OSS `update` merges metadata flat, so the key cannot be dropped there: it is
//    set to null and `restore` says so in `why`. On the platform the metadata sent is replaced whole (whether it merges is (u)).
// 10. `delete` then `restore` re-adds the text with `infer: false` under a new id (`restored_new_id`); the `add` options
//     `userId` and `infer` on the platform class are (u), as no real package is imported here.
import { Client } from './index.js';
import { META, ONE_CORRECTION, refuse, reportConflicts, retrievalRoute, struckMeta, struckText, undone, verify, versionsOf, intact, type Change, type Connector, type OnIncomplete, type Original, type Outcome, type Pending, type Read, type Report, type Scan, type StoreItem } from './strike.js';

export { META, WithsayStruck, type Change, type Report } from './strike.js';

export const TESTED_WITH = 'fakes of mem0ai 3.3.1 (read from source)';
const PAGE_SIZE = 100; // platform getAll page size

export interface Mem0Options {
  /** Passed to `getAll` unchanged; snake-case identity keys (`{ user_id: 'u1' }`). Bounds what a strike can touch. */
  filters: Record<string, unknown>;
  /** The withsay session whose errata apply; `null` = every active erratum of the ledger root. */
  session: string | null;
  client?: Client;
  /** Default: `typeof memory.batchUpdate === 'function'` (`MemoryClient` has it, OSS `Memory` does not). */
  platform?: boolean;
  /** At most this many memories are scanned (default 10000). */
  limit?: number;
  /** `add` rejects on a daemon failure instead of failing open. */
  strict?: boolean;
  /** `stop`: `add` rejects with `WithsayIncomplete` when the check was cut or could not run, and writes nothing. Default `proceed`, or `stop` when the daemon reports `profile: strict`; an explicit value wins. `strict` keeps its meaning. */
  onIncomplete?: OnIncomplete;
  /** The part of the channel name after `store:mem0:`. Default: the identity in `filters` (`user_id`, `agent_id`, `run_id`), else `default`. */
  name?: string;
  /** What a plan asks of this channel: `placeholder` (default) or `delete` (this store drops the row, nothing else; restore re-adds it under a new id). */
  mode?: 'placeholder' | 'delete';
  /** Mem0 has no atomic precondition (frameworks.md §21.1). Default true: you vouch that nothing else writes. False: `remove`, `restore`, `strike` and `undo` write nothing. */
  singleWriter?: boolean;
  /** This writer's hold scope (unlearn.md §21.3), from trusted configuration. Declared by the host; not authenticated. */
  guardScope?: string | null;
}

/** Metadata key of a placeholder written by `remove`, `"W-0042#3"`. */
export const WITHHELD_KEY = 'withsay_withheld';
const RESTORED_KEY = 'withsay_restored'; // on a re-added memory: the withholding and action it puts back
const PLACEHOLDER = /^\[withheld (W-\d{4,}) #(\d+)\]$/;
const IDENTITY = ['user_id', 'agent_id', 'run_id'] as const;
const NOT_SAFE = 'this store offers no atomic precondition; use a controlled writer';
const CAMEL = { user_id: 'userId', agent_id: 'agentId', run_id: 'runId' } as const;

/** A string `source_version` in a memory's metadata: the tag a plan finds a memory by. */
const versionOf = (meta: Record<string, unknown>): string | null => (typeof meta.source_version === 'string' ? meta.source_version : null);

interface Item {
  id: string;
  text: string;
  meta: Record<string, unknown>;
}

/** Strike, undo and write-back refusal for one Mem0 scope (`filters`) and one withsay `session`. */
export class Mem0Connector implements Connector {
  readonly channel: string;
  readonly can = ['placeholder', 'delete'] as const;
  readonly mode: 'placeholder' | 'delete';
  /** What `plan` prints beside this channel (unlearn.md §10.2). */
  readonly notReached: readonly string[] = ['Mem0 history rows keep the old text (old_memory)', 'a consolidation may rewrite the memory'];
  /** Ids this connector dropped with `delete` in this process: a restore may re-add them even when the daemon's pending entry names no `act`. */
  #dropped = new Set<string>();
  /** Ids this process re-added under a new id: `read` cannot tell whether the old one came back. */
  #readded = new Set<string>();
  readonly support: Readonly<Record<string, string>>;
  readonly guardScope: string | null;
  /** Text of each item as the last `locate` read it: the compare-and-set base of `remove`. */
  #located = new Map<string, string>();
  /** Whether that `locate` read the whole scope. */
  #complete = true;
  readonly memory: any;
  readonly filters: Record<string, unknown>;
  readonly session: string | null;
  readonly client: Client;
  readonly platform: boolean;
  readonly limit: number;
  readonly strict: boolean;
  /** Undefined follows the daemon's `health.profile`: `stop` under `strict`, else `proceed`. */
  readonly onIncomplete: OnIncomplete | undefined;

  constructor(memory: any, opts: Mem0Options) {
    const limit = opts.limit ?? 10_000;
    if (!(limit >= 1)) throw new Error('withsay: limit must be at least 1');
    // Required as in Python: an omitted session must not silently mean every erratum of the root.
    if (opts.session === undefined) throw new Error('withsay: session is required (a session id, or null for every active erratum)');
    this.memory = memory;
    this.filters = opts.filters;
    this.session = opts.session;
    this.client = opts.client ?? new Client();
    this.platform = opts.platform ?? typeof memory?.batchUpdate === 'function';
    this.limit = limit;
    this.strict = opts.strict ?? false;
    this.onIncomplete = opts.onIncomplete;
    this.support = Object.freeze({ writers: (opts.singleWriter ?? true) ? 'single-writer-assumed' : 'refused' });
    this.guardScope = opts.guardScope ?? null;
    // Refused here: a connector that fails open would otherwise write unchecked on the daemon's `bad_request`.
    if (this.guardScope !== null && !(this.guardScope !== '' && Buffer.byteLength(this.guardScope) <= 128)) throw new Error('withsay: guardScope must be 1 to 128 bytes');
    const identity = IDENTITY.map((k) => opts.filters[k]).find((v) => typeof v === 'string' && v !== '');
    this.mode = opts.mode ?? 'placeholder';
    this.channel = `store:mem0:${opts.name ?? identity ?? 'default'}`;
  }

  /** Reads the scope again, as it is now, and keeps each item's text for `remove`. */
  async locate(): Promise<Scan> {
    const { items, complete } = await this.#scan();
    this.#located = new Map(items.map((it) => [it.id, it.text]));
    this.#complete = complete;
    return { items: items.map((it): StoreItem => ({ id: it.id, text: it.text, sourceVersion: versionOf(it.meta), metadata: it.meta })), complete };
  }

  /**
   * Compare-and-set: acts only if the item's text still equals what `locate` returned for this id. An error before the
   * write is `failed`; one from the write or after it is left to the caller, which reports `unknown` (unlearn.md §21.1).
   */
  async remove(action: Pending): Promise<Outcome> {
    if (this.support.writers === 'refused') return { state: 'skipped', why: NOT_SAFE };
    const id = action.locator;
    const was = this.#located.get(id);
    if (was === undefined) {
      // On a retry a dropped item, or one outside a cut scope, may be this hold's own lost write: never final (§21.1).
      const lost = (action.act === 'delete' || !this.#complete) && (await this.client.capabilities()).has('unlearn_reconcile');
      return { state: lost ? 'unknown' : 'skipped', why: 'the item was not in the scope locate read' };
    }
    let now: Item | undefined;
    let cover: boolean;
    try {
      now = (await this.#scan()).items.find((it) => it.id === id);
      // Without the daemon's cover rule a skip would let the first restore put the text back under the second hold.
      cover = (await this.client.capabilities()).has('restore_coverage');
    } catch (e) {
      return { state: 'failed', why: message(e) };
    }
    if (now === undefined || now.text !== was) return { state: 'skipped', why: 'changed since locate' };
    // §21.2: the same item held twice. Judged by the text: a flag left beside rewritten text is not a placeholder.
    const held = PLACEHOLDER.exec(now.text)?.[1];
    if (cover && held !== undefined && held !== PLACEHOLDER.exec(action.placeholder ?? '')?.[1]) return { state: 'skipped', why: `already withheld by ${held}` };
    if (action.act === 'delete') {
      this.#dropped.add(id); // before the write: a lost reply may still have dropped it
      await this.memory.delete(id);
      const left = (await this.#scan()).items.some((it) => it.id === id);
      if (left) return { state: 'unknown', why: 'the item is still in the store after delete' };
      return { state: 'applied', readback: null };
    }
    const m = PLACEHOLDER.exec(action.placeholder ?? '');
    if (m === null) return { state: 'failed', why: 'the daemon sent no placeholder of the form [withheld W-0000 #n]' };
    try {
      await this.memory.update(id, { text: action.placeholder!, metadata: { ...now.meta, [WITHHELD_KEY]: `${m[1]}#${m[2]}` } });
    } catch (e) {
      if (!rejected(e)) throw e;
      return { state: 'failed', why: message(e) };
    }
    const after = (await this.#scan()).items.find((it) => it.id === id);
    return { state: 'applied', readback: after?.text ?? null };
  }

  /** Puts `original` back, only if the item still equals the placeholder written by `remove`. Errors as in `remove`, with `not_restored`. */
  async restore(action: Pending, original: Original): Promise<Outcome> {
    if (this.support.writers === 'refused') return { state: 'not_restored', why: NOT_SAFE };
    const meta = original.metadata ?? {};
    if (action.act === 'delete' || this.#dropped.has(action.locator)) return this.#readd(action, original, meta);
    let now: Item | undefined;
    try {
      now = (await this.#scan()).items.find((it) => it.id === action.locator);
    } catch (e) {
      return { state: 'not_restored', why: message(e) };
    }
    if (now === undefined) return { state: 'not_restored', why: 'the item is not in the store' };
    if (now.text === original.text) return { state: 'restored', readback: now.text }; // an earlier call wrote and was not reported
    const key = now.meta[WITHHELD_KEY];
    const m = typeof key === 'string' ? /^(W-\d{4,})#(\d+)$/.exec(key) : null;
    const placeholder = m ? `[withheld ${m[1]} #${m[2]}]` : null;
    if (placeholder === null || Number(m![2]) !== action.n || now.text !== placeholder || (action.placeholder != null && action.placeholder !== placeholder)) {
      return { state: 'not_restored', why: 'changed since it was withheld' };
    }
    // Nothing but the placeholder changed at the hold, so a key that differs from the original was edited during it: kept.
    const want = Object.fromEntries(Object.entries(now.meta).filter(([k]) => k !== WITHHELD_KEY));
    const kept = Object.keys(want).filter((k) => !(k in meta) || JSON.stringify(want[k]) !== JSON.stringify(meta[k])).sort();
    // OSS merges metadata flat and cannot drop the trail key; the platform is sent the metadata whole.
    try {
      await this.memory.update(action.locator, { text: original.text, metadata: this.platform ? want : { ...want, [WITHHELD_KEY]: null } });
    } catch (e) {
      if (!rejected(e)) throw e;
      return { state: 'not_restored', why: message(e) };
    }
    const after = (await this.#scan()).items.find((it) => it.id === action.locator);
    if (after === undefined || after.text !== original.text) return { state: 'unknown', why: 'the text read back after the update differs from the original', readback: after?.text ?? null };
    const extra = Object.keys(after.meta).filter((k) => !(k in want));
    const same = Object.keys(want).every((k) => JSON.stringify(after.meta[k]) === JSON.stringify(want[k]));
    if (!same || extra.some((k) => k !== WITHHELD_KEY || after.meta[k] !== null)) return { state: 'not_restored', why: 'the text was put back but the metadata read back differs from what was sent', readback: after.text };
    const notes = [
      ...(kept.length ? [`kept metadata edited during the hold: ${kept.join(', ')}`] : []),
      ...(extra.length ? [`metadata key ${WITHHELD_KEY} stays with the value null (OSS update cannot drop a key)`] : []),
    ];
    return notes.length ? { state: 'restored', readback: after.text, why: `text restored; ${notes.join('; ')}` } : { state: 'restored', readback: after.text };
  }

  /** The item as it is now, for `reconcile`. `null` when the scope was cut (absence is not shown) or it was re-added with no mark. */
  async read(action: Pending): Promise<Read | null> {
    if (this.#readded.has(action.locator)) return null;
    const { items, complete } = await this.#scan();
    const now = items.find((it) => it.id === action.locator);
    if (now !== undefined) return { present: true, text: now.text };
    return complete ? { present: false } : null;
  }

  /** A retrieval route (frameworks.md §19.2) from this memory's own `search`. Never sets `complete`. */
  async reprobe(queries: readonly string[]): Promise<Record<string, unknown>> {
    return { ...(await retrievalRoute(this.channel, async (q) => results(await this.memory.search(q, { filters: this.filters, topK: 10 })) as any[], queries, { id: (r: any) => String(r.id), text: (r: any) => (typeof r.memory === 'string' ? r.memory : null), version: (r: any) => (r.metadata?.[WITHHELD_KEY] === undefined ? r.metadata?.source_version : undefined) })) };
  }

  /** `delete` mode's restore: a re-add that infers nothing; Mem0 assigns a new id. */
  async #readd(action: Pending, original: Original, meta: Record<string, unknown>): Promise<Outcome> {
    const locator = action.locator;
    const m = PLACEHOLDER.exec(action.placeholder ?? '');
    const tag = m ? `${m[1]}#${m[2]}` : null;
    let before: Set<string>;
    try {
      const { items } = await this.#scan();
      if (items.some((it) => it.id === locator)) return { state: 'not_restored', why: 'the id exists again' };
      // An earlier restore may have added it and not been reported.
      const added = tag === null ? undefined : items.find((it) => it.meta[RESTORED_KEY] === tag && it.text === original.text);
      if (added !== undefined) return { state: 'restored_new_id', readback: added.text, newId: added.id };
      before = new Set(items.map((it) => it.id));
    } catch (e) {
      return { state: 'not_restored', why: message(e) };
    }
    const ids = Object.fromEntries(IDENTITY.filter((k) => this.filters[k] !== undefined).map((k) => [CAMEL[k], this.filters[k]]));
    if (tag === null) this.#readded.add(locator); // no mark to find it by: `read` must not show the old id as absent
    await this.memory.add([{ role: 'user', content: original.text }], { ...ids, infer: false, metadata: tag === null ? meta : { ...meta, [RESTORED_KEY]: tag } });
    const added = (await this.#scan()).items.find((it) => !before.has(it.id) && it.text === original.text);
    if (added === undefined) return { state: 'unknown', why: 'the re-added text was not found in the store' };
    return { state: 'restored_new_id', readback: added.text, newId: added.id };
  }

  /** Marks every memory that repeats an active erratum, under every erratum it repeats; a dry run (the default) only reports. Never deletes. */
  async strike(opts: { apply?: boolean } = {}): Promise<Report> {
    const apply = opts.apply ?? false;
    const { items, scanned, complete } = await this.#scan();
    const changes: Change[] = [];
    for (const it of items) {
      if (intact(it.text, it.meta)) continue; // already struck; a struck memory Mem0 rewrote since is checked again
      const errata = await this.client.reassertsAll(it.text, this.session);
      if (errata.length === 0) continue;
      const after = struckText(it.text, errata);
      const skipped = apply ? await this.#update(it.id, after, struckMeta(it.meta, it.text, errata)) : this.support.writers === 'refused' ? NOT_SAFE : null;
      changes.push({ id: it.id, erratumId: errata[0]!.erratumId, receipt: errata[0]!.receipt, before: it.text, after, applied: apply && skipped === null, skipped });
    }
    return { changes, scanned, complete, ...reportConflicts('strike', changes), ...(await this.#notes(changes.length > 0)) };
  }

  /**
   * Takes back one correction (`erratumId`), or every one no longer active, from the struck memories that carry it. A memory
   * still repeating a correction that applies is rendered again with the rest and stays marked; otherwise its original comes
   * back byte-identical with the flag false. A memory changed since the strike is skipped as `"changed"`.
   */
  async undo(erratumId?: string): Promise<Report> {
    const { items, scanned, complete } = await this.#scan();
    // A non-string id is a candidate and is reported "changed" below, as intact() fails.
    const named = (meta: Record<string, unknown>): unknown[] => {
      const list = meta[META.corrections];
      return [meta[META.erratum], ...(Array.isArray(list) ? list.map((c) => c?.erratum_id) : [])];
    };
    let struck = items.filter((it) => it.meta[META.struck] === true);
    if (erratumId !== undefined) {
      struck = struck.filter((it) => named(it.meta).includes(erratumId));
    } else {
      const active = new Set((await this.client.errata(null)).items.map((e) => e.erratumId));
      struck = struck.filter((it) => named(it.meta).some((eid) => typeof eid !== 'string' || !active.has(eid)));
    }
    const changes: Change[] = [];
    for (const it of struck) {
      const id = it.id;
      const eid = String(it.meta[META.erratum]);
      const receipt = String(it.meta[META.receipt] || '');
      const original = it.meta[META.original];
      const { intact: ok, note } = typeof original === 'string' ? await verify(this.client, it.text, it.meta) : { intact: false, note: null };
      if (typeof original !== 'string' || !ok) {
        changes.push({ id, erratumId: eid, receipt, before: it.text, after: it.text, applied: false, skipped: 'changed' });
        continue;
      }
      const remaining = (await this.client.reassertsAll(original, this.session)).filter((e) => e.erratumId !== erratumId);
      const w = undone(original, it.meta, remaining);
      const skipped = await this.#update(id, w.text, w.meta);
      changes.push({ id, erratumId: eid, receipt, before: it.text, after: w.text, applied: skipped === null, skipped, ...(note === null ? {} : { note }) });
    }
    return { changes, scanned, complete, ...reportConflicts('undo', changes), ...(await this.#notes(struck.length > 0)) };
  }

  /** A daemon that sends no `errata` in its `reasserts` reply returns one correction per item; the report says so. */
  async #notes(touched: boolean): Promise<{ notes?: string[] }> {
    if (!touched) return {};
    const caps = (await this.client.health().catch(() => ({ capabilities: ['reasserts_all'] }))).capabilities;
    return Array.isArray(caps) && caps.includes('reasserts_all') ? {} : { notes: [ONE_CORRECTION] };
  }

  /** `memory.add(messages, options)`, rejected with `WithsayStruck` when a message re-asserts an active erratum or repeats withheld content, or `metadata.source_version` is withheld. */
  async add(messages: unknown, options?: Record<string, unknown>): Promise<unknown> {
    const [versions, malformedVersion] = versionsOf((options?.metadata ?? {}) as Record<string, unknown>);
    await refuse(this.client, texts(messages), this.session, this.strict, this.onIncomplete, { versions, malformedVersion, scope: this.guardScope });
    return this.memory.add(messages, options);
  }

  /** The memories with text among up to `limit` items of the scope, the item count, and whether that was all. */
  async #scan(): Promise<{ items: Item[]; scanned: number; complete: boolean }> {
    if (!this.platform) {
      const raw = results(await this.memory.getAll({ filters: this.filters, topK: this.limit }));
      return { items: toItems(raw), scanned: raw.length, complete: raw.length < this.limit };
    }
    const raw: unknown[] = [];
    for (let page = 1; ; page++) {
      const res = await this.memory.getAll({ filters: this.filters, page, pageSize: PAGE_SIZE });
      const got = results(res);
      raw.push(...got);
      if (raw.length >= this.limit) return { items: toItems(raw.slice(0, this.limit)), scanned: this.limit, complete: false };
      if (got.length === 0 || !res.next) return { items: toItems(raw), scanned: raw.length, complete: true };
    }
  }

  /** `memory.update(id, { text, metadata })`; the thrown value's message (≤ 200 chars) when it fails. */
  async #update(id: string, text: string, metadata: Record<string, unknown>): Promise<string | null> {
    if (this.support.writers === 'refused') return NOT_SAFE; // strike and undo rewrite a memory too (§21.1)
    try {
      await this.memory.update(id, { text, metadata });
      return null;
    } catch (e) {
      return message(e);
    }
  }
}

/** Mem0's refusal to update an immutable memory: a write the store rejected, so the outcome is known. */
const rejected = (e: unknown): boolean => /immutable/i.test(message(e));

/** The thrown value's message, at most 200 characters. */
function message(e: unknown): string {
  const m = (e as { message?: unknown } | null)?.message;
  return [...(typeof m === 'string' && m ? m : String(e))].slice(0, 200).join('');
}

/** `res.results`, or a thrown error: an unexpected response must not pass for an empty, complete scope. */
function results(res: any): unknown[] {
  if (!Array.isArray(res?.results)) throw new Error('withsay: unexpected Mem0 getAll response (no results array)');
  return res.results;
}

function toItems(raw: unknown[]): Item[] {
  const out: Item[] = [];
  for (const item of raw as any[]) {
    if (typeof item?.memory === 'string' && item.memory) out.push({ id: String(item.id), text: item.memory, meta: { ...(item.metadata ?? {}) } });
  }
  return out;
}

/** What Mem0 would store: a string, or the string `content` of each non-system message (one object or an array). */
function* texts(messages: unknown): Generator<string> {
  if (typeof messages === 'string') {
    yield messages;
    return;
  }
  const list = Array.isArray(messages) ? messages : messages !== null && typeof messages === 'object' ? [messages] : [];
  for (const m of list) {
    if (m !== null && typeof m === 'object' && m.role !== 'system' && typeof m.content === 'string') yield m.content;
  }
}
