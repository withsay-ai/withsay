// withsay/unlearn: client side of the withholding ops (docs/design/unlearn.md §10.3).
// Withsay changes no model. A withholding replaces a subject with a placeholder in the channels the caller shows it,
// checks text for the subject, signs what it did and keeps what it replaced in a local vault so it can be put back.
// A daemon error is thrown to the caller (R17), never absorbed. A result has no success flag and no truth value.
// Zero runtime dependencies.
import type { Client, Hit, ScanOptions } from './index.js';
import { WithsayError } from './proto.js';
import type { Control } from './revocation.js';

export type { Hit } from './index.js';

/** Printed once per result. The same strings are in the Rust and Python sides. */
export const HEADER = 'Withsay changes no model. A withholding acts on the channels listed below and on nothing else.';

/** Printed and signed with every result, in this order. */
export const NOT_REACHED = Object.freeze([
  'trained or fine-tuned model weights',
  'provider-side logs, retention and abuse-monitoring copies',
  'provider and harness prompt caches',
  'context already sent to a model in a running session',
  'answers already delivered',
  'paraphrased, summarised or translated derivatives without a tag or a declared link',
  'embeddings outside the registered channels',
  'stores, files and namespaces not given to the plan',
  'backups, snapshots, replicas and git history',
  'logs, traces and exports written before the withholding',
  'other machines, clones and tenants',
  'anything a person remembers or copied by hand',
] as const);

/** What the caller withholds: its `text` (the daemon hashes it) or only its `sha256`, and 1 to 16 explicit `markers` of 12 to 512 folded characters. */
export interface Subject {
  id: string;
  text?: string;
  sha256?: string;
  markers: readonly string[];
  tags?: readonly string[];
  /** Default `local`. */
  scope?: string;
  purpose?: string | null;
  derived?: readonly string[];
  /** Holds this scope only (§21.3, 1 to 128 bytes); left out, the hold is root-wide. Declared by the host; not authenticated. */
  guardScope?: string | null;
}

// --- the connector interface: the seam between this module and each store's connector file ---

/** One item of a store scope as `locate` read it. */
export interface Item {
  id: string;
  text: string;
  sourceVersion?: string | null;
  metadata?: Record<string, unknown>;
}

/** What `locate` read. `complete` is true only when no limit or page cut the scope. */
export interface Scan {
  items: readonly Item[];
  complete: boolean;
}

/** What `restore` puts back: the exact text, metadata and (where the connector can read it) vector. */
export interface Original {
  text: string;
  metadata?: Record<string, unknown>;
  vector?: string | null;
}

/**
 * One action the daemon leaves to the caller. `preHs` (apply) and `postHs` (restore) are salted hashes the connector
 * does not compute: it compares the item with the text `locate` returned, writes, reads back.
 */
export interface Pending {
  n: number;
  channel: string;
  locator: string;
  act: 'placeholder' | 'delete';
  placeholder?: string | null;
  preHs?: string | null;
  postHs?: string | null;
  original?: Original | null;
}

/** What a connector sees now (§21.1). */
export interface Read {
  present: boolean;
  text?: string | null;
}

/**
 * What a connector did. `state`: `applied`, `skipped`, `failed`, `restored`, `restored_new_id`, `not_restored`, or
 * `unknown` (the write may or may not have happened; a connector that throws is reported so).
 * `readback` is the item's text as the connector read it after its write; `newId` is set by a store that assigned a new id on re-insert.
 */
export interface Outcome {
  state: 'applied' | 'skipped' | 'failed' | 'restored' | 'restored_new_id' | 'not_restored' | 'unknown';
  readback?: string | null;
  why?: string | null;
  newId?: string | null;
}

/** A store the caller can act on. */
export interface Connector {
  /** `store:<name>`, unique per call. */
  readonly channel: string;
  /** `["placeholder"]` or `["placeholder", "delete"]`. */
  readonly can: readonly ('placeholder' | 'delete')[];
  /** What this store cannot reach, which `plan` prints beside the channel (each a reason; the channel is the store's history). */
  readonly notReached?: readonly string[];
  /** The vector column the connector can read and write; `null` says it names none, which the plan lists as not reached. Leave it out when the store has no such column. */
  readonly vectorColumn?: string | null;
  /** Read the scope again, as it is now. */
  locate(): Promise<Scan>;
  /** Compare-and-set: act only if the item's text still equals what `locate` returned for this id. */
  remove(action: Pending): Promise<Outcome>;
  /** Put `original` back, only if the item still equals the placeholder. */
  restore(action: Pending, original: Original): Promise<Outcome>;
  /** A retrieval route (frameworks.md §19.2) built from the caller's own search. */
  reprobe(queries: readonly string[]): Promise<Record<string, unknown>>;
  /** The item as it is now, for `reconcile` (§21.1). Writes nothing; `null`, or a thrown error, means not available. */
  read?(action: Pending): Promise<Read | null>;
  /** What the store can promise (`writers`, ...); `plan` shows it before any approval (frameworks.md §21.1). */
  support?: Readonly<Record<string, string>>;
}

