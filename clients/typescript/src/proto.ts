// Wire protocol of `withsay serve` (frameworks.md §5): discovery, framing, result types, errors.
import { existsSync, readFileSync, statSync } from 'node:fs';
import { connect, type Socket } from 'node:net';
import { dirname, join, resolve } from 'node:path';

export const PROTOCOL = 1;

export type Json = null | boolean | number | string | Json[] | { [k: string]: Json };

/** `serve.json` as written by the daemon (§5.2). */
export interface ServeInfo {
  v: number;
  transport: 'unix' | 'tcp';
  path?: string;
  addr?: string;
  token?: string;
  pid?: number;
  version?: string;
}

export class WithsayError extends Error {
  /** The daemon's `data.retry_after_ms` (`busy`, `timeout`, frameworks.md §21.5). */
  retryAfterMs?: number;
  constructor(readonly code: string, message: string) {
    super(message);
    this.name = new.target.name;
  }
}

/** No endpoint, connect/read failure or timeout. */
export class WithsayUnavailable extends WithsayError {
  constructor(message: string) {
    super('unavailable', message);
  }
}

/** Raised by adapters with `onExhausted: "raise"`. */
export class WithsayContradicted extends WithsayError {
  constructor(readonly result: WitnessResult) {
    super('contradicted', result.instruction ?? 'withsay: a claim was contradicted');
  }
}

/** The check could not be completed and the caller asked to stop (`onIncomplete: 'stop'`). `why` says what was not read. */
export class WithsayIncomplete extends WithsayError {
  constructor(readonly why: string) {
    super('incomplete_check', `withsay: the check was not complete: ${why}`);
  }
}

/** How strongly the system of record bears out a verdict: E0 asserted, E1 invoked, E2 accepted, E3 confirmed, E4 reconciled. */
export type EvidenceLevel = 'E0' | 'E1' | 'E2' | 'E3' | 'E4';
export type ReasonCode = 'target_mismatch' | 'effect_mismatch' | 'pending_in_body' | 'duplicate_items' | 'evidence_below_minimum';

/** A tool contract declared by the caller (the object form of `tools.<name>`). Only `effect` is required. */
export interface ToolContract {
  effect: 'read' | 'write' | 'unknown';
  operations?: readonly string[];
  id_arg?: string;
  done?: { path: string; equals: readonly unknown[] };
  pending?: { path: string; equals: readonly unknown[] };
  /** A later read that settles a pending or lost write (§21.3); read only by a daemon with `status_contract`. */
  status?: { tool: string; id_arg: string; done: { path: string; equals: readonly unknown[] } };
  /** For `runProtected` only, never sent: the argument the guard sets to the intent's `operationId`. */
  idempotency_arg?: string;
}

export interface Verdict {
  readonly claimId: string;
  readonly type: string;
  readonly excerpt: string;
  readonly verdict: string;
  readonly reason: string;
  readonly rule: string | null;
  readonly tier: number;
  readonly probe: string | null;
  readonly receipt: string | null;
  readonly index: number | null;
  readonly display: string | null;
  readonly erratumId: string | null;
  readonly repeat: boolean;
  /** The receipt was recorded by an earlier, identical request (§21.2); present only when true. */
  readonly replayed?: boolean;
  /** Absent (undefined) from a daemon that does not send it. */
  readonly evidence?: EvidenceLevel;
  /** Present only on a match. */
  readonly identity?: 'exact' | 'bounded';
  readonly reasonCode?: ReasonCode;
}

/** Text the report did not cover. Advisory and unsigned. */
export interface Uncovered {
  readonly type: string;
  readonly excerpt: string;
  readonly why: string;
}

export interface Erratum {
  readonly erratumId: string;
  readonly claimId: string;
  readonly excerpt: string;
  readonly reason: string;
  readonly date: string;
  readonly receipt: string;
  readonly display: string;
  readonly text: string;
}

type Wire = Record<string, any>;

/** One place a withheld marker was found in a text. `range` is in bytes of the text as sent; null in a `witness` result's `withheld` list. */
export interface Hit {
  readonly text: number;
  readonly id: string;
  readonly marker: number;
  readonly range: readonly [number, number] | null;
}

/** The fixed sentence an adapter injects where it injects errata, for one withholding. */
export interface Notice {
  readonly id: string;
  readonly text: string;
}

