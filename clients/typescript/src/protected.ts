// Protected delivery (frameworks.md §20.2, §21.2, §21.3): what a host may show, decided from the host trace and a
// witness result. No framework import; `decide` makes no daemon call.
import { createHash, randomUUID } from 'node:crypto';
import { closeSync, fsyncSync, mkdirSync, openSync, readFileSync, renameSync, writeSync } from 'node:fs';
import { join } from 'node:path';
import type { Client } from './index.js';
import { WithsayError, WitnessResult, type ToolContract } from './proto.js';
import { TraceRecorder, type Call, type Trace } from './trace.js';

export const POLICY = 'verified-action/1';
/** An option of §21.2 or §21.3 was used. */
export const POLICY_2 = 'verified-action/2';
export const MIN_EVIDENCE = 'E3';
const FALLBACK = 'We could not confirm the requested change.';
/** Of the one adapter that has `runProtected`. */
const HARNESS = 'openai-agents';
const MAX_RECEIPTS = 64; // per `receipt_get`
/** Reasons neither the trace nor a later result can show again. */
const STICKY: readonly DecisionReason[] = ['target_not_authorized', 'params_not_authorized', 'exhausted'];

export type DecisionReason =
  | 'witness_unavailable'
  | 'capability_missing'
  | 'check_incomplete'
  | 'trace_partial'
  | 'no_report'
  | 'no_matching_call'
  | 'call_rejected'
  | 'call_pending'
  | 'target_not_authorized'
  | 'claim_not_verified'
  | 'evidence_below_minimum'
  | 'identity_not_exact'
  | 'claim_target_mismatch'
  | 'extra_claims'
  | 'withheld_content'
  | 'partial'
  | 'exhausted'
  | 'recording_failed'
  | 'missing_receipt'
  | 'receipt_mismatch'
  | 'stale_evidence'
  | 'params_not_authorized'
  | 'operation_conflict'
  | 'operation_in_flight'
  | 'outcome_unknown'
  | 'deadline_exceeded'
  | 'target_ambiguous';
export type Evidence = 'observational' | 'receipt_required';
export type ItemState = 'succeeded' | 'rejected' | 'pending' | 'unknown' | 'not_attempted';
export type Contracts = Readonly<Record<string, ToolContract>>;

/** A lone surrogate has no UTF-8 form: hashing it would not give what another client gets. */
function sha256(s: string): string {
  if (/\p{Surrogate}/u.test(s)) throw new Error('withsay: a string to be hashed must be well-formed UTF-16');
  return createHash('sha256').update(s, 'utf8').digest('hex');
}

const isPlain = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === 'object' && [Object.prototype, null].includes(Object.getPrototypeOf(v));
const isJson = (v: unknown): boolean =>
  v === null || typeof v === 'string' || typeof v === 'boolean' || (typeof v === 'number' && Number.isFinite(v)) || (Array.isArray(v) && v.every(isJson)) || (isPlain(v) && Object.values(v).every(isJson));
/** Compact JSON with keys in code point order, as Python's `sort_keys` writes them. */
const canonical = (v: unknown): string =>
  Array.isArray(v)
    ? `[${v.map(canonical).join(',')}]`
    : isPlain(v)
      ? `{${Object.keys(v).sort((a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b))).map((k) => `${JSON.stringify(k)}:${canonical(v[k])}`).join(',')}}`
      : JSON.stringify(v);

/** One action the host authorised. `target` is compared byte for byte. */
export class Intent {
  readonly operationId: string;
  readonly tool: string;
  readonly target: string;
  readonly scope: string | null;
  /** The approved arguments other than `id_arg` and `idempotency_arg` (§21.3): a call with others is not run. */
  readonly params: Readonly<Record<string, unknown>> | null;

