'use client';

import { useEffect, useRef, useState } from 'react';
import type { OutputLine, Receipt, Step } from './recording';
import { ReceiptHead } from './ReceiptCard';

export type StepReceipt = Pick<Receipt, 'index' | 'kind' | 'verdict' | 'action' | 'rule' | 'reason' | 'erratum_id' | 'check_line'> & {
  ledger: number;
};

const PLAY_MS = 2200;

function range(lines: number[]) {
  if (!lines.length) return 'no output line';
  const a = lines[0];
  const b = lines[lines.length - 1];
  return a === b ? `line ${a}` : `lines ${a}-${b}`;
}

/**
 * Steps on the left, the recorded output and the step's receipts on the right. Everything is in the HTML without
 * script (the full receipts are also on the page below); the script only moves the highlight, never adds content.
 */
export function Replay({ output, steps, receipts }: { output: OutputLine[]; steps: Step[]; receipts: StepReceipt[] }) {
  const [at, setAt] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [ready, setReady] = useState(false);
  const term = useRef<HTMLPreElement>(null);
  const reduce = useRef(false);
  const last = steps.length - 1;
  const step = steps[at];
  const hl = new Set(step?.lines ?? []);

  useEffect(() => {
    setReady(true);
    reduce.current = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  }, []);

  useEffect(() => {
    if (!playing) return;
    if (at >= last) {
      setPlaying(false);
      return;
    }
    const t = setTimeout(() => setAt((a) => Math.min(a + 1, last)), PLAY_MS);
    return () => clearTimeout(t);
  }, [playing, at, last]);

  // keep the first highlighted line in view inside the terminal only (the page itself never scrolls)
  useEffect(() => {
    const box = term.current;
    const first = box?.querySelector<HTMLElement>('mark');
    if (!box || !first) return;
    const top = first.offsetTop;
    const bottom = top + first.offsetHeight;
    if (top >= box.scrollTop && bottom <= box.scrollTop + box.clientHeight) return; // already in view
    box.scrollTo({ top: Math.max(0, top - box.clientHeight / 3), behavior: reduce.current ? 'auto' : 'smooth' });
  }, [at]);

  const go = (n: number) => setAt(Math.max(0, Math.min(last, n)));
  const mine = receipts.filter((r) => step?.receipts.some((x) => x.ledger === r.ledger && x.index === r.index));

  return (
    <section
      className="wx-replay not-prose"
      aria-label="Replay of the recorded run"
      onKeyDown={(e) => {
        if (e.altKey || e.ctrlKey || e.metaKey) return;
        if (e.key === 'ArrowRight') go(at + 1);
        else if (e.key === 'ArrowLeft') go(at - 1);
        else return;
        e.preventDefault();
      }}
    >
      <div className="wx-bar" hidden={!ready}>
        <button type="button" onClick={() => go(at - 1)} disabled={at === 0}>
          Prev
        </button>
        <button type="button" onClick={() => go(at + 1)} disabled={at === last}>
          Next
        </button>
        <button
          type="button"
          aria-pressed={playing}
          onClick={() => {
            if (!playing && at === last) setAt(0);
            setPlaying(!playing);
          }}
        >
          {playing ? 'Pause' : 'Play'}
        </button>
        <span className="wx-count">
          step {at + 1} of {steps.length}
        </span>
        <span className="wx-hint">Left and right arrow keys step too.</span>
      </div>
      <p className="sr-only" role="status" aria-live="polite">
        {ready && step ? `${playing ? 'Playing. ' : ''}Step ${at + 1} of ${steps.length}: ${step.caption}` : ''}
      </p>
      <div className="wx-grid">
        <ol className="wx-steps">
          {steps.map((s, i) => (
            <li key={s.n}>
              <button type="button" aria-current={i === at ? 'step' : undefined} onClick={() => go(i)}>
                <span className="wx-n">{s.n}</span>
                <span className="wx-cap">{s.caption}</span>
                <span className="wx-meta">
                  {range(s.lines)}
                  {s.receipts.length > 0 && ` · receipt ${s.receipts.map((x) => `#${x.index}`).join(', ')}`}
                </span>
              </button>
            </li>
          ))}
        </ol>
        <div className="wx-right">
          <p className="wx-label">recorded output</p>
          <pre className="wx-term" role="log" aria-live="off" aria-label="Recorded output of the example" tabIndex={0} ref={term}>
            {output.map((l) => (
              <span key={l.n} className={`wx-line${l.stream === 'stderr' ? ' err' : ''}`}>
                <span className="ln" aria-hidden="true">
                  {l.n}
                </span>
                {hl.has(l.n) ? (
                  <mark>
                    <span className="sr-only">in this step: </span>
                    {l.text}
                  </mark>
                ) : (
                  <span>{l.text}</span>
                )}
              </span>
            ))}
          </pre>
          <p className="wx-label">receipts of this step</p>
          {mine.length === 0 ? (
            <p className="wx-none">No receipt belongs to this step. The output lines are the record.</p>
          ) : (
            <ul className="wx-mini">
              {mine.map((r) => (
                <li key={`${r.ledger}:${r.index}`}>
                  <ReceiptHead r={r} />
                  <span className="wx-idx">#{r.index}</span>
                  {r.rule && <code>{r.rule}</code>}
                  {r.erratum_id && <code>{r.erratum_id}</code>}
                  <span className="wx-reason">{r.reason ?? r.check_line}</span>
                  <a href={`#receipt-${r.ledger}-${r.index}`}>full receipt</a>
                </li>
              ))}
            </ul>
          )}
        </div>
      </div>
    </section>
  );
}