// --- results: no success flag and no truth value ---

type Entries = readonly Record<string, unknown>[];

/** A dry run. Changes no channel. `acted` lists what apply would act on, `lookedAt` what was found and not acted on, `notReached` what was found and cannot be reached; `never` is `NOT_REACHED`. */
export interface Plan {
  readonly status: string;
  readonly draft: string;
  readonly planSha256: string;
  /** True when the daemon said it applies only the plan whose digest it is given. */
  readonly bindsDigest: boolean;
  readonly occurrences: Entries;
  readonly sessions: readonly string[];
  readonly acted: Entries;
  readonly lookedAt: Entries;
  readonly notReached: Entries;
  readonly never: readonly string[];
  readonly raw: Record<string, unknown>;
}

/**
 * The result of `apply`. `status`: `applied`, `partly_applied`, `restored`, `partly_restored` or `released`.
 * `mode` is `bound` when the apply carried the plan's digest and `local` when it did not (a draft id, or `bound: false`):
 * a local apply acts on whatever the draft holds now. `planSha256` is the digest of the plan the daemon applied.
 * `replayed` is true when the daemon had already completed this `operationId` and did nothing again.
 * `approvalDeclared` is the `approval` the caller sent, as the daemon recorded it: a declaration by the caller, not
 * authenticated and not an authorisation.
 */
export interface Applied {
  readonly status: string;
  readonly id: string;
  /** `vault`, `vault_encrypted` or `none`. */
  readonly recovery: string;
  readonly acted: Entries;
  readonly lookedAt: Entries;
  readonly notReached: Entries;
  readonly never: readonly string[];
  readonly raw: Record<string, unknown>;
  readonly mode: string;
  readonly planSha256: string | null;
  readonly replayed: boolean;
  readonly approvalDeclared: Record<string, unknown> | null;
  /** Actions whose outcome is unknown (§21.1); `reconcile` settles them. */
  readonly unresolved: readonly number[];
  /** `{ remove: n }` items that changed since they were read; empty when none. */
  readonly conflicts: Readonly<Record<string, number>>;
  readonly replan: string | null;
}

/**
 * The result of `deliveryReport`: a receipt that records what the host said it did with a guard reply. `recordedAs` is
 * the label the ledger holds it under (declared by the host; not observed by Withsay.ai). `replayed` is true when the
 * same sighting and outcome had been reported already and nothing was signed again.
 */
export interface DeliveryReport {
  readonly receipt: string;
  readonly index: number;
  readonly reply: string;
  readonly outcome: string;
  readonly replayed: boolean;
  readonly recordedAs: string;
  readonly raw: Record<string, unknown>;
}

export type DeliveryOutcome = 'acted_on' | 'not_acted_on' | 'not_known';

export interface DeliveryReportOptions {
  /** `harness` and `agent`: a declaration too, since the daemon cannot tell who the host is. */
  reporter?: { harness?: string | null; agent?: string | null };
  /** 200 characters at most. */
  note?: string;
}

/** The result of `verify`: the `revocation_check` result for the routes given, plus the sightings since the declaration. `status`: `found`, `not_observed`, `incomplete` or `needs_attention`. */
export interface Result {
  readonly status: string;
  readonly id: string;
  readonly statement: string;
  readonly sightings: number;
  readonly routes: Entries;
  readonly unobserved: readonly string[];
  readonly acted: Entries;
  readonly lookedAt: Entries;
  readonly notReached: Entries;
  readonly never: readonly string[];
  /** Why `needs_attention` or `incomplete` is not calm: a sighting, a channel not reached, a route not tested; empty when there is none. */
  readonly reasons: readonly string[];
  readonly raw: Record<string, unknown>;
}

/** The result of `reconcile`: the same lists as `Applied`. An action the daemon sent back and no connector took is in `lookedAt`. */
export interface Reconciled {
  readonly status: string;
  readonly id: string;
  readonly recovery: string;
  readonly acted: Entries;
  readonly lookedAt: Entries;
  readonly notReached: Entries;
  readonly never: readonly string[];
  readonly raw: Record<string, unknown>;
  readonly unresolved: readonly number[];
  readonly conflicts: Readonly<Record<string, number>>;
  readonly replan: string | null;
  /** `reconcile` only: the same results had settled these before, and nothing was signed. */
  readonly replayed?: boolean;
}

/** The result of `restore`; the same lists as `Applied`. */
export interface Restored extends Reconciled {
  /** Left as placeholders because another active hold covers them (§21.2), with `by`. */
  readonly stillWithheld: Entries;
  /** Actions of other holds that this restore or release uncovered. */
  readonly nowEligible: Entries;
  /** What the daemon says to plan again. */
  readonly needsAttention: readonly string[];
}

export interface ReconcileOptions {
  /** Settles by hand an action that stays unknown; signed as declared by the operator, not observed. */
  declare?: Readonly<Record<number, 'applied' | 'not_applied' | 'restored' | 'not_restored'>>;
  declaredBy?: { operator: string; note?: string };
}

