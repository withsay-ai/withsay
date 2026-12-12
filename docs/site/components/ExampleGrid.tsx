import { exampleIndex, recording, source } from '@/lib/recordings';
import { ExampleGridClient } from './ExampleGridClient';

/** The explorer: every example of the recorded index. All cards are in the HTML; the client only filters them. */
export function ExampleGrid() {
  const cards = exampleIndex().map((e) => ({ ...e, command: recording(e.example)?.command ?? '' }));
  return <ExampleGridClient cards={cards} fixture={source.fixture} />;
}
