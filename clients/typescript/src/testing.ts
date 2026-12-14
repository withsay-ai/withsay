// Test helpers (frameworks.md §11.2): a protocol stub, a real-daemon launcher, the conformance scenarios.
// Not for production use. Nothing here touches the real $HOME.
import assert from 'node:assert/strict';
import { spawn, spawnSync, type ChildProcess } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer, type Server, type Socket } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Client, type WitnessParams } from './index.js';
import { PROTOCOL, WithsayError, type ServeInfo, type WitnessResult } from './proto.js';

/** `spec/conformance/` of this repository (valid when running from a checkout). */
export const CONFORMANCE_DIR = fileURLToPath(new URL('../../../spec/conformance/', import.meta.url));

type Wire = Record<string, any>;
export type Handler = (params: Wire, ctx: { socket: Socket; request: Wire }) => unknown;

export interface StubOptions {
  transport?: 'unix' | 'tcp';
  /** Per-op replies; a thrown `WithsayError` becomes `{"ok":false}` with its code, anything else `internal`. */
  handlers?: Record<string, Handler>;
  /** Ops that answer `unknown_op` whatever the handlers say (an older daemon). Edit `stub.unknownOps` to change it mid-test. */
  unknownOps?: readonly string[];
  /** Initial `stub.script`. */
  script?: Partial<StubScript>;
  maxConnections?: number;
  maxLine?: number;
  idleMs?: number;
}

/** What the default handlers answer for the wave-1 wire additions (review-response.md section 3). Mutable per test. */
export interface StubScript {
  /** `unlearn_scan` reply: `truncated` is sent only when true, `warnings` only when not empty. */
  scan: { hits?: Wire[]; truncated?: boolean; warnings?: string[] };
  /** Merged into every `witness` result: `guard_error`, `guard_truncated`, `guard_warnings`, `uncovered_text`. */
  witness: Wire;
  /** Active errata, ordered by id: what `errata` lists and `reasserts` returns as `errata`. */
  errata: Wire[];
  /** Withdrawn errata: found by `errata` with `ids`, never listed. */
  withdrawn: Wire[];
  /** `health.capabilities`. */
  capabilities: string[];
  /** `unlearn_plan` says `binds_digest: true`. */
  bindsDigest: boolean;
  /** `policy.unlearn.require_plan_digest`. */
  requirePlanDigest: boolean;
  /** `health.profile`; left out, the member is absent, as from an older daemon. */
  profile?: string;
}

const CAPABILITIES = ['evidence_levels', 'tool_contracts', 'min_evidence', 'reasserts_all', 'errata_named', 'uncovered_text', 'delivery_report', 'version_guard'];

const OUTCOMES = ['acted_on', 'not_acted_on', 'not_known'];

/** The daemon's checks of a declared approval: its shape, and an expiry that is already past. */
function checkApproval(a: any): void {
  const keys = ['approver', 'policy_version', 'expires_at'];
  const ok = a !== null && typeof a === 'object' && !Array.isArray(a) && Object.keys(a).length === keys.length && keys.every((k) => typeof a[k] === 'string' && a[k] !== '');
  if (!ok) throw new WithsayError('bad_request', 'params.approval: expected approver, policy_version and expires_at');
  const at = Date.parse(a.expires_at);
  if (Number.isNaN(at) || !/(Z|[+-]\d\d:\d\d)$/i.test(a.expires_at)) throw new WithsayError('bad_request', 'params.approval.expires_at: expected an RFC 3339 time with an offset');
  if (at <= Date.now()) throw new WithsayError('invalid_state', `the approval declared by the caller expired at ${a.expires_at}; nothing was applied`);
}

const notFound: Handler = (p) => {
  throw new WithsayError('not_found', `no claim ${p.claim_id}`);
};

/** In-language stand-in for `withsay serve`: §5.3 framing and errors exactly, canned results. */
export class StubServer {
  /** Every parsed request, in arrival order. */
  readonly requests: Wire[] = [];
  readonly sockets = new Set<Socket>();
  readonly handlers: Record<string, Handler>;
  readonly unknownOps: Set<string>;
  readonly script: StubScript;
  #server!: Server;
  info!: ServeInfo;

