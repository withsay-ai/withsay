// withsay/revocation: client side of the `revocation_check` op (frameworks.md §19, R15). Imports nothing but `./index.js`.
// The caller declares a withdrawal and runs its own routes; the daemon scans what it is given and signs one receipt per
// tested route. Nothing here decides anything: a daemon error or a timeout is thrown to the caller (R17), never absorbed.
import type { Client } from './index.js';

/** Route classes the pilot cannot see; every receipt carries this list (frameworks.md §19.3). */
export const NEVER_OBSERVED = Object.freeze([
  'direct store reads that bypass the tested route',
  'vector similarity over embeddings of the withdrawn text',
  'paraphrased or summarised derivatives without a version tag',
  'caches, including prompt caches',
  'logs, traces and transcripts',
  'backups and snapshots not supplied',
  'fine-tuned or trained model weights',
  'other tenants, stores and namespaces',
  'delayed jobs and exports',
] as const);

/** A document by its caller's id and exactly one of its text or its SHA-256 (64 lower-case hex). */
export interface Source {
  id: string;
  text?: string;
  sha256?: string;
}

/** What the caller declares; the daemon keeps no registry of it (R2). `effective` is RFC 3339 UTC, second precision. */
export interface Withdrawal {
  source: Source;
  markers: readonly string[];
  tenant: string;
  effective: string;
  purpose?: string | null;
  by?: string | null;
}

/** An independently authorised source: proves the tested route can show anything at all (R10). */
export interface Control {
  source: Source;
  markers: readonly string[];
}

/** Wire shapes of §19.2: `retrievalRoute` and `resumeRoute` build them. */
export interface RetrievalRoute {
  kind: 'retrieval';
  name: string;
  queries: string[];
  items: { id: string; text: string; source_version?: string }[];
  complete: boolean;
}
export interface ResumeRoute {
  kind: 'resume';
  name: string;
  checkpoint_b64: string;
}
export type Route = RetrievalRoute | ResumeRoute;

type Found<T> = Iterable<T> | AsyncIterable<T>;

export interface RetrievalOptions<T> {
  id: (result: T) => string;
  /** `null` or `undefined` is sent as empty text (a tag on the result still counts); any other non-string throws TypeError. */
  text: (result: T) => string | null | undefined;
  /** The store's own lineage tag, `<id>@sha256:<64 hex>`, when the application wrote one; a non-string throws TypeError. */
  version?: (result: T) => string | null | undefined;
  /** Your vouch that every result of every query is in the items. Sent as given; default false. */
  complete?: boolean;
}

/**
 * Runs the caller's own `search` once per query, in order, and shapes the results as a retrieval route. Keeps every
 * result except an exact duplicate (same id, text and version tag); a non-string text or tag throws TypeError rather
 * than dropping the result. Never sets `complete` itself.
 */
export async function retrievalRoute<T>(
  name: string,
  search: (query: string) => Found<T> | Promise<Found<T>>,
  queries: readonly string[],
  opts: RetrievalOptions<T>,
): Promise<RetrievalRoute> {
  const items: RetrievalRoute['items'] = [];
  const seen = new Set<string>();
  for (const q of queries) {
    for await (const r of await search(q)) {
      const id = opts.id(r);
      const raw = opts.text(r);
      if (raw != null && typeof raw !== 'string') throw new TypeError(`text of result ${JSON.stringify(id)} is a ${typeof raw}, not a string`);
      const text = raw ?? '';
      const tag = opts.version?.(r) ?? undefined;
      if (tag !== undefined && typeof tag !== 'string') throw new TypeError(`version tag of result ${JSON.stringify(id)} is a ${typeof tag}, not a string`);
      const key = JSON.stringify([id, text, tag ?? null]);
      if (seen.has(key)) continue;
      seen.add(key);
      items.push(tag === undefined ? { id, text } : { id, text, source_version: tag });
    }
  }
  return { kind: 'retrieval', name, queries: [...queries], items, complete: opts.complete ?? false };
}

/**
 * Shapes a checkpoint as a resume route. Bytes are sent as they are, a string as UTF-8, anything else as JSON; a value
 * JSON cannot hold (a Date, a Map, a bigint, a class instance, a cycle) throws TypeError, since a lossy stand-in would
 * hide state from the scan.
 */
