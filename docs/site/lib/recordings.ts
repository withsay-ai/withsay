import fs from 'node:fs';
import path from 'node:path';
import { type IndexEntry, type Recording, indexEntry, parseRecording } from '@/components/recording';

// Recordings are committed under data/recordings/ (written by examples/record.py). Until that directory exists the
// site is built from the hand-written fixtures of spec/recording/fixtures/ and says so on every page that uses them.
// RECORDINGS_DIR overrides both (used to test the pages against throwaway shapes).
const dataDir = path.join(process.cwd(), 'data', 'recordings');
const fixtureDir = path.join(process.cwd(), '..', '..', 'spec', 'recording', 'fixtures');

function pickDir(): { dir: string; fixture: boolean } {
  if (process.env.RECORDINGS_DIR) return { dir: path.resolve(process.env.RECORDINGS_DIR), fixture: false };
  if (fs.existsSync(path.join(dataDir, 'index.json'))) return { dir: dataDir, fixture: false };
  return { dir: fixtureDir, fixture: true };
}

export const source = pickDir();

let cache: Recording[] | undefined;

/** Every recording, validated; throws at build time on the first bad one. */
export function allRecordings(): Recording[] {
  cache ??= fs
    .readdirSync(source.dir)
    .filter((f) => f.endsWith('.json') && f !== 'index.json')
    .sort()
    .map((f) => {
      const r = parseRecording(JSON.parse(fs.readFileSync(path.join(source.dir, f), 'utf8')));
      if (f !== `${r.example}.json`) throw new Error(`recording ${f} names example "${r.example}"`);
      return r;
    });
  return cache;
}

export function recording(example: string): Recording | undefined {
  return allRecordings().find((r) => r.example === example);
}

/** The explorer's cards. With real data the generated index.json is authoritative; with fixtures it is derived. */
export function exampleIndex(): IndexEntry[] {
  const file = path.join(source.dir, 'index.json');
  if (!source.fixture && fs.existsSync(file)) return JSON.parse(fs.readFileSync(file, 'utf8')) as IndexEntry[];
  return allRecordings().map(indexEntry);
}

/** First recording of the list that exists, else the first receipt-bearing one; the tour never invents one. */
export function pick(prefer: string[]): Recording | undefined {
  for (const name of prefer) {
    const r = recording(name);
    if (r) return r;
  }
  return undefined;
}

/** The sample lineage viewer, if one was generated into public/lineage/ (RX owns that directory). */
export function lineageSample(): string | undefined {
  const dir = path.join(process.cwd(), 'public', 'lineage');
  for (const name of ['sample.html', 'support-rag-python.html', 'lineage-python.html'])
    if (fs.existsSync(path.join(dir, name))) return `lineage/${name}`;
  return undefined;
}

export function lineageFileExists(rel: string): boolean {
  return fs.existsSync(path.join(process.cwd(), 'public', rel));
}