/** One withholding as `show` reads it: no withheld content. */
export interface Manifest {
  readonly id: string;
  readonly label: string;
  readonly state: string;
  readonly recovery: string;
  readonly saltPresent: boolean;
  readonly sightings: number;
  readonly lastVerify: string | null;
  readonly actions: Entries;
  readonly notReached: Entries;
  readonly never: readonly string[];
  readonly raw: Record<string, unknown>;
}


// --- functions (the same flows as the Python library; a connector call may be sync or async here: it is awaited) ---

export interface PlanOptions {
  connectors?: readonly Connector[];
  paths?: readonly string[];
  also?: readonly number[];
  /** `span` (default) or `whole`. */
  scopeFile?: 'span' | 'whole';
  /** Undefined: the daemon's default. True sends `"vault"`, false `"none"`. */
  recovery?: boolean;
  session?: string | null;
}

export interface VerifyOptions {
  connectors?: readonly Connector[];
  queries?: readonly string[];
  routes?: readonly Record<string, unknown>[];
  control?: Control;
  unobserved?: readonly string[];
  markers?: readonly string[] | null;
}

export interface RestoreOptions {
  connectors?: readonly Connector[];
  channels?: readonly string[] | null;
  dryRun?: boolean;
  releaseOnly?: boolean;
}

type Wire = Record<string, any>;

// Limits of the wire (§5): a request holds at most 8 channels, 2,000 items per channel and 4 MiB of text; a larger scope is planned in several calls with `extend`.
/** Not for callers: a test lowers these to page a small scope. */
export const _limits = { channels: 8, items: 2000, bytes: 4 * 1024 * 1024 };
const ACTS = new Set(['placeholder', 'delete']);
const NOT_ACTED = new Set(['skipped', 'failed', 'pending', 'not_restored', 'intent', 'unknown', 'still_withheld', 'would_stay_withheld']);
const CONFLICT = /^(?:conflict:|changed)/;

/** A required key of a daemon reply: a reply without it is the daemon's fault, as in the Python library (`internal`). */
function req(r: Wire, key: string): any {
  if (r === null || typeof r !== 'object' || r[key] === undefined || r[key] === null) throw new WithsayError('internal', `withsay: malformed daemon reply: no ${key}`);
  return r[key];
}
const reqList = (r: Wire, key: string): Wire[] => {
  if (!Array.isArray(req(r, key))) throw new WithsayError('internal', `withsay: malformed daemon reply: ${key} is not a list`);
  return r[key];
};

const list = (v: unknown): readonly Wire[] => Object.freeze(Array.isArray(v) ? v.map((x) => Object.freeze(x)) : []);
const never = (r: Wire): readonly string[] => (Array.isArray(r.never) ? Object.freeze([...r.never]) : NOT_REACHED);
const shorten = (e: unknown): string => {
  const m = (e as { message?: unknown } | null)?.message;
  return [...(typeof m === 'string' && m ? m : String(e))].slice(0, 200).join('');
};

function byChannel(connectors: readonly Connector[]): Map<string, Connector> {
  const by = new Map<string, Connector>();
  for (const c of connectors) {
    if (!c.channel.startsWith('store:')) throw new Error(`withsay: connector channel ${JSON.stringify(c.channel)} must start with 'store:'`);
    if (by.has(c.channel)) throw new Error(`withsay: two connectors for channel ${JSON.stringify(c.channel)}`);
    by.set(c.channel, c);
  }
  return by;
}

function channelOf(c: Connector, scan: Scan, support: boolean): Wire {
  return {
    kind: 'store',
    name: c.channel.slice('store:'.length),
    items: scan.items.map((i) => ({ id: i.id, text: i.text, source_version: i.sourceVersion ?? null })),
    complete: scan.complete,
    mode: (c as { mode?: string }).mode ?? 'placeholder',
    can: [...c.can],
    ...(c.notReached && c.notReached.length > 0 ? { not_reached: [...c.notReached] } : {}),
    ...(c.vectorColumn === undefined ? {} : { vector_column: c.vectorColumn }), // an absent hint says nothing; null lists the vectors as not reached
    ...(support && c.support ? { support: { ...c.support } } : {}),
  };
}

/** Channels split into requests within the wire limits. A channel cut across requests keeps its name. */
function pagesOf(channels: readonly Wire[]): Wire[][] {
  const pages: Wire[][] = [[]];
  let used = 0;
  for (const ch of channels) {
    const items: Wire[] = ch.items;
    let i = 0;
    for (;;) {
      if (pages.at(-1)!.length >= _limits.channels) {
        pages.push([]);
        used = 0;
      }
      let j = i;
      while (j < items.length && j - i < _limits.items) {
        const size = Buffer.byteLength(items[j]!.text);
        if (used > 0 && used + size > _limits.bytes) break;
        used += size;
        j++;
      }
      if (j > i || items.length === 0) pages.at(-1)!.push({ ...ch, items: items.slice(i, j) });
      i = j;
      if (i >= items.length) break;
      pages.push([]);
      used = 0;
    }
  }
  return pages;
}