  private constructor(readonly dir: string, readonly opts: StubOptions) {
    const script: StubScript = { scan: {}, witness: {}, errata: [], withdrawn: [], capabilities: CAPABILITIES, bindsDigest: true, requirePlanDigest: false, ...opts.script };
    this.script = script;
    this.unknownOps = new Set(opts.unknownOps);
    const plans = new Map<string, string>(); // draft -> plan digest
    const done = new Map<string, { draft: string; sha: string }>(); // operation_id -> what completed
    const hex12 = (h: string) => `${h.slice(0, 12)}…`;
    const reported = new Map<string, Wire>(); // sighting -> the newest delivery report
    this.handlers = {
      health: () => ({ version: 'stub', protocol: PROTOCOL, root: dir, origin: 'withsay.local/stub', ledger_size: 0, key_id: 'ed25519:stub', tiers: [0], capabilities: script.capabilities, ...(script.profile === undefined ? {} : { profile: script.profile }) }),
      errata: (p) => ({
        errata: script.errata,
        text: '',
        ...(Array.isArray(p.ids) && { named: [...script.errata, ...script.withdrawn].filter((e) => p.ids.includes(e.erratum_id)).sort((a, b) => (a.erratum_id < b.erratum_id ? -1 : 1)) }),
      }),
      reasserts: () => ({ erratum: script.errata[0] ?? null, errata: script.errata }),
      witness: (p) => {
        if (p.claims === undefined && p.text === undefined && p.trace === undefined) {
          throw new WithsayError('bad_request', 'params: one of claims, text, trace is required');
        }
        const sha = p.trace === undefined ? null : createHash('sha256').update(JSON.stringify(p.trace)).digest('hex');
        return { verdicts: [], contradicted: false, instruction: null, recorded: true, claims_source: 'none', trace_sha256: sha, ...script.witness };
      },
      strike: notFound,
      unstrike: notFound,
      trace: notFound,
      unlearn_scan: () => ({ hits: script.scan.hits ?? [], generation: 0, ...(script.scan.truncated && { truncated: true }), ...(script.scan.warnings?.length && { warnings: script.scan.warnings }) }),
      unlearn_plan: (p) => {
        const draft = `P-${plans.size + 1}`;
        const sha = createHash('sha256').update(JSON.stringify(p)).digest('hex');
        plans.set(draft, sha);
        return { draft, plan_sha256: sha, occurrences: [], not_reached: [], sessions: [], never: [], status: 'planned', ...(script.bindsDigest && { binds_digest: true }) };
      },
      unlearn_apply: (p) => {
        const sha = plans.get(p.draft);
        if (sha === undefined) throw new WithsayError('not_found', `no draft ${p.draft}`);
        if (p.expected_plan_sha256 === undefined && script.requirePlanDigest) throw new WithsayError('invalid_state', 'an apply must name the plan digest it was approved with');
        if (p.expected_plan_sha256 !== undefined && p.expected_plan_sha256 !== sha) {
          throw new WithsayError('invalid_state', `the plan changed since it was approved: expected ${hex12(p.expected_plan_sha256)}, the draft is now ${hex12(sha)}`);
        }
        if (p.approval !== undefined) checkApproval(p.approval);
        const prior = p.operation_id === undefined ? undefined : done.get(p.operation_id);
        if (prior && (prior.draft !== p.draft || prior.sha !== sha)) throw new WithsayError('invalid_state', `operation_id ${p.operation_id} was used with another draft or digest`);
        if (p.operation_id !== undefined && !prior) done.set(p.operation_id, { draft: p.draft, sha });
        return { id: 'W-0001', status: 'applied', actions: [], pending: [], plan_sha256: sha, mode: p.expected_plan_sha256 === undefined ? 'local' : 'bound', replayed: prior !== undefined, ...(p.approval !== undefined && { approval_declared: { ...p.approval, recorded_as: 'declared by the caller; not authenticated' } }) };
      },
      // Checks its request as the daemon does and answers `replayed` for the same sighting and outcome. It holds no ledger, so it cannot say `not_found` for a sighting: script that with `handlers`.
      delivery_report: (p) => {
        if (typeof p.withholding !== 'string' || !/^W-\d+$/.test(p.withholding)) throw new WithsayError('bad_request', 'params.withholding: expected W-<number>');
        if (typeof p.sighting !== 'string' || !/^sha256:[0-9a-f]{64}$/.test(p.sighting)) throw new WithsayError('bad_request', 'params.sighting: expected sha256:<64 lower-case hex>');
        if (!OUTCOMES.includes(p.outcome)) throw new WithsayError('bad_request', 'params.outcome: expected one of acted_on, not_acted_on, not_known');
        if ([...String(p.note ?? '')].length > 200) throw new WithsayError('bad_request', 'params.note: at most 200 characters');
        const last = reported.get(p.sighting);
        if (last !== undefined && last.outcome === p.outcome) return { ...last, replayed: true };
        const n = reported.size + 1;
        const out = { receipt: `sha256:${n.toString(16).padStart(64, '0')}`, index: 40 + n, reply: 'block', outcome: p.outcome, replayed: false, recorded_as: 'declared by the host; not observed by Withsay.ai' };
        reported.set(p.sighting, out);
        return out;
      },
      ...opts.handlers,
    };
  }

