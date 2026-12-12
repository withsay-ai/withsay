import fs from 'node:fs';
import path from 'node:path';
import type { ReactNode } from 'react';
import Link from 'next/link';
import { allRecordings, pick, source } from '@/lib/recordings';
import type { Receipt, Recording } from './recording';
import { ReceiptHead } from './ReceiptCard';
import { Stamp, Struck } from './stamp';
import { HowItWorks } from './HowItWorks';
import { Stepper } from './Stepper';

// The tour is authored explanation (labelled so) wrapped around slices of real recordings (labelled with where they
// came from). It picks receipts by property, never by a hand-copied value, and says so when a recording lacks one.

type Hit = { rec: Recording; ledger: number; r: Receipt };

function find(rec: Recording | undefined, test: (r: Receipt) => boolean, after?: Hit): Hit | undefined {
  if (!rec) return undefined;
  for (const [ledger, l] of rec.ledgers.entries())
    for (const r of l.receipts) {
      if (after && (after.ledger !== ledger || r.index <= after.r.index)) continue;
      if (test(r)) return { rec, ledger, r };
    }
  return undefined;
}

function Expl({ children }: { children: ReactNode }) {
  return (
    <div className="wx-expl">
      <p className="wx-label">explanation</p>
      {children}
    </div>
  );
}

function Rec({ from, children }: { from: string; children: ReactNode }) {
  return (
    <div className="wx-rec">
      <p className="wx-label">recorded · {from}</p>
      {children}
    </div>
  );
}

function stepOf(h: Hit) {
  return h.rec.steps.find((s) => s.receipts.some((x) => x.ledger === h.ledger && x.index === h.r.index));
}

const origin = (h: Hit) => `${h.rec.example}${stepOf(h) ? `, step ${stepOf(h)!.n}` : ''}`;

function Fields({ rows }: { rows: [string, string | null | undefined][] }) {
  return (
    <dl className="wx-fields">
      {rows.map(([k, v]) =>
        v ? (
          <div key={k}>
            <dt>{k}</dt>
            <dd>{v}</dd>
          </div>
        ) : null,
      )}
    </dl>
  );
}

/** Inline `code` and **bold** of the limitations page, as React nodes (no HTML parsing). */
function inline(s: string): ReactNode[] {
  const plain = s.replace(/\[([^\]]+)\]\([^)]*\)/g, '$1');
  return plain.split(/(`[^`]+`|\*\*[^*]+\*\*)/).map((t, i) =>
    t.startsWith('`') ? <code key={i}>{t.slice(1, -1)}</code> : t.startsWith('**') ? <b key={i}>{t.slice(2, -2)}</b> : t,
  );
}

