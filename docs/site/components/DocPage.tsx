import { DocsBody, DocsDescription, DocsPage, DocsTitle, MarkdownCopyButton, ViewOptionsPopover } from 'fumadocs-ui/layouts/docs/page';
import { createRelativeLink } from 'fumadocs-ui/mdx';
import type { Metadata } from 'next';
import { notFound } from 'next/navigation';
import type { MDXComponents } from 'mdx/types';
import { getMDXComponents } from '@/components/mdx';
import { source } from '@/lib/source';
import { basePath, getPageImageUrl, markdownUrl } from '@/lib/shared';

/**
 * One docs page. Pages that embed a heavy client component (tour, examples, lineage) have their own route and pass it in
 * `components`, so its script ships only there and not with every page of the catch-all route.
 */
export async function DocPage({ slug, components }: { slug?: string[]; components?: MDXComponents }) {
  const page = source.getPage(slug);
  if (!page) notFound();

  const MDX = page.data.body;
  // Static export: the markdown copy is a prebuilt file under /llms.mdx (no server rewrite).
  const md = markdownUrl(page.url);

  return (
    <DocsPage toc={page.data.toc} full={page.data.full}>
      <DocsTitle>{page.data.title}</DocsTitle>
      <DocsDescription className="mb-0">{page.data.description}</DocsDescription>
      <div className="flex flex-row gap-2 items-center border-b pb-6">
        <MarkdownCopyButton markdownUrl={md} />
        <ViewOptionsPopover markdownUrl={md} />
      </div>
      <DocsBody>
        <MDX
          components={getMDXComponents({
            // links to other pages may use relative file paths
            a: createRelativeLink(source, page),
            ...components,
          })}
        />
      </DocsBody>
    </DocsPage>
  );
}

export function docMetadata(slug?: string[]): Metadata {
  const page = source.getPage(slug);
  if (!page) notFound();

  return {
    title: page.data.title,
    description: page.data.description,
    // metadata URLs are not given the base path by Next, so add it here
    openGraph: { images: `${basePath}${getPageImageUrl(page).url}` },
  };
}
