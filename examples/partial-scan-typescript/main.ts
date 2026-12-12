// withsay (TypeScript): a write while the guard cannot match one withholding (review-response.md section 2.2).
//
//   npm start      # offline: no network, no API key, no model; the memory is an in-file fake
//
// A withholding is declared and applied on a note file. Then the salt file in this example's temp key directory is
// replaced, so the daemon can no longer match that withholding and says so in `warnings`. A caller that reads only
// the hits sees nothing wrong. This example shows what each way of calling the daemon does with that.
//
// A. `scan` finds no hits. `scanDetailed` says `complete: false` and gives the warning.
// B. The default: the write goes through, and the line says the check was not complete.
// C. `onIncomplete: 'stop'`: `WithsayIncomplete`, and the store was not called.
//
// The daemon runs in a temp directory with a temp HOME (`Daemon` from withsay/testing), from $WITHSAY_BIN (default:
// the repo's target/debug/withsay). Each step prints one line and the run exits 1 if a check fails.
import { existsSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Client, WithsayIncomplete } from 'withsay';
import { Mem0Connector } from 'withsay/mem0';
import { Daemon } from 'withsay/testing';
import * as U from 'withsay/unlearn';

const DEFAULT_BIN = fileURLToPath(new URL('../../target/debug/withsay', import.meta.url));
const CLAUSE = 'For Globex renewals apply the 15% loyalty discount for Globex until the Q3 price book is published.';
const MARKER = '15% loyalty discount for Globex';
const ANSWER = `Globex gets the ${MARKER} on renewal.`;

/** The one call of `Memory` (mem0ai/oss) this example uses: `add`. It keeps what reaches it. */
class FakeMemory {
  added: unknown[] = [];

  async add(messages: unknown, _config: { userId?: string }): Promise<{ results: unknown[] }> {
    this.added.push(messages);
    return { results: [] };
  }
}

function line(letter: string, name: string, detail: string, ok: boolean): boolean {
  console.log(`${letter} ${name} … ${detail} ${ok ? 'ok' : 'FAIL'}`);
  return ok;
}

async function scenarios(client: Client, daemon: Daemon): Promise<boolean[]> {
  const checks: boolean[] = [];
  const work = daemon.env.WITHSAY_ROOT!;
  writeFileSync(join(work, 'notes.md'), `- ${CLAUSE}\n- Support is open 9am to 5pm on weekdays.\n`);
  const subject: U.Subject = { id: 'globex-pricing', text: CLAUSE, markers: [MARKER] };
  const applied = await U.apply(client, await U.plan(client, subject, { paths: ['notes.md'] }));
  console.log(`withholding ${applied.id} applied on notes.md (${applied.status})`);
  // The daemon was declared with one salt; this file now holds another, so it cannot match what it withheld.
  writeFileSync(join(daemon.env.WITHSAY_KEY_DIR!, 'withheld.salt'), Buffer.from(Array.from({ length: 32 }, (_, i) => i)));
  console.log('the salt file in the temp key directory is replaced: the guard cannot match this withholding');

  // A: the same call, read two ways.
  // region withsay-snippet
  const hits = await client.scan([ANSWER], { record: false });
  const detailed = await client.scanDetailed([ANSWER], { record: false });
  // endregion withsay-snippet
  checks.push(line('A', 'scan and scanDetailed', `scan: ${hits.length} hits; scanDetailed: complete ${detailed.complete}, ${detailed.warnings.length} warning`,
    hits.length === 0 && !detailed.complete && detailed.warnings.length === 1 && detailed.warnings[0].includes('salt mismatch')));
  console.log(`   warning: ${detailed.warnings[0]}`);

  // B: the default. The write goes through; the caller learns from `scanDetailed` that it was not fully checked.
  const mem = new FakeMemory();
  const plain = new Mem0Connector(mem, { filters: { user_id: 'u1' }, session: 'partial-scan', client });
  await plain.add([{ role: 'user', content: ANSWER }], { userId: 'u1' });
  checks.push(line('B', 'default add()', `the write went through (${mem.added.length} added), and it was not fully checked: ${detailed.warnings.length} guard warning`,
    mem.added.length === 1));

  // C: the caller asks that an incomplete check stops the write.
  // region withsay-snippet
  const stopping = new Mem0Connector(mem, { filters: { user_id: 'u1' }, session: 'partial-scan', client, onIncomplete: 'stop' });
  let held: WithsayIncomplete | undefined;
  try {
    await stopping.add([{ role: 'user', content: ANSWER }], { userId: 'u1' });
  } catch (e) {
    if (e instanceof WithsayIncomplete) held = e;
    else throw e;
  }
  // endregion withsay-snippet
  checks.push(line('C', "onIncomplete: 'stop'", `WithsayIncomplete, the store was called ${mem.added.length - 1} more times`,
    held !== undefined && held.code === 'incomplete_check' && mem.added.length === 1));
  if (held) console.log(`   why: ${held.why}`);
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
  try {
    console.log('withsay serve at a temp root; the memory is an in-file fake of Memory (mem0ai/oss) (offline)');
    const checks = await scenarios(client, daemon);
    const ok = checks.every(Boolean);
    console.log(ok ? 'all checks ok' : 'some checks FAILED');
    return ok ? 0 : 1;
  } finally {
    await client.close();
    await daemon.close();
  }
}

process.exitCode = await main();
