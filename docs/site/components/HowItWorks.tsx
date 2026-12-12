import { useId } from 'react';
import type { Family, Recording } from './recording';

// One static SVG per example family, drawn by one small layout function. Boxes sit in two lanes (left: the caller's
// side, right: withsay) and rows; edges are routed from those cells. Labels come from the recording where it has them.

type Box = { id: string; lane: 0 | 1; row: number; lines: string[]; tone?: 'strike' };
type Edge = { from: string; to: string; label?: string; loop?: boolean };
type Spec = { title: string; desc: string; lanes: [string, string]; boxes: Box[]; edges: Edge[]; steps: string[] };

const W = 360;
const BW = 148;
const LX = [14, 198];
const TOP = 30;
const GAP = 36;
const LINE = 14;

function clip(s: string, n: number) {
  return s.length > n ? `${s.slice(0, n - 1)}…` : s;
}

function counts(r: Recording): string[] {
  const v: Record<string, number> = {};
  for (const l of r.ledgers) for (const x of l.receipts) if (x.verdict) v[x.verdict] = (v[x.verdict] ?? 0) + 1;
  const s = Object.entries(v).map(([k, n]) => `${n} ${k}`);
  return s.length ? s : ['no verdict recorded'];
}

function firstExcerpt(r: Recording) {
  for (const l of r.ledgers) for (const x of l.receipts) if (x.excerpt) return clip(x.excerpt, 22);
  return 'a claim';
}

