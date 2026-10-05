import { HeadContent, Scripts, createRootRoute } from '@tanstack/react-router'
import { TanStackRouterDevtoolsPanel } from '@tanstack/react-router-devtools'
import { TanStackDevtools } from '@tanstack/react-devtools'
import { TooltipProvider } from '../components/ui/tooltip'
import { ErrorBoundary } from '../components/editor/ErrorBoundary'

import appCss from '../styles.css?url'
import { PREFERENCES_STORAGE_KEY, themeBootstrapScript } from '../lib/editor/index.ts'

export const Route = createRootRoute({
  head: () => ({
    meta: [
      {
        charSet: 'utf-8',
      },
      {
        name: 'viewport',
        content: 'width=device-width, initial-scale=1',
      },
      {
        title: 'VICUT — free open-source video editor',
      },
    ],
    links: [
      {
        rel: 'icon',
        href: '/favicon.svg',
        type: 'image/svg+xml',
      },
      {
        rel: 'alternate icon',
        href: '/favicon.ico',
        type: 'image/x-icon',
      },
      {
        rel: 'apple-touch-icon',
        href: '/apple-touch-icon.png',
      },
      {
        rel: 'manifest',
        href: '/manifest.json',
      },
      {
        rel: 'preconnect',
        href: 'https://fonts.googleapis.com',
      },
      {
        rel: 'preconnect',
        href: 'https://fonts.gstatic.com',
        crossOrigin: 'anonymous',
      },
      {
        // Inter Variable is self-hosted through @fontsource (see styles.css), so
        // the editor never blocks on a third-party stylesheet.
        rel: 'stylesheet',
        href: appCss,
      },
    ],
    scripts: [
      {
        // Mission 33 — apply the stored theme before first paint so the dark
        // shell never flashes a light surface (and so the previous session's
        // light preference is honoured without a flash).
        children: themeBootstrapScript(PREFERENCES_STORAGE_KEY),
      },
    ],
  }),
  shellComponent: RootDocument,
})

function RootDocument({ children }: { children: React.ReactNode }) {
  return (
    <html lang="en" className="dark">
      <head>
        <HeadContent />
      </head>
      <body>
        <TooltipProvider>
          <ErrorBoundary label="app shell">
            {children}
          </ErrorBoundary>
        </TooltipProvider>
        <TanStackDevtools
          config={{
            position: 'bottom-right',
          }}
          plugins={[
            {
              name: 'Tanstack Router',
              render: <TanStackRouterDevtoolsPanel />,
            },
          ]}
        />
        <Scripts />
      </body>
    </html>
  )
}