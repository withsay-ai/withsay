import fs from 'node:fs';
import path from 'node:path';
import { DocsBody, DocsDescription, DocsPage, DocsTitle } from 'fumadocs-ui/layouts/docs/page';
import type { Metadata } from 'next';
import { basePath } from '@/lib/shared';

// /demo: a plain static page. The walkthrough itself is one generated file, public/demo/walkthrough.html (see
// scripts/build-demo.mjs), shown here in a frame that can run its own script and nothing else. No client JS on this route.
const title = 'Walkthrough';
const description = 'One withdrawn source, four agents, two rounds: a recorded run of the withsay withholding example, with its receipts.';
export const metadata: Metadata = { title, description };

const HEADER = 'Withsay changes no model. A withholding acts on the channels listed below and on nothing else.';
const exists = (rel: string) => fs.existsSync(path.join(process.cwd(), 'public', rel));
const url = (rel: string) => `${basePath}/${rel}`;

const LIMITS = [
  'No model is changed. A model that knows the figure from training, fine-tuning or an earlier context can still state it.',
  'The run is a recording of a scripted example on synthetic data. The model is a script; the stores are in-file fakes behind the shipped connectors; the harness names are declared labels.',
  'Withsay acted on the three, then four, channels it was given. It did not find the fourth store; an answer that repeated the figure was sighted, and the operator then named the store.',
  'The sighting matched the figure word for word. A paraphrase, a translation or other units would not have been sighted.',
  "Store actions are the connector's report, signed as reported. Only the file action was read back by the daemon.",
  'The final check is UNVERIFIABLE by rule. It covers four routes at one moment, lists crm-export as not tested, and carries the fixed never-observed and not-reached lists. It is not evidence that the figure is absent.',
  "Who approved a plan is not recorded; the plan's hash is. Whether an application honoured a sent-back reply is not recorded.",
  'Steps 1 and 2 are not commands: Withsay keeps no source registry and controls no access.',
  'The demo key signs only this run. The pack shows the checking mechanism.',
  "The log's own excerpts quote the figure and are not edited.",
  'No part of this page names a regulation or says that a request under one was fulfilled.',
];

const btn = 'inline-flex min-h-10 items-center border-2 border-fd-foreground px-4 py-2 font-mono text-xs font-bold uppercase tracking-wider no-underline';

export default function Page() {
  const lineage = exists('demo/lineage-source.html');
  const pack = exists('demo/pack.zip');
  return (
    <DocsPage full>
      <DocsTitle>{title}</DocsTitle>
      <DocsDescription>{description}</DocsDescription>
      <DocsBody>
        <p>{HEADER}</p>
        <p>
          Larkspur Freight, a fictional operator, has one finance document and four agents with four memory stores. The document is withdrawn and replaced.
          The page below replays what the ledger recorded: which stores were acted on, what an agent said afterwards, and what the record still does not cover.
          Withsay.ai cannot change model weights; every answer is printed by a scripted model.
        </p>
        <p className="not-prose flex flex-wrap gap-3">
          <a className={`${btn} bg-fd-foreground text-fd-background`} href={url('demo/walkthrough.html')}>
            Open full page
          </a>
          {pack && (
            <a className={btn} href={url('demo/pack.zip')} download>
              Download the pack
            </a>
          )}
          {lineage && (
            <a className={btn} href={url('demo/lineage-source.html')}>
              Open the lineage of the source
            </a>
          )}
        </p>
        <figure className="wx-lineage not-prose">
          <iframe src={url('demo/walkthrough.html')} title="Walkthrough of a recorded run: one withdrawn source, four agents, two rounds" sandbox="allow-scripts" loading="lazy" />
          <figcaption>
            <a href={url('demo/walkthrough.html')}>Open the walkthrough full page</a>
            <span className="wx-sub"> · one offline file, sandboxed here, no network; downloads and the lineage link work on the full page</span>
          </figcaption>
        </figure>
        <h2>What this does not show</h2>
        <ul>
          {LIMITS.map((l) => (
            <li key={l}>{l}</li>
          ))}
        </ul>
      </DocsBody>
    </DocsPage>
  );
}