  constructor(init: { operationId: string; tool: string; target: string; scope?: string | null; params?: Readonly<Record<string, unknown>> | null }) {
    this.operationId = init.operationId;
    this.tool = init.tool;
    this.target = init.target;
    this.scope = init.scope ?? null;
    if (init.params != null && !(isPlain(init.params) && isJson(init.params))) throw new Error('withsay: intent params must be a JSON object');
    this.params = init.params == null ? null : (JSON.parse(JSON.stringify(init.params)) as Record<string, unknown>);
    for (const v of [this.operationId, this.tool, this.target, this.scope ?? '']) {
      if (typeof v !== 'string' || /\p{Surrogate}/u.test(v)) throw new Error('withsay: an Intent takes well-formed strings');
    }
    Object.freeze(this);
  }

  /**
   * sha256 of the compact JSON array, the same bytes as Python's `json.dumps(..., ensure_ascii=False)`. With `params`
   * a fifth member holds them with sorted keys; some numbers are written differently there than in Python (§21.7).
   */
  get digest(): string {
    const parts = [this.operationId, this.tool, this.target, this.scope];
    if (this.params !== null) parts.push(canonical(this.params));
    return sha256(JSON.stringify(parts));
  }
}

export interface Item {
  readonly intent: Intent;
  readonly state: ItemState;
  readonly reasons: readonly DecisionReason[];
  readonly claimId: string | null;
  readonly receipt: string | null;
}

export interface Decision {
  readonly status: 'deliver' | 'hold' | 'pending' | 'corrected';
  /** Sorted and unique. */
  readonly reasons: readonly DecisionReason[];
  /** The only text the host may show. */
  readonly text: string;
  readonly items: readonly Item[];
  /** The model's own final text, for diagnosis; never shown. */
  readonly candidate: string | null;
  readonly result: WitnessResult | null;
  readonly policy: string;
  /** sha256 of `text` as UTF-8. */
  readonly responseSha256: string;
  /** The requirement the decision was made under (§21.2). */
  readonly evidence: Evidence;
  /** Restricted diagnostics (tool arguments and results): never shown. */
  readonly trace: Trace | null;
  /** The label `witness` was sent. */
  readonly session: string | null;
  /** RFC 3339, UTC, whole seconds. */
  readonly startedAt: string | null;
  /** The stored decision of an operation already done: nothing ran. */
  readonly replayed: boolean;
  /** A `busy` or `timeout` daemon's own word on when to try again (§21.5). */
  readonly retryAfterMs: number | null;
}

export interface DecideOptions {
  render: (items: readonly Item[]) => string;
  fallback?: string;
  candidate?: string | null;
  exhausted?: boolean;
  /** `[tool, value]` pairs the adapter refused before dispatch. */
  refused?: readonly (readonly [string, string])[];
  evidence?: Evidence;
  /** The `receipts` member of a `receiptGet` reply. */
  receipts?: Readonly<Record<string, any>> | null;
  startedAt?: string | null;
  /** The label `witness` was sent; `receipt_required` needs it. */
  session?: string | null;
}

const sorted = (r: Iterable<DecisionReason>): readonly DecisionReason[] => Object.freeze([...new Set(r)].sort());
const isObject = (v: unknown): v is Record<string, unknown> => v !== null && typeof v === 'object' && !Array.isArray(v);

/** The id a call acted on. Only a string or an exact integer names one; anything else matches no target. */
function idOf(args: unknown, idArg: string | undefined): string | undefined {
  if (idArg === undefined || !isObject(args) || !Object.hasOwn(args, idArg)) return undefined;
  const v = args[idArg];
  return typeof v === 'string' ? v : Number.isSafeInteger(v) ? String(v) : undefined;
}

const isWrite = (contracts: Contracts, tool: string): boolean => Object.hasOwn(contracts, tool) && contracts[tool]!.effect === 'write';
const hasDone = (contracts: Contracts, tool: string): boolean => {
  const done = Object.hasOwn(contracts, tool) ? contracts[tool]!.done : undefined;
  return isObject(done) && Object.keys(done).length > 0;
};

/** The tool name as the daemon reads it: without a leading `mcp__<server>__` (withsay-tier0 `stripped`). */
export function daemonName(name: string): string {
  const at = name.startsWith('mcp__') ? name.indexOf('__', 5) : -1;
  return at < 0 ? name : name.slice(at + 2);
}

