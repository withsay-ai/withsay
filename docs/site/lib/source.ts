import { llms, loader } from 'fumadocs-core/source';
import { basePath, docsRoute } from './shared';
import { defineDocs } from 'fumadocs-mdx/macro';
import { metaSchema, pageSchema } from 'fumadocs-core/source/schema';

const docs = defineDocs({
  dir: 'content/docs',
  docs: {
    schema: pageSchema,
    postprocess: {
      includeProcessedMarkdown: true,
    },
  },
  meta: {
    schema: metaSchema,
  },
});

export const source = loader({
  baseUrl: docsRoute,
  source: docs.toFumadocsSource(),
});

export const docsLlms = llms(source, {
  // Page links in llms.txt point at the prebuilt markdown copies under /llms.mdx.
  renderUrl: (node) => (node.url.endsWith('.md') ? `${basePath}/llms.mdx${node.url}` : `${basePath}${node.url}`),
  renderPage: async (page) => `# ${page.data.title} (${page.url})

${await page.data.getText('processed')}`,
});