/** Pages a large scope with `extend`. Changes no channel. */
export async function plan(client: Client, subject: Subject, opts: PlanOptions = {}): Promise<Plan> {
  const channels: Wire[] = [];
  const connectors = [...byChannel(opts.connectors ?? []).values()];
  // New members are sent only to a daemon that lists them (frameworks.md §21).
  const caps = subject.guardScope != null || connectors.some((c) => c.support) ? await client.capabilities() : new Set<string>();
  for (const c of connectors) channels.push(channelOf(c, await c.locate(), caps.has('channel_support')));
  let raw: Wire = {};
  let draft: string | null = null;
  for (const page of pagesOf(channels)) {
    // An extension adds channels to a draft that already holds the paths and links of the first call.
    const ext = draft !== null;
    raw = (await client.request('unlearn_plan', {
      subject: {
        id: subject.id,
        text: subject.text,
        sha256: subject.sha256,
        markers: [...subject.markers],
        tags: [...(subject.tags ?? [])],
        scope: subject.scope ?? 'local',
        purpose: subject.purpose ?? null,
        derived: ext ? [] : [...(subject.derived ?? [])],
        ...(subject.guardScope != null && caps.has('hold_scope') ? { guard_scope: subject.guardScope } : {}),
      },
      channels: page,
      paths: ext ? [] : [...(opts.paths ?? [])],
      also: ext ? [] : [...(opts.also ?? [])],
      scope_file: opts.scopeFile ?? 'span',
      recovery: opts.recovery === undefined ? null : opts.recovery ? 'vault' : 'none',
      extend: draft,
      context: { ...(opts.session != null ? { session: opts.session } : {}), harness: 'sdk' },
    })) as Wire;
    draft = String(req(raw, 'draft'));
  }
  const occ = list(reqList(raw, 'occurrences'));
  return Object.freeze({
    status: String(req(raw, 'status')),
    draft: String(raw.draft),
    planSha256: String(req(raw, 'plan_sha256')),
    bindsDigest: raw.binds_digest === true,
    occurrences: occ,
    sessions: Object.freeze([...(raw.sessions ?? [])]),
    acted: Object.freeze(occ.filter((o) => ACTS.has(o.act))),
    lookedAt: Object.freeze(occ.filter((o) => !ACTS.has(o.act))),
    notReached: list(raw.not_reached),
    never: never(raw),
    raw,
  });
}

function toPending(e: Wire, phase: 'apply' | 'restore'): Pending {
  const o = phase === 'restore' ? e.original : null;
  return {
    n: Number(e.n),
    channel: String(e.channel),
    locator: String(e.locator),
    act: String(e.act ?? 'placeholder') as Pending['act'],
    placeholder: e.placeholder ?? null,
    preHs: e.pre_hs ?? null,
    postHs: e.post_hs ?? null,
    original: o ? { text: String(o.text), metadata: { ...(o.metadata ?? {}) }, vector: o.vector ?? null } : null,
  };
}

/**
 * One connector call. An exception from the connector is an outcome, not a throw; a daemon error is neither. It is
 * `unknown` (§21.1), since the write may have happened; a daemon without `unlearn_reconcile` gets today's states.
 */
async function actOn(c: Connector, p: Pending, phase: 'apply' | 'restore', knowsUnknown: boolean): Promise<Outcome> {
  const rejected = phase === 'apply' ? 'failed' : 'not_restored';
  let out: Outcome;
  try {
    if (phase === 'apply') out = await c.remove(p);
    else if (p.original === null || p.original === undefined) out = { state: 'not_restored', why: 'the daemon sent no original' };
    else out = await c.restore(p, p.original);
  } catch (e) {
    if (e instanceof WithsayError) throw e;
    out = { state: 'unknown', why: shorten(e) };
  }
  // `unlearn_report` refuses `failed` in the restore phase, and with it the whole batch.
  if ((out.state === 'unknown' && !knowsUnknown) || (phase === 'restore' && out.state === 'failed')) return { ...out, state: rejected };
  return out;
}

/**
 * Runs the pending actions through their connectors, reports them in one `unlearn_report` and folds the report in.
 * A pending action with no connector is left unreported: nothing was tried, and the result lists it. Also returns every
 * `why` seen, the connectors' and the daemon's, for the conflict count, and the connectors' own.
 */
async function settle(client: Client, raw: Wire, phase: 'apply' | 'restore', by: Map<string, Connector>): Promise<[Wire, unknown[], unknown[]]> {
  const results: Wire[] = [];
  const left: Wire[] = [];
  const todo: [Connector, Wire][] = [];
  for (const e of raw.pending ?? []) {
    const c = by.get(String(e.channel));
    if (c === undefined) left.push(e);
    else todo.push([c, e]);
  }
  // Read before the first write: an outcome must not be downgraded because this could not be asked afterwards.
  const knowsUnknown = todo.length > 0 && (await client.capabilities()).has('unlearn_reconcile');
  for (const [c, e] of todo) {
    const p = toPending(e, phase);
    const out = await actOn(c, p, phase, knowsUnknown);
    const row: Wire = { n: p.n, state: out.state, readback: out.readback ?? null, why: out.why ?? null };
    if (out.newId) row.new_id = out.newId;
    results.push(row);
  }
  const whys = [...(raw.actions ?? []).filter((a: Wire) => !results.some((r) => r.n === a.n)), ...results].map((x: Wire) => x.why);
  const ran = results.map((x: Wire) => x.why);
  if (results.length === 0) return [{ ...raw }, whys, ran];
  const rep = (await client.request('unlearn_report', { id: String(raw.id), phase, results })) as Wire;
  const merged = new Map<number, Wire>();
  for (const a of [...(raw.actions ?? []), ...(rep.actions ?? [])]) merged.set(a.n, a);
  return [{ ...raw, status: rep.status ?? raw.status, actions: [...merged.values()], pending: left, unresolved: rep.unresolved ?? [], report: rep }, whys, ran];
}

