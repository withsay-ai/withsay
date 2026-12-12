import type { BaseLayoutProps } from 'fumadocs-ui/layouts/shared';
import { Wordmark } from '@/components/wordmark';
import { repo, siteUrl } from './shared';

export function baseOptions(): BaseLayoutProps {
  return {
    nav: {
      title: <Wordmark suffix="docs" />,
    },
    githubUrl: repo,
    // Auto / Light / Dark, as the website's header control
    themeSwitch: { mode: 'light-dark-system' },
    // A plain URL: next/link would prefix the docs base path to it.
    links: [{ text: 'Website', url: siteUrl, external: true }],
  };
}
