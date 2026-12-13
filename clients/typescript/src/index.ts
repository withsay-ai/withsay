// withsay: client for `withsay serve` (frameworks.md §7.2). Imports no agent framework.
import { Connection, discover, Errata, isBrokenPipe, readServeInfo, toErratum, toHit, toScanResult, WithsayError, WitnessResult, type Erratum, type Hit, type ScanResult, type ToolContract } from './proto.js';

export * from './claims.js';
export { TraceRecorder, type Call, type Coverage, type Effect, type Trace } from './trace.js';
export {
  discover,
  Errata,
  WithsayContradicted,
  WithsayError,
  WithsayIncomplete,
  WithsayUnavailable,
  WitnessResult,
  type Erratum,
  type EvidenceLevel,
  type Hit,
  type Notice,
  type ReasonCode,
  type ScanResult,
  type ServeInfo,
  type ToolContract,
  type Uncovered,
  type Verdict,
  type VersionHit,
} from './proto.js';
export { configureSessions } from './sessions.js';
// The rest of protected.ts is for the adapters.
export {
  ackDelivery,
  checkIntents,
  daemonName,
  decide,
  FileOperations,
  Intent,
  MemoryOperations,
  MIN_EVIDENCE,
  operationOf,
  POLICY,
  POLICY_2,
  reconcileEvidence,
  resolvePending,
  type Begun,
  type Contracts,
  type DecideOptions,
  type Decision,
  type DecisionReason,
  type Evidence,
  type Item,
  type ItemState,
  type OperationStore,
  type ResolveOptions,
  type SettleOptions,
} from './protected.js';

export const VERSION = '0.4.0';
const CONNECT_TIMEOUT_MS = 200;

export interface ClientOptions {
  /** Path to a `serve.json`; else `$WITHSAY_SERVE`, else walk up from the cwd. */
  endpoint?: string;
  /** Read timeout in seconds (default 2, as in the Python client). */
  timeout?: number;
}

/** Where a scanned text was seen: it decides the channel and the reply a recorded sighting is signed with. */
export type ScanSite = 'context' | 'tool_result' | 'write_back' | 'output';

export interface ScanOptions {
  session?: string | null;
  /** False: no receipt is appended. */
  record?: boolean;
  /** Left out: the daemon's default, `output`. */
  site?: ScanSite;
  /** Source versions to check against active withholdings (§20.1). Send only when `capabilities()` has `version_guard`. */
  versions?: readonly string[];
  /** The writer's hold scope (§21.3). Send only when `capabilities()` has `hold_scope`. */
  scope?: string | null;
}

export interface WitnessParams {
  claims?: Record<string, unknown>[];
  text?: string;
  trace?: unknown;
  /** A tool's effect, or its contract (`ToolContract`): what it acts on, and when its result counts as done. */
  tools?: Record<string, 'read' | 'write' | 'unknown' | ToolContract>;
  /** Verdicts below this evidence level are reported UNVERIFIABLE with `reasonCode: 'evidence_below_minimum'`. */
  minEvidence?: 'E1' | 'E2' | 'E3' | 'E4';
  harness?: string;
  session?: string | null;
  turn?: string | null;
  agentId?: string | null;
  tiers?: readonly number[];
  /** Documents the app supplied; values stated in `text` are checked against them (frameworks.md §16). */
  sources?: readonly { name?: string; text: string }[];
  /** The trace's string tool results are sources too; they verify a value but contradict one only when the trace is complete (frameworks.md §17 G14). */
  traceSources?: boolean;
  /** `receipt_required` (with `operation`) needs the capability of that name (frameworks.md §21.2). */
  evidence?: 'observational' | 'receipt_required';
  /** 1 to 64 of `A-Za-z0-9._-`. */
  operation?: string;
  /** The host's hold scope (unlearn.md §21.3); needs `hold_scope`. */
  scope?: string;
  /** Asks for `WitnessResult.timing` (§21.5). */
  timing?: boolean;
}

