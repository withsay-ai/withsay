// withsay/unlearn: client side of the withholding ops (docs/design/unlearn.md §10.3).
// Withsay changes no model. A withholding replaces a subject with a placeholder in the channels the caller shows it,
// checks text for the subject, signs what it did and keeps what it replaced in a local vault so it can be put back.
// A daemon error is thrown to the caller (R17), never absorbed. A result has no success flag and no truth value.
// Phase 0: this file holds the connector interface and the data types only; the function bodies belong to the
// TypeScript package. Zero runtime dependencies.
import type { Client, Hit } from './index.js';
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
  'stores, files and namespaces not passed to the plan',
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

/**
 * What a connector did. `state`: `applied`, `skipped`, `failed`, `restored`, `restored_new_id` or `not_restored`.
 * `readback` is the item's text as the connector read it after its write; `newId` is set by a store that assigned a new id on re-insert.
 */
export interface Outcome {
  state: 'applied' | 'skipped' | 'failed' | 'restored' | 'restored_new_id' | 'not_restored';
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
  /** Read the scope again, as it is now. */
  locate(): Promise<Scan>;
  /** Compare-and-set: act only if the item's text still equals what `locate` returned for this id. */
  remove(action: Pending): Promise<Outcome>;
  /** Put `original` back, only if the item still equals the placeholder. */
  restore(action: Pending, original: Original): Promise<Outcome>;
  /** A retrieval route (frameworks.md §19.2) built from the caller's own search. */
  reprobe(queries: readonly string[]): Promise<Record<string, unknown>>;
}

// --- results: no success flag and no truth value ---

type Entries = readonly Record<string, unknown>[];

/** A dry run. Changes no channel. `acted` lists what apply would act on, `lookedAt` what was found and not acted on, `notReached` what was found and cannot be reached; `never` is `NOT_REACHED`. */
export interface Plan {
  readonly status: string;
  readonly draft: string;
  readonly planSha256: string;
  readonly occurrences: Entries;
  readonly sessions: readonly string[];
  readonly acted: Entries;
  readonly lookedAt: Entries;
  readonly notReached: Entries;
  readonly never: readonly string[];
  readonly raw: Record<string, unknown>;
}

/** The result of `apply`. `status`: `applied`, `partly_applied`, `restored`, `partly_restored` or `released`. */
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
  readonly raw: Record<string, unknown>;
}

/** The result of `restore`; the same lists as `Applied`. */
export interface Restored {
  readonly status: string;
  readonly id: string;
  readonly recovery: string;
  readonly acted: Entries;
  readonly lookedAt: Entries;
  readonly notReached: Entries;
  readonly never: readonly string[];
  readonly raw: Record<string, unknown>;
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

// --- functions: bodies are the TypeScript package's ---

const PHASE_0 = 'withholding client: phase 0 holds the interface and data types only';

export interface PlanOptions {
  connectors?: readonly Connector[];
  paths?: readonly string[];
  also?: readonly number[];
  /** `span` (default) or `whole`. */
  scopeFile?: 'span' | 'whole';
  /** Undefined: the daemon's default. */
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

/** Pages a large scope with `extend`. Changes no channel. */
export async function plan(_client: Client, _subject: Subject, _opts: PlanOptions = {}): Promise<Plan> {
  throw new Error(PHASE_0);
}

/** `plan` is a `Plan` or a draft id. */
export async function apply(_client: Client, _plan: Plan | string, _connectors: readonly Connector[] = []): Promise<Applied> {
  throw new Error(PHASE_0);
}

/** Never sets `complete` on a route (R8). */
export async function verify(_client: Client, _id: string, _opts: VerifyOptions = {}): Promise<Result> {
  throw new Error(PHASE_0);
}

export async function restore(_client: Client, _id: string, _opts: RestoreOptions = {}): Promise<Restored> {
  throw new Error(PHASE_0);
}

/** `id` undefined or null: every withholding. */
export async function show(_client: Client, _id?: string | null): Promise<Manifest | readonly Manifest[]> {
  throw new Error(PHASE_0);
}

export async function scan(_client: Client, _texts: readonly string[], _opts: { session?: string | null; record?: boolean } = {}): Promise<readonly Hit[]> {
  throw new Error(PHASE_0);
}

/** Put the placeholder into the byte ranges of `hits` that belong to `texts[index]`. */
export function withholdSpans(_text: string, _hits: readonly Hit[], _index: number): string {
  throw new Error(PHASE_0);
}
