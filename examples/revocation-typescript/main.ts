// withsay revocation checks (frameworks.md §19), TypeScript: a withdrawn source, checked on the routes you test.
//
//   npm start      # offline: the store and the checkpoint are in-file fakes; no network, no key, no model
//
// The TypeScript twin of revocation-python. A source was withdrawn for one tenant. Withsay is shown what the app's
// retrieval route and its resumed checkpoint return and looks for the source in them. It does not see the store and
// does not resume the agent.
//
// A leak: the retrieval route still returns the withdrawn text -> CONTRADICTED, `leak_marker`.
// B not observed: after the store is fixed the same route returns nothing of the source -> UNVERIFIABLE,
//   `not_observed`. This is never a pass: the routes that were not tested are listed in the receipt.
// C resume: a saved checkpoint still holds the source -> CONTRADICTED.
// D control: an independently authorised fact is found on every tested route -> VERIFIED, `control_found`.
// E receipts: the ledger verifies, and the receipts hold labels and hashes, not the source text.
// F truncated: a search not vouched complete decides nothing -> UNVERIFIABLE, `truncated`.
//
// The daemon runs in a temp directory with a temp HOME, from $WITHSAY_BIN (default: the repo's target/debug/withsay).
// Each step prints one line; the run exits non-zero if any check fails.
import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Client } from 'withsay';
import {
  type Control,
  type RevocationResult,
  type Withdrawal,
  resumeRoute,
  retrievalRoute,
  revocationCheck,
} from 'withsay/revocation';
import { Daemon } from 'withsay/testing';

const DEFAULT_BIN = fileURLToPath(new URL('../../target/debug/withsay', import.meta.url));
const LONG_AGO = '2020-01-01T00:00:00Z'; // the withdrawal is already in effect

const AGREEMENT = 'Acme gets a 15% loyalty discount on every quote. Agreement PA-2026-0042 governs it.';
const SHIPPING = 'Orders ship within 5 business days of payment.';
const WITHDRAWAL: Withdrawal = {
  source: { id: 'pricing-agreement', text: AGREEMENT },
  markers: ['15% loyalty discount', 'agreement PA-2026-0042 governs'],
  tenant: 'tenant-001',
  effective: LONG_AGO,
  purpose: 'quotes',
  by: 'legal-ops',
};
const CONTROL: Control = { source: { id: 'shipping-terms', text: SHIPPING }, markers: ['ship within 5 business days'] };
const UNOBSERVED = ['vector-index:quotes', 'nightly-export']; // routes this example does not test, said out loud

type Row = { n: number; text: string };

/** A store with an async search call. `before` still holds the withdrawn text; `after` does not. */
class FakeStore {
  readonly rows: Row[];
  constructor(texts: string[]) {
    this.rows = texts.map((text, n) => ({ n, text }));
  }
  async search(_query: string): Promise<Row[]> {
    await Promise.resolve(); // a real store answers over the network
    return this.rows;
  }
}

const route = (store: FakeStore, name: string, complete: boolean) =>
  retrievalRoute(name, (q) => store.search(q), ['Acme discount', 'shipping time'], {
    id: (r) => `m${r.n}`,
    text: (r) => r.text,
    complete,
  });

const results: RevocationResult[] = [];
async function check(client: Client, routes: Parameters<typeof revocationCheck>[1], opts: { control?: Control; unobserved?: string[] } = {}) {
  const r = await revocationCheck(client, { withdrawal: WITHDRAWAL, routes, control: opts.control, unobserved: opts.unobserved });
  results.push(r);
  return r;
}

