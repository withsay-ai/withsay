import { DocPage, docMetadata } from '@/components/DocPage';
import { source } from '@/lib/source';

// These pages have their own routes: they embed a client component that must not ship with every docs page.
const ownRoutes = ['tour', 'examples', 'concepts/lineage'];

export default async function Page(props: PageProps<'/[[...slug]]'>) {
  return <DocPage slug={(await props.params).slug} />;
}

export async function generateStaticParams() {
  return source.generateParams().filter((p) => !ownRoutes.includes((p.slug ?? []).join('/')));
}

export async function generateMetadata(props: PageProps<'/[[...slug]]'>) {
  return docMetadata((await props.params).slug);
}