function specFor(f: Family, r: Recording): Spec {
  const said = ['says:', `"${firstExcerpt(r)}"`];
  switch (f) {
    case 'framework':
      return {
        title: 'How a framework adapter checks an agent',
        desc: 'The agent makes a claim; the adapter hands it to withsay, which compares it with the run\'s own tool calls, signs a verdict, and sends a contradicted answer back with the erratum.',
        lanes: ['your agent', 'withsay'],
        boxes: [
          { id: 'a', lane: 0, row: 0, lines: ['Agent run', ...said] },
          { id: 'b', lane: 1, row: 0, lines: ['Adapter', 'hands the claim over'] },
          { id: 'c', lane: 1, row: 1, lines: ['Check', "claim vs this run's", 'tool calls'] },
          { id: 'd', lane: 1, row: 2, lines: ['Signed receipt', ...counts(r)] },
          { id: 'e', lane: 0, row: 2, lines: ['Answer', 'released, or sent back', 'with the erratum'], tone: 'strike' },
          { id: 'f', lane: 1, row: 3, lines: ['Ledger', 'chained, verify-able'] },
        ],
        edges: [
          { from: 'a', to: 'b' },
          { from: 'b', to: 'c' },
          { from: 'c', to: 'd' },
          { from: 'd', to: 'e' },
          { from: 'd', to: 'f' },
          { from: 'e', to: 'a', loop: true, label: 'fix it' },
        ],
        steps: [
          'The agent finishes and its answer contains a claim.',
          'The adapter (a hook, middleware or guardrail of that framework) passes the claim to withsay.',
          "withsay compares the claim with the tool calls this run actually made. At this tier, VERIFIED means consistent with the run's own calls, not an observation of the world.",
          'The verdict is signed into a receipt.',
          'A CONTRADICTED claim creates an erratum; the answer is sent back with that text, or released, depending on what the framework lets the adapter do.',
          'Each receipt is appended to the ledger, which withsay verify can re-check.',
        ],
      };
    case 'memory':
      return {
        title: 'How a memory connector strikes a false claim',
        desc: 'A contradicted claim has an erratum. The connector finds items that repeat it in the store, marks them in place, refuses a write-back of the same text, and can undo the mark.',
        lanes: ['your store', 'withsay'],
        boxes: [
          { id: 'a', lane: 0, row: 0, lines: ['Agent run', ...said] },
          { id: 'b', lane: 1, row: 0, lines: ['Check', 'verdict and erratum'] },
          { id: 'c', lane: 0, row: 1, lines: ['Memory store', 'the false text', 'was saved as an item'] },
          { id: 'd', lane: 1, row: 1, lines: ['Connector', 'searches the store'] },
          { id: 'e', lane: 0, row: 2, lines: ['Item struck', 'text kept, marked', 'in its metadata'], tone: 'strike' },
          { id: 'f', lane: 1, row: 2, lines: ['Write-back', 'refused; undo', 'restores the item'] },
        ],
        edges: [
          { from: 'a', to: 'b' },
          { from: 'b', to: 'd', label: 'erratum' },
          { from: 'c', to: 'd' },
          { from: 'd', to: 'e', label: 'strike' },
          { from: 'd', to: 'f' },
        ],
        steps: [
          'The agent states something false; a check records CONTRADICTED and creates an erratum.',
          'The false text was also saved to a memory store (Mem0, Graphiti, LangGraph Store or pgvector).',
          'The connector searches the store for items that repeat the claim.',
          'It strikes each item in place: the text stays readable and the store keeps the mark in its own metadata.',
          'A later write-back of the same text is refused, and an undo restores the item.',
          'The ledger does not see what happens inside the store. That is why the page for the lineage of a claim draws it as not recorded.',
        ],
      };
    case 'grounding':
      return {
        title: 'How source grounding checks a summary',
        desc: 'The caller supplies the source text; withsay checks each stated number or quote against it and signs the result with the hash of the source.',
        lanes: ['your app', 'withsay'],
        boxes: [
          { id: 'a', lane: 0, row: 0, lines: ['Source text', 'supplied by the app'] },
          { id: 'b', lane: 0, row: 1, lines: ['Summary', ...said] },
          { id: 'c', lane: 1, row: 1, lines: ['Find in source', 'each number or quote'] },
          { id: 'd', lane: 1, row: 2, lines: ['Verdict', 'found, conflicting,', 'or not about it'] },
          { id: 'e', lane: 1, row: 3, lines: ['Signed receipt', ...counts(r)] },
        ],
        edges: [
          { from: 'a', to: 'c', label: 'text + hash' },
          { from: 'b', to: 'c' },
          { from: 'c', to: 'd' },
          { from: 'd', to: 'e' },
        ],
        steps: [
          'The app passes the source text it gave the model.',
          'The model writes a summary with numbers or quotes.',
          'withsay checks each of them against the supplied text. It does not judge whether the source itself is right.',
          'A value the source states is VERIFIED. A source that states another value, and nowhere the claimed one, is CONTRADICTED. A source that is silent, ambiguous or hedged is UNVERIFIABLE.',
          'The receipt carries the source hash, so the claim stays tied to the exact text it was checked against.',
        ],
      };
    case 'revocation':
      return {
        title: 'How a revocation check looks for a withdrawn source',
        desc: 'The caller declares a source withdrawn, passes what its routes returned, and withsay scans for literal copies. A copy found is CONTRADICTED; nothing found is UNVERIFIABLE and lists the routes not tested.',
        lanes: ['your app', 'withsay'],
        boxes: [
          { id: 'a', lane: 0, row: 0, lines: ['Withdrawal', 'declared by the caller,', 'for one tenant'] },
          { id: 'b', lane: 0, row: 1, lines: ['Routes', 'what retrieval and', 'saved state returned'] },
          { id: 'c', lane: 1, row: 1, lines: ['Scan', 'literal copies and', 'tagged versions'] },
          { id: 'd', lane: 1, row: 2, lines: ['Found on a', 'tested route', 'CONTRADICTED'], tone: 'strike' },
          { id: 'e', lane: 0, row: 2, lines: ['Not observed', 'UNVERIFIABLE; routes', 'not tested listed'] },
          { id: 'f', lane: 1, row: 3, lines: ['Signed receipt', ...counts(r)] },
        ],
        edges: [
          { from: 'a', to: 'c', label: 'declared' },
          { from: 'b', to: 'c' },
          { from: 'c', to: 'd' },
          { from: 'c', to: 'e' },
          { from: 'd', to: 'f' },
        ],
        steps: [
          'The caller declares a source withdrawn for one tenant. withsay does not decide that; it records what was declared.',
          'The caller passes what each tested route returned: the retrieval results, a saved checkpoint.',
          'withsay scans that text for literal copies and for the withdrawn version tag.',
          'A copy found on a route is CONTRADICTED. Nothing found is UNVERIFIABLE: it does not show the source is gone.',
          'A control (a source that is still allowed) shows the route can find what it should.',
          'The receipt lists the routes that were not tested, and holds no source text.',
        ],
      };
    case 'cli':
      return {
        title: 'How the command line flow works',
        desc: 'A shell command checks a claim against the repository state, records the verdict, and the Stop hook sends the agent back with the erratum. verify re-checks the whole ledger.',
        lanes: ['your shell', 'withsay'],
        boxes: [
          { id: 'a', lane: 0, row: 0, lines: ['withsay check', ...said] },
          { id: 'b', lane: 1, row: 0, lines: ['Probe', 'read-only, e.g. the', 'git remote'] },
          { id: 'c', lane: 1, row: 1, lines: ['Verdict', ...counts(r)] },
          { id: 'd', lane: 0, row: 1, lines: ['Stop hook', 'sends the agent back', 'with the erratum'], tone: 'strike' },
          { id: 'e', lane: 1, row: 2, lines: ['Ledger', 'receipts, chained'] },
          { id: 'f', lane: 0, row: 2, lines: ['withsay verify', 'fails if one byte', 'changed'] },
        ],
        edges: [
          { from: 'a', to: 'b' },
          { from: 'b', to: 'c' },
          { from: 'c', to: 'd' },
          { from: 'c', to: 'e' },
          { from: 'e', to: 'f' },
        ],
        steps: [
          'withsay check takes the sentence and looks at state the agent did not write.',
          'A read-only probe reads that state (the remote, the working tree).',
          'The verdict is a pure function of what was observed, and the exit code says which one it was.',
          'A CONTRADICTED claim becomes an active erratum, and the Stop hook sends the agent back with its text.',
          'The receipt is appended to the ledger.',
          'withsay verify re-checks the chain; a changed byte makes it fail.',
        ],
      };
    case 'lineage':
      return {
        title: 'How a lineage is drawn from a ledger',
        desc: 'withsay lineage reads one ledger and draws what it recorded about one subject, joins only on named keys, and draws every gap as a gap.',
        lanes: ['the ledger', 'lineage'],
        boxes: [
          { id: 'a', lane: 0, row: 0, lines: ['Ledger', 'signed receipts,', 'read only'] },
          { id: 'c', lane: 0, row: 1, lines: ['Local index', 'unsigned, marked', 'as unsigned'] },
          { id: 'b', lane: 1, row: 1, lines: ['Graph', 'nodes and edges,', 'each join named'] },
          { id: 'd', lane: 1, row: 2, lines: ['Gaps', 'what is not recorded', 'drawn as gaps'], tone: 'strike' },
          { id: 'e', lane: 1, row: 3, lines: ['One file', 'HTML, SVG or JSON'] },
        ],
        edges: [
          { from: 'a', to: 'b' },
          { from: 'c', to: 'b' },
          { from: 'b', to: 'd' },
          { from: 'd', to: 'e' },
        ],
        steps: [
          'The command reads the signed ledger and, unless told not to, the local index. It changes nothing.',
          'It builds a graph. An edge exists only when two receipts share a named key; nothing is joined by guess.',
          'What the ledger does not record (a hook sending an answer back, an erratum shown to a later session) is drawn as a gap, never as an event.',
          'The result is one offline file. The page says what one ledger recorded; an empty space is not evidence of absence.',
        ],
      };
    case 'withholding':
      return {
        title: 'How a subject is withheld',
        desc: "The caller names a subject; the daemon plans, then puts a placeholder where the caller's files and stores held it and keeps the originals in a local vault. A guard sends back answers that repeat it, verify tests only the routes it is given, and restore puts the originals back. It acts at the application layer and cannot change model weights.",
        lanes: ['caller, store, file', 'daemon and vault'],
        boxes: [
          { id: 'a', lane: 0, row: 0, lines: ['Caller', 'names the subject and', 'the channels to look at'] },
          { id: 'b', lane: 1, row: 0, lines: ['Plan', 'daemon finds copies;', 'changes nothing'] },
          { id: 'c', lane: 0, row: 1, lines: ['Store or file', 'a placeholder takes', "the subject's place"] },
          { id: 'd', lane: 1, row: 1, lines: ['Apply', 'daemon signs a receipt', 'for each action'] },
          { id: 'e', lane: 0, row: 2, lines: ['Guard', 'an answer that repeats', 'it is sent back'], tone: 'strike' },
          { id: 'f', lane: 1, row: 2, lines: ['Vault', 'the originals, outside', 'the repository'] },
          { id: 'g', lane: 0, row: 3, lines: ['Verify', 'tested routes only;', 'never proof'] },
          { id: 'h', lane: 1, row: 3, lines: ['Restore', 'originals put back', 'byte for byte'] },
        ],
        edges: [
          { from: 'a', to: 'b' },
          { from: 'b', to: 'd', label: 'draft' },
          { from: 'd', to: 'c' },
          { from: 'd', to: 'f' },
          { from: 'c', to: 'e' },
          { from: 'e', to: 'g' },
          { from: 'g', to: 'h' },
          { from: 'f', to: 'h' },
        ],
        steps: [
          'The caller names one subject and the channels to look at. plan finds copies on them and writes a draft. It changes nothing.',
          'apply puts a placeholder where the subject was in each channel it can reach, saves each original in a vault outside the repository, and signs a receipt per action. No receipt holds the subject text.',
          'From then on the guard sends back an answer that repeats the subject. It matches by salted hashes and does not open the vault.',
          'verify looks only at the routes the caller passes. Not found there is UNVERIFIABLE, listed with the routes not tested; it is never proof that the subject is absent elsewhere.',
          'restore writes each original back from the vault, byte for byte. With --no-recovery no copy is kept, so there is nothing to restore.',
          'Every result lists what was acted on, what was looked at and what was never reached. Model weights, a live context window and any route the caller did not pass belong to the last list.',
        ],
      };
  }
}