export class Client {
  readonly #endpoint: string | undefined;
  readonly #timeoutMs: number;
  #conn: Promise<Connection> | undefined;
  #profile: 'standard' | 'strict' | undefined; // health.profile, read once per connection
  #capabilities: ReadonlySet<string> | undefined; // health.capabilities, likewise
  #seq = 0;

  constructor(opts: ClientOptions = {}) {
    this.#endpoint = opts.endpoint;
    this.#timeoutMs = (opts.timeout ?? 2) * 1000;
  }

  async witness(p: WitnessParams = {}): Promise<WitnessResult> {
    const context = { harness: p.harness ?? 'sdk', session: p.session, turn: p.turn, agent_id: p.agentId, tiers: p.tiers ?? [0], min_evidence: p.minEvidence, evidence: p.evidence, operation: p.operation, scope: p.scope, timing: p.timing || undefined };
    const r = await this.request('witness', { claims: p.claims, text: p.text, trace: p.trace, tools: p.tools, sources: p.sources, trace_sources: p.traceSources || undefined, context });
    return new WitnessResult(r as Record<string, unknown>);
  }

  async errata(session: string | null = null, opts: { snapshot?: boolean } = {}): Promise<Errata> {
    return new Errata((await this.request('errata', { session, snapshot: opts.snapshot ?? false })) as object);
  }

  /** Every active erratum `text` re-asserts, ordered by id. Falls back to the single `erratum` of an older daemon. */
  async reassertsAll(text: string, session: string | null = null): Promise<readonly Erratum[]> {
    const r = (await this.request('reasserts', { text, session })) as { erratum?: Record<string, unknown> | null; errata?: Record<string, unknown>[] };
    return Object.freeze((r.errata ?? (r.erratum ? [r.erratum] : [])).map(toErratum));
  }

  /** The errata with these ids (at most 64) as the ledger holds them, active or withdrawn. Empty when the daemon does not send `named`. */
  async errataNamed(ids: readonly string[], session: string | null = null): Promise<readonly Erratum[]> {
    const r = (await this.request('errata', { session, snapshot: false, ids })) as { named?: Record<string, unknown>[] };
    return Object.freeze((r.named ?? []).map(toErratum));
  }

  async reasserts(text: string, session: string | null = null): Promise<Erratum | null> {
    const r = (await this.request('reasserts', { text, session })) as { erratum: Record<string, unknown> | null };
    return r.erratum ? toErratum(r.erratum) : null;
  }

  async strike(claimId: string, opts: { receipt?: string | null; apply?: boolean } = {}): Promise<Record<string, any>> {
    return (await this.request('strike', { claim_id: claimId, receipt: opts.receipt ?? null, apply: opts.apply ?? false })) as Record<string, any>;
  }

  async unstrike(claimId: string, reason: string): Promise<Record<string, any>> {
    return (await this.request('unstrike', { claim_id: claimId, reason })) as Record<string, any>;
  }

  async trace(claimId: string): Promise<Record<string, any>[]> {
    return ((await this.request('trace', { claim_id: claimId })) as { occurrences: Record<string, any>[] }).occurrences;
  }

  /**
   * Withheld markers found in `texts`, with byte ranges. `record: false` appends no receipt. `site` says where the texts
   * were seen, which decides the channel and the reply a recorded sighting is signed with: `context` or `tool_result` (a
   * rewrite before a model reads it), `write_back` (a refused write) or `output` (a final answer). Left out: the daemon's
   * default, `output`.
   */
  async scan(texts: readonly string[], opts: ScanOptions = {}): Promise<readonly Hit[]> {
    return (await this.scanDetailed(texts, opts)).hits;
  }

  /** `scan`, and whether it read everything: `complete` is false when the daemon cut the scan or warned it cannot match something. */
  async scanDetailed(texts: readonly string[], opts: ScanOptions = {}): Promise<ScanResult> {
    const params = { texts, session: opts.session ?? null, record: opts.record ?? true, ...(opts.site === undefined ? {} : { site: opts.site }), ...(opts.versions?.length ? { versions: opts.versions } : {}), ...(opts.scope != null && { scope: opts.scope }) };
    return toScanResult((await this.request('unlearn_scan', params)) as Record<string, any>);
  }

