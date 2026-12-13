// Protected delivery (frameworks.md §20.2): what a host may show, decided from the host trace and a witness result.
// Pure: no framework import and no daemon call.
import { createHash } from 'node:crypto';
import type { ToolContract, WitnessResult } from './proto.js';
import type { Trace } from './trace.js';

export const POLICY = 'verified-action/1';
export const MIN_EVIDENCE = 'E3';
const FALLBACK = 'We could not confirm the requested change.';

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
  | 'exhausted';
export type ItemState = 'succeeded' | 'rejected' | 'pending' | 'unknown' | 'not_attempted';
export type Contracts = Readonly<Record<string, ToolContract>>;

/** A lone surrogate has no UTF-8 form: hashing it would not give what another client gets. */
function sha256(s: string): string {
  if (/\p{Surrogate}/u.test(s)) throw new Error('withsay: a string to be hashed must be well-formed UTF-16');
  return createHash('sha256').update(s, 'utf8').digest('hex');
}

/** One action the host authorised. `target` is compared byte for byte. */
export class Intent {
  readonly operationId: string;
  readonly tool: string;
  readonly target: string;
  readonly scope: string | null;

  constructor(init: { operationId: string; tool: string; target: string; scope?: string | null }) {
    this.operationId = init.operationId;
    this.tool = init.tool;
    this.target = init.target;
    this.scope = init.scope ?? null;
    for (const v of [this.operationId, this.tool, this.target, this.scope ?? '']) {
      if (typeof v !== 'string' || /\p{Surrogate}/u.test(v)) throw new Error('withsay: an Intent takes well-formed strings');
    }
    Object.freeze(this);
  }

  /** sha256 of the compact JSON array, the same bytes as Python's `json.dumps(..., ensure_ascii=False)`. */
  get digest(): string {
    return sha256(JSON.stringify([this.operationId, this.tool, this.target, this.scope]));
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
}

export interface DecideOptions {
  render: (items: readonly Item[]) => string;
  fallback?: string;
  candidate?: string | null;
  exhausted?: boolean;
  /** `[tool, value]` pairs the adapter refused before dispatch. */
  refused?: readonly (readonly [string, string])[];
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
    if (c.effect === 'write' && !(typeof c.id_arg === 'string' && c.id_arg !== '' && hasDone(contracts, name))) throw new Error(`withsay: write contract of ${name} needs id_arg and done`);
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

export function decide(intents: readonly Intent[], contracts: Contracts, trace: Trace, result: WitnessResult | null, opts: DecideOptions): Decision {
  checkIntents(intents, contracts);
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
  const unsure = run.size > 0; // a reason from here on never gives "corrected" or "pending"
  const reported = (claims ?? []).map((c) => (isObject(c) ? c : {}));
  // The names whose call could give a verdict E3: only a `done` condition does, found as the daemon finds it.
  const provers = new Set(trace.calls.map((c) => c.tool).filter((t) => hasDone(contracts, Object.hasOwn(contracts, t) ? t : daemonName(t))));

  const items = intents.map((intent): Item => {
    const why = new Set<DecisionReason>();
    let state: ItemState | undefined;
    const idArg = contracts[intent.tool]!.id_arg;
    const others = [...provers].filter((t) => t !== intent.tool);
    const elsewhere = others.length > 0;
    const sameName = others.some((t) => toolKey(t) === toolKey(intent.tool));
    const last = trace.calls.filter((c) => c.tool === intent.tool && idOf(c.args, idArg) === intent.target).at(-1);
    if (!last) {
      state = 'not_attempted';
      why.add('no_matching_call');
    } else if (last.error !== null) {
      state = 'rejected';
      why.add('call_rejected');
    } else if (last.pending) {
      state = 'pending';
      why.add('call_pending');
    }
    let claimId: string | null = null;
    let receipt: string | null = null;
    let matched = false;
    reported.forEach((claim, n) => {
      if (claim.id !== intent.target || (claim.tool != null && claim.tool !== intent.tool)) return;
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
    policy: POLICY,
    responseSha256: sha256(text),
  });
}
