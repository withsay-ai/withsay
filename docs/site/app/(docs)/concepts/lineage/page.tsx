import { DocPage, docMetadata } from '@/components/DocPage';
import { LineageFrame } from '@/components/LineageFrame';

export default function Page() {
  return <DocPage slug={['concepts', 'lineage']} components={{ LineageFrame }} />;
}

export const generateMetadata = () => docMetadata(['concepts', 'lineage']);