  /** `{ receipts: { hash: {...} }, missing }` for at most 64 receipt hashes (frameworks.md §21.2); needs `receipt_required`. */
  async receiptGet(receipts: readonly string[]): Promise<Record<string, any>> {
    return (await this.request('receipt_get', { receipts })) as Record<string, any>;
  }

  /** Signs what the host reports about one delivery (frameworks.md §21.3); needs `delivery_ack`. */
  async deliveryAck(operation: string, responseSha256: string, sink: string, outcome: 'delivered' | 'failed' | 'mismatch'): Promise<Record<string, any>> {
    return (await this.request('delivery_ack', { operation, response_sha256: responseSha256, sink, outcome })) as Record<string, any>;
  }

  async health(): Promise<Record<string, any>> {
    return (await this.request('health', {})) as Record<string, any>;
  }

  /**
   * The daemon's defaults profile (`health.profile`), read once per connection. A daemon without the field, with a
   * value this client does not know, or one that cannot be reached is `standard`; an unreachable daemon is asked again
   * at the next call.
   */
  async profile(): Promise<'standard' | 'strict'> {
    if (this.#profile === undefined) {
      try {
        const profile = (await this.health()).profile === 'strict' ? 'strict' : 'standard';
        this.#profile = profile;
      } catch (e) {
        if (e instanceof WithsayError) return 'standard';
        throw e;
      }
    }
    return this.#profile ?? 'standard';
  }

  /** `health.capabilities`, read once per connection. Empty, and asked again next time, when the daemon cannot be reached. */
  async capabilities(): Promise<ReadonlySet<string>> {
    if (this.#capabilities === undefined) {
      try {
        const names = (await this.health()).capabilities;
        this.#capabilities = new Set(Array.isArray(names) ? names : []);
      } catch (e) {
        if (e instanceof WithsayError) return new Set();
        throw e;
      }
    }
    return this.#capabilities ?? new Set();
  }

  async close(): Promise<void> {
    const c = this.#conn;
    this.#conn = undefined;
    this.#profile = undefined;
    this.#capabilities = undefined;
    if (c) (await c.catch(() => undefined))?.close();
  }

  /** Sends any op. The connection is opened lazily, reused, and reopened once when a reused one turns out broken. */
  async request(op: string, params: unknown): Promise<unknown> {
    const id = String(++this.#seq);
    let fresh = false;
    if (!this.#conn || (await this.#conn.catch(() => undefined))?.closed !== false) {
      this.#conn = this.#open();
      fresh = true;
    }
    const conn = await this.#conn.catch((e) => {
      this.#conn = undefined;
      throw e;
    });
    try {
      return await conn.request(id, op, params, this.#timeoutMs);
    } catch (e) {
      if (fresh || !isBrokenPipe(e)) throw e;
      this.#conn = this.#open();
      return (await this.#conn).request(id, op, params, this.#timeoutMs);
    }
  }

  #open(): Promise<Connection> {
    this.#profile = undefined;
    this.#capabilities = undefined;
    return Promise.resolve().then(() => Connection.open(readServeInfo(discover(this.#endpoint)), CONNECT_TIMEOUT_MS));
  }
}

/**
 * Whether an incomplete check holds the write or the answer. An explicit `onIncomplete` wins; left out, the daemon's
 * `health.profile` decides (`strict` means `stop`). A client without `profile` is `standard`.
 */
export async function stopOnIncomplete(client: Pick<Client, 'profile'> | { profile?: undefined }, onIncomplete?: 'proceed' | 'stop'): Promise<boolean> {
  if (onIncomplete !== undefined) return onIncomplete === 'stop';
  return typeof client.profile === 'function' && (await client.profile()) === 'strict';
}

let warned = false;
/**
 * Adapter failure policy (§7.3 rule 6): a `WithsayError` warns once per process and is swallowed,
 * unless `strict`. Anything else is rethrown.
 */
export function failOpen(e: unknown, strict = false): void {
  if (strict || !(e instanceof WithsayError)) throw e;
  if (warned) return;
  warned = true;
  process.emitWarning(`${e.message}; continuing without verification`, { code: 'WITHSAY_FAIL_OPEN' });
}
