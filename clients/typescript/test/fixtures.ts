// Shared test helpers. With WITHSAY_BIN set, `endpoint()` is a real daemon; otherwise the in-language stub.
import { readFileSync } from 'node:fs';
import { connect } from 'node:net';
import { join } from 'node:path';
import { WithsayError } from 'withsay';
import { CONFORMANCE_DIR, Daemon, StubServer, type Handler, type StubOptions } from 'withsay/testing';

export const REAL = Boolean(process.env.WITHSAY_BIN);
/** Option for tests that need canned replies or fault injection only the stub can give. */
export const STUB_ONLY = REAL ? { skip: 'needs StubServer (WITHSAY_BIN is set)' } : {};

export interface Server {
  endpoint: string;
  stub?: StubServer;
  close(): Promise<void>;
}

export async function server(opts: StubOptions = {}): Promise<Server> {
  if (REAL) {
    const d = await Daemon.start();
    return { endpoint: d.endpoint, close: () => d.close() };
  }
  const stub = await StubServer.start(opts);
  return { endpoint: stub.endpoint, stub, close: () => stub.close() };
}

/** Writes raw lines on one connection and collects `n` reply lines (or fewer if the daemon closes). */
export function raw(endpoint: string, lines: string[], n: number): Promise<{ replies: any[]; closed: boolean }> {
  const info = JSON.parse(readFileSync(endpoint, 'utf8'));
  const [, host, port] = /^\[?(.*?)\]?:(\d+)$/.exec(info.addr ?? '') ?? [];
  const s = info.transport === 'tcp' ? connect({ host: host!, port: Number(port) }) : connect({ path: info.path });
  return new Promise((ok, fail) => {
    let buf = '';
    const replies: any[] = [];
    const done = (closed: boolean) => {
      s.destroy();
      ok({ replies, closed });
    };
    s.setEncoding('utf8');
    s.on('error', fail);
    s.on('data', (d: string) => {
      buf += d;
      let i: number;
      while ((i = buf.indexOf('\n')) >= 0) {
        replies.push(JSON.parse(buf.slice(0, i)));
        buf = buf.slice(i + 1);
      }
      if (replies.length >= n) done(false);
    });
    s.on('end', () => done(true));
    s.write(lines.map((l) => l + '\n').join(''));
  });
}

export const CONTRADICTED = {
  verdicts: [
    {
      claim_id: '01JF3M8Q2T0000000000000000',
      type: 'action.write',
      excerpt: 'refunded order A-17',
      verdict: 'CONTRADICTED',
      reason: 'no write call in this run: 1 read calls, 0 writes',
      rule: 'read_only',
      tier: 0,
      probe: 'trace.consistency',
      receipt: 'sha256:ab',
      index: 12,
      display: 'r_0012',
      erratum_id: 'E-0003',
      repeat: false,
    },
  ],
  contradicted: true,
  instruction: 'withsay: 1 claim in your last message does not match what was observed.\n- "refunded order A-17": no write call (receipt r_0012)\nMake it true or correct the statement before finishing.',
  recorded: true,
  claims_source: 'report_completion',
  trace_sha256: 'ab',
};

export const ERRATUM = {
  erratum_id: 'E-0003',
  claim_id: '01JF3M8Q2T0000000000000000',
  excerpt: 'refunded order A-17',
  reason: 'no write call',
  date: '2026-12-10',
  receipt: 'sha256:ab',
  display: 'r_0012',
  text: 'Struck 2026-12-10: "refunded order A-17" (no write call; receipt r_0012)',
};

/** `spec/conformance/clients/profile.json`: a `health` reply, the caller's `onIncomplete` (or none), and what follows. */
export interface ProfileRow {
  id: string;
  health: Record<string, any>;
  argument: 'proceed' | 'stop' | null;
  expect: { on_incomplete: 'proceed' | 'stop'; write: 'allowed' | 'stopped' };
}
export const PROFILE_ROWS: ProfileRow[] = JSON.parse(readFileSync(join(CONFORMANCE_DIR, 'clients', 'profile.json'), 'utf8'));
/** The row's `health` as a stub handler: the result, or the error it names. */
export const healthOf =
  (row: ProfileRow): Handler =>
  () => {
    if (row.health.error) throw new WithsayError(row.health.error.code, row.health.error.message);
    return row.health;
  };
/** `health` is read once, and not at all when the caller gave `onIncomplete`. */
export const healthReads = (row: ProfileRow): number => (row.argument === null ? 1 : 0);