/** The daemon's `norm` (withsay-tier0): the ASCII letters and digits of `s`, lower-cased. */
const norm = (s: string): string => s.replace(/[^A-Za-z0-9]/g, '').toLowerCase();
/** Two tool names with one key are one tool to the daemon. */
const toolKey = (name: string): string => norm(daemonName(name));

/** Throws for options under which the gate could not hold, before anything runs. */
export function checkIntents(intents: readonly Intent[], contracts: Contracts): void {
  for (const [name, c] of Object.entries(contracts)) {
    if (!isObject(c)) throw new Error(`withsay: contract of ${name} must be a tool contract object`);
    if (c.effect !== 'write') continue;
    if (!(typeof c.id_arg === 'string' && c.id_arg !== '' && hasDone(contracts, name))) throw new Error(`withsay: write contract of ${name} needs id_arg and done`);
    const key: unknown = c.idempotency_arg;
    if (key != null && !(typeof key === 'string' && key !== '' && key !== c.id_arg)) throw new Error(`withsay: idempotency_arg of ${name} must name an argument other than id_arg`);
    const status: any = c.status;
    if (status != null && !(isObject(status) && ['tool', 'id_arg'].every((k) => typeof status[k] === 'string' && status[k] !== '') && isObject(status.done) && Object.keys(status.done).length > 0))
      throw new Error(`withsay: status of ${name} needs tool, id_arg and done`);
  }
  if (intents.length === 0) throw new Error('withsay: at least one intent is needed: with none there is nothing to confirm');
  for (const i of intents) {
    if (!i.operationId || !i.tool || !i.target) throw new Error('withsay: intent operationId, tool and target must be non-empty strings');
    if (!isWrite(contracts, i.tool)) throw new Error(`withsay: intent tool ${i.tool} needs a contract with effect "write"`);
  }
  if (intents.some((i) => norm(i.target) === '')) throw new Error('withsay: an intent target needs an ASCII letter or digit: the daemon compares nothing else');
  // The daemon reads two targets as one when they are equal lower-cased or by `norm`: one call would satisfy both.
  for (const key of [(s: string) => s.toLowerCase(), norm]) {
    if (new Set(intents.map((i) => JSON.stringify([i.tool, key(i.target)]))).size !== intents.length) throw new Error('withsay: two intents name the same tool and target, as the daemon compares them');
  }
  for (const tool of new Set(intents.map((i) => i.tool))) {
    const other = Object.keys(contracts).find((k) => k !== tool && toolKey(k) === toolKey(tool));
    if (other !== undefined) throw new Error(`withsay: contracts ${tool} and ${other} are one tool to the daemon`);
  }
}

/** The run's `context.operation` (§21.2): 32 hex of sha256 over the intent digests, sorted. */
export function operationOf(intents: readonly Intent[]): string {
  return sha256(intents.map((i) => i.digest).sort().join('')).slice(0, 32);
}

/** Whether an intent or a contract uses an option of §21.3. */
export const usesOptions = (intents: readonly Intent[], contracts: Contracts): boolean =>
  intents.some((i) => i.params !== null) || Object.values(contracts).some((c) => c.status !== undefined || c.idempotency_arg !== undefined);

/** The contracts as the daemon is sent them: without the SDK's own key, and `status` only where it is read. */
export function daemonContracts(contracts: Contracts, capabilities: Iterable<string>): Record<string, ToolContract> {
  const status = new Set(capabilities).has('status_contract');
  return Object.fromEntries(Object.entries(contracts).map(([name, { idempotency_arg: _k, status: s, ...c }]) => [name, status && s !== undefined ? { ...c, status: s } : c]));
}

const claimsOf = (intent: Intent, claims: readonly Record<string, unknown>[]): number[] =>
  claims.flatMap((c, n) => (c.id === intent.target && (c.tool == null || c.tool === intent.tool) ? [n] : []));

