import { DocsBody, DocsDescription, DocsPage, DocsTitle } from 'fumadocs-ui/layouts/docs/page';
import type { Metadata } from 'next';
import { notFound } from 'next/navigation';
import Link from 'next/link';
import { HowItWorks } from '@/components/HowItWorks';
import { LineageFrame } from '@/components/LineageFrame';
import { ReceiptCard } from '@/components/ReceiptCard';
import { Replay, type StepReceipt } from '@/components/Replay';
import { Stamp } from '@/components/stamp';
import { allRecordings, recording, source } from '@/lib/recordings';
import { basePath, repo } from '@/lib/shared';

export const dynamicParams = false;

export function generateStaticParams() {
  return allRecordings().map((r) => ({ example: r.example }));
}

export async function generateMetadata(props: PageProps<'/examples/[example]'>): Promise<Metadata> {
  const rec = recording((await props.params).example);
  if (!rec) notFound();
  return { title: `${rec.title} (example)`, description: rec.problem };
}

const toc = [
  { title: 'Replay', url: '#replay' },
  { title: 'Verdicts and receipts', url: '#receipts' },
  { title: 'How it works', url: '#how' },
  { title: 'Run it', url: '#run' },
];

export default async function Page(props: PageProps<'/examples/[example]'>) {
  const rec = recording((await props.params).example);
  if (!rec) notFound();

  // only the receipts a step points at go to the client; every receipt is a full card below
  const used = new Set(rec.steps.flatMap((s) => s.receipts.map((x) => `${x.ledger}:${x.index}`)));
  const stepReceipts: StepReceipt[] = rec.ledgers.flatMap((l, ledger) =>
    l.receipts
      .filter((r) => used.has(`${ledger}:${r.index}`))
      .map((r) => ({
        ledger,
        index: r.index,
        kind: r.kind,
        verdict: r.verdict,
        action: r.action,
        rule: r.rule,
        reason: r.reason,
        erratum_id: r.erratum_id,
        check_line: r.check_line,
      })),
  );
  const dir = `${repo}/tree/main/examples/${rec.example}`;
  const nav = rec.lineage ? [...toc.slice(0, 3), { title: 'Lineage', url: '#lineage' }, toc[3]] : toc;

  return (
    <DocsPage full>
      <DocsTitle>{rec.title}</DocsTitle>
      <DocsDescription className="mb-0">{rec.problem}</DocsDescription>
      <DocsBody>
        <p className="wx-label">
          {rec.family} · {rec.language} · <Link href="/examples">all examples</Link>
        </p>
        <nav aria-label="On this page" className="wx-scenes">
          {nav.map((t) => (
            <a key={t.url} href={t.url}>
              {t.title}
            </a>
          ))}
        </nav>
        {source.fixture && (
          <p className="wx-note" role="note">
            Sample recording: this file is a hand-written fixture of the recording format, not a captured run.
          </p>
        )}

        <h2 id="replay">Replay</h2>
        <p className="wx-expl-line">
          <span className="wx-label">explanation</span> Step through the run. Each step lists the output lines and the receipts that
          belong to it; the highlighted lines are in the recorded output.
        </p>
        <Replay output={rec.output} steps={rec.steps} receipts={stepReceipts} />
        <p className="wx-sub">
          Exit code of the run: <code>{rec.exit}</code>. Command: <code>{rec.command}</code>.
        </p>

        <h2 id="receipts">Verdicts and receipts</h2>
        {rec.ledgers.length === 0 ? (
          <p className="wx-note" role="note">
            Ledger not captured for this example: the output above is recorded, but no receipts are shown.
          </p>
        ) : (
          rec.ledgers.map((l, li) => (
            <div key={li} className="wx-ledger not-prose">
              <p className="wx-ledger-head">
                <span className="wx-label">ledger {rec.ledgers.length > 1 ? li + 1 : ''}</span>
                <code>
                  withsay verify: exit {l.verify.exit}, {l.verify.entries} entries, {l.verify.checkpoints} checkpoints
                </code>
              </p>
              {l.tampered_later && (
                <p className="wx-note" role="note">
                  This example then damages its own ledger to show <code>verify</code> failing; see the output. The result above is for the
                  copy saved before that.
                </p>
              )}
              <div className="wx-receipts">
                {l.receipts.map((r) => (
                  <ReceiptCard key={r.index} r={r} ledger={li} id={`receipt-${li}-${r.index}`} />
                ))}
              </div>
              {l.receipts.length === 0 && <p className="wx-sub">This ledger holds no receipt.</p>}
            </div>
          ))
        )}
        <p className="wx-sub">
          Verdict words: <Stamp>VERIFIED</Stamp> <Stamp>CONTRADICTED</Stamp> <Stamp>UNVERIFIABLE</Stamp> <Stamp>STALE</Stamp>. See{' '}
          <Link href="/concepts/verdicts">verdicts</Link>.
        </p>

        <h2 id="how">How it works</h2>
        <p>{rec.how}</p>
        <HowItWorks rec={rec} />

        {rec.lineage && (
          <>
            <h2 id="lineage">Lineage</h2>
            <p>
              What this ledger recorded about <code>{rec.lineage.subject}</code>: status <code>{rec.lineage.status}</code>,{' '}
              {rec.lineage.statement}. The viewer below is the real output of <code>withsay lineage</code> on the saved ledger. See{' '}
              <Link href="/concepts/lineage">lineage</Link> for how to read it.
            </p>
            <LineageFrame src={rec.lineage.html} command={`withsay lineage ${rec.lineage.subject}`} />
            <p className="wx-sub">
              <a href={`${basePath}/${rec.lineage.json}`}>The same document as JSON</a>
            </p>
          </>
        )}

        <h2 id="run">Run it</h2>
        <p>
          Build the binary, point the example at it, and run the command from inside <a href={dir}>
            <code>examples/{rec.example}</code>
          </a>
          . Nothing uses the network, an API key or a real model.
        </p>
        <pre className="wx-cmd big">{`cargo build -p withsay-cli
export WITHSAY_BIN=$PWD/target/debug/withsay
cd examples/${rec.example}
${rec.command}`}</pre>
        {!source.fixture && (
          <p className="wx-sub">
            Recorded from <code>examples/{rec.example}</code> with withsay {rec.withsay} on {rec.recorded}. Regenerated and compared in CI.
          </p>
        )}
      </DocsBody>
    </DocsPage>
  );
}
