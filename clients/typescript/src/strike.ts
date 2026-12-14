// Shared strike core of the memory connectors (frameworks.md §15.2): marker text, flags, write-back refusal.
// Imports the client core, and re-exports the connector types of unlearn.ts. Byte-identical with Python's `withsay._strike` (spec/conformance/strike/marker.json).
import { createHash } from 'node:crypto';
import { failOpen, stopOnIncomplete, WithsayError, WithsayIncomplete, type Client, type Erratum } from './index.js';

// What the connectors share with the withholding client (unlearn.ts): its connector types and the retrieval route builder.
export { retrievalRoute } from './revocation.js';
export type { Connector, Item as StoreItem, Original, Outcome, Pending, Read, Scan } from './unlearn.js';

export const META = {
  struck: 'withsay_struck',
  erratum: 'withsay_erratum',
  receipt: 'withsay_receipt',
  original: 'withsay_original',
  /** `sha256:<hex>` of the entire rendered text the strike wrote. */
  digest: 'withsay_digest',
  /** `[{erratum_id, receipt}]` in id order; `erratum` and `receipt` above hold the first. */
  corrections: 'withsay_corrections',
} as const;

/** What `on_incomplete` does with a check that was cut or could not run: `proceed` writes as before, `stop` raises `WithsayIncomplete`. Left out, the daemon's `health.profile` decides: `stop` under `strict`, else `proceed`. */
export type OnIncomplete = 'proceed' | 'stop';

/** Said in a report when the daemon cannot return a withdrawn correction (no `named` in its `errata` reply). */
export const NOT_NAMED = 'correction line not checked: this daemon cannot return a withdrawn correction';
/** Said in a report when the daemon sends one correction per item (no `errata` in its `reasserts` reply). */
export const ONE_CORRECTION = 'this daemon returns one correction per item';

/** Raised by a connector's guarded write when the text re-asserts an active erratum; nothing was written. */
export class WithsayStruck extends WithsayError {
  /** The id (`W-0042`) of the withholding the text repeats, or null for an erratum. */
  readonly withheldId: string | null;
  /** For a withholding, an erratum-shaped record holding only its fixed sentence; read `withheldId` first. */
  constructor(readonly erratum: Erratum, withheldId: string | null = null) {
    super('struck', erratum.text);
    this.withheldId = withheldId;
  }
}

/** The sentence of a refusal for withheld content; it never quotes the match. */
export const withheldRefusal = (id: string): string => `This text repeats content the operator withheld (${id}); it was not written.`;

function forWithheld(id: string): WithsayStruck {
  const text = withheldRefusal(id);
  return new WithsayStruck({ erratumId: id, claimId: '', excerpt: '', reason: text, date: '', receipt: '', display: text, text }, id);
}

export interface Change {
  readonly id: string;
  readonly erratumId: string;
  readonly receipt: string;
  readonly before: string;
  readonly after: string;
  readonly applied: boolean;
  /** Why the item was left as it was; null when applied or in a dry run. */
  readonly skipped: string | null;
  /** A limit of the check that decided this item, present only when there is one. */
  readonly note?: string;
}

export interface Report {
  readonly changes: readonly Change[];
  readonly scanned: number;
  /** False when `limit` cut the scan. */
  readonly complete: boolean;
  /** Limits of the daemon that touched this run, present only when there are any. */
  readonly notes?: readonly string[];
  /** `{ strike: n }` or `{ undo: n }`: items skipped as changed, with `replan`; both present only when there are any. */
  readonly conflicts?: Readonly<Record<string, number>>;
  readonly replan?: string;
}

/** `conflicts` and `replan` for a report (frameworks.md §21.1). */
export function reportConflicts(verb: 'strike' | 'undo', changes: readonly Change[]): Pick<Report, 'conflicts' | 'replan'> {
  const n = changes.filter((c) => c.skipped?.startsWith('changed')).length;
  return n === 0 ? {} : { conflicts: { [verb]: n }, replan: `${n} item(s) changed since they were read; plan again` };
}

// Python's str.splitlines() terminators; a trailing one adds no empty line.
const LINE_BREAK = /\r\n|[\n\r\v\f\x1c\x1d\x1e\x85\u2028\u2029]/;
function splitlines(s: string): string[] {
  const parts = s.split(LINE_BREAK);
  if (parts.at(-1) === '') parts.pop();
  return parts;
}