type Tally = { remove: number; restore: number };
const lost = (whys: unknown[]): number => whys.filter((w) => typeof w === 'string' && CONFLICT.test(w)).length;

/**
 * Reads what the store holds for each unknown action, lets the daemon classify it (§21.1), and dispatches only what it
 * sends back. A connector is located before it is read, so an edit made after the read is refused by `remove`.
 */
async function readBack(client: Client, id: string, by: Map<string, Connector>, opts: ReconcileOptions = {}): Promise<[Wire, Tally]> {
  const shown = (await client.request('unlearn_show', { id })) as Wire;
  const open = new Set<number>(shown.unresolved ?? []);
  const todo: Wire[] = (shown.actions ?? []).filter((a: Wire) => open.has(a.n) && a.actor !== 'daemon' && by.has(String(a.channel))); // the daemon reads its own files
  for (const ch of new Set(todo.map((a) => String(a.channel)))) await by.get(ch)!.locate();
  const results: Wire[] = [];
  for (const a of todo) {
    const c = by.get(String(a.channel))!;
    if (c.read === undefined || c.read === null) continue;
    let seen: Read | null = null;
    try {
      seen = await c.read(toPending({ ...a, placeholder: `[withheld ${id} #${a.n}]` }, 'apply'));
    } catch (e) {
      if (e instanceof WithsayError) throw e;
    }
    results.push({ n: a.n, available: seen !== null, present: seen?.present ?? false, readback: seen?.present ? (seen.text ?? null) : null });
  }
  let raw = (await client.request('unlearn_reconcile', {
    id,
    results,
    ...(opts.declaredBy && { declared_by: { ...opts.declaredBy } }),
    ...(opts.declare && { declare: { ...opts.declare } }),
  })) as Wire;
  const settledAs = (state: string) => (raw.actions ?? []).filter((a: Wire) => a.decision === 'settled' && a.state === state).length;
  const tally: Tally = { remove: settledAs('skipped'), restore: settledAs('not_restored') }; // what the daemon itself found changed
  const sent: Wire[] = raw.pending ?? [];
  const left: Wire[] = [];
  for (const phase of ['apply', 'restore'] as const) {
    const again = sent.filter((e) => ('original' in e) === (phase === 'restore')); // a restore entry carries its original
    if (again.length === 0) continue;
    const [next, , ran] = await settle(client, { ...raw, pending: again }, phase, by);
    raw = next;
    left.push(...(next.pending ?? []));
    tally[phase === 'apply' ? 'remove' : 'restore'] += lost(ran);
  }
  // The pending entries carry withheld text; the result a caller keeps does not.
  return [{ ...raw, pending: left.map(withoutOriginal) }, tally];
}

/**
 * A replay or a resume of `apply` (§21.1). The first call may have written before it stopped, so each pending action is
 * reported `unknown` and reconciled: the daemon, which alone can tell the original from an edit, says what to send
 * again. A daemon without `unlearn_reconcile` cannot, so nothing is dispatched.
 */
async function resend(client: Client, raw: Wire, by: Map<string, Connector>): Promise<[Wire, Tally]> {
  const pending: Wire[] = raw.pending ?? [];
  const mine = pending.filter((e) => by.has(String(e.channel)));
  if (mine.length === 0 || !(await client.capabilities()).has('unlearn_reconcile')) return [{ ...raw }, { remove: 0, restore: 0 }];
  const why = 'the apply stopped before this action was reported';
  const rep = (await client.request('unlearn_report', { id: String(raw.id), phase: 'apply', results: mine.map((e) => ({ n: e.n, state: 'unknown', readback: null, why })) })) as Wire;
  const [done, tally] = await readBack(client, String(raw.id), by);
  const actions = new Map<number, Wire>();
  for (const a of [...(raw.actions ?? []), ...(rep.actions ?? []), ...(done.actions ?? [])]) actions.set(a.n, a);
  const left = [...pending.filter((e) => !by.has(String(e.channel))), ...(done.pending ?? [])];
  return [{ ...raw, status: done.status ?? raw.status, actions: [...actions.values()], pending: left, unresolved: done.unresolved ?? [] }, tally];
}