export function toHit(h: Wire): Hit {
  return Object.freeze({ text: h.text, id: h.id, marker: h.marker, range: h.range ? ([h.range[0], h.range[1]] as const) : null });
}

/** A sent source version that an active withholding holds: its index into `versions`, and the withholding. */
export interface VersionHit {
  readonly version: number;
  readonly id: string;
}

/** What `scanDetailed` returns: the hits and whether the scan read everything it was given. */
export interface ScanResult {
  readonly hits: readonly Hit[];
  /** `!truncated && warnings.length === 0` */
  readonly complete: boolean;
  readonly truncated: boolean;
  readonly warnings: readonly string[];
  /** The `unlearn_scan` result as received. */
  readonly reply: Wire;
  readonly versionHits: readonly VersionHit[];
  /** Changes whenever the active withholdings do (§20.1); absent from an older daemon. */
  readonly generation?: number;
}

export function toScanResult(r: Wire): ScanResult {
  const truncated = r.truncated === true;
  const warnings = Object.freeze([...(r.warnings ?? [])]) as readonly string[];
  return Object.freeze({ hits: Object.freeze((r.hits ?? []).map(toHit)) as readonly Hit[], complete: !truncated && warnings.length === 0, truncated, warnings, reply: r, versionHits: Object.freeze((r.version_hits ?? []).map((h: Wire): VersionHit => Object.freeze({ version: h.version, id: h.id }))), ...(r.generation != null && { generation: r.generation }) });
}

export class WitnessResult {
  readonly verdicts: readonly Verdict[];
  readonly contradicted: boolean;
  readonly instruction: string | null;
  readonly recorded: boolean;
  /** Why `recorded` is false, under `receipt_required` (§21.2). */
  readonly recordError?: string;
  /** `{queue_ms, check_ms, record_ms, encode_ms}`, when asked for. */
  readonly timing?: Readonly<Record<string, number>>;
  readonly claimsSource: string;
  readonly traceSha256: string | null;
  /** Set only when the trace was an OTLP document (frameworks.md §14.2). */
  readonly otel: Wire | null;
  /** Withheld content the answer repeats; empty when none. */
  readonly withheld: readonly Hit[];
  /** The daemon's guard policy ("block", "report", "off"), sent with `withheld`. */
  readonly withheldPolicy: string | null;
  /** The guard could not run. Absent (undefined) when it did. */
  readonly guardError?: string;
  /** True when the guard scan stopped at a bound. */
  readonly guardTruncated?: boolean;
  /** Lines saying what the guard cannot match; empty when none. */
  readonly guardWarnings: readonly string[];
  /** Report-less text the check did not cover; empty when none. Advisory: never adds to `unresolved`. */
  readonly uncoveredText: readonly Uncovered[];
  /** Short reasons the guard did not run in full; empty when it did. */
  readonly unresolved: readonly string[];
  readonly #wire: string;

  constructor(wire: Wire) {
    this.#wire = JSON.stringify(wire);
    this.verdicts = Object.freeze(
      (wire.verdicts ?? []).map((v: Wire): Verdict =>
        Object.freeze({
          claimId: v.claim_id,
          type: v.type,
          excerpt: v.excerpt,
          verdict: v.verdict,
          reason: v.reason,
          rule: v.rule ?? null,
          tier: v.tier,
          probe: v.probe ?? null,
          receipt: v.receipt ?? null,
          index: v.index ?? null,
          display: v.display ?? null,
          erratumId: v.erratum_id ?? null,
          repeat: Boolean(v.repeat),
          ...(v.replayed === true && { replayed: true }),
          ...(v.evidence != null && { evidence: v.evidence }),
          ...(v.identity != null && { identity: v.identity }),
          ...(v.reason_code != null && { reasonCode: v.reason_code }),
        }),
      ),
    );
    this.contradicted = Boolean(wire.contradicted);
    this.instruction = wire.instruction ?? null;
    this.recorded = Boolean(wire.recorded);
    if (wire.record_error != null) this.recordError = wire.record_error;
    if (wire.timing != null) this.timing = wire.timing;
    this.claimsSource = wire.claims_source;
    this.traceSha256 = wire.trace_sha256 ?? null;
    this.otel = wire.otel ?? null;
    this.withheld = Object.freeze((wire.withheld ?? []).map(toHit));
    this.withheldPolicy = wire.policy ?? null;
    if (wire.guard_error != null) this.guardError = wire.guard_error;
    if (wire.guard_truncated != null) this.guardTruncated = wire.guard_truncated;
    this.guardWarnings = Object.freeze([...(wire.guard_warnings ?? [])]);
    this.uncoveredText = Object.freeze((wire.uncovered_text ?? []).map((u: Wire): Uncovered => Object.freeze({ type: u.type, excerpt: u.excerpt, why: u.why })));
    this.unresolved = Object.freeze([
      ...(this.guardError === undefined ? [] : [`guard error: ${this.guardError}`]),
      ...(this.guardTruncated === true ? ['guard scan was cut'] : []),
      ...this.guardWarnings.map((w) => `guard warning: ${w}`),
    ]);
  }