/** The limits are read from content/docs/limitations.mdx at build time, so the tour cannot drift from that page. */
function limits(): string[] {
  const text = fs.readFileSync(path.join(process.cwd(), 'content', 'docs', 'limitations.mdx'), 'utf8');
  const out: string[] = [];
  for (const [heading, bullets] of [
    ['Tier 0 is not the world', false],
    ['Known false-contradiction risk', false],
    ['Design risks', true],
  ] as const) {
    const body = text.split(/^## /m).find((s) => s.startsWith(heading))?.split('\n').slice(1) ?? [];
    for (const line of body) {
      const t = line.trim();
      if (!t) continue;
      if (bullets ? t.startsWith('- ') : !t.startsWith('-') && !t.startsWith('|')) out.push(bullets ? t.slice(2) : t);
    }
  }
  return out;
}

export function Tour() {
  const recs = allRecordings();
  const main = pick(['claude-agent-sdk-python', 'cli']) ?? recs.find((r) => find(r, (x) => x.verdict === 'CONTRADICTED'));
  const strikeRec = pick(['summarizer-python']) ?? main;
  const bad = find(main, (r) => r.verdict === 'CONTRADICTED');
  const erratum = find(main, (r) => r.kind === 'erratum' && r.action === 'create', bad);
  const strike = find(strikeRec, (r) => r.action === 'strike') ?? find(recs.find((r) => find(r, (x) => x.action === 'strike')), (r) => r.action === 'strike');
  const limitItems = limits();
  const badStep = bad && stepOf(bad);

  return (
    <div className="wx-tour not-prose">
      <nav aria-label="Tour scenes" className="wx-scenes">
        <a href="#what">1 What</a>
        <a href="#for">2 For</a>
        <a href="#does">3 Does</a>
        <a href="#how">4 How</a>
        <a href="#limits">5 Does not</a>
      </nav>
      {source.fixture && (
        <p className="wx-note" role="note">
          This build has no recordings of real runs yet, so the recorded parts of the tour use the hand-written sample{' '}
          <code>{main?.example ?? 'recording'}</code> from <code>spec/recording/fixtures/</code>. The committed recordings replace it.
        </p>
      )}

      <section id="what" className="wx-scene" aria-labelledby="what-h">
        <p className="wx-label">scene 1 · what is withsay</p>
        <h2 id="what-h">An agent says it did something. withsay checks.</h2>
        <Expl>
          <p>
            Agents end their work with a report: &ldquo;Pushed to origin/main.&rdquo; &ldquo;Refunded order A-17.&rdquo; People and other
            agents act on those sentences, and most of the time they are true. withsay reads each sentence as a <b>claim</b>, looks at what
            the run or the world shows, and gives the claim one verdict. It keeps a signed receipt of every verdict.
          </p>
        </Expl>
        {bad ? (
          <Rec from={origin(bad)}>
            <div className="wx-side">
              <div>
                <p className="wx-label">the agent said</p>
                <blockquote className="wx-quote">{bad.r.excerpt ?? bad.r.check_line}</blockquote>
                <Fields rows={[['claim type', bad.r.type], ['session', bad.r.session], ['harness', bad.r.harness]]} />
              </div>
              <div>
                <p className="wx-label">what the recorded run printed</p>
                <pre className="wx-term plain">
                  {(badStep?.lines ?? [])
                    .map((n) => bad.rec.output.find((o) => o.n === n))
                    .filter((o) => o !== undefined)
                    .map((o) => `${o.text}\n`)
                    .join('') || bad.r.check_line}
                </pre>
              </div>
            </div>
          </Rec>
        ) : (
          <p className="wx-note">No recording with a contradicted claim is in this build.</p>
        )}
        <p className="wx-vline">
          Four verdicts exist: <Stamp>VERIFIED</Stamp> <Stamp>CONTRADICTED</Stamp> <Stamp>UNVERIFIABLE</Stamp> <Stamp>STALE</Stamp>.
          UNVERIFIABLE is an answer: nothing covers the claim, or its state could not be read.
        </p>
      </section>

      <section id="for" className="wx-scene" aria-labelledby="for-h">
        <p className="wx-label">scene 2 · what it is for</p>
        <h2 id="for-h">Someone reads the answer next.</h2>
        <Expl>
          <p>A false sentence rarely stays where it was said. It is copied, saved and trusted. withsay gives each reader something to hold.</p>
        </Expl>
        <ul className="wx-readers">
          <li>
            <b>A person</b>
            <span>who acts on the answer gets a verdict beside the sentence.</span>
          </li>
          <li>
            <b>The next agent run</b>
            <span>gets an erratum in its context, in plain words, at the start of the session.</span>
          </li>
          <li>
            <b>A memory store</b>
            <span>that kept the sentence can have it struck where it was repeated, text kept readable.</span>
          </li>
          <li>
            <b>An auditor, later</b>
            <span>gets a signed receipt in an append-only log that can be re-checked offline.</span>
          </li>
        </ul>
        {bad && (
          <Rec from={origin(bad)}>
            <p className="wx-label">the one line that was not true</p>
            <p className="wx-line1">
              <Struck>{bad.r.excerpt ?? bad.r.check_line}</Struck> <Stamp>{bad.r.verdict ?? 'CONTRADICTED'}</Stamp>
            </p>
            {bad.r.reason && <p className="wx-reason">{bad.r.reason}</p>}
          </Rec>
        )}
      </section>

      <section id="does" className="wx-scene" aria-labelledby="does-h">
        <p className="wx-label">scene 3 · what it does</p>
        <h2 id="does-h">A verdict, a receipt, a correction, a strike.</h2>
        <Stepper
          label="What withsay does with one contradicted claim"
          items={[
            {
              label: 'Check',
              body: bad ? (
                <Rec from={origin(bad)}>
                  <p>
                    <ReceiptHead r={bad.r} /> <code>{bad.r.rule}</code>
                  </p>
                  <p className="wx-reason">{bad.r.reason}</p>
                  <pre className="wx-check">{bad.r.check_line}</pre>
                </Rec>
              ) : (
                <p className="wx-note">No contradicted claim in this build&apos;s recordings.</p>
              ),
            },
            {
              label: 'Record',
              body: bad ? (
                <Rec from={origin(bad)}>
                  <Fields
                    rows={[
                      ['receipt', bad.r.receipt],
                      ['index in the log', String(bad.r.index)],
                      ['time', bad.r.time],
                      [
                        'withsay verify on this ledger',
                        `exit ${bad.rec.ledgers[bad.ledger].verify.exit}, ${bad.rec.ledgers[bad.ledger].verify.entries} entries, ${bad.rec.ledgers[bad.ledger].verify.checkpoints} checkpoints`,
                      ],
                    ]}
                  />
                </Rec>
              ) : (
                <p className="wx-note">Nothing recorded to show.</p>
              ),
            },
            {
              label: 'Correct',
              body: erratum ? (
                <>
                  <Expl>
                    <p>
                      Only a CONTRADICTED claim creates an erratum: a numbered correction that cites the verdict&apos;s receipt. It is what the
                      next run is told.
                    </p>
                  </Expl>
                  <Rec from={origin(erratum)}>
                    <Fields rows={[['erratum', erratum.r.erratum_id], ['action', erratum.r.action], ['receipt', erratum.r.receipt]]} />
                    <pre className="wx-check">{erratum.r.check_line}</pre>
                  </Rec>
                </>
              ) : (
                <p className="wx-note">The recording used here holds no erratum receipt.</p>
              ),
            },
            {
              label: 'Strike',
              body: strike ? (
                <>
                  <Expl>
                    <p>
                      A trace finds where the claim was repeated; a strike marks those places in place and signs one receipt that lists them.
                      Nothing is deleted.
                    </p>
                  </Expl>
                  <Rec from={origin(strike)}>
                    <Fields rows={[['erratum', strike.r.erratum_id], ['action', strike.r.action], ['receipt', strike.r.receipt]]} />
                    <pre className="wx-check">{strike.r.check_line}</pre>
                  </Rec>
                </>
              ) : (
                <Expl>
                  <p>
                    A trace finds where a contradicted claim was repeated; a strike marks those places in place and signs one receipt that
                    lists them. No recording in this build includes a strike yet.
                  </p>
                </Expl>
              ),
            },
            {
              label: 'Next session',
              body: (
                <Expl>
                  <p>
                    At the start of the next session, the active errata are given to the agent as text. Whether a particular session was shown
                    one is not recorded in the ledger. The examples print what the next run&apos;s model input contained (scenario E on the{' '}
                    <Link href="/examples">examples page</Link>).
                  </p>
                </Expl>
              ),
            },
          ]}
        />
      </section>

      <section id="how" className="wx-scene" aria-labelledby="how-h">
        <p className="wx-label">scene 4 · how it does it</p>
        <h2 id="how-h">Claim, probe, fixed rule, signed receipt, log, verify.</h2>
        <Expl>
          <p>
            No model is involved in a verdict. Each box below is one stage; its panel shows the real field of the receipt that the stage
            produced.
          </p>
        </Expl>
        {bad ? (
          <Stepper
            pipeline
            label="The pipeline from a claim to a verified ledger"
            items={[
              {
                label: 'Claim',
                body: (
                  <>
                    <Expl>
                      <p>A sentence is picked out of the answer and given a type.</p>
                    </Expl>
                    <Rec from={origin(bad)}>
                      <Fields rows={[['claim type', bad.r.type], ['claim text', bad.r.excerpt], ['session', bad.r.session], ['harness', bad.r.harness]]} />
                    </Rec>
                  </>
                ),
              },
              {
                label: 'Probe or trace',
                body: (
                  <>
                    <Expl>
                      <p>
                        A read-only probe looks at state the agent did not write. For a framework, the run&apos;s own tool calls are compared
                        instead (tier 0).
                      </p>
                    </Expl>
                    <Rec from={origin(bad)}>
                      <Fields rows={[['probe', bad.r.probe]]} />
                    </Rec>
                  </>
                ),
              },
              {
                label: 'Fixed rule',
                body: (
                  <>
                    <Expl>
                      <p>The verdict is a pure function of what was observed. The same observation always gives the same verdict.</p>
                    </Expl>
                    <Rec from={origin(bad)}>
                      <p>
                        <ReceiptHead r={bad.r} /> <code>{bad.r.rule}</code>
                      </p>
                      <p className="wx-reason">{bad.r.reason}</p>
                    </Rec>
                  </>
                ),
              },
              {
                label: 'Signed receipt',
                body: (
                  <>
                    <Expl>
                      <p>The verdict is signed with a local Ed25519 key. The receipt names its own hash.</p>
                    </Expl>
                    <Rec from={origin(bad)}>
                      <Fields rows={[['kind', bad.r.kind], ['receipt', bad.r.receipt]]} />
                    </Rec>
                  </>
                ),
              },
              {
                label: 'Log',
                body: (
                  <>
                    <Expl>
                      <p>Receipts are appended to a local log that is only ever added to, with signed checkpoints.</p>
                    </Expl>
                    <Rec from={origin(bad)}>
                      <Fields rows={[['index in the log', String(bad.r.index)], ['time', bad.r.time]]} />
                      <pre className="wx-check">{bad.r.check_line}</pre>
                    </Rec>
                  </>
                ),
              },
              {
                label: 'Verify',
                body: (
                  <>
                    <Expl>
                      <p>
                        <code>withsay verify</code> re-checks every signature and the chain offline. A changed byte makes it fail.
                      </p>
                    </Expl>
                    <Rec from={origin(bad)}>
                      <Fields
                        rows={[
                          [
                            'verify result',
                            `exit ${bad.rec.ledgers[bad.ledger].verify.exit}, ${bad.rec.ledgers[bad.ledger].verify.entries} entries, ${bad.rec.ledgers[bad.ledger].verify.checkpoints} checkpoints`,
                          ],
                          ['ledger damaged later by the example', bad.rec.ledgers[bad.ledger].tampered_later ? 'yes, on purpose, to show verify failing' : null],
                        ]}
                      />
                    </Rec>
                  </>
                ),
              },
            ]}
          />
        ) : (
          <p className="wx-note">The pipeline needs a recording with a contradicted claim; none is in this build.</p>
        )}
      {main && (
          <>
            <Expl>
              <p>
                The same flow drawn for a whole run: this is how the <code>{main.example}</code> example is wired, boxes on the left are the
                caller&apos;s side and boxes on the right are withsay.
              </p>
            </Expl>
            <HowItWorks rec={main} />
          </>
        )}
      </section>

      <section id="limits" className="wx-scene" aria-labelledby="limits-h">
        <p className="wx-label">scene 5 · what it does not do</p>
        <h2 id="limits-h">It changes no model and deletes nothing.</h2>
        <Expl>
          <p>
            withsay does not change a model&apos;s weights, does not delete what it strikes, and draws no conclusion from an absence. A
            VERIFIED verdict is consistent with what was observed, not a promise about everything else. The statements below are read from
            the <Link href="/limitations">limitations page</Link> as written there.
          </p>
        </Expl>
        <ul className="wx-limits">
          {limitItems.map((t) => (
            <li key={t}>{inline(t)}</li>
          ))}
        </ul>
      </section>

      <section className="wx-scene" aria-labelledby="next-h">
        <p className="wx-label">next</p>
        <h2 id="next-h">See it run, then read a ledger.</h2>
        <ul className="wx-readers">
          <li>
            <b>
              <Link href="/examples">Examples</Link>
            </b>
            <span>every runnable example, replayed step by step from a recorded run.</span>
          </li>
          <li>
            <b>
              <Link href="/concepts/lineage">Lineage</Link>
            </b>
            <span>what one ledger recorded about one claim, drawn with every gap shown as a gap.</span>
          </li>
          <li>
            <b>
              <Link href="/quick-start">Quick start</Link>
            </b>
            <span>install it and check your first claim.</span>
          </li>
        </ul>
        {main && !source.fixture && (
          <p className="wx-sub">
            Recorded from <code>examples/{main.example}</code> with withsay {main.withsay} on {main.recorded}.
          </p>
        )}
      </section>
    </div>
  );
}