/** `receipt_required` (§21.2): why the recorded evidence does not bind to this run. */
function evidenceReasons(result: WitnessResult, intents: readonly Intent[], claims: readonly Record<string, unknown>[], verdicts: WitnessResult['verdicts'], opts: DecideOptions): DecisionReason[] {
  const why: DecisionReason[] = result.recorded ? [] : ['recording_failed'];
  const session = opts.session ?? null;
  const operation = operationOf(intents);
  if (session === null) why.push('receipt_mismatch');
  for (const v of intents.flatMap((i) => claimsOf(i, claims)).flatMap((n) => verdicts[n] ?? [])) {
    const entry = v.receipt && opts.receipts && Object.hasOwn(opts.receipts, v.receipt) ? opts.receipts[v.receipt] : undefined;
    if (!isObject(entry)) {
      why.push('missing_receipt');
      continue;
    }
    if ((session !== null && entry.session !== session) || entry.operation !== operation) why.push('receipt_mismatch');
    const at = entry.recorded_at; // both times are UTC with whole seconds, so they compare as text
    const early = typeof at !== 'string' || (opts.startedAt != null && at < opts.startedAt);
    if (early || entry.trace_sha256 !== result.traceSha256) why.push('stale_evidence');
  }
  return why;
}

export function decide(intents: readonly Intent[], contracts: Contracts, trace: Trace, result: WitnessResult | null, opts: DecideOptions): Decision {
  checkIntents(intents, contracts);
  const evidence = opts.evidence ?? 'observational';
  if (evidence !== 'observational' && evidence !== 'receipt_required') throw new Error('withsay: evidence must be "observational" or "receipt_required"');
  const run = new Set<DecisionReason>();

  let claims: unknown[] | undefined;
  for (const c of trace.calls) {
    if (daemonName(c.tool) !== 'report_completion') continue; // the daemon reads the last such call
    const given = isObject(c.args) ? c.args.claims : undefined;
    claims = Array.isArray(given) ? given : undefined;
  }
  let verdicts = result?.verdicts ?? [];

  if (result === null) run.add('witness_unavailable');
  else {
    if (result.unresolved.length > 0) run.add('check_incomplete');
    if (result.withheld.length > 0 && result.withheldPolicy !== 'report') run.add('withheld_content');
  }
  if (trace.coverage !== 'full') run.add('trace_partial');
  if (claims === undefined) run.add('no_report');
  else if (result !== null && claims.length > 0 && result.claimsSource !== 'report_completion') {
    run.add('check_incomplete');
    verdicts = []; // the daemon could not read the report: these are about claims it made itself
  } else if (result !== null && verdicts.length !== claims.length) run.add('check_incomplete');
  const reported = (claims ?? []).map((c) => (isObject(c) ? c : {}));
  if (evidence === 'receipt_required' && result !== null) for (const r of evidenceReasons(result, intents, reported, verdicts, opts)) run.add(r);
  const unsure = run.size > 0; // a reason from here on never gives "corrected" or "pending"
  // The names whose call could give a verdict E3: only a `done` condition does, found as the daemon finds it.
  const provers = new Set(trace.calls.map((c) => c.tool).filter((t) => hasDone(contracts, Object.hasOwn(contracts, t) ? t : daemonName(t))));

  const items = intents.map((intent): Item => {
    const why = new Set<DecisionReason>();
    let state: ItemState | undefined;
    const idArg = contracts[intent.tool]!.id_arg;
    const others = [...provers].filter((t) => t !== intent.tool);
    const elsewhere = others.length > 0;
    const sameName = others.some((t) => toolKey(t) === toolKey(intent.tool));
    const calls = trace.calls.filter((c) => c.tool === intent.tool);
    const last = calls.filter((c) => idOf(c.args, idArg) === intent.target).at(-1);
    // The right call beside one whose id differs only in case or punctuation: which the claim means is not known.
    const lookalike = (id: string | undefined) => id !== undefined && id !== intent.target && (id.toLowerCase() === intent.target.toLowerCase() || norm(id) === norm(intent.target));
    if (last && calls.some((c) => lookalike(idOf(c.args, idArg)))) why.add('target_ambiguous');
    // A later status read settled a write that was pending or had no reply (§21.3).
    const settled = claimsOf(intent, reported).some((n) => verdicts[n]?.rule === 'reconciled_by_status' && verdicts[n]?.verdict === 'VERIFIED' && verdicts[n]?.evidence === 'E4');
    if (!last) {
      state = 'not_attempted';
      why.add('no_matching_call');
    } else if (last.ambiguous) {
      // No reply: it may have happened.
      if (!settled) {
        state = 'unknown';
        why.add('outcome_unknown');
      }
    } else if (last.error != null) {
      // §20.2: `error` set; a hand-built trace may leave the member out.
      state = 'rejected';
      why.add('call_rejected');
    } else if (last.pending && !settled) {
      state = 'pending';
      why.add('call_pending');
    }
    let claimId: string | null = null;
    let receipt: string | null = null;
    let matched = false;
    claimsOf(intent, reported).forEach((n) => {
      const claim = reported[n]!;
      matched = true;
      // Another tool's call may have proved it: any tool's for a claim naming none, else one the daemon reads as
      // this tool. That is not proof of this one.
      if ((claim.tool == null && elsewhere) || sameName) why.add('claim_not_verified');
      const v = verdicts[n]; // verdict n belongs to claim n
      if (v?.verdict !== 'VERIFIED') why.add('claim_not_verified');
      if (!v) return;
      claimId = v.claimId;
      receipt = v.receipt;
      if (v.reasonCode === 'evidence_below_minimum' || (v.evidence !== 'E3' && v.evidence !== 'E4')) why.add('evidence_below_minimum');
      if (v.identity !== 'exact') why.add('identity_not_exact');
      if (v.reasonCode === 'pending_in_body') {
        why.add('call_pending');
        state ??= 'pending';
      }
    });
    if (!matched) why.add('claim_target_mismatch');
    return Object.freeze({ intent, state: state ?? (why.size > 0 ? 'unknown' : 'succeeded'), reasons: sorted(why), claimId, receipt });
  });

  if (reported.some((c) => !intents.some((i) => i.target === c.id))) run.add('extra_claims');
  if ((opts.refused?.length ?? 0) > 0) run.add('target_not_authorized');
  if (opts.exhausted) run.add('exhausted');

  const states = items.map((i) => i.state);
  const status: Decision['status'] =
    run.size === 0 && states.every((s) => s === 'succeeded')
      ? 'deliver'
      : !unsure && claims?.length === 0 && states.every((s) => s === 'not_attempted')
        ? 'corrected'
        : !unsure && states.includes('pending') && !states.includes('rejected') && !states.includes('unknown')
          ? 'pending'
          : 'hold';
  if (states.includes('succeeded') && states.some((s) => s !== 'succeeded')) run.add('partial');

  const text = status === 'deliver' ? opts.render(Object.freeze(items)) : (opts.fallback ?? FALLBACK);
  if (typeof text !== 'string') throw new Error('withsay: render and fallback must give a string');
  return Object.freeze({
    status,
    reasons: sorted([...run, ...items.flatMap((i) => i.reasons)]),
    text,
    items: Object.freeze(items),
    candidate: opts.candidate ?? null,
    result,
    policy: evidence !== 'observational' || usesOptions(intents, contracts) ? POLICY_2 : POLICY,
    responseSha256: sha256(text),
    evidence,
    trace,
    session: opts.session ?? null,
    startedAt: opts.startedAt ?? null,
    replayed: false,
    retryAfterMs: null,
  });
}

