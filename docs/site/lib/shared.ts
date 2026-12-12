import { createGetUrl } from 'fumadocs-core/source';

export const appName = 'withsay';
export const repo = 'https://github.com/rushabh31/withsay.ai';
export const basePath = process.env.NEXT_PUBLIC_BASE_PATH ?? '';
// The docs are served under <site>/docs; the website is one level up.
export const siteUrl = basePath.replace(/\/docs$/, '') + '/';
// Docs live at the root of this app, so the export maps 1:1 onto <site>/docs/.
export const docsRoute = '/';
export const docsImageRoute = '/og';

const getImageUrl = createGetUrl(docsImageRoute);

export function getPageImageUrl(page: { slugs: string[]; locale?: string }) {
  const segments = [...page.slugs, 'image.png'];

  return { segments, url: getImageUrl(segments, page.locale) };
}

/** URL of the prebuilt markdown copy of a page (the index page is `/index.md`). */
export function markdownUrl(pageUrl: string) {
  return `${basePath}/llms.mdx${pageUrl === '/' ? '/index' : pageUrl}.md`;
}