  /** The wire result, as the daemon sent it. */
  toDict(): Wire {
    return JSON.parse(this.#wire);
  }
}

export function toErratum(e: Wire): Erratum {
  return Object.freeze({
    erratumId: e.erratum_id,
    claimId: e.claim_id,
    excerpt: e.excerpt,
    reason: e.reason,
    date: e.date,
    receipt: e.receipt,
    display: e.display,
    text: e.text,
  });
}

export class Errata {
  readonly items: readonly Erratum[];
  readonly text: string;
  /** One fixed notice per active withholding. */
  readonly notices: readonly Notice[];
  constructor(wire: Wire) {
    this.items = Object.freeze((wire.errata ?? []).map(toErratum));
    this.text = wire.text ?? '';
    this.notices = Object.freeze((wire.notices ?? []).map((n: Wire): Notice => Object.freeze({ id: n.id, text: n.text })));
  }
  /** The injected-errata block; `""` when none. */
  render(): string {
    return this.text;
  }
}

/** Endpoint discovery (§5.2): explicit path → `$WITHSAY_SERVE` → walk up from `cwd`. Returns the path of `serve.json`. */
export function discover(explicit?: string, env = process.env, cwd = process.cwd()): string {
  const given = explicit ?? env.WITHSAY_SERVE;
  if (given) {
    if (!existsSync(given)) throw new WithsayUnavailable(`withsay: no serve.json at ${given}`);
    return resolve(given);
  }
  for (let dir = resolve(cwd); ; dir = dirname(dir)) {
    const p = join(dir, '.withsay', 'run', 'serve.json');
    if (existsSync(p)) return trusted(p);
    if (dirname(dir) === dir) throw new WithsayUnavailable('withsay: no daemon found (run `withsay serve`)');
  }
}

/**
 * A serve.json found by walking up (possibly planted in an untrusted checkout) is used only when its endpoint is a
 * unix socket or loopback TCP and, on POSIX, the file is ours and not group/world-writable. Else: no daemon.
 */
function trusted(file: string): string {
  let ok = false;
  try {
    const info = readServeInfo(file);
    const host = /^\[?(.*?)\]?:\d+$/.exec(String(info.addr ?? ''))?.[1] ?? '';
    const local = info.transport === 'unix' || (info.transport === 'tcp' && /^(127\.\d+\.\d+\.\d+|::1)$/.test(host));
    const st = statSync(file);
    ok = local && (process.getuid === undefined || (st.uid === process.getuid() && (st.mode & 0o022) === 0));
  } catch {
    // unreadable or not an object: not trusted (below)
  }
  if (!ok) throw new WithsayUnavailable(`withsay: ignoring ${file}: not a local endpoint in a file only this user can write`);
  return file;
}

export function readServeInfo(file: string): ServeInfo {
  try {
    return JSON.parse(readFileSync(file, 'utf8')) as ServeInfo;
  } catch (e) {
    throw new WithsayUnavailable(`withsay: cannot read ${file}: ${(e as Error).message}`);
  }
}

const broken = new WeakSet<Error>();
function brokenPipe(message: string): WithsayUnavailable {
  const e = new WithsayUnavailable(message);
  broken.add(e);
  return e;
}
/** True when the connection dropped without a reply (safe to resend once); false for timeouts and error replies. */
export const isBrokenPipe = (e: unknown): boolean => e instanceof Error && broken.has(e);

interface Pending {
  resolve(v: unknown): void;
  reject(e: Error): void;
  timer: NodeJS.Timeout;
}

/** One newline-JSON connection. Replies are matched by echoed `id`. */
export class Connection {
  readonly #socket: Socket;
  readonly #pending = new Map<string, Pending>();
  readonly #token: string | undefined;
  #buf = '';
  #closed: Error | undefined;

