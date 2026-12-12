// The paired cases against the hosted Mem0 platform (`MemoryClient` from `mem0ai`). It spends the owner's account quota
// and sends the planted text to that account, so it needs two variables this repository never sets:
// WITHSAY_LIVE_MEM0_PLATFORM=1 and MEM0_API_KEY. Skipped with a stated reason otherwise, and when `mem0ai` is not
// installed (it is not a dependency of this client). The platform may apply a write after it replies, so the glue
// waits up to 30 s for what it planted. This repository's doubles cannot carry its glue, so WITHSAY_LIVE_DOUBLE=1 skips it.
import { counting, runPaired, settle, skipReason, type Glue } from './harness.js';

const MODULE: string = 'mem0ai'; // a non-literal specifier: the package is imported only when the module runs
const skip = skipReason('mem0-platform', ['WITHSAY_LIVE_MEM0_PLATFORM', 'MEM0_API_KEY'], ['mem0ai'], false);

async function open(): Promise<Glue> {
  const user = `withsay-live-${Math.random().toString(16).slice(2, 14)}`;
  const mod = await import(MODULE);
  const Client = mod.default ?? mod.MemoryClient;
  const raw: any = new Client({ apiKey: process.env.MEM0_API_KEY });
  const { memory, writes } = counting(raw);
  const filters = { user_id: user };
  const rows = async (): Promise<any[]> => {
    const out: any[] = [];
    for (let page = 1; ; page++) {
      const res = await raw.getAll({ filters, page, pageSize: 100 });
      out.push(...(res.results ?? []));
      if (!res.results?.length || !res.next) return out;
    }
  };
  return {
    memory,
    platform: true,
    dropsKeys: true,
    filters,
    async seed(text, metadata) {
      await raw.add([{ role: 'user', content: text }], { userId: user, metadata, infer: false });
      await settle(async () => (await rows()).some((r) => r.memory === text), 'the seeded memory');
      return String((await rows()).find((r) => r.memory === text).id);
    },
    async read(id) {
      const row = (await rows()).find((r) => r.id === id);
      if (!row) throw new Error(`memory ${id} is not in the store`);
      return { text: row.memory, metadata: row.metadata ?? {} };
    },
    writes,
    async finish() {
      for (const r of await rows()) await raw.delete(r.id);
    },
  };
}

runPaired('mem0-platform', skip, open);