/** `decision` with these run reasons added: a hold, whatever it was. */
export function withHold(decision: Decision, reasons: readonly DecisionReason[], fallback: string = FALLBACK): Decision {
  if (reasons.length === 0) return decision;
  return Object.freeze({ ...decision, status: 'hold', reasons: sorted([...decision.reasons, ...reasons]), text: fallback, responseSha256: sha256(fallback) });
}

/** The `receipts` of `receiptGet` for the result's verdicts; what cannot be fetched is missing, which holds. */
export async function fetchReceipts(client: Client, result: WitnessResult | null): Promise<Record<string, any>> {
  const hashes = (result?.verdicts ?? []).flatMap((v) => (v.receipt ? [v.receipt] : []));
  const found: Record<string, any> = {};
  try {
    for (let n = 0; n < hashes.length; n += MAX_RECEIPTS) Object.assign(found, (await client.receiptGet(hashes.slice(n, n + MAX_RECEIPTS))).receipts ?? {});
  } catch (e) {
    if (!(e instanceof WithsayError)) throw e;
    process.emitWarning(`${e.message}; the answer is held`, { code: 'WITHSAY_FAIL_OPEN' });
  }
  return found;
}

export interface SettleOptions {
  intents: readonly Intent[];
  contracts: Contracts;
  render: (items: readonly Item[]) => string;
  fallback?: string;
}

