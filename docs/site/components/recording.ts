// Types for `withsay-recording/1` (spec/recording/recording.schema.json) and the runtime guard used at build time.
// Plain erasable TypeScript with no imports, so scripts/check-recordings.mjs can load this same file with Node.

export type Family = 'framework' | 'memory' | 'grounding' | 'revocation' | 'cli' | 'lineage' | 'withholding';
export const FAMILIES: Family[] = ['framework', 'memory', 'grounding', 'revocation', 'cli', 'lineage', 'withholding'];

export type OutputLine = { n: number; stream: 'stdout' | 'stderr'; text: string };

export type Receipt = {
  index: number;
  receipt: string;
  kind: string;
  time: string;
  type: string | null;
  verdict: string | null;
  rule: string | null;
  reason: string | null;
  excerpt: string | null;
  session: string | null;
  harness: string | null;
  probe: string | null;
  erratum_id: string | null;
  action: string | null;
  check_line: string;
};

export type Ledger = {
  root: string;
  tampered_later: boolean;
  verify: { exit: number; entries: number; checkpoints: number };
  receipts: Receipt[];
};

export type Step = { n: number; key?: string; caption: string; lines: number[]; receipts: { ledger: number; index: number }[] };

export type LineageRef = { subject: string; status: string; statement: string; html: string; json: string };

export type Artifact = {
  key: string;
  kind: 'lineage' | 'bundle' | 'pack';
  subject: string | null;
  path: string; // relative to docs/site/public/
  sha256: string;
  bytes: number;
};

export type Recording = {
  schema: 'withsay-recording/1';
  example: string;
  family: Family;
  language: string;
  title: string;
  problem: string;
  how: string;
  command: string;
  withsay: string;
  recorded: string;
  exit: number;
  output: OutputLine[];
  ledgers: Ledger[];
  steps: Step[];
  lineage: LineageRef | null;
  artifacts?: Artifact[];
};

export type IndexEntry = {
  example: string;
  family: Family;
  language: string;
  title: string;
  problem: string;
  steps: number;
  receipts: number;
  verdicts: Record<string, number>;
};

const STEP_KEY = /^[a-z0-9][a-z0-9.-]{0,47}$/;
const ARTIFACT_KINDS = ['lineage', 'bundle', 'pack'];

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => typeof v === 'object' && v !== null && !Array.isArray(v);

function fail(path: string, want: string): never {
  throw new Error(`recording: ${path} must be ${want}`);
}
const str = (o: Obj, k: string, p: string) => (typeof o[k] === 'string' ? (o[k] as string) : fail(`${p}.${k}`, 'a string'));
const int = (o: Obj, k: string, p: string) => (Number.isInteger(o[k]) ? (o[k] as number) : fail(`${p}.${k}`, 'an integer'));
const strOrNull = (o: Obj, k: string, p: string) =>
  o[k] === null || typeof o[k] === 'string' ? (o[k] as string | null) : fail(`${p}.${k}`, 'a string or null');
const arr = (o: Obj, k: string, p: string) => (Array.isArray(o[k]) ? (o[k] as unknown[]) : fail(`${p}.${k}`, 'an array'));
const obj = (v: unknown, p: string) => (isObj(v) ? v : fail(p, 'an object'));

/** Throws a message naming the first field that is wrong; returns the value typed otherwise. */
export function parseRecording(input: unknown): Recording {
  const r = obj(input, 'root');
  if (r.schema !== 'withsay-recording/1') fail('schema', '"withsay-recording/1"');
  for (const k of ['example', 'language', 'title', 'problem', 'how', 'command', 'withsay', 'recorded']) str(r, k, '');
  if (!FAMILIES.includes(r.family as Family)) fail('family', `one of ${FAMILIES.join(', ')}`);
  int(r, 'exit', '');
  const output = arr(r, 'output', '').map((v, i) => {
    const o = obj(v, `output[${i}]`);
    int(o, 'n', `output[${i}]`);
    str(o, 'text', `output[${i}]`);
    if (o.stream !== 'stdout' && o.stream !== 'stderr') fail(`output[${i}].stream`, 'stdout or stderr');
    return o;
  });
  const ledgers = arr(r, 'ledgers', '').map((v, li) => {
    const l = obj(v, `ledgers[${li}]`);
    const p = `ledgers[${li}]`;
    str(l, 'root', p);
    if (typeof l.tampered_later !== 'boolean') fail(`${p}.tampered_later`, 'a boolean');
    const ver = obj(l.verify, `${p}.verify`);
    for (const k of ['exit', 'entries', 'checkpoints']) int(ver, k, `${p}.verify`);
    const receipts = arr(l, 'receipts', p).map((rv, ri) => {
      const x = obj(rv, `${p}.receipts[${ri}]`);
      const q = `${p}.receipts[${ri}]`;
      int(x, 'index', q);
      for (const k of ['receipt', 'kind', 'time', 'check_line']) str(x, k, q);
      for (const k of ['type', 'verdict', 'rule', 'reason', 'excerpt', 'session', 'harness', 'probe', 'erratum_id', 'action'])
        strOrNull(x, k, q);
      return x;
    });
    return { l, receipts };
  });
  const lines = new Set(output.map((o) => o.n));
  arr(r, 'steps', '').forEach((v, i) => {
    const s = obj(v, `steps[${i}]`);
    const p = `steps[${i}]`;
    int(s, 'n', p);
    str(s, 'caption', p);
    if ('key' in s && !(typeof s.key === 'string' && STEP_KEY.test(s.key))) fail(`${p}.key`, 'a string like "s7.check1"');
    for (const n of arr(s, 'lines', p)) if (!lines.has(n as number)) fail(`${p}.lines`, `output line numbers that exist (got ${n})`);
    for (const ref of arr(s, 'receipts', p)) {
      const o = obj(ref, `${p}.receipts[]`);
      const led = ledgers[int(o, 'ledger', p)];
      if (!led || !led.receipts.some((x) => x.index === int(o, 'index', p)))
        fail(`${p}.receipts`, `receipts that exist (got ledger ${o.ledger} index ${o.index})`);
    }
  });
  if (r.lineage !== null) {
    const l = obj(r.lineage, 'lineage');
    for (const k of ['subject', 'status', 'statement', 'html', 'json']) str(l, k, 'lineage');
  }
  if ('artifacts' in r)
    arr(r, 'artifacts', '').forEach((v, i) => {
      const a = obj(v, `artifacts[${i}]`);
      const p = `artifacts[${i}]`;
      for (const k of ['key', 'path', 'sha256']) str(a, k, p);
      int(a, 'bytes', p);
      strOrNull(a, 'subject', p);
      if (!ARTIFACT_KINDS.includes(a.kind as string)) fail(`${p}.kind`, `one of ${ARTIFACT_KINDS.join(', ')}`);
    });
  return input as Recording;
}

/** The explorer card for a recording: counts are derived, never typed by hand. */
export function indexEntry(r: Recording): IndexEntry {
  const verdicts: Record<string, number> = {};
  let receipts = 0;
  for (const l of r.ledgers)
    for (const x of l.receipts) {
      receipts++;
      if (x.verdict) verdicts[x.verdict] = (verdicts[x.verdict] ?? 0) + 1;
    }
  return {
    example: r.example,
    family: r.family,
    language: r.language,
    title: r.title,
    problem: r.problem,
    steps: r.steps.length,
    receipts,
    verdicts,
  };
}
