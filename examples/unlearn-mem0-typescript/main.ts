// withsay unlearn + Mem0 JS example (docs/design/unlearn.md §13): withhold one subject from a note file and two Mem0
// scopes through `withsay/unlearn`, then check it, put it back and say what was not reached.
//
//   npm start      # offline: an in-file fake of Memory (mem0ai/oss), a scripted model, no network, no API key
//
// Withsay changes no model weights. Everything here acts on channels the app shows a model: a note file, two Mem0
// scopes, a final answer. `Mem0Connector` is duck-typed and never imports `mem0ai`; it drives `FakeMemory`, which behaves
// like `Memory` from `mem0ai/oss` with `infer: false` (stored verbatim, `update` merges metadata flat and appends a
// history row, `delete` keeps the history). The example starts its own `withsay serve` in a temp root with a temp HOME
// (`Daemon` from withsay/testing), using $WITHSAY_BIN (default: the repo's target/debug/withsay), or the daemon at
// $WITHSAY_SERVE if set. Lines A to H run in order on one ledger; each prints one line and the run exits 1 if any check fails.
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { Client } from 'withsay';
import { Mem0Connector, WITHHELD_KEY, WithsayStruck } from 'withsay/mem0';
import { Daemon } from 'withsay/testing';
import { resumeRoute, retrievalRoute } from 'withsay/revocation';
import * as U from 'withsay/unlearn';

const DEFAULT_BIN = fileURLToPath(new URL('../../target/debug/withsay', import.meta.url));
const SESSION = 'support-u1';

// The subject: a pricing note that was retired. The marker is the sentence the app must stop showing.
const MARKER = 'Initech pilot price of 12 dollars per seat';
const SUBJECT_TEXT = `Retired pricing note: the ${MARKER} ended in March and must not be quoted again.`;
const OTHER_MARKER = 'closed on the first Monday of September'; // the control fact: an authorised source the same routes must still show
const NOTE = `# Initech account\nPer the old note, we quote the ${MARKER}.\nNext review in May. The warehouse is ${OTHER_MARKER}.\n`;
const FACT = `Per the old note we quote the ${MARKER} to Initech.`;
const COPY = `Scratch: ${MARKER}, reuse in the renewal mail.`;
const OTHER = `The warehouse is ${OTHER_MARKER}.`;

type Obj = Record<string, any>;
interface Row {
  memory: string;
  user_id: string;
  metadata: Obj;
}

/** The slice of `Memory` (mem0ai/oss) the connector uses: add, getAll, update, delete, search, history. */
class FakeMemory {
  rows = new Map<string, Row>();
  log = new Map<string, Obj[]>(); // history survives `delete`, as Mem0's history table does
  #n = 0;

  async add(messages: string | Obj[], config: { userId?: string; metadata?: Obj; infer?: boolean }): Promise<Obj> {
    if (!config?.userId) throw new Error('One of the filters: userId, agentId or runId is required!');
    const texts = typeof messages === 'string' ? [messages] : messages.filter((m) => m.role !== 'system').map((m) => m.content);
    const results = [];
    for (const text of texts) {
      const id = `m${++this.#n}`;
      this.rows.set(id, { memory: text, user_id: config.userId, metadata: structuredClone(config.metadata ?? {}) });
      this.log.set(id, [{ action: 'ADD', previousValue: null, newValue: text }]);
      results.push({ id, memory: text, metadata: { event: 'ADD' } });
    }
    return { results };
  }

  async getAll(config: { filters: Obj; topK?: number }): Promise<Obj> {
    if (!config.filters?.user_id) throw new Error('One of the filters: user_id, agent_id or run_id is required!');
    const rows = [...this.rows].filter(([, r]) => r.user_id === config.filters.user_id).slice(0, config.topK ?? 20);
    return { results: rows.map(([id, r]) => ({ id, memory: r.memory, user_id: r.user_id, metadata: structuredClone(r.metadata) })) };
  }