const byId = (a: Erratum, b: Erratum): number => (a.erratumId < b.erratumId ? -1 : a.erratumId > b.erratumId ? 1 : 0);
const asList = (e: Erratum | readonly Erratum[]): Erratum[] => ('erratumId' in e ? [e] : [...e]).sort(byId);
const hex12Of = (receipt: string): string => (receipt.startsWith('sha256:') ? receipt.slice(7) : receipt).slice(0, 12);

/** `sha256:` and the hex SHA-256 of the UTF-8 bytes of `text`. */
export const digestOf = (text: string): string => `sha256:${createHash('sha256').update(text, 'utf8').digest('hex')}`;

/**
 * `contract.md` §9.1 marker form on every line, so the matcher no longer sees the claim, then one `ERRATUM` line per
 * correction in id order. The lines carry the lowest id.
 */
export function struckText(text: string, errata: Erratum | readonly Erratum[]): string {
  const list = asList(errata);
  const lines = splitlines(text).map((line) => `STRUCK ${list[0]!.erratumId}: ${line}`);
  return [...lines, ...list.map((e) => `ERRATUM ${e.erratumId}: ${splitlines(e.reason).join(' ')}; receipt sha256:${hex12Of(e.receipt)}…`)].join('\n');
}

/**
 * Struck by withsay and unchanged since. With `withsay_digest`: the text hashes to it. Without (an item an older client
 * wrote): exactly the marker lines of the stored original, then an erratum line; `verify` checks that line against the ledger.
 */
export function intact(text: string, meta: Record<string, unknown>): boolean {
  const eid = meta[META.erratum];
  const original = meta[META.original];
  if (meta[META.struck] !== true || typeof eid !== 'string' || typeof original !== 'string') return false;
  const digest = meta[META.digest];
  if (digest !== undefined) return digestOf(text) === digest;
  const receipt = meta[META.receipt];
  if (typeof receipt !== 'string') return false;
  const lines = text.split('\n');
  const last = lines.pop() ?? '';
  const want = splitlines(original).map((line) => `STRUCK ${eid}: ${line}`);
  return (
    lines.length === want.length &&
    lines.every((line, i) => line === want[i]) &&
    last.startsWith(`ERRATUM ${eid}: `) &&
    last.endsWith(`; receipt sha256:${hex12Of(receipt)}…`)
  );
}

/** `intact`, and for an item without a digest the correction line compared with the one the ledger holds. `note` states a limit. */
export async function verify(client: Client, text: string, meta: Record<string, unknown>): Promise<{ intact: boolean; note: string | null }> {
  if (!intact(text, meta)) return { intact: false, note: null };
  if (meta[META.digest] !== undefined) return { intact: true, note: null };
  const eid = meta[META.erratum] as string;
  const named = (await client.errataNamed([eid], null)).find((e) => e.erratumId === eid);
  if (named === undefined) return { intact: true, note: NOT_NAMED };
  return { intact: struckText(meta[META.original] as string, named) === text, note: null };
}

export function struckMeta(meta: Record<string, unknown>, original: string, errata: Erratum | readonly Erratum[]): Record<string, unknown> {
  const list = asList(errata);
  return {
    ...meta,
    [META.struck]: true,
    [META.erratum]: list[0]!.erratumId,
    [META.receipt]: list[0]!.receipt,
    [META.original]: original,
    [META.digest]: digestOf(struckText(original, list)),
    [META.corrections]: list.map((e) => ({ erratum_id: e.erratumId, receipt: e.receipt })),
  };
}

/** The flags stay as the trail; only the copy of the claim is cleared. */
export function restoredMeta(meta: Record<string, unknown>): Record<string, unknown> {
  return { ...meta, [META.struck]: false, [META.original]: '' };
}

/** What undo writes: the original back, or, while a correction still applies to it, the original rendered again with those. */
export function undone(original: string, meta: Record<string, unknown>, remaining: readonly Erratum[]): { text: string; meta: Record<string, unknown> } {
  return remaining.length === 0 ? { text: original, meta: restoredMeta(meta) } : { text: struckText(original, remaining), meta: struckMeta(meta, original, remaining) };
}

/** The `source_version` tag a written value carries, for `refuse`: `[versions, malformed]`. */
export function versionsOf(meta: Readonly<Record<string, unknown>>): [readonly string[], boolean] {
  const v = meta.source_version;
  if (v === undefined) return [[], false]; // never reaches a store as JSON: the same as absent
  return typeof v === 'string' && v !== '' ? [[v], false] : [[], true];
}

/** What the daemon accepts; one version outside it would fail the whole scan, the text check with it. */
const sendable = (v: string): boolean => v !== '' && Buffer.byteLength(v) <= 4096 && !/\p{Surrogate}/u.test(v);

