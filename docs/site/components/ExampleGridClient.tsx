'use client';

import Link from 'next/link';
import { useEffect, useState } from 'react';
import type { IndexEntry } from './recording';
import { Stamp } from './stamp';

type Card = IndexEntry & { command: string };
type Filters = { family: string; language: string; verdict: string; q: string };
const none: Filters = { family: '', language: '', verdict: '', q: '' };
const KEYS = Object.keys(none) as (keyof Filters)[];

function read(): Filters {
  const p = new URLSearchParams(window.location.search);
  return { family: p.get('family') ?? '', language: p.get('language') ?? '', verdict: p.get('verdict') ?? '', q: p.get('q') ?? '' };
}

function Chips({ label, name, options, value, set }: { label: string; name: keyof Filters; options: string[]; value: string; set: (k: keyof Filters, v: string) => void }) {
  return (
    <div className="wx-chips" role="group" aria-label={label}>
      <span className="wx-label">{label}</span>
      {options.map((o) => (
        <button key={o} type="button" aria-pressed={value === o} onClick={() => set(name, value === o ? '' : o)}>
          {o}
        </button>
      ))}
    </div>
  );
}

export function ExampleGridClient({ cards, fixture }: { cards: Card[]; fixture: boolean }) {
  const [f, setF] = useState<Filters>(none);
  const [ready, setReady] = useState(false);

  useEffect(() => {
    setF(read());
    setReady(true);
  }, []);

  const set = (k: keyof Filters, v: string) => {
    const next = { ...f, [k]: v };
    setF(next);
    const p = new URLSearchParams();
    for (const key of KEYS) if (next[key]) p.set(key, next[key]);
    const qs = p.toString();
    try {
      window.history.replaceState(null, '', `${window.location.pathname}${qs ? `?${qs}` : ''}${window.location.hash}`);
    } catch {
      // a sandboxed frame may refuse; the filter still works
    }
  };

  const uniq = (get: (c: Card) => string[]) => [...new Set(cards.flatMap(get))].sort();
  const needle = f.q.trim().toLowerCase();
  const shown = cards.filter(
    (c) =>
      (!f.family || c.family === f.family) &&
      (!f.language || c.language === f.language) &&
      (!f.verdict || (c.verdicts[f.verdict] ?? 0) > 0) &&
      (!needle || `${c.example} ${c.title} ${c.problem}`.toLowerCase().includes(needle)),
  );

  return (
    <div className="wx-grid-wrap not-prose">
      {fixture && (
        <p className="wx-note" role="note">
          These cards come from the two hand-written sample recordings in <code>spec/recording/fixtures/</code>. The committed recordings of
          real runs replace them.
        </p>
      )}
      <div className="wx-filters" hidden={!ready}>
        <Chips label="family" name="family" options={uniq((c) => [c.family])} value={f.family} set={set} />
        <Chips label="language" name="language" options={uniq((c) => [c.language])} value={f.language} set={set} />
        <Chips label="has verdict" name="verdict" options={uniq((c) => Object.keys(c.verdicts))} value={f.verdict} set={set} />
        <label className="wx-search">
          <span className="wx-label">search</span>
          <input type="search" value={f.q} onChange={(e) => set('q', e.target.value)} placeholder="name or problem" />
        </label>
        <p role="status" aria-live="polite" className="wx-count">
          {shown.length} of {cards.length} examples
        </p>
      </div>
      <ul className="wx-cards">
        {cards.map((c) => (
          <li key={c.example} hidden={ready && !shown.includes(c)}>
            <article>
              <p className="wx-label">
                {c.family} · {c.language}
              </p>
              <h3>
                <Link href={`/examples/${c.example}`}>{c.title}</Link>
              </h3>
              <p className="wx-problem">{c.problem}</p>
              {c.command && <pre className="wx-cmd">{c.command}</pre>}
              <p className="wx-verdicts">
                {Object.entries(c.verdicts).map(([v, n]) => (
                  <span key={v}>
                    <Stamp>{v}</Stamp> <b>{n}</b>
                  </span>
                ))}
                {Object.keys(c.verdicts).length === 0 && <span className="wx-sub">no verdict receipts</span>}
              </p>
              <p className="wx-sub">
                {c.steps} steps · {c.receipts} receipts
              </p>
            </article>
          </li>
        ))}
      </ul>
    </div>
  );
}
