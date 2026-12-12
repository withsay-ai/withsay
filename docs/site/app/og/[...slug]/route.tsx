import { source } from '@/lib/source';
import { notFound } from 'next/navigation';
import { generateOGImage } from 'fumadocs-ui/og';
import { appName, getPageImageUrl } from '@/lib/shared';

export const revalidate = false;

export async function GET(_req: Request, { params }: RouteContext<'/og/[...slug]'>) {
  const { slug } = await params;
  const page = source.getPage(slug.slice(0, -1));
  if (!page) notFound();

  // The generator draws on a near-black ground, so use the website's dark-theme ink and vermilion.
  return generateOGImage({
    title: page.data.title,
    description: page.data.description,
    site: `${appName} docs`,
    primaryColor: '#FF5A3C',
    primaryTextColor: '#E8E8E2',
    icon: (
      <svg width="56" height="56" viewBox="0 0 64 64">
        <path d="M5 15 14 46 23 23 32 46 41 15" fill="none" stroke="#E8E8E2" strokeWidth="8" strokeLinejoin="miter" />
        <path d="M45.5 60 59.5 4" stroke="#FF5A3C" strokeWidth="6.5" />
      </svg>
    ),
  });
}

export function generateStaticParams() {
  return source.getPages().map((page) => ({
    slug: getPageImageUrl(page).segments,
  }));
}
