'use client';

import { type ReactNode, useEffect, useId, useState } from 'react';

type Item = { label: string; body: ReactNode };

/**
 * Step-through for a short sequence. Every panel is in the HTML and visible without script; once the script runs, only
 * the current panel shows and the buttons move between them. `pipeline` draws the labels as a chain of boxes.
 */
export function Stepper({ items, label, pipeline }: { items: Item[]; label: string; pipeline?: boolean }) {
  const [at, setAt] = useState(0);
  const [ready, setReady] = useState(false);
  const id = useId();
  useEffect(() => setReady(true), []);
  const last = items.length - 1;
  const go = (n: number) => setAt(Math.max(0, Math.min(last, n)));

  return (
    <div
      className={`wx-stepper${pipeline ? ' pipeline' : ''}`}
      role="group"
      aria-label={label}
      onKeyDown={(e) => {
        if (e.altKey || e.ctrlKey || e.metaKey) return;
        if (e.key === 'ArrowRight') go(at + 1);
        else if (e.key === 'ArrowLeft') go(at - 1);
        else return;
        e.preventDefault();
      }}
    >
      <ol className="wx-tabs" hidden={!ready}>
        {items.map((it, i) => (
          <li key={it.label}>
            <button type="button" aria-pressed={i === at} aria-controls={`${id}-${i}`} onClick={() => go(i)}>
              <span className="wx-n">{i + 1}</span>
              {it.label}
            </button>
          </li>
        ))}
      </ol>
      {items.map((it, i) => (
        <section key={it.label} id={`${id}-${i}`} className="wx-panel" hidden={ready && i !== at} aria-label={`${i + 1}. ${it.label}`}>
          <h4>
            <span className="wx-n">{i + 1}</span> {it.label}
          </h4>
          {it.body}
        </section>
      ))}
      <div className="wx-bar" hidden={!ready}>
        <button type="button" onClick={() => go(at - 1)} disabled={at === 0}>
          Back
        </button>
        <button type="button" onClick={() => go(at + 1)} disabled={at === last}>
          Next
        </button>
        <span className="wx-count">
          step {at + 1} of {items.length}
        </span>
        <span className="wx-hint">Left and right arrow keys step too.</span>
      </div>
    </div>
  );
}
