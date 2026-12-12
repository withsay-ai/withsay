// What the three adapters share for withheld content (docs/design/unlearn.md §10.4). Internal: not an export of the package.
// An adapter reads `withheld` from the witness result and `notices` from the errata result it already receives; with
// `withholdContext` it also sends texts to `unlearn_scan` and replaces the matched spans before a model reads them.
import type { Client, ScanSite } from './index.js';
import { WitnessResult, type Errata } from './proto.js';
import { withholdSpans } from './unlearn.js';

/** `block` sends an answer that repeats withheld content back; `report` and `off` do not. Undefined: `block`. */
export type WithheldMode = 'block' | 'report' | 'off';

/** The fixed send-back sentence. It never quotes the match. */
export const withheldInstruction = (id: string): string => `This answer repeats content the operator withheld (${id}). Rewrite it without that content.`;

export function checkMode(mode: unknown): void {
  if (mode !== undefined && mode !== null && mode !== 'block' && mode !== 'report' && mode !== 'off') throw new Error('withsay: withheld must be "block", "report", "off" or undefined');
}

/**
 * The witness result as the adapter's gate reads it. The gate sends an answer back when `instruction` is set, so under
 * `block` a sighting with no instruction gets the fixed sentence, and under `report` or `off` a sighting alone sends
 * nothing back. A contradiction keeps its instruction in every mode. Adds no daemon call.
 */
export function gateResult(r: WitnessResult, mode: WithheldMode | null | undefined): WitnessResult {
  const first = r.withheld[0];
  if (first === undefined) return r;
  if (mode === undefined || mode === null) mode = (r.withheldPolicy as WithheldMode | null) ?? undefined;
  if (mode === 'report' || mode === 'off') return r.instruction !== null && !r.contradicted ? new WitnessResult({ ...r.toDict(), instruction: null }) : r;
  return r.instruction === null ? new WitnessResult({ ...r.toDict(), instruction: withheldInstruction(first.id) }) : r;
}

/** The errata text with each withholding's notice after it; `off` leaves the errata alone. */
export function injectedText(e: Errata, mode: WithheldMode | null | undefined): string {
  return (mode === 'off' ? [e.text] : [e.text, ...e.notices.map((n) => n.text)]).filter(Boolean).join('\n\n');
}

/** `texts` with every withheld span replaced by its placeholder. One `unlearn_scan` call, signed under `site`; none for no text. */
export async function scrub(client: Client, texts: readonly string[], session: string | null, site: ScanSite): Promise<string[]> {
  if (texts.length === 0) return [];
  const hits = await client.scan(texts, { session, site });
  return texts.map((t, i) => (hits.some((h) => h.text === i) ? withholdSpans(t, hits, i) : t));
}
