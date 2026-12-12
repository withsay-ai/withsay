import { RootProvider } from 'fumadocs-ui/provider/next';
import './global.css';
import type { Metadata } from 'next';
import { appName } from '@/lib/shared';

const origin = process.env.NEXT_PUBLIC_SITE_ORIGIN;

export const metadata: Metadata = {
  title: { template: `%s · ${appName} docs`, default: `${appName} docs` },
  description: 'withsay checks what AI agents say they did against what actually happened, and strikes false claims.',
  ...(origin ? { metadataBase: new URL(origin) } : {}),
};

export default function Layout({ children }: LayoutProps<'/'>) {
  return (
    <html lang="en" suppressHydrationWarning>
      <head>
        {/* The website's fonts, loaded the same way (website/index.html) */}
        <link rel="preconnect" href="https://fonts.googleapis.com" />
        <link rel="preconnect" href="https://fonts.gstatic.com" crossOrigin="" />
        <link
          rel="stylesheet"
          href="https://fonts.googleapis.com/css2?family=Libre+Franklin:wght@300;400;500;700;800&family=Sometype+Mono:wght@400;500;700&display=swap"
        />
      </head>
      <body className="flex flex-col min-h-screen">
        {/* Auto / light / dark as on the website; the same storage key, so the choice carries across. */}
        <RootProvider
          theme={{ defaultTheme: 'system', enableSystem: true, storageKey: 'withsay-theme' }}
          search={{ options: { type: 'static', api: `${process.env.NEXT_PUBLIC_BASE_PATH ?? ''}/api/search` } }}
        >
          {children}
        </RootProvider>
      </body>
    </html>
  );
}