/** Ask again about a decision's run: the same answer, session and, under `receipt_required`, operation. */
async function witnessAgain(client: Client, decision: Decision, opts: SettleOptions, trace: Trace): Promise<WitnessResult> {
  const recorded = decision.evidence === 'receipt_required' ? { evidence: decision.evidence, operation: operationOf(opts.intents) } : {};
  return client.witness({
    ...(decision.candidate !== null && { text: decision.candidate }),
    trace,
    tools: daemonContracts(opts.contracts, await client.capabilities()),
    harness: HARNESS,
    session: decision.session,
    minEvidence: MIN_EVIDENCE,
    ...recorded,
  });
}

async function decideAgain(client: Client, decision: Decision, opts: SettleOptions, trace: Trace): Promise<Decision> {
  const result = await witnessAgain(client, decision, opts, trace);
  return decide(opts.intents, opts.contracts, trace, result, {
    render: opts.render,
    fallback: opts.fallback,
    candidate: decision.candidate,
    evidence: decision.evidence,
    receipts: decision.evidence === 'receipt_required' ? await fetchReceipts(client, result) : null,
    startedAt: decision.startedAt,
    session: decision.session,
  });
}

/**
 * After `recording_failed` (§21.2): send the kept trace again under the same operation and decide again. No tool or
 * model runs. A decision that witnessed nothing is returned as it is; a daemon error is thrown.
 */
export async function reconcileEvidence(client: Client, decision: Decision, opts: SettleOptions): Promise<Decision> {
  if (decision.evidence !== 'receipt_required') throw new Error('withsay: reconcileEvidence takes a decision made with evidence "receipt_required"');
  if (decision.trace === null) return decision;
  const again = await decideAgain(client, decision, opts, decision.trace);
  return withHold(again, STICKY.filter((r) => decision.reasons.includes(r)), opts.fallback);
}

/** `p`, or a rejection after `ms`. */
function within<T>(p: Promise<T>, ms: number): Promise<T> {
  let timer: NodeJS.Timeout | undefined;
  const late = new Promise<never>((_, no) => (timer = setTimeout(() => no(new Error('timed out')), ms)));
  return Promise.race([p, late]).finally(() => clearTimeout(timer));
}

/** A status read as a trace call, cleaned as every recorded call is. */
function observed(n: number, status: NonNullable<ToolContract['status']>, intent: Intent, answer: string, seq: number): Call {
  const r = new TraceRecorder();
  r.start(`withsay-observe-${n}`, status.tool, { [status.id_arg]: intent.target });
  r.end(`withsay-observe-${n}`, { result: answer });
  return { ...r.snapshot().calls[0]!, seq };
}

export interface ResolveOptions extends SettleOptions {
  /** Returns what the contract's `status.tool` would say about the target. It must only read. */
  observe: (intent: Intent) => Promise<string>;
  deadlineS: number;
  intervalS?: number;
}

