import type { NextConfig } from 'next'

/**
 * MCP Prism Studio is exported as a fully static bundle (`out/`) and embedded
 * into the Rust single binary via rust-embed. There is no Node runtime in
 * production, so every route must be statically prerenderable and every data
 * fetch happens client-side against the same-origin `/api/v1/admin/*` plane.
 */
const nextConfig: NextConfig = {
  output: 'export',
  images: {
    unoptimized: true,
  },
  trailingSlash: false,
  reactStrictMode: true,
  poweredByHeader: false,
}

export default nextConfig