/** The withholding that holds one of `versions`, asked without the text; null when none does or none can say. */
async function versionHeld(client: Client, versions: string[], session: string | null, scope: string | null): Promise<string | null> {
  try {
    if (!(await client.capabilities()).has('version_guard')) return null;
    return (await client.scanDetailed([], { session, site: 'write_back', versions, scope })).versionHits[0]?.id ?? null;
  } catch (e) {
    if (e instanceof WithsayError) return null;
    throw e;
  }
}

const NO_GENERATION = 'the daemon reports no hold generation; the write cannot be rechecked';
let warnedNoGeneration = false;

/** A scan reply without `generation` (frameworks.md §21.1): incomplete under stop, one warning per process under proceed. */
function noGeneration(stop: boolean, why: string[]): void {
  if (stop) why.push(NO_GENERATION);
  else if (!warnedNoGeneration) {
    warnedNoGeneration = true;
    process.emitWarning(NO_GENERATION, { code: 'WITHSAY_NO_GENERATION' });
  }
}

/**
 * Rejects with `WithsayStruck` for the first text that re-asserts an active erratum or repeats withheld content, or a
 * source version that an active withholding holds (`withheldId` is then set). A daemon failure fails open (one warning
 * per process) unless `strict`; a daemon that does not know `unlearn_scan` has nothing withheld, so the scan is skipped.
 * Under `onIncomplete: 'stop'` an `unknown_op`, a cut scan, a scan warning or a version that could not be checked
 * rejects with `WithsayIncomplete`, and so does a daemon failure unless `strict`, which rejects with the failure itself. Resolves to the guard's generation, if known.
 */
export async function refuse(
  client: Client,
  texts: Iterable<string>,
  session: string | null,
  strict: boolean,
  onIncomplete?: OnIncomplete,
  opts: { versions?: readonly string[]; malformedVersion?: boolean; scope?: string | null } = {},
): Promise<number | undefined> {
  const stop = await stopOnIncomplete(client, onIncomplete);
  const all = [...texts]; // read once: callers pass generators
  const versions = opts.versions ?? [];
  let hit: Erratum | null = null;
  let withheld: string | null = null;
  let generation: number | undefined;
  let scope: string | null = null;
  const why: string[] = opts.malformedVersion ? ['source_version is not a string'] : [];
  let sent = versions.filter(sendable).slice(0, 64);
  if (sent.length < versions.length) why.push('source_version not sent: the daemon takes at most 64 of 1 to 4096 bytes');
  try {
    // §21.3: a daemon that cannot scope holds is scanned unscoped, which only matches more.
    if (opts.scope != null) {
      if ((await client.capabilities()).has('hold_scope')) scope = opts.scope;
      else why.push('the daemon cannot scope holds');
    }
    for (const text of all) {
      if ((hit = await client.reasserts(text, session)) !== null) break;
    }
    // Scanned even when no version can be sent: a daemon that is down must still raise under `strict`.
    if (hit === null && (all.length > 0 || versions.length > 0)) {
      if (sent.length > 0 && !(await client.capabilities()).has('version_guard')) {
        why.push('the daemon cannot check source versions');
        sent = [];
      }
      try {
        const scan = await client.scanDetailed(all, { session, site: 'write_back', versions: sent, scope }); // a refused write
        withheld = scan.hits[0]?.id ?? scan.versionHits[0]?.id ?? null;
        generation = scan.generation;
        if (generation === undefined) noGeneration(stop, why);
        if (scan.truncated) why.push('the scan was cut');
        else if (scan.warnings.length > 0) why.push(`scan warning: ${scan.warnings[0]}`);
      } catch (e) {
        if (!(e instanceof WithsayError && e.code === 'unknown_op')) throw e;
        why.push('this daemon cannot scan for withheld content');
      }
    }
  } catch (e) {
    // A text too large for one scan (4 MiB) or one request (8 MiB) refuses the whole check: still ask about the
    // versions alone. The text stays unchecked, so this error then stands.
    if (hit === null && all.length > 0 && sent.length > 0 && e instanceof WithsayError && (e.code === 'bad_request' || e.code === 'too_large')) {
      withheld = await versionHeld(client, sent, session, scope);
    }
    if (withheld === null) {
      if (stop && !strict && e instanceof WithsayError) throw new WithsayIncomplete(`daemon error: ${e.message}`);
      failOpen(e, strict);
    }
  }
  if (hit !== null) throw new WithsayStruck(hit);
  if (withheld !== null) throw forWithheld(withheld);
  if (stop && why.length > 0) throw new WithsayIncomplete(why.join('; '));
  return generation;
}
