import { DocPage, docMetadata } from '@/components/DocPage';
import { Tour } from '@/components/Tour';

export default function Page() {
  return <DocPage slug={['tour']} components={{ Tour }} />;
}

export const generateMetadata = () => docMetadata(['tour']);
