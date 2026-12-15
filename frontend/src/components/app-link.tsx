import type { AnchorHTMLAttributes } from 'react'

/**
 * Internal navigation link.
 *
 * The Studio ships as a static export embedded in the Rust binary; every route
 * is a pre-rendered `.html` file (`/servers` → `servers.html`) and there is no
 * RSC payload route. A plain full-document anchor keeps navigation independent
 * of Next's client router fetches and gives every page a clean boot (theme and
 * auth token are restored from localStorage by the inline head script).
 */
export function AppLink({ href, children, ...props }: AnchorHTMLAttributes<HTMLAnchorElement> & { href: string }) {
  return (
    <a href={href} {...props}>
      {children}
    </a>
  )
}

/** Programmatic full-document navigation for the command palette etc. */
export function navigate(href: string): void {
  if (typeof window !== 'undefined') {
    window.location.assign(href)
  }
}