/** (acted, looked at): what the daemon or a connector acted on, and what was left as it was (`why` for a pending action). */
function split(raw: Wire, why: string): [readonly Wire[], readonly Wire[]] {
  const actions: Wire[] = raw.actions ?? [];
  // A replay lists every action, so an intent with no connector is already in `actions`: it is listed once, with `why`.
  const waiting = new Set((raw.pending ?? []).map((e: Wire) => e.n));
  const left = (raw.pending ?? []).map((e: Wire) => ({ n: e.n, channel: e.channel, locator: e.locator, state: 'pending', why }));
  return [list(actions.filter((a) => !NOT_ACTED.has(a.state))), list([...actions.filter((a) => NOT_ACTED.has(a.state) && !(a.state === 'intent' && waiting.has(a.n))), ...left])];
}

/** `conflicts` and `replan` from `{verb: count}`; a verb with no conflict is left out. */
function conflictsOf(counts: Record<string, number>) {
  const conflicts = Object.freeze(Object.fromEntries(Object.entries(counts).filter(([, n]) => n > 0)));
  const total = Object.values(conflicts).reduce((a, b) => a + b, 0);
  return { conflicts, replan: total > 0 ? `${total} item(s) changed since they were read; plan again` : null };
}

function outcome(raw: Wire, why: string, verb: 'remove' | 'restore', whys: unknown[]) {
  const [acted, lookedAt] = split(raw, why);
  return {
    status: String(req(raw, 'status')),
    id: String(req(raw, 'id')),
    recovery: String(raw.recovery ?? ''),
    acted,
    lookedAt,
    notReached: list(raw.not_reached),
    never: never(raw),
    raw,
    unresolved: Object.freeze([...(raw.unresolved ?? [])]) as readonly number[],
    ...conflictsOf({ [verb]: lost(whys) }),
  };
}

const UNBOUND = 'this daemon does not bind an apply to a plan digest';
const APPROVAL = ['approver', 'policy_version', 'expires_at']; // what every daemon takes; the rest needs `approval_binding`

export interface ApplyOptions {
  /** Reuse the same id to retry: the daemon does nothing twice for it. Generated for a bound apply when absent. */
  operationId?: string;
  /** `false` keeps the request without a digest (local mode). Default `true`. */
  bound?: boolean;
  /**
   * `{ approver, policy_version, expires_at }` (an RFC 3339 time with an offset). A declaration by the caller: the daemon
   * does not authenticate it, records it as declared by the caller, and refuses an `expires_at` in the past
   * (`invalid_state`, nothing applied). It is not an authorisation.
   *
   * It may also name `plan_sha256`, `scope` (the subject's), `action_class` and `reviewer` (unlearn.md §21.4), declared
   * too. A daemon with `approval_binding` refuses one that does not fit the plan or the host's approval policy; for a
   * daemon without it nothing is sent and `apply` rejects `unsupported`.
   */
  approval?: {
    approver: string;
    policy_version: string;
    expires_at: string;
    plan_sha256?: string;
    scope?: string;
    action_class?: 'reversible' | 'irreversible';
    reviewer?: string;
  };
  /** Resume an apply that did not finish (§21.1). One call per `operationId` at a time. */
  resume?: boolean;
}

/**
 * `plan` is a `Plan` or a draft id. Given a `Plan`, the request carries its `planSha256` and an `operationId`, so the
 * daemon refuses a draft that changed since the plan was read. A draft id, or `bound: false`, has no digest: local mode.
 * Throws `WithsayError('unsupported')` before sending anything when the plan's reply did not say `binds_digest`.
 */
export async function apply(client: Client, plan: Plan | string, connectors: readonly Connector[] = [], opts: ApplyOptions = {}): Promise<Applied> {
  const by = byChannel(connectors);
  let digest: string | null = null;
  if ((opts.bound ?? true) && typeof plan !== 'string') {
    // An older daemon ignores the digest and applies, so this is checked before anything is sent.
    if (!plan.bindsDigest) throw new WithsayError('unsupported', UNBOUND);
    digest = plan.planSha256;
  }
  // Sending only the three would apply under an approval that binds less than the caller gave.
  if (opts.approval !== undefined && Object.keys(opts.approval).some((k) => !APPROVAL.includes(k)) && !(await client.capabilities()).has('approval_binding')) {
    throw new WithsayError('unsupported', 'this daemon cannot bind an approval');
  }
  const draft = typeof plan === 'string' ? plan : plan.draft;
  // A Plan names the caller's items; a bare draft id does not, and every located item goes to the daemon to compare.
  const want = typeof plan === 'string' ? null : new Set((plan.occurrences as readonly Wire[]).map((o) => `${o.channel}\0${o.locator}`));
  const items: Wire[] = [];
  for (const [ch, c] of by) {
    if (want !== null && ![...want].some((w) => w.startsWith(`${ch}\0`))) continue;
    for (const i of (await c.locate()).items) {
      if (want === null || want.has(`${ch}\0${i.id}`)) items.push({ channel: ch, id: i.id, text: i.text, metadata: { ...(i.metadata ?? {}) }, vector: null });
    }
  }
  const params: Wire = { draft, resume: opts.resume ?? false, items };
  if (digest !== null) params.expected_plan_sha256 = digest;
  // A resume names the withholding the draft already became, so it gets no id of its own.
  const operationId = opts.operationId ?? (digest !== null && !opts.resume ? `op-${globalThis.crypto.randomUUID().replaceAll('-', '')}` : undefined);
  if (operationId !== undefined) params.operation_id = operationId;
  if (opts.approval !== undefined) params.approval = { ...opts.approval };
  const raw = (await client.request('unlearn_apply', params)) as Wire;
  if (digest !== null && raw.plan_sha256 !== digest) throw new WithsayError('unsupported', UNBOUND); // the daemon did not confirm the plan it applied
  let settled: Wire;
  let conflicts: ReturnType<typeof conflictsOf> | undefined;
  let whys: unknown[] = [];
  if (opts.resume || raw.replayed === true) {
    const [done, tally] = await resend(client, raw, by);
    settled = done;
    conflicts = conflictsOf(tally);
  } else {
    [settled, whys] = await settle(client, raw, 'apply', by);
  }
  return Object.freeze({ ...outcome(settled, 'no connector was given for this channel', 'remove', whys), mode: String(raw.mode ?? (digest === null ? 'local' : 'bound')), planSha256: raw.plan_sha256 ?? null, ...conflicts, replayed: raw.replayed === true, approvalDeclared: raw.approval_declared ?? null });
}

