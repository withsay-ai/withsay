import type { Receipt } from './recording';
import { Stamp } from './stamp';

/** Receipt headline: the verdict stamp for a verdict receipt, otherwise the kind and action in plain words. */
export function ReceiptHead({ r }: { r: Pick<Receipt, 'kind' | 'verdict' | 'action'> }) {
  if (r.verdict) return <Stamp>{r.verdict}</Stamp>;
  return <span className="wx-tag">{[r.kind, r.action].filter(Boolean).join(' ')}</span>;
}

const rows: [keyof Receipt, string][] = [
  ['type', 'claim type'],
  ['rule', 'rule'],
  ['reason', 'reason'],
  ['probe', 'probe'],
  ['erratum_id', 'erratum'],
  ['session', 'session'],
  ['harness', 'harness'],
  ['time', 'time'],
];

/** One signed receipt exactly as recorded: nothing here is authored, every value is a field of the recording. */
export function ReceiptCard({ r, ledger, id }: { r: Receipt; ledger: number; id: string }) {
  return (
    <article className="wx-receipt" id={id} aria-label={`Receipt ${r.index}`}>
      <header>
        <span className="wx-idx">
          #{r.index}
          {ledger > 0 && <span className="wx-sub"> ledger {ledger + 1}</span>}
        </span>
        <ReceiptHead r={r} />
      </header>
      {r.excerpt && (
        <blockquote className="wx-quote">
          <span className="wx-label">claim text</span>
          {r.verdict === 'CONTRADICTED' ? <s className="struck">{r.excerpt}</s> : r.excerpt}
        </blockquote>
      )}
      <dl>
        {rows.map(([k, label]) =>
          r[k] != null ? (
            <div key={k}>
              <dt>{label}</dt>
              <dd>{String(r[k])}</dd>
            </div>
          ) : null,
        )}
        <div>
          <dt>receipt</dt>
          <dd className="wx-hash">{r.receipt}</dd>
        </div>
      </dl>
      <p className="wx-label">as withsay watch prints it</p>
      <pre className="wx-check">{r.check_line}</pre>
    </article>
  );
}