  private constructor(socket: Socket, token: string | undefined) {
    this.#socket = socket;
    this.#token = token;
    socket.unref(); // an idle connection must not keep the process alive; pending requests hold a timer
    socket.setEncoding('utf8');
    socket.on('data', (chunk: string) => this.#onData(chunk));
    socket.on('error', (e) => this.#fail(brokenPipe(`withsay: connection error: ${e.message}`)));
    socket.on('close', () => this.#fail(brokenPipe('withsay: connection closed by the daemon')));
  }

  static open(info: ServeInfo, connectTimeoutMs: number): Promise<Connection> {
    return new Promise((ok, fail) => {
      let opts: { path: string } | { host: string; port: number };
      if (info.transport === 'tcp') {
        const m = /^\[?(.*?)\]?:(\d+)$/.exec(info.addr ?? '');
        if (!m) return fail(new WithsayUnavailable(`withsay: bad tcp address ${info.addr}`));
        opts = { host: m[1]!, port: Number(m[2]) };
      } else {
        if (!info.path) return fail(new WithsayUnavailable('withsay: serve.json has no socket path'));
        opts = { path: info.path };
      }
      const socket = connect(opts);
      const timer = setTimeout(() => {
        socket.destroy();
        fail(new WithsayUnavailable(`withsay: connect timed out after ${connectTimeoutMs} ms`));
      }, connectTimeoutMs);
      socket.once('error', (e) => {
        clearTimeout(timer);
        fail(new WithsayUnavailable(`withsay: cannot connect: ${e.message}`));
      });
      socket.once('connect', () => {
        clearTimeout(timer);
        socket.removeAllListeners('error');
        ok(new Connection(socket, info.transport === 'tcp' ? info.token : undefined));
      });
    });
  }

  get closed(): boolean {
    return this.#closed !== undefined;
  }

  /** Sends one request; resolves with `result` or rejects with `WithsayError`. */
  request(id: string, op: string, params: unknown, timeoutMs: number): Promise<unknown> {
    if (this.#closed) return Promise.reject(this.#closed);
    let line: string;
    try {
      line = JSON.stringify({ v: PROTOCOL, id, op, token: this.#token, params }) + '\n';
    } catch (e) {
      // e.g. a BigInt: a WithsayError, so adapters fail open instead of rethrowing it
      return Promise.reject(new WithsayError('bad_request', `withsay: cannot encode the request: ${(e as Error).message}`));
    }
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        // The reply may still arrive and be recorded; never resend, drop the connection instead.
        this.#fail(new WithsayUnavailable(`withsay: no reply to ${op} within ${timeoutMs} ms`));
      }, timeoutMs);
      this.#pending.set(id, { resolve, reject, timer });
      this.#socket.write(line);
    });
  }

  close(): void {
    this.#fail(new WithsayUnavailable('withsay: client closed'));
  }

  #onData(chunk: string): void {
    this.#buf += chunk;
    let nl: number;
    while ((nl = this.#buf.indexOf('\n')) >= 0) {
      const line = this.#buf.slice(0, nl);
      this.#buf = this.#buf.slice(nl + 1);
      if (line.trim()) this.#onLine(line);
    }
  }

  #onLine(line: string): void {
    let msg: Wire;
    try {
      msg = JSON.parse(line);
    } catch {
      return this.#fail(new WithsayError('internal', `withsay: unparsable reply: ${line.slice(0, 80)}`));
    }
    const p = typeof msg.id === 'string' ? this.#pending.get(msg.id) : undefined;
    const err = msg.ok ? undefined : new WithsayError(msg.error?.code ?? 'internal', msg.error?.message ?? 'withsay: error');
    if (err && Number.isInteger(msg.error?.data?.retry_after_ms)) err.retryAfterMs = msg.error.data.retry_after_ms;
    if (!p) {
      // `id: null` or unknown id (e.g. `busy` before any request was read): fail everything with that code.
      return this.#fail(err ?? new WithsayError('internal', 'withsay: reply to an unknown request'));
    }
    this.#pending.delete(msg.id);
    clearTimeout(p.timer);
    if (err) p.reject(err);
    else p.resolve(msg.result);
  }

  #fail(e: Error): void {
    this.#closed ??= e;
    for (const p of this.#pending.values()) {
      clearTimeout(p.timer);
      p.reject(e);
    }
    this.#pending.clear();
    this.#socket.destroy();
  }
}