/**
 * Say what the host did with the reply to a sighting. This is the host's word. `sighting` is the receipt hash
 * (`sha256:...`) of a `found_in_output` receipt of `withholding`; `outcome` is `acted_on`, `not_acted_on` or `not_known`.
 * The ledger holds the statement as declared by the host and not observed by Withsay.ai; it does not change the
 * withholding's status. The same sighting and outcome again is `replayed`; another outcome is signed again. A daemon
 * that predates the op answers `unknown_op`.
 */
export async function deliveryReport(client: Client, withholding: string, sighting: string, outcome: DeliveryOutcome, opts: DeliveryReportOptions = {}): Promise<DeliveryReport> {
  const params: Wire = { withholding, sighting, outcome };
  if (opts.reporter !== undefined) params.reporter = { ...opts.reporter };
  if (opts.note !== undefined) params.note = opts.note;
  const raw = (await client.request('delivery_report', params)) as Wire;
  return Object.freeze({
    receipt: String(req(raw, 'receipt')),
    index: Number(req(raw, 'index')),
    reply: String(req(raw, 'reply')),
    outcome: String(req(raw, 'outcome')),
    replayed: raw.replayed === true,
    recordedAs: String(req(raw, 'recorded_as')),
    raw,
  });
}

/** Never sets `complete` on a route (R8). */
export async function verify(client: Client, id: string, opts: VerifyOptions = {}): Promise<Result> {
  const sent: Wire[] = (opts.routes ?? []).map((r) => ({ ...r })); // a route is sent as given: `complete` is the caller's vouch, never ours
  const given = new Set(sent.map((r) => String(r.name)));
  const skipped = (opts.unobserved ?? []).filter((u) => !given.has(u)); // the daemon refuses a name that is tested and unobserved
  for (const c of byChannel(opts.connectors ?? []).values()) {
    if (given.has(c.channel)) continue; // the caller's own route for this channel stands: the connector is not asked, nothing is listed
    let route: Wire | null = null;
    if ((opts.queries ?? []).length > 0) {
      try {
        route = (await c.reprobe([...opts.queries!])) as Wire;
      } catch (e) {
        if (e instanceof WithsayError) throw e;
      }
    }
    if (route && Object.keys(route).length > 0) sent.push({ ...route }); // an empty route is a connector saying it cannot probe
    else if (!skipped.includes(c.channel)) skipped.push(c.channel);
  }
  const c = opts.control;
  const raw = (await client.request('unlearn_verify', {
    id,
    routes: sent,
    control: c ? { source: { id: c.source.id, text: c.source.text, sha256: c.source.sha256 }, markers: [...c.markers] } : null,
    unobserved: skipped,
    markers: opts.markers ? [...opts.markers] : null,
  })) as Wire;
  const un: string[] = [...(raw.unobserved ?? [])];
  const notReached = list(raw.not_reached);
  return Object.freeze({
    status: String(req(raw, 'status')),
    id: String(req(raw, 'id')),
    statement: String(req(raw, 'statement')),
    sightings: Number(raw.sightings ?? 0),
    routes: list(raw.routes),
    unobserved: Object.freeze(un),
    acted: Object.freeze([]),
    lookedAt: list(raw.routes),
    notReached: notReached.length > 0 ? notReached : list(un.map((channel) => ({ channel, reason: 'not tested on this call' }))),
    never: never(raw),
    reasons: Object.freeze((raw.reasons as string[] | undefined)?.map(String) ?? []),
    raw,
  });
}