function layout(boxes: Box[]) {
  const rows = Math.max(...boxes.map((b) => b.row)) + 1;
  const height: number[] = [];
  for (let r = 0; r < rows; r++) height[r] = Math.max(...boxes.filter((b) => b.row === r).map((b) => 16 + b.lines.length * LINE));
  const y: number[] = [];
  let acc = TOP;
  for (let r = 0; r < rows; r++) {
    y[r] = acc;
    acc += height[r] + GAP;
  }
  const at = new Map(boxes.map((b) => [b.id, { x: LX[b.lane], y: y[b.row], h: height[b.row], lane: b.lane, row: b.row }]));
  return { at, total: acc - GAP + 10 };
}

export function HowItWorks({ rec }: { rec: Recording }) {
  const spec = specFor(rec.family, rec);
  const { at, total } = layout(spec.boxes);
  const uid = useId().replace(/:/g, '');
  const mk = `arrow-${uid}`;
  const titleId = `t-${uid}`;
  return (
    <figure className="wx-how not-prose">
      <svg viewBox={`0 0 ${W} ${total}`} role="img" aria-labelledby={`${titleId} d-${uid}`} className="wx-d">
        <title id={titleId}>{spec.title}</title>
        <desc id={`d-${uid}`}>{spec.desc}</desc>
        <defs>
          <marker id={mk} viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse">
            <path d="M0 0 10 5 0 10z" className="ah" />
          </marker>
        </defs>
        {spec.lanes.map((l, i) => (
          <text key={l} x={LX[i]} y={16} className="lane">
            {l.toUpperCase()}
          </text>
        ))}
        {spec.edges.map((e, i) => {
          const a = at.get(e.from)!;
          const b = at.get(e.to)!;
          let d: string;
          let lx: number;
          let ly: number;
          if (e.loop) {
            const ya = a.y + a.h / 2;
            const yb = b.y + b.h / 2;
            d = `M${a.x} ${ya}H6V${yb}H${b.x}`;
            lx = 8;
            ly = (ya + yb) / 2;
          } else if (a.lane === b.lane) {
            d = `M${a.x + BW / 2} ${a.y + a.h}V${b.y}`;
            lx = a.x + BW / 2 + 6;
            ly = (a.y + a.h + b.y) / 2 + 3;
          } else if (a.row === b.row) {
            const l2r = a.lane < b.lane;
            const xa = l2r ? a.x + BW : a.x;
            const xb = l2r ? b.x : b.x + BW;
            const yy = a.y + a.h / 2;
            d = `M${xa} ${yy}H${xb}`;
            lx = (xa + xb) / 2;
            ly = yy - 4;
          } else {
            const ym = a.y + a.h + GAP / 2;
            d = `M${a.x + BW / 2} ${a.y + a.h}V${ym}H${b.x + BW / 2}V${b.y}`;
            lx = (a.x + b.x + BW) / 2;
            ly = ym - 4;
          }
          return (
            <g key={i}>
              <path d={d} className="edge" markerEnd={`url(#${mk})`} />
              {e.label && (
                <text x={lx} y={ly} className="elabel" textAnchor={e.loop || a.lane === b.lane ? 'start' : 'middle'}>
                  {e.label}
                </text>
              )}
            </g>
          );
        })}
        {spec.boxes.map((b) => {
          const p = at.get(b.id)!;
          return (
            <g key={b.id} className={`box lane${b.lane}${b.tone ? ` ${b.tone}` : ''}`}>
              <rect x={p.x} y={p.y} width={BW} height={p.h} />
              {b.lines.map((t, i) => (
                <text key={i} x={p.x + 8} y={p.y + 17 + i * LINE} className={i === 0 ? 'bt' : 'bs'}>
                  {clip(t, 24)}
                </text>
              ))}
            </g>
          );
        })}
      </svg>
      <figcaption>
        <p className="wx-label">the same diagram, in words</p>
        <ol>
          {spec.steps.map((s) => (
            <li key={s}>{s}</li>
          ))}
        </ol>
      </figcaption>
    </figure>
  );
}
