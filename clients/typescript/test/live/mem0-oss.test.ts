// The paired cases against Mem0 OSS (`mem0ai/oss`). Skipped with a stated reason unless WITHSAY_LIVE_MEM0_OSS=1 and
// OPENAI_API_KEY are set and `mem0ai` and its peer `better-sqlite3` are installed (neither is a dependency of this client). Optional:
// WITHSAY_LIVE_MEM0_OSS_CONFIG, a JSON file for `new Memory(config)`. `mem0ai/oss` writes its history database and
// default vector store under the working directory, so the module works in a temporary one. With
// WITHSAY_LIVE_DOUBLE=1 it runs on the strict fake of `Memory` and the run is a double, not a Mem0 run.
import { mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { FakeMemory } from '../mem0/fakes.js';
import { counting, isDouble, runPaired, skipReason, type Glue } from './harness.js';

const MODULE: string = 'mem0ai/oss'; // a non-literal specifier: the package is imported only when the module runs
const skip = skipReason('mem0-oss', ['WITHSAY_LIVE_MEM0_OSS', 'OPENAI_API_KEY'], ['mem0ai', 'better-sqlite3'], true);

async function open(): Promise<Glue> {
  const user = `withsay-live-${Math.random().toString(16).slice(2, 14)}`;
  let raw: any;
  if (isDouble()) raw = new FakeMemory();
  else {
    process.chdir(mkdtempSync(join(tmpdir(), 'withsay-live-')));
    const config = process.env.WITHSAY_LIVE_MEM0_OSS_CONFIG;
    const { Memory } = await import(MODULE);
    raw = new Memory(config ? JSON.parse(readFileSync(config, 'utf8')) : undefined);
  }
  const { memory, writes } = counting(raw);
  const filters = { user_id: user };
  const rows = async (): Promise<any[]> => (await raw.getAll({ filters, topK: 1000 })).results;
  return {
    memory,
    platform: false,
    dropsKeys: false,
    filters,
    async seed(text, metadata) {
      const res = await raw.add([{ role: 'user', content: text }], { userId: user, metadata, infer: false });
      const id = res.results?.[0]?.id ?? (await rows()).find((r) => r.memory === text)?.id;
      if (!id) throw new Error(`no id for the seeded memory: ${JSON.stringify(res)}`);
      return String(id);
    },
    async read(id) {
      const row = (await rows()).find((r) => r.id === id);
      if (!row) throw new Error(`memory ${id} is not in the store`);
      return { text: row.memory, metadata: row.metadata ?? {} };
    },
    writes,
    async finish() {
      if (isDouble()) return;
      for (const r of await rows()) await raw.delete(r.id);
    },
  };
}

runPaired('mem0-oss', skip, open);