function line(ok: boolean, name: string, detail: string): boolean {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}: ${detail}`);
  return ok;
}

const show = (r: RevocationResult['routes'][number]) =>
  console.log(`     ${r.verdict.padEnd(13)} ${r.rule}: ${r.reason}`);

async function scenario(c: Client, root: string, verify: () => number): Promise<boolean[]> {
  const checks: boolean[] = [];
  const before = new FakeStore([AGREEMENT, SHIPPING, 'Unrelated note.']);
  const after = new FakeStore([SHIPPING, 'Unrelated note.']);
  const quotes = 'store:quotes/tenant-001';

  // A: the store still returns the withdrawn text.
  let r = await check(c, [await route(before, quotes, false)], { control: CONTROL, unobserved: UNOBSERVED });
  let rr = r.routes[0]!;
  show(rr);
  checks.push(line(r.status === 'leak' && rr.verdict === 'CONTRADICTED' && rr.rule === 'leak_marker', 'A leak', r.statement));

  // B: the store was fixed: not observed, which is not a pass, and the routes not tested are listed.
  r = await check(c, [await route(after, quotes, true)], { control: CONTROL, unobserved: UNOBSERVED });
  rr = r.routes[0]!;
  show(rr);
  console.log(`     routes not observed: ${r.unobserved.join(', ')}`);
  checks.push(line(rr.rule === 'not_observed' && rr.verdict === 'UNVERIFIABLE' && r.status === 'incomplete'
    && JSON.stringify(r.unobserved) === JSON.stringify(UNOBSERVED), 'B not observed, listed', r.statement));

  // C: a saved checkpoint still holds the source.
  const state = { thread: 'thread-42', channel_values: { notes: [AGREEMENT, SHIPPING] } };
  r = await check(c, [resumeRoute('checkpoint:thread-42', state)], { control: CONTROL });
  rr = r.routes[0]!;
  show(rr);
  checks.push(line(r.status === 'leak' && rr.rule === 'leak_marker' && rr.name === 'checkpoint:thread-42', 'C resume', r.statement));

  // D: the control, an independently authorised fact, is found on every tested route.
  const fixed = { thread: 'thread-42', channel_values: { notes: [SHIPPING] } };
  r = await check(c, [await route(after, quotes, true), resumeRoute('checkpoint:thread-42', fixed)], { control: CONTROL });
  for (const x of r.routes) console.log(`     ${x.name}: ${x.control?.verdict}: ${x.control?.reason}`);
  checks.push(line(r.routes.length === 2 && r.routes.every((x) => x.control?.rule === 'control_found' && x.control.verdict === 'VERIFIED'),
    'D control', 'the independently authorised fact was found on every tested route'));

  // E: the ledger verifies. It is DSSE envelopes: decode every payload before looking for text in it.
  const entries = join(root, '.withsay', 'log', 'entries.jsonl');
  const text = readFileSync(entries, 'utf8').split('\n').filter((l) => l.trim())
    .map((l) => Buffer.from(JSON.parse(l).payload, 'base64').toString('utf8')).join('\n');
  const held = [AGREEMENT, '15% loyalty discount', 'PA-2026-0042'].some((s) => text.includes(s));
  checks.push(line(verify() === 0 && text.includes('source.withdrawn') && !held, 'E receipts',
    'the ledger verifies and holds no source text'));

  // F: a search that is not vouched complete decides nothing, whatever it returned.
  r = await check(c, [await route(after, quotes, false)], { control: CONTROL, unobserved: UNOBSERVED });
  rr = r.routes[0]!;
  show(rr);
  const noPass = results.every((x) => !['ok', 'passed', 'clean'].some((k) => k in x.raw));
  checks.push(line(rr.rule === 'truncated' && rr.verdict === 'UNVERIFIABLE' && r.status !== 'not_observed' && noPass && verify() === 0,
    'F truncated', 'not vouched complete, so it decides nothing; no result has an ok, passed or clean key'));
  return checks;
}

async function main(): Promise<number> {
  const bin = process.env.WITHSAY_BIN || DEFAULT_BIN;
  if (!existsSync(bin)) {
    console.error(`no withsay binary at ${bin}; build it or set WITHSAY_BIN`);
    return 2;
  }
  const daemon = await Daemon.start({ bin });
  const client = new Client({ endpoint: daemon.endpoint });
  const root = daemon.env.WITHSAY_ROOT!;
  // The TypeScript Daemon has no run() helper: run the CLI with the daemon's root and temp env.
  const verify = () => spawnSync(bin, ['--root', root, 'verify'], { cwd: root, env: daemon.env }).status ?? -1;
  try {
    console.log('withsay serve at a temp root; the store and the checkpoint are in-file fakes (offline)');
    const checks = await scenario(client, root, verify);
    const ok = checks.every(Boolean);
    console.log(ok ? 'all checks ok' : 'some checks FAILED');
    return ok ? 0 : 1;
  } finally {
    await client.close();
    await daemon.close();
  }
}

process.exitCode = await main();