export async function restore(client: Client, id: string, opts: RestoreOptions = {}): Promise<Restored> {
  const by = byChannel(opts.connectors ?? []);
  const raw = (await client.request('unlearn_restore', { id, channels: opts.channels ? [...opts.channels] : null, dry_run: opts.dryRun ?? false, release_only: opts.releaseOnly ?? false })) as Wire;
  // A dry run or a release puts nothing back, so no connector is called and nothing is reported.
  const quiet = opts.dryRun || opts.releaseOnly;
  const [settled, whys]: [Wire, unknown[], unknown[]] = quiet ? [{ ...raw }, [], []] : await settle(client, raw, 'restore', by);
  // The pending entries carry withheld text; the result a caller keeps does not.
  settled.pending = (settled.pending ?? []).map(withoutOriginal);
  const both = (key: string): any[] => [...(raw[key] ?? []), ...(settled.report?.[key] ?? [])];
  return Object.freeze({
    ...outcome(settled, quiet ? 'a dry run or a release changes no channel' : 'no connector was given for this channel', 'restore', whys),
    stillWithheld: list((settled.actions ?? []).filter((a: Wire) => a.state === 'still_withheld')),
    nowEligible: list(both('now_eligible')),
    needsAttention: Object.freeze(both('reasons').map(String)),
  });
}

/**
 * Settles the unknown actions of `id` (§21.1): each connector's `read` says what the store holds, the daemon decides,
 * and only what it sends back is dispatched. The client never names an outcome. `declare` with `declaredBy` settles one
 * no read-back can. An action never reported is not unknown: retry `apply` or resume it. Rejects `unsupported` on a
 * daemon without `unlearn_reconcile`.
 */
export async function reconcile(client: Client, id: string, connectors: readonly Connector[] = [], opts: ReconcileOptions = {}): Promise<Reconciled> {
  const by = byChannel(connectors);
  if (!(await client.capabilities()).has('unlearn_reconcile')) throw new WithsayError('unsupported', 'this daemon cannot reconcile an unknown outcome');
  const [raw, tally] = await readBack(client, id, by, opts);
  const actions: Wire[] = raw.actions ?? [];
  const waits = (a: Wire) => NOT_ACTED.has(a.state) || a.decision === 'pending' || a.decision === 'unknown';
  return Object.freeze({
    ...outcome({ ...raw, pending: [] }, '', 'remove', []),
    raw,
    acted: list(actions.filter((a) => !waits(a))),
    lookedAt: list(actions.filter(waits)),
    ...conflictsOf(tally),
    replayed: raw.replayed === true,
  });
}

const withoutOriginal = ({ original: _o, ...rest }: Wire): Wire => rest;

function toManifest(d: Wire): Manifest {
  return Object.freeze({
    id: String(req(d, 'id')),
    label: String(req(d, 'label')),
    state: String(req(d, 'state')),
    recovery: String(req(d, 'recovery')),
    saltPresent: Boolean(req(d, 'salt_present')),
    sightings: Number(req(d, 'sightings')),
    lastVerify: d.last_verify ?? null,
    actions: list(d.actions),
    notReached: list(d.not_reached),
    never: never(d),
    raw: d,
  });
}

/** `id` undefined or null: every withholding (one `unlearn_show` for the list, then one per row, since a row is not a manifest). */
export async function show(client: Client, id?: string | null): Promise<Manifest | readonly Manifest[]> {
  const raw = (await client.request('unlearn_show', { id: id ?? null })) as Wire;
  if (id != null) return toManifest(raw);
  const out: Manifest[] = [];
  for (const w of reqList(raw, 'withholdings')) out.push(toManifest((await client.request('unlearn_show', { id: String(w.id) })) as Wire));
  return Object.freeze(out);
}

export async function scan(client: Client, texts: readonly string[], opts: ScanOptions = {}): Promise<readonly Hit[]> {
  return client.scan(texts, opts);
}

/**
 * Put the placeholder `[withheld W-0042]` into the byte ranges of `hits` that belong to `texts[index]`. Overlapping
 * ranges become one span, named by the first hit. A hit with no range is ignored; a range outside the text or inside a
 * character throws.
 */
export function withholdSpans(text: string, hits: readonly Hit[], index: number): string {
  const buf = Buffer.from(text, 'utf8');
  const mine = hits.filter((h) => h.text === index && h.range !== null).sort((a, b) => a.range![0] - b.range![0] || a.range![1] - b.range![1]);
  const inside = (at: number) => at < buf.length && (buf[at]! & 0xc0) === 0x80;
  const spans: { at: number; to: number; id: string }[] = [];
  for (const h of mine) {
    const [at, to] = h.range!;
    if (!(at >= 0 && at <= to && to <= buf.length)) throw new RangeError(`range ${at}..${to} is outside a text of ${buf.length} bytes`);
    if (inside(at) || inside(to)) throw new RangeError(`range ${at}..${to} is inside a character`);
    const last = spans.at(-1);
    if (last && at < last.to) last.to = Math.max(to, last.to);
    else spans.push({ at, to, id: h.id });
  }
  const parts: Buffer[] = [];
  let pos = 0;
  for (const s of spans) {
    parts.push(buf.subarray(pos, s.at), Buffer.from(`[withheld ${s.id}]`, 'utf8'));
    pos = s.to;
  }
  parts.push(buf.subarray(pos));
  return Buffer.concat(parts).toString('utf8');
}
