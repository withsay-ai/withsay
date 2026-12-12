import { DocPage, docMetadata } from '@/components/DocPage';
import { ExampleGrid } from '@/components/ExampleGrid';

export default function Page() {
  return <DocPage slug={['examples']} components={{ ExampleGrid }} />;
}

export const generateMetadata = () => docMetadata(['examples']);
