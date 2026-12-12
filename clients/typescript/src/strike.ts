// Shared strike core of the memory connectors (frameworks.md §15.2): marker text, flags, write-back refusal.
// Imports the client core, and re-exports the connector types of unlearn.ts. Byte-identical with Python's `withsay._strike` (spec/conformance/strike/marker.json).
import { failOpen, WithsayError, type Client, type Erratum } from './index.js';

// What the connectors share with the withholding client (unlearn.ts): its connector types and the retrieval route builder.
export { retrievalRoute } from './revocation.js';
export type { Connector, Item as StoreItem, Original, Outcome, Pending, Scan } from './unlearn.js';

export const META = {
  struck: 'withsay_struck',
  erratum: 'withsay_erratum',
  receipt: 'withsay_receipt',
  original: 'withsay_original',
} as const;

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
}

export interface Report {
  readonly changes: readonly Change[];
  readonly scanned: number;
  /** False when `limit` cut the scan. */
  readonly complete: boolean;
}

// Python's str.splitlines() terminators; a trailing one adds no empty line.
const LINE_BREAK = /\r\n|[\n\r\v\f\x1c\x1d\x1e\x85\u2028\u2029]/;
function splitlines(s: string): string[] {
  const parts = s.split(LINE_BREAK);
  if (parts.at(-1) === '') parts.pop();
  return parts;
}

/** `contract.md` §9.1 marker form on every line, so the matcher no longer sees the claim. */
export function struckText(text: string, e: Erratum): string {
  const hex12 = (e.receipt.startsWith('sha256:') ? e.receipt.slice(7) : e.receipt).slice(0, 12);
  const reason = splitlines(e.reason).join(' ');
  const lines = splitlines(text).map((line) => `STRUCK ${e.erratumId}: ${line}`);
  return [...lines, `ERRATUM ${e.erratumId}: ${reason}; receipt sha256:${hex12}…`].join('\n');
}

/**
 * Struck by withsay and unchanged since: exactly the marker lines of the stored original, then the erratum line.
 * Anything added, removed or edited after the strike makes it false, so undo reports it as changed.
 */
export function intact(text: string, meta: Record<string, unknown>): boolean {
  const eid = meta[META.erratum];
  const original = meta[META.original];
  const receipt = meta[META.receipt];
  if (meta[META.struck] !== true || typeof eid !== 'string' || typeof original !== 'string' || typeof receipt !== 'string') return false;
  const lines = text.split('\n');
  const last = lines.pop() ?? '';
  const want = splitlines(original).map((line) => `STRUCK ${eid}: ${line}`);
  const hex12 = (receipt.startsWith('sha256:') ? receipt.slice(7) : receipt).slice(0, 12);
  return (
    lines.length === want.length &&
    lines.every((line, i) => line === want[i]) &&
    last.startsWith(`ERRATUM ${eid}: `) &&
    last.endsWith(`; receipt sha256:${hex12}…`)
  );
}

export function struckMeta(meta: Record<string, unknown>, original: string, e: Erratum): Record<string, unknown> {
  return { ...meta, [META.struck]: true, [META.erratum]: e.erratumId, [META.receipt]: e.receipt, [META.original]: original };
}

/** The flags stay as the trail; only the copy of the claim is cleared. */
export function restoredMeta(meta: Record<string, unknown>): Record<string, unknown> {
  return { ...meta, [META.struck]: false, [META.original]: '' };
}

/**
 * Rejects with `WithsayStruck` for the first text that re-asserts an active erratum or repeats withheld content
 * (`withheldId` is then set). A daemon failure fails open (one warning per process) unless `strict`; a daemon that
 * does not know `unlearn_scan` has nothing withheld, so the scan is skipped.
 */
export async function refuse(client: Client, texts: Iterable<string>, session: string | null, strict: boolean): Promise<void> {
  const all = [...texts]; // read once: callers pass generators
  let hit: Erratum | null = null;
  let withheld: string | null = null;
  try {
    for (const text of all) {
      if ((hit = await client.reasserts(text, session)) !== null) break;
    }
    if (hit === null && all.length > 0) {
      try {
        withheld = (await client.scan(all, { session, site: 'write_back' }))[0]?.id ?? null; // a refused write
      } catch (e) {
        if (!(e instanceof WithsayError && e.code === 'unknown_op')) throw e;
      }
    }
  } catch (e) {
    failOpen(e, strict);
  }
  if (hit !== null) throw new WithsayStruck(hit);
  if (withheld !== null) throw forWithheld(withheld);
}