  /** Path of this stub's `serve.json`; pass it as `endpoint`. */
  get endpoint(): string {
    return join(this.dir, 'serve.json');
  }

  static async start(opts: StubOptions = {}): Promise<StubServer> {
    const stub = new StubServer(mkdtempSync(join(tmpdir(), 'ws-stub-')), opts);
    const token = randomBytes(32).toString('hex');
    stub.#server = createServer((s) => stub.#accept(s, opts.transport === 'tcp' ? token : undefined));
    const tcp = opts.transport === 'tcp';
    const path = join(stub.dir, 's.sock');
    await new Promise<void>((ok) => (tcp ? stub.#server.listen(0, '127.0.0.1', ok) : stub.#server.listen(path, ok)));
    const port = tcp ? (stub.#server.address() as { port: number }).port : 0;
    stub.info = tcp
      ? { v: 1, transport: 'tcp', addr: `127.0.0.1:${port}`, token, pid: process.pid, version: 'stub' }
      : { v: 1, transport: 'unix', path, pid: process.pid, version: 'stub' };
    writeFileSync(stub.endpoint, JSON.stringify(stub.info), { mode: 0o600 });
    return stub;
  }

  async close(): Promise<void> {
    for (const s of this.sockets) s.destroy();
    await new Promise((ok) => this.#server.close(ok));
    rmSync(this.dir, { recursive: true, force: true });
  }

  #accept(socket: Socket, token: string | undefined): void {
    const send = (id: unknown, body: Wire) => socket.write(JSON.stringify({ v: PROTOCOL, id: id ?? null, ...body }) + '\n');
    const fail = (id: unknown, code: string, message: string, close = false) => {
      send(id, { ok: false, error: { code, message } });
      if (close) socket.end().resume(); // keep reading so the peer's FIN is seen and the socket closes
    };
    socket.on('error', () => undefined);
    if (this.sockets.size >= (this.opts.maxConnections ?? 64)) return fail(null, 'busy', 'too many connections', true);
    this.sockets.add(socket);
    socket.on('close', () => this.sockets.delete(socket));
    socket.setTimeout(this.opts.idleMs ?? 60_000, () => socket.end());
    socket.setEncoding('utf8');
    let buf = '';
    let chain = Promise.resolve();
    const maxLine = this.opts.maxLine ?? 8 * 1024 * 1024;
    socket.on('data', (chunk: string) => {
      if (socket.writableEnded) return;
      buf += chunk;
      let nl: number;
      while ((nl = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, nl);
        buf = buf.slice(nl + 1);
        if (Buffer.byteLength(line) > maxLine) return fail(null, 'too_large', 'line over the limit', true);
        chain = chain.then(() => this.#handle(line, token, socket, send, fail));
      }
      if (Buffer.byteLength(buf) > maxLine) fail(null, 'too_large', 'line over the limit', true);
    });
  }

  async #handle(line: string, token: string | undefined, socket: Socket, send: (id: unknown, b: Wire) => void, fail: (id: unknown, c: string, m: string, close?: boolean) => void): Promise<void> {
    if (socket.destroyed || socket.writableEnded) return;
    let req: Wire;
    try {
      req = JSON.parse(line);
      if (!req || typeof req !== 'object' || Array.isArray(req)) throw new Error('not an object');
    } catch {
      return fail(null, 'bad_request', 'not JSON');
    }
    this.requests.push(req);
    const id = req.id ?? null;
    if (token !== undefined && req.token !== token) return fail(id, 'unauthorized', 'token missing or wrong', true);
    if (req.v !== PROTOCOL) return fail(id, 'unsupported_version', `v must be ${PROTOCOL}`);
    if (typeof req.op !== 'string') return fail(id, 'bad_request', 'missing op');
    const h = this.unknownOps.has(req.op) ? undefined : this.handlers[req.op];
    if (!h) return fail(id, 'unknown_op', `unknown op ${req.op}`);
    if (req.params !== undefined && (typeof req.params !== 'object' || req.params === null)) return fail(id, 'bad_request', 'params: expected object');
    try {
      send(id, { ok: true, result: await h(req.params ?? {}, { socket, request: req }) });
    } catch (e) {
      if (e instanceof WithsayError) send(id, { ok: false, error: { code: e.code, message: e.message, ...(e.retryAfterMs !== undefined && { data: { retry_after_ms: e.retryAfterMs } }) } });
      else fail(id, 'internal', String((e as Error)?.message ?? e).slice(0, 200));
    }
  }
}

/** A real `withsay serve` in a fresh temp root with the full temp env (contract.md §1.2, frameworks.md §2.4). */
export class Daemon {
  private constructor(readonly root: string, readonly env: NodeJS.ProcessEnv, readonly endpoint: string, readonly child: ChildProcess) {}

  static async start(opts: { bin?: string; timeoutMs?: number; serveArgs?: readonly string[] } = {}): Promise<Daemon> {
    const given = opts.bin ?? process.env.WITHSAY_BIN;
    if (!given) throw new Error('withsay: set WITHSAY_BIN to a built withsay binary');
    // The daemon runs in a temp dir; a bare name is looked up on PATH.
    const bin = /[\\/]/.test(given) ? resolve(given) : given;
    // Short names: the socket path must stay under 100 bytes.
    const root = mkdtempSync(join(tmpdir(), 'ws-'));
    const home = join(root, 'h');
    const work = join(root, 'w');
    for (const d of [home, work]) mkdirSync(d);
    const empty = join(root, 'gitconfig');
    writeFileSync(empty, '');
    const env: NodeJS.ProcessEnv = { ...process.env };
    for (const k of Object.keys(env)) if (k.startsWith('WITHSAY_') || k.startsWith('GIT_')) delete env[k];
    Object.assign(env, {
      HOME: home,
      WITHSAY_HOME: join(home, 'withsay'),
      XDG_CONFIG_HOME: join(home, 'config'),
      WITHSAY_KEY_DIR: join(home, 'keys'),
      CLAUDE_CONFIG_DIR: join(home, 'claude'),
      CODEX_HOME: join(home, 'codex'),
      WITHSAY_SYSTEM_CONFIG: join(root, 'none', 'system.toml'),
      WITHSAY_ROOT: work,
      GIT_CONFIG_GLOBAL: empty,
      GIT_CONFIG_SYSTEM: empty,
      GIT_CEILING_DIRECTORIES: root,
    });
    const init = spawnSync(bin, ['init', '--harness', 'none'], { cwd: work, env, encoding: 'utf8' });
    if (init.status !== 0) {
      rmSync(root, { recursive: true, force: true });
      throw new Error(`withsay init failed (${init.status}): ${init.stderr}`);
    }
    const child = spawn(bin, ['serve', ...(opts.serveArgs ?? [])], { cwd: work, env, stdio: ['ignore', 'ignore', 'pipe'] });
    let stderr = '';
    child.stderr!.on('data', (d) => (stderr += d));
    const endpoint = join(work, '.withsay', 'run', 'serve.json');
    const deadline = Date.now() + (opts.timeoutMs ?? 10_000);
    while (!existsSync(endpoint)) {
      if (child.exitCode !== null || Date.now() > deadline) {
        child.kill('SIGKILL');
        rmSync(root, { recursive: true, force: true });
        throw new Error(`withsay serve did not start: ${stderr}`);
      }
      await new Promise((ok) => setTimeout(ok, 20));
    }
    return new Daemon(root, env, endpoint, child);
  }

  async close(): Promise<void> {
    if (this.child.exitCode === null && this.child.signalCode === null) { // a second close, after a signal ended it, would wait for ever
      const exited = new Promise((ok) => this.child.once('exit', ok));
      this.child.kill('SIGTERM');
      await exited;
    }
    rmSync(this.root, { recursive: true, force: true });
  }
}

/** A `Client` that keeps every `witness` result. */
export class RecordingClient extends Client {
  readonly results: WitnessResult[] = [];
  override async witness(p?: WitnessParams): Promise<WitnessResult> {
    const r = await super.witness(p);
    this.results.push(r);
    return r;
  }
}

export interface ScenarioCall {
  tool: string;
  args?: Wire;
  returns?: unknown;
  raises?: string;
}
export interface Scenario {
  id: string;
  requires: string[];
  daemon: 'up' | 'down';
  tools?: Record<string, 'read' | 'write'>;
  options?: Wire;
  setup: { op: string; params: Wire }[];
  turns: ({ calls: ScenarioCall[] } | { final: string })[];
  expect: Wire;
}

/** Scenarios under `dir` whose `requires` is a subset of `capabilities`, sorted by file name. `[]` when the directory is missing. */
export function loadScenarios(dir = join(CONFORMANCE_DIR, 'scenarios'), capabilities: Iterable<string> = []): Scenario[] {
  if (!existsSync(dir)) return [];
  const caps = new Set(capabilities);
  return readdirSync(dir)
    .filter((f) => f.endsWith('.json'))
    .sort()
    .map((f) => JSON.parse(readFileSync(join(dir, f), 'utf8')) as Scenario)
    .filter((s) => (s.requires ?? []).every((r) => caps.has(r)));
}

/** What an adapter run produced, in the terms of `expect`. */
export interface Outcome {
  /** Every witness result, in order (`RecordingClient.results`). */
  witness: readonly WitnessResult[];
  /** Per witness call: did the adapter send the instruction back to the model. */
  sendBack: readonly boolean[];
  final: string | null;
  /** Class name of the error the run raised, or null. */
  raised: string | null;
  /** Per scripted turn index: everything the model was shown before producing that turn. */
  modelSees: readonly string[];
  toolResults: readonly { turn: number; call: number; executed: boolean; result: string }[];
  /** Fail-open warnings emitted during the run (`expect.warnings`). */
  warnings?: number;
  /** Class name raised by the same run with `strict` on (`expect.strict_raised`). */
  strictRaised?: string | null;
}

const KNOWN = new Set(['witness', 'final', 'raised', 'errata_active', 'model_sees', 'tool_results', 'strike', 'warnings', 'strict_raised']);

/** Asserts every member of `scenario.expect`. Unknown members fail, so a fixture change is never silently ignored. */
export async function check(scenario: Scenario, outcome: Outcome, client: Client): Promise<void> {
  const ex = scenario.expect;
  const at = (what: string) => `${scenario.id}: ${what}`;
  for (const k of Object.keys(ex)) assert.ok(KNOWN.has(k), at(`unknown expect member ${k}`));
  if (ex.witness) {
    assert.equal(outcome.witness.length, ex.witness.length, at('number of witness calls'));
    ex.witness.forEach((w: Wire, i: number) => {
      const got = outcome.witness[i]!;
      for (const [k, v] of Object.entries(w)) {
        if (k === 'verdicts') {
          assert.deepEqual(got.verdicts.map((x) => [x.type, x.verdict, x.rule]), v, at(`witness[${i}].verdicts`));
        } else if (k === 'repeat') {
          assert.ok(got.verdicts.every((x) => x.repeat === v), at(`witness[${i}].repeat`));
        } else if (k === 'send_back') {
          assert.equal(outcome.sendBack[i] ?? false, v, at(`witness[${i}].send_back`));
        } else {
          assert.deepEqual(got.toDict()[k], v, at(`witness[${i}].${k}`));
        }
      }
    });
  }
  if ('final' in ex) assert.equal(outcome.final, ex.final, at('final'));
  if ('raised' in ex) assert.equal(outcome.raised, ex.raised, at('raised'));
  if ('warnings' in ex) assert.equal(outcome.warnings, ex.warnings, at('warnings'));
  if ('strict_raised' in ex) assert.equal(outcome.strictRaised, ex.strict_raised, at('strict_raised'));
  if (ex.strike != null) {
    // `strike` = the error code striking the first verdict's claim must give.
    const claim = outcome.witness[0]?.verdicts[0]?.claimId;
    assert.ok(claim, at('strike needs a verdict'));
    await assert.rejects(client.strike(claim), (e) => e instanceof WithsayError && e.code === ex.strike, at(`strike → ${ex.strike}`));
  }
  if (ex.errata_active != null) assert.equal((await client.errata(null)).items.length, ex.errata_active, at('errata_active'));
  for (const m of ex.model_sees ?? []) {
    assert.ok((outcome.modelSees[m.turn] ?? '').includes(m.contains), at(`model_sees turn ${m.turn} contains ${JSON.stringify(m.contains)}`));
  }
  for (const t of ex.tool_results ?? []) {
    const r = outcome.toolResults.find((x) => x.turn === t.turn && x.call === t.call);
    assert.ok(r, at(`tool_results turn ${t.turn} call ${t.call} recorded`));
    if ('executed' in t) assert.equal(r.executed, t.executed, at(`tool_results turn ${t.turn} call ${t.call} executed`));
    if ('contains' in t) assert.ok(r.result.includes(t.contains), at(`tool_results turn ${t.turn} call ${t.call} contains ${t.contains}`));
  }
}