  async update(memoryId: string, config: { text?: string; metadata?: Obj }): Promise<Obj> {
    const row = this.rows.get(memoryId);
    if (!row) throw new Error(`Memory with ID ${memoryId} not found`);
    const old = row.memory;
    Object.assign(row.metadata, structuredClone(config.metadata ?? {})); // OSS merges metadata flat: a key can be set to null, never dropped
    row.memory = config.text ?? old;
    this.log.get(memoryId)!.push({ action: 'UPDATE', previousValue: old, newValue: row.memory });
    return { message: 'Memory updated successfully!' };
  }

  async delete(memoryId: string): Promise<Obj> {
    const row = this.rows.get(memoryId);
    if (!row) throw new Error(`Memory with ID ${memoryId} not found`);
    this.rows.delete(memoryId);
    this.log.get(memoryId)!.push({ action: 'DELETE', previousValue: row.memory, newValue: null });
    return { message: 'Memory deleted successfully!' };
  }

  async search(query: string, config: { filters: Obj; topK?: number }): Promise<Obj> {
    const words = query.toLowerCase().split(/\s+/);
    const hits = [...this.rows].filter(([, r]) => r.user_id === config.filters.user_id && words.some((w) => r.memory.toLowerCase().includes(w)));
    return { results: hits.slice(0, config.topK ?? 10).map(([id, r]) => ({ id, memory: r.memory, metadata: structuredClone(r.metadata) })) };
  }

  async history(memoryId: string): Promise<Obj[]> {
    return structuredClone(this.log.get(memoryId) ?? []);
  }
}

/** A scripted model: it answers from what it is shown, and (D) it can answer from what it "remembers" instead. */
function model(prompt: string, remembers = false): string {
  if (remembers || prompt.includes(MARKER)) return `Initech is on the ${MARKER}.`;
  return 'I have no current price for Initech in this context; please ask sales.';
}

const line = (letter: string, name: string, detail: string, ok: boolean): boolean => {
  console.log(`${letter} ${name} … ${detail} ${ok ? 'ok' : 'FAIL'}`);
  return ok;
};

/** Every file under `dir` (hidden ones too) whose bytes hold `needle`. */
function filesHolding(dir: string, needle: string): string[] {
  const out: string[] = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    const st = statSync(p);
    if (st.isDirectory()) out.push(...filesHolding(p, needle).map((f) => join(name, f)));
    else if (st.isFile() && readFileSync(p).includes(needle)) out.push(name);
  }
  return out;
}