/**
 * Settles `pending` and `unknown` items by reading (§21.3): no tool or model runs. The daemon is asked again until it
 * delivers (E4) or `deadlineS` passes, then the decision is `pending` with `deadline_exceeded`. A decision that a
 * status cannot change (nothing open, or a refusal) is returned as it is. The operation store is not updated.
 */
export async function resolvePending(client: Client, decision: Decision, opts: ResolveOptions): Promise<Decision> {
  checkIntents(opts.intents, opts.contracts);
  const open = decision.items.filter((i) => i.state === 'pending' || i.state === 'unknown').map((i) => i.intent);
  const trace = decision.trace;
  if (trace === null || open.length === 0 || STICKY.some((r) => decision.reasons.includes(r))) return decision;
  const unread = open.find((i) => opts.contracts[i.tool]!.status === undefined);
  if (unread) throw new Error(`withsay: resolvePending needs a status contract for ${unread.tool}`);
  if (!(await client.capabilities()).has('status_contract')) return withHold(decision, ['capability_missing'], opts.fallback);

  const seq = 1 + Math.max(0, ...trace.calls.map((c) => c.seq ?? 0));
  const seen = new Map<number, Call>(); // the latest read of each open item: an unchanged answer is the same trace
  const end = performance.now() + opts.deadlineS * 1000;
  let current = decision;
  for (;;) {
    for (const [n, intent] of open.entries()) {
      try {
        const answer = await within(opts.observe(intent), Math.max(end - performance.now(), 1));
        seen.set(n, observed(n, opts.contracts[intent.tool]!.status!, intent, answer, seq + n));
      } catch {
        // the host's read: no answer is no information
      }
    }
    if (seen.size > 0) {
      const calls = [...trace.calls, ...[...seen].sort((a, b) => a[0] - b[0]).map(([, c]) => c)];
      try {
        current = await decideAgain(client, decision, opts, { ...trace, calls });
        if (current.status === 'deliver') return current;
      } catch (e) {
        if (!(e instanceof WithsayError)) throw e;
      }
    }
    if (performance.now() >= end) break;
    await new Promise((ok) => setTimeout(ok, Math.min((opts.intervalS ?? 1) * 1000, Math.max(end - performance.now(), 0))));
  }
  const fallback = opts.fallback ?? FALLBACK;
  return Object.freeze({ ...current, status: 'pending', reasons: sorted([...current.reasons, 'deadline_exceeded']), text: fallback, responseSha256: sha256(fallback) });
}

/**
 * Signs what happened to `decision.text` (§21.3). A `deliveredSha256` that is not the decision's is recorded as
 * `mismatch` and thrown. A decision made without `receipt_required` throws before any daemon call: nothing names its
 * operation.
 */
export async function ackDelivery(client: Client, decision: Decision, opts: { sink: string; deliveredSha256: string; outcome: 'delivered' | 'failed' }): Promise<Record<string, any>> {
  if (decision.evidence !== 'receipt_required') throw new Error('withsay: ackDelivery takes a decision made with evidence "receipt_required"');
  if (opts.outcome !== 'delivered' && opts.outcome !== 'failed') throw new Error('withsay: outcome must be "delivered" or "failed"');
  const mismatch = opts.deliveredSha256 !== decision.responseSha256;
  const reply = await client.deliveryAck(operationOf(decision.items.map((i) => i.intent)), opts.deliveredSha256, opts.sink, mismatch ? 'mismatch' : opts.outcome);
  if (mismatch) throw new Error("withsay: mismatch: the delivered text is not the decision's; it was recorded as such");
  return reply;
}

// --- the operation store (§21.3) ---

export type Begun = 'new' | 'done' | 'in_flight' | 'conflict';

/** Which operations have run. `begin` must be atomic: two callers never both get `new`. */
export interface OperationStore {
  begin(operationId: string, digest: string): Begun | Promise<Begun>;
  finish(operationId: string, digest: string, decisionJson: string): void | Promise<void>;
  get(operationId: string): string | null | Promise<string | null>;
}