export function resumeRoute(name: string, checkpoint: Uint8Array | string | object): ResumeRoute {
  const bytes = checkpoint instanceof Uint8Array ? checkpoint : Buffer.from(typeof checkpoint === 'string' ? checkpoint : toJson(checkpoint), 'utf8');
  return { kind: 'resume', name, checkpoint_b64: Buffer.from(bytes).toString('base64') };
}

function toJson(v: object): string {
  const walk = (x: unknown, path: string, stack: object[]): void => {
    if (x === null || x === undefined || typeof x === 'string' || typeof x === 'boolean') return;
    if (typeof x === 'number') {
      if (!Number.isFinite(x)) throw new TypeError(`${path}: ${x} is not JSON`);
      return;
    }
    if (typeof x !== 'object') throw new TypeError(`${path}: a ${typeof x} is not JSON`);
    if (stack.includes(x)) throw new TypeError(`${path}: circular reference`);
    const proto: unknown = Object.getPrototypeOf(x);
    if (!Array.isArray(x) && proto !== Object.prototype && proto !== null) throw new TypeError(`${path}: ${(proto as { constructor?: { name?: string } }).constructor?.name ?? 'an object'} is not JSON`);
    stack.push(x);
    for (const [k, y] of Object.entries(x)) walk(y, `${path}.${k}`, stack);
    stack.pop();
  };
  walk(v, '$', []);
  return JSON.stringify(v);
}

export interface Hit {
  /** The matching item's id: in this response only, never in a receipt (R16). */
  item: string;
  marker: number | null;
  by: string;
}
export interface ControlResult {
  rule: string;
  verdict: string;
  reason: string;
  claimId: string;
  receipt: string;
  index: number;
}
export interface RouteResult {
  kind: string;
  name: string;
  rule: string;
  verdict: string;
  reason: string;
  claimId: string;
  receipt: string;
  index: number;
  hits: readonly Hit[];
  control: ControlResult | null;
}
/** `status` is `leak`, `not_observed` or `incomplete`. There is no pass: a route was either found to hold the source or not observed to. */
export interface RevocationResult {
  status: string;
  statement: string;
  version: string;
  withdrawalSha256: string;
  routes: readonly RouteResult[];
  unobserved: readonly string[];
  neverObserved: readonly string[];
  /** The daemon's reply as received. */
  raw: Record<string, any>;
}

export interface RevocationCheckParams {
  withdrawal: Withdrawal;
  routes: readonly Route[];
  control?: Control | null;
  /** Routes you know of and did not test; listed in every receipt (R14). */
  unobserved?: readonly string[];
  session?: string | null;
}

/** Sends one `revocation_check`. Rejects with the client's `WithsayError` on any daemon error or timeout (R17). */
export async function revocationCheck(client: Client, p: RevocationCheckParams): Promise<RevocationResult> {
  const w = p.withdrawal;
  const params = {
    withdrawal: { source: wireSource(w.source), markers: [...w.markers], tenant: w.tenant, purpose: w.purpose ?? undefined, by: w.by ?? undefined, effective: w.effective },
    control: p.control ? { source: wireSource(p.control.source), markers: [...p.control.markers] } : undefined,
    routes: [...p.routes],
    unobserved: [...(p.unobserved ?? [])],
    context: { session: p.session ?? undefined, harness: 'sdk' },
  };
  return toResult((await client.request('revocation_check', params)) as Record<string, any>);
}

const wireSource = (s: Source) => ({ id: s.id, text: s.text, sha256: s.sha256 });

function toResult(r: Record<string, any>): RevocationResult {
  return {
    status: r.status,
    statement: r.statement,
    version: r.version,
    withdrawalSha256: r.withdrawal_sha256,
    routes: (r.routes ?? []).map((x: Record<string, any>) => ({
      kind: x.kind,
      name: x.name,
      rule: x.rule,
      verdict: x.verdict,
      reason: x.reason,
      claimId: x.claim_id,
      receipt: x.receipt,
      index: x.index,
      hits: (x.hits ?? []).map((h: Record<string, any>) => ({ item: h.item, marker: h.marker ?? null, by: h.by })),
      control: x.control ? toControl(x.control) : null,
    })),
    unobserved: r.unobserved ?? [],
    neverObserved: r.never_observed ?? [],
    raw: r,
  };
}

const toControl = (c: Record<string, any>): ControlResult => ({ rule: c.rule, verdict: c.verdict, reason: c.reason, claimId: c.claim_id, receipt: c.receipt, index: c.index });