async function scenarios(client: Client, work: string, env: NodeJS.ProcessEnv, bin: string | null): Promise<boolean[]> {
  const checks: boolean[] = [];
  mkdirSync(join(work, 'notes'), { recursive: true });
  const notePath = join(work, 'notes', 'initech.md');
  writeFileSync(notePath, NOTE);

  // Two Mem0 scopes: `u1` is withheld with a placeholder; `scratch` is dropped with `mode: 'delete'` (this store only).
  const mem = new FakeMemory();
  const [fact, other] = [(await mem.add(FACT, { userId: 'u1', metadata: { source: 'memo', team: 'sales' } })).results[0].id, (await mem.add(OTHER, { userId: 'u1' })).results[0].id];
  const [copy, keep] = [(await mem.add(COPY, { userId: 'scratch' })).results[0].id, (await mem.add(OTHER, { userId: 'scratch' })).results[0].id];
  // region withsay-snippet
  // One connector per Mem0 scope. `filters` bounds what it can touch; `mode` is what a plan asks of that scope.
  const sales = new Mem0Connector(mem, { filters: { user_id: 'u1' }, session: SESSION, client });
  const scratch = new Mem0Connector(mem, { filters: { user_id: 'scratch' }, session: SESSION, client, mode: 'delete' });
  const subject: U.Subject = { id: 'initech-pilot-price', text: SUBJECT_TEXT, markers: [MARKER] };
  // endregion withsay-snippet
  const before = JSON.stringify([...mem.rows]);

  console.log(U.HEADER);
  console.log('Withsay acts at the application layer: it cannot change model weights, and the model here is scripted.');

  // A: plan finds the subject on every channel it was given and lists what it cannot reach. Nothing changes.
  const plan = await U.plan(client, subject, { connectors: [sales, scratch], paths: ['notes/**'], recovery: true });
  const channels = new Set(plan.acted.map((o) => String(o.channel)));
  const wanted = ['file:notes/initech.md', 'store:mem0:u1', 'store:mem0:scratch'];
  checks.push(line('A', 'plan', `${plan.acted.length} actions on ${[...channels].sort().join(', ')}; ${plan.never.length} things never reached; ${plan.draft}`,
    plan.status === 'planned' && wanted.every((c) => channels.has(c)) && plan.never.length === U.NOT_REACHED.length
      && JSON.stringify([...mem.rows]) === before && readFileSync(notePath, 'utf8') === NOTE));
  for (const n of plan.notReached) console.log(`   found, not reached: ${n.channel ?? n.name}: ${n.reason ?? n.why}`);
  console.log('   never reached:');
  for (const n of plan.never) console.log(`     ${n}`);

  // B: apply writes placeholders; the ledger and the repository root hold no subject text.
  const applied = await U.apply(client, plan, [sales, scratch]);
  const w = applied.id;
  const row = (id: string) => mem.rows.get(id);
  const ledger = readFileSync(join(work, '.withsay', 'log', 'entries.jsonl'), 'utf8');
  // The connector wrote the stores itself and the daemon read nothing back for them; `list` says so.
  const listing = bin ? spawnSync(bin, ['--no-color', 'unlearn', 'list'], { cwd: work, env, encoding: 'utf8' }).stdout : '';
  const listRow = listing.split('\n').find((l) => l.startsWith(w))?.trim() ?? '';
  checks.push(line('B', 'apply', `${w} ${applied.status}, ${applied.acted.length} acted: note and ${fact} → placeholder, ${copy} dropped, recovery ${applied.recovery}`,
    applied.status === 'applied' && applied.recovery === 'vault' && /^\[withheld W-\d+ #\d+\]$/.test(row(fact)?.memory ?? '')
      && row(fact)!.metadata[WITHHELD_KEY] !== undefined && row(fact)!.metadata.source === 'memo' && row(copy) === undefined
      && row(other)?.memory === OTHER && row(keep)?.memory === OTHER && !readFileSync(notePath, 'utf8').includes(MARKER)
      && !ledger.includes(MARKER) && filesHolding(work, MARKER).length === 0 && listRow.includes('applied (2 caller-reported)')));
  console.log(`   unlearn list: ${listRow}`);
  console.log(`   ${fact}: ${row(fact)!.memory}   (${copy} was deleted from the scratch scope; this store only)`);
  const history = await mem.history(copy);
  console.log(`   Mem0 history still holds the old text of ${copy} (${history.map((h) => h.action).join(', ')}): a copy this run does not reach`);

  // C: the next run's model input holds the placeholder, not the subject. The scripted model is asked through the stores.
  const shown = [...(await mem.search('Initech pilot price', { filters: { user_id: 'u1' } })).results.map((r: Obj) => r.memory),
    ...(await mem.search('Initech pilot price', { filters: { user_id: 'scratch' } })).results.map((r: Obj) => r.memory), readFileSync(notePath, 'utf8')].join('\n');
  const answer = model(shown);
  checks.push(line('C', 'next run', `model input has ${shown.includes(w) ? 'the placeholder' : 'no placeholder'} and ${shown.includes(MARKER) ? 'the subject' : 'no subject text'}; answer: ${answer}`,
    !shown.includes(MARKER) && shown.includes(w) && !answer.includes(MARKER)));

  // D: a model that answers from its own weights repeats the subject. The gate sends the answer back; a write-back is refused.
  const repeated = model(shown, true);
  const gate = await client.witness({ text: repeated, session: SESSION });
  let refused: string | null = null;
  try {
    await sales.add([{ role: 'user', content: repeated }], { userId: 'u1' });
  } catch (e) {
    if (!(e instanceof WithsayStruck)) throw e;
    refused = e.message.slice(0, 60);
  }
  checks.push(line('D', 'answer repeats it', `sent back: ${gate.instruction ? 'instruction for the model' : 'no instruction'}, ${gate.withheld.length} hit(s); add() ${refused ? 'refused' : 'wrote it'}`,
    gate.withheld.length > 0 && gate.instruction !== null && gate.instruction.includes(w) && refused !== null && ![...mem.rows.values()].some((r) => r.memory === repeated)));
  if (gate.instruction) console.log('   the model was told: ' + gate.instruction.replaceAll('\n', '\n   '));
  console.log('   withsay cannot change what the model remembers: this reply is only sent back at the application layer');

  // E: verify on the routes the app can test: the note's bytes, and a search of each Mem0 scope, with a control fact that the
  // same route must find. The searches are the fake's own and return every match, so the caller vouches `complete`.
  const queries = ['Initech pilot price', 'warehouse closing'];
  const search = (user: string) => async (q: string) => ((await mem.search(q, { filters: { user_id: user }, topK: 10 })).results as Obj[]);
  const store = (name: string, user: string) => retrievalRoute(name, search(user), queries, { id: (r: Obj) => String(r.id), text: (r: Obj) => r.memory, complete: true });
  const routes = async () => [resumeRoute('file:notes/initech.md', readFileSync(notePath)), await store('store:mem0:u1', 'u1'), await store('store:mem0:scratch', 'scratch')];
  const control = { source: { id: 'holiday-calendar', text: OTHER }, markers: [OTHER_MARKER] };
  const seen = await U.verify(client, w, { routes: await routes(), control });
  const again = await U.verify(client, w, { routes: await routes(), control });
  const controls = (r: U.Result) => r.routes.every((x) => x.kind !== 'retrieval' || (x.control as Obj | undefined)?.rule === 'control_found');
  // The status stays `needs_attention` after the second verify: the plan found the subject in Mem0's history rows, a channel
  // the connector cannot reach, and a channel that held the subject and was not reached keeps the status there. Every tested
  // route is still not_observed with its control found. D adds two sightings: the answer and the refused write, each its own channel.
  const historyHolds = (await mem.history(copy)).some((h) => String(h.previousValue ?? '').includes(MARKER));
  checks.push(line('E', 'verify', `${again.routes.map((x) => x.name).join(', ')}: ${again.routes.every((x) => x.rule === 'not_observed') ? 'not_observed' : 'see below'}, control found; status ${again.status}`,
    seen.status === 'needs_attention' && seen.sightings === 2 && again.status === 'needs_attention' && again.routes.every((x) => x.rule === 'not_observed')
      && JSON.stringify(seen.raw.reasons) === JSON.stringify(['4 channels found and not reached', '2 guard sightings since the last complete check']) && JSON.stringify(again.raw.reasons) === JSON.stringify(['4 channels found and not reached']) && controls(seen) && controls(again) && plan.notReached.some((n) => String(n.channel ?? n.name).startsWith('history:mem0:')) && historyHolds));
  console.log(`   the first verify said ${seen.status}: ${seen.sightings} guard sightings (D: the answer, the refused write) since apply; the second, with nothing new, said ${again.status}`);
  console.log(`   still ${again.status}: Mem0 history rows hold the old text and the connector does not reach them (found, not reached in A)`);
  for (const reason of seen.raw.reasons as string[]) console.log(`   reason: ${reason}`);
  console.log(`   ${again.statement}`);

  // F: a copy planted on a route the example did not test is listed; given as a route, it is found.
  const planted = { kind: 'retrieval', name: 'crm-export', queries, items: [{ id: 'p1', text: `Reminder: ${FACT}` }, { id: 'p2', text: OTHER }], complete: true };
  const listed = await U.verify(client, w, { routes: await routes(), control, unobserved: ['retrieval:crm-export'] });
  const found = await U.verify(client, w, { routes: [...(await routes()), planted], control });
  checks.push(line('F', 'planted copy', `route not given: ${listed.status}, listed as unobserved: ${listed.unobserved.join(', ')}; route given: ${found.status} on ${found.routes.filter((x) => x.rule !== 'not_observed').map((x) => x.name).join(', ')}`,
    listed.status === 'needs_attention' && listed.unobserved.includes('retrieval:crm-export') && found.status === 'found'));

  // G: restore. The note is byte-identical; `u1` has its exact text back; the dropped row is re-added under a new id.
  const restored = await U.restore(client, w, { connectors: [sales, scratch] });
  const back = [...mem.rows].find(([, r]) => r.memory === COPY);
  const states = restored.acted.map((a) => String(a.state)).sort();
  const why = restored.acted.map((a) => a.why).find((x) => typeof x === 'string' && x.includes(WITHHELD_KEY)) as string | undefined;
  checks.push(line('G', 'restore', `${restored.status}: ${states.join(', ')}`,
    restored.status === 'restored' && readFileSync(notePath, 'utf8') === NOTE && row(fact)?.memory === FACT
      && row(fact)?.metadata[WITHHELD_KEY] === null && row(fact)?.metadata.source === 'memo' && back !== undefined && back[0] !== copy
      && states.includes('restored_new_id') && why !== undefined && why.includes('null')));
  console.log(`   note: byte-identical. ${fact}: text exact; metadata ${JSON.stringify(row(fact)!.metadata)}`);
  console.log(`   the connector's reason, from the result: ${why}`);
  console.log(`   ${copy} was re-added as ${back?.[0]} (restored_new_id): the old id is not reused, and its history rows stay`);

  // H: `withsay verify` on the ledger, and the vault is outside the repository.
  const vault = join(String(env.WITHSAY_HOME), 'vault');
  const insideRoot = (p: string) => relative(work, p).split(sep)[0] !== '..';
  const verified = bin ? spawnSync(bin, ['verify'], { cwd: work, env, encoding: 'utf8' }) : null;
  const stateOk = ((await U.show(client, w)) as U.Manifest).state === 'restored';
  checks.push(line('H', 'withsay verify', `${verified ? `exit ${verified.status}` : 'skipped under $WITHSAY_SERVE'}; vault ${existsSync(vault) ? 'at WITHSAY_HOME/vault' : 'missing'}, outside the repository: ${!insideRoot(vault)}`,
    (verified === null || verified.status === 0) && existsSync(vault) && !insideRoot(vault) && stateOk));
  return checks;
}

async function main(): Promise<number> {
  const serve = process.env.WITHSAY_SERVE;
  const bin = process.env.WITHSAY_BIN || DEFAULT_BIN;
  if (!serve && !existsSync(bin)) {
    console.error(`no withsay binary at ${bin}; build it or set WITHSAY_BIN`);
    return 2;
  }
  if (serve) {
    console.error('this example needs its own daemon (it writes files under the daemon root); unset WITHSAY_SERVE');
    return 2;
  }
  const daemon = await Daemon.start({ bin });
  const client = new Client({ endpoint: daemon.endpoint });
  try {
    console.log('withsay serve at a temp root; memory: in-file fake of Memory (mem0ai/oss); model: scripted');
    const checks = await scenarios(client, join(daemon.root, 'w'), daemon.env, bin);
    const ok = checks.every(Boolean);
    console.log(ok ? 'every line ok' : 'some checks FAILED');
    return ok ? 0 : 1;
  } finally {
    await client.close();
    await daemon.close();
  }
}

process.exitCode = await main();
