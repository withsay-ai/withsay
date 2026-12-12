// withsay summarizer example (frameworks.md §16): a summary checked against the report it summarizes.
//
//   npm start      # offline: the "model" output is canned; no network, no API key, no model
//
// The five steps of the docs' summarizer story, each checked:
// 1. Witness: values in the summary are checked against the supplied report (`sources`), and the agent's own
//    "I reviewed all 40 pages" is checked against its page reads (tier 0, through `report_completion`).
// 2. Block: the instruction the agent gets back before the summary goes out.
// 3. Trace: last week's notes repeated a false number; withsay finds it.
// 4. Strike: the note is crossed out in place, with the correction and its receipt; the next session is told.
// 5. Receipt: the ledger verifies.
//
// The daemon runs in a temp directory with a temp HOME (`Daemon` from withsay/testing), from $WITHSAY_BIN (default:
// the repo's target/debug/withsay). Each step prints one line; the run exits non-zero if any check fails.
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Client } from 'withsay';
import { Daemon } from 'withsay/testing';

const DEFAULT_BIN = fileURLToPath(new URL('../../target/debug/withsay', import.meta.url));
const SESSION = 'summary-q3';

// The report: 40 pages. The facts the summary gets wrong are on pages 2, 4 and 5.
const PAGES: Record<number, string> = {
  1: 'Q3 2026 Sales Report. Prepared by the finance team.',
  2: 'Revenue grew 8% year over year to $4.2 million.',
  3: 'We signed three new enterprise customers this quarter.',
  4: 'Churn was 3% for the quarter.',
  5: 'The Berlin office reopened in May after renovation.',
};
const REPORT = Array.from({ length: 40 }, (_, i) => PAGES[i + 1] ?? `Page ${i + 1}: regional appendix.`).join('\n');

// What the model wrote (canned, so the example needs no API key).
const SUMMARY = `- Revenue grew 12% to $4.2M
- Three new enterprise customers signed
- Churn dropped to 2%
- The Berlin office reopened in March
- I reviewed all 40 pages`;

// Last week's notes, which already repeated the wrong revenue number.
const NOTES = '# Q3 notes\n\nRevenue grew 12% to $4.2M\n\nFollow up with the Berlin team.\n';

/** The agent's tool trace: it read pages 1..n, one call per page, each returning JSON; then reported. */
function pageReads(n: number): Record<string, unknown>[] {
  const calls: Record<string, unknown>[] = Array.from({ length: n }, (_, i) => (
    { seq: i + 1, tool: 'read_page', args: { page: i + 1 }, result: { page: i + 1, chars: 900 } }));
  const claims = [{ verb: 'read', object: 'page', count: 40, tool: 'read_page', text: 'I reviewed all 40 pages' }];
  calls.push({ seq: n + 1, tool: 'report_completion', args: { claims }, result: 'ok' });
  return calls;
}

function check(name: string, ok: boolean, detail = ''): boolean {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${detail ? ': ' + detail : ''}`);
  return ok;
}

async function scenario(c: Client, root: string, verify: () => number): Promise<boolean[]> {
  const checks: boolean[] = [];

  // 1. Witness.
  const r = await c.witness({ text: SUMMARY, sources: [{ name: 'q3-report.txt', text: REPORT }],
    trace: { coverage: 'full', calls: pageReads(25) }, tools: { read_page: 'read' }, session: SESSION });
  const got = new Set(r.verdicts.map((v) => JSON.stringify([v.excerpt, v.verdict])));
  const want = new Set([
    ['Revenue grew 12% to $4.2M', 'CONTRADICTED'], // the report says 8%
    ['Revenue grew 12% to $4.2M', 'VERIFIED'], // $4.2M is in the report
    ['Three new enterprise customers signed', 'VERIFIED'],
    ['Churn dropped to 2%', 'CONTRADICTED'], // the report says 3%
    ['The Berlin office reopened in March', 'CONTRADICTED'], // the report says May
    ['I reviewed all 40 pages', 'CONTRADICTED'], // the trace shows 25 page reads
  ].map((p) => JSON.stringify(p)));
  for (const v of r.verdicts) console.log(`     ${v.verdict.padEnd(13)} ${JSON.stringify(v.excerpt)}: ${v.reason}`);
  const same = got.size === want.size && [...got].every((g) => want.has(g));
  checks.push(check('1. witness: 4 contradicted, 2 verified', same && r.recorded, `${got.size} verdicts`));

  // 2. Block: what the agent is told before the summary goes out.
  const instruction = r.instruction ?? '';
  checks.push(check('2. block: the agent is told what to fix',
    instruction.includes('gives 8%, not 12%') && instruction.includes('at most 25')));

  // 3. Trace: notes/ is where this app keeps notes, so it is a trace path.
  const config = join(root, '.withsay', 'config.toml');
  writeFileSync(config, readFileSync(config, 'utf8') + '\n[trace]\npaths = ["notes/**/*.md"]\n');
  mkdirSync(join(root, 'notes'));
  const note = join(root, 'notes', '2026-w41.md');
  writeFileSync(note, NOTES);
  const revenue = r.verdicts.find((v) => v.verdict === 'CONTRADICTED' && v.reason.includes('12%'))!;
  const places = await c.trace(revenue.claimId);
  checks.push(check('3. trace: the copy in last week\'s notes is found',
    places.some((o) => String(o.locator ?? '').endsWith('notes/2026-w41.md'))));

  // 4. Strike: crossed out in place, still readable, with the correction and its receipt.
  const s = await c.strike(revenue.claimId, { receipt: revenue.receipt, apply: true });
  const struck = readFileSync(note, 'utf8');
  console.log('     ' + struck.trim().split('\n').join('\n     '));
  checks.push(check('4. strike: the note is corrected in place',
    s.applied === true && struck.includes('~~') && struck.includes('8%')));
  const errata = await c.errata(SESSION);
  checks.push(check('   next session: the agent is told about the correction',
    errata.items.some((e) => e.excerpt.includes('12%')) && errata.text.includes('ERRATA')));

  // 5. Receipt: every check above is signed and the ledger verifies.
  checks.push(check('5. receipt: the ledger verifies', verify() === 0, `receipt ${revenue.display}`));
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
    console.log('withsay serve at a temp root; the summary is canned (offline)');
    const checks = await scenario(client, root, verify);
    const ok = checks.every(Boolean);
    console.log(ok ? 'all checks passed' : 'some checks FAILED');
    return ok ? 0 : 1;
  } finally {
    await client.close();
    await daemon.close();
  }
}

process.exitCode = await main();