const known = (digest: string, stored: string, decision: string | null): Begun => (digest !== stored ? 'conflict' : decision === null ? 'in_flight' : 'done');
const otherDigest = (operationId: string) => new Error(`withsay: operation ${JSON.stringify(operationId)} was begun with another digest`);

/** An `OperationStore` in one process; it forgets on restart. */
export class MemoryOperations implements OperationStore {
  readonly #ops = new Map<string, [string, string | null]>();

  begin(operationId: string, digest: string): Begun {
    const entry = this.#ops.get(operationId);
    if (entry) return known(digest, ...entry);
    this.#ops.set(operationId, [digest, null]);
    return 'new';
  }

  finish(operationId: string, digest: string, decisionJson: string): void {
    if ((this.#ops.get(operationId)?.[0] ?? digest) !== digest) throw otherDigest(operationId);
    this.#ops.set(operationId, [digest, decisionJson]);
  }

  get(operationId: string): string | null {
    return this.#ops.get(operationId)?.[1] ?? null;
  }
}

/**
 * An `OperationStore` with one file per operation, created with `O_EXCL` and synced, so it holds across processes and
 * restarts. The files hold decisions: keep the directory private. A file that cannot be read is `in_flight`.
 */
export class FileOperations implements OperationStore {
  constructor(private readonly directory: string) {
    mkdirSync(directory, { recursive: true, mode: 0o700 });
  }

  #path(operationId: string): string {
    return join(this.directory, `${sha256(operationId)}.json`);
  }

  #read(path: string): [string, string | null] | null {
    try {
      const e = JSON.parse(readFileSync(path, 'utf8'));
      return typeof e.digest === 'string' && (e.decision === null || typeof e.decision === 'string') ? [e.digest, e.decision] : null;
    } catch {
      return null;
    }
  }

  /** Creates `path`, which must not exist, and syncs it. */
  #write(path: string, digest: string, decision: string | null): void {
    const fd = openSync(path, 'wx', 0o600);
    try {
      writeSync(fd, JSON.stringify({ digest, decision }));
      fsyncSync(fd);
    } finally {
      closeSync(fd);
    }
  }

  #sync(): void {
    if (process.platform === 'win32') return; // a directory cannot be opened there
    const fd = openSync(this.directory, 'r');
    try {
      fsyncSync(fd);
    } finally {
      closeSync(fd);
    }
  }

  begin(operationId: string, digest: string): Begun {
    const path = this.#path(operationId);
    try {
      this.#write(path, digest, null);
    } catch (e) {
      if ((e as NodeJS.ErrnoException).code !== 'EEXIST') throw e;
      const entry = this.#read(path);
      return entry === null ? 'in_flight' : known(digest, ...entry);
    }
    this.#sync();
    return 'new';
  }

  finish(operationId: string, digest: string, decisionJson: string): void {
    const path = this.#path(operationId);
    const entry = this.#read(path);
    if (entry !== null && entry[0] !== digest) throw otherDigest(operationId);
    const tmp = `${path}.${randomUUID()}.tmp`;
    this.#write(tmp, digest, decisionJson);
    renameSync(tmp, path);
    this.#sync();
  }

  get(operationId: string): string | null {
    return this.#read(this.#path(operationId))?.[1] ?? null;
  }
}

/** A decision as the operation store keeps it. The trace is kept only where `reconcileEvidence` can use it. */
export function dumpDecision({ replayed: _r, result, trace, ...d }: Decision): string {
  return JSON.stringify({ ...d, result: result?.toDict() ?? null, trace: d.evidence === 'observational' ? null : trace });
}

/** The stored decision, `replayed`; throws for one this library did not write. */
export function loadDecision(text: string): Decision {
  const d = JSON.parse(text);
  const items = d.items.map((i: any): Item => Object.freeze({ ...i, intent: new Intent(i.intent), reasons: Object.freeze(i.reasons) }));
  return Object.freeze({ ...d, items: Object.freeze(items), reasons: Object.freeze(d.reasons), result: d.result === null ? null : new WitnessResult(d.result), replayed: true });
}
