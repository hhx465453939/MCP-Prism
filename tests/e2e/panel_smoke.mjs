#!/usr/bin/env node
// Headless Playwright smoke test for MCP Prism Studio (M3 / AC-6).
//
// Usage:
//   node tests/e2e/panel_smoke.mjs --base-url http://127.0.0.1:10950 \
//        --admin-token <admin-token> --out-dir ./screenshots
//
// Asserts: login gate -> all 5 workspaces -> dark/light theme toggle -> Cmd/Ctrl+K
// command palette, with 0 console errors, 0 page errors, 0 HTTP >= 400 responses
// and 0 missing assets. Saves desktop (1440x900) dark + light screenshots for every
// workspace. Exits non-zero on any assertion failure.

import { createRequire } from 'node:module'
import { mkdir, writeFile } from 'node:fs/promises'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const __dirname = path.dirname(fileURLToPath(import.meta.url))
const repoRoot = path.resolve(__dirname, '..', '..')
const requireFromFrontend = createRequire(path.join(repoRoot, 'frontend', 'package.json'))
const { chromium } = requireFromFrontend('playwright-core')

function parseArgs(argv) {
  const args = {
    baseUrl: process.env.PRISM_E2E_BASE_URL || 'http://127.0.0.1:10950',
    adminToken: process.env.PRISM_E2E_ADMIN_TOKEN || '',
    outDir: process.env.PRISM_E2E_OUT_DIR || path.join(repoRoot, '..', 'prism-e2e-screenshots'),
    headed: false,
  }
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index]
    const next = argv[index + 1]
    if (arg === '--base-url' && next) {
      args.baseUrl = next
      index += 1
    } else if (arg === '--admin-token' && next) {
      args.adminToken = next
      index += 1
    } else if (arg === '--out-dir' && next) {
      args.outDir = next
      index += 1
    } else if (arg === '--headed') {
      args.headed = true
    }
  }
  args.baseUrl = args.baseUrl.replace(/\/+$/, '')
  return args
}

const ROUTES = [
  { path: '/', name: 'overview', testId: 'page-overview', requires: ['quick-connect'] },
  { path: '/servers', name: 'servers', testId: 'page-servers', requires: [] },
  { path: '/keys', name: 'keys', testId: 'page-keys', requires: [] },
  { path: '/activity', name: 'activity', testId: 'page-activity', requires: [] },
  { path: '/settings', name: 'settings', testId: 'page-settings', requires: ['settings-update-card', 'settings-network-card', 'settings-env-card', 'settings-stack-card'] },
]

async function launchBrowser(headed) {
  const options = { headless: !headed, args: ['--disable-gpu', '--no-sandbox'] }
  try {
    return await chromium.launch(options)
  } catch (firstError) {
    // Fall back to an installed Chrome/Edge channel when the bundled browser is absent.
    for (const channel of ['chrome', 'msedge']) {
      try {
        return await chromium.launch({ ...options, channel })
      } catch {
        // try next channel
      }
    }
    throw firstError
  }
}

async function main() {
  const args = parseArgs(process.argv.slice(2))
  if (!args.adminToken) {
    console.error('missing --admin-token (or PRISM_E2E_ADMIN_TOKEN)')
    process.exit(2)
  }
  await mkdir(args.outDir, { recursive: true })
  const browser = await launchBrowser(args.headed)
  const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 })
  const page = await context.newPage()

  const consoleErrors = []
  const pageErrors = []
  const badResponses = []
  const failedRequests = []
  let currentRoute = 'boot'

  page.on('console', (message) => {
    if (message.type() === 'error') {
      consoleErrors.push({ route: currentRoute, text: message.text() })
    }
  })
  page.on('pageerror', (error) => {
    pageErrors.push({ route: currentRoute, text: error.message })
  })
  page.on('response', (response) => {
    if (response.status() >= 400) {
      badResponses.push({ route: currentRoute, status: response.status(), url: response.url() })
    }
  })
  page.on('requestfailed', (request) => {
    const failure = request.failure()
    failedRequests.push({ route: currentRoute, url: request.url(), error: failure?.errorText ?? 'unknown' })
  })

  const checks = []
  const record = (name, ok, detail = '') => {
    checks.push({ name, ok, detail })
    console.log(`${ok ? 'PASS' : 'FAIL'} ${name}${detail ? ` — ${detail}` : ''}`)
  }

  // 1) Login gate
  currentRoute = 'login'
  const loginResponse = await page.goto(`${args.baseUrl}/`, { waitUntil: 'domcontentloaded', timeout: 30_000 })
  record('root responds 200', loginResponse?.status() === 200, `status=${loginResponse?.status()}`)
  await page.waitForSelector('[data-testid="login-gate"]', { timeout: 20_000 })
  await page.screenshot({ path: path.join(args.outDir, 'login-dark.png') })
  await page.fill('[data-testid="admin-token-input"]', args.adminToken)
  await page.click('[data-testid="login-submit"]')
  await page.waitForSelector('[data-testid="studio-shell"]', { timeout: 20_000 })
  await page.waitForSelector('[data-testid="page-overview"]', { timeout: 20_000 })
  record('login gate -> studio shell', true)

  // 2) Every workspace: dark + light screenshots, content assertions, theme toggle.
  for (const route of ROUTES) {
    currentRoute = route.name
    if (route.path !== '/') {
      await page.goto(`${args.baseUrl}${route.path}`, { waitUntil: 'domcontentloaded', timeout: 30_000 })
    }
    await page.waitForSelector(`[data-testid="${route.testId}"]`, { timeout: 20_000 })
    await page.waitForTimeout(700)

    // Force dark for the first screenshot.
    const themeBefore = await page.evaluate(() => document.documentElement.dataset.theme)
    if (themeBefore !== 'dark') {
      await page.click('[data-testid="theme-toggle"]')
      await page.waitForTimeout(250)
    }
    const darkTheme = await page.evaluate(() => document.documentElement.dataset.theme)
    record(`${route.name} dark theme active`, darkTheme === 'dark', `theme=${darkTheme}`)
    await page.screenshot({ path: path.join(args.outDir, `${route.name}-dark.png`) })

    for (const required of route.requires) {
      const count = await page.locator(`[data-testid="${required}"]`).count()
      record(`${route.name} renders ${required}`, count > 0, `count=${count}`)
    }

    // Toggle to light, verify attribute + persisted storage, screenshot.
    await page.click('[data-testid="theme-toggle"]')
    await page.waitForTimeout(300)
    const lightTheme = await page.evaluate(() => document.documentElement.dataset.theme)
    const stored = await page.evaluate(() => window.localStorage.getItem('prism_theme'))
    record(`${route.name} light theme active`, lightTheme === 'light', `theme=${lightTheme} stored=${stored}`)
    await page.screenshot({ path: path.join(args.outDir, `${route.name}-light.png`) })

    // Back to dark for the next route.
    await page.click('[data-testid="theme-toggle"]')
    await page.waitForTimeout(200)
  }

  // 3) Command palette (Cmd/Ctrl+K) from overview.
  currentRoute = 'palette'
  await page.goto(`${args.baseUrl}/`, { waitUntil: 'domcontentloaded' })
  await page.waitForSelector('[data-testid="page-overview"]', { timeout: 20_000 })
  await page.keyboard.press('Control+K')
  await page.waitForSelector('[data-testid="command-palette"]', { timeout: 5_000 })
  await page.waitForTimeout(200)
  await page.screenshot({ path: path.join(args.outDir, 'command-palette-dark.png') })
  await page.keyboard.press('Escape')
  await page.waitForTimeout(250)
  const paletteVisibleAfterEscape = await page.locator('[data-testid="command-palette"]').count()
  record('command palette opens via Ctrl/Cmd+K and closes on Escape', paletteVisibleAfterEscape === 0)

  // 4) Global assertions.
  const missingNextAssets = failedRequests.filter((item) => item.url.includes('/_next/'))
  record('0 console errors', consoleErrors.length === 0, JSON.stringify(consoleErrors.slice(0, 5)))
  record('0 page errors', pageErrors.length === 0, JSON.stringify(pageErrors.slice(0, 5)))
  record('0 HTTP >= 400 responses', badResponses.length === 0, JSON.stringify(badResponses.slice(0, 5)))
  record('0 failed network requests', failedRequests.length === 0, JSON.stringify(failedRequests.slice(0, 5)))
  record('0 missing /_next assets', missingNextAssets.length === 0, JSON.stringify(missingNextAssets.slice(0, 5)))

  const report = {
    baseUrl: args.baseUrl,
    routes: ROUTES.map((route) => route.path),
    checks,
    consoleErrors,
    pageErrors,
    badResponses,
    failedRequests,
    screenshots: ROUTES.flatMap((route) => [
      path.join(args.outDir, `${route.name}-dark.png`),
      path.join(args.outDir, `${route.name}-light.png`),
    ]),
  }
  await writeFile(path.join(args.outDir, 'panel-smoke-report.json'), JSON.stringify(report, null, 2), 'utf8')
  await browser.close()

  const failed = checks.filter((check) => !check.ok)
  if (failed.length > 0) {
    console.error(`\nFAILED: ${failed.length} check(s) failed`)
    process.exit(1)
  }
  console.log(`\nALL GREEN: ${checks.length} checks passed`)
}

main().catch((error) => {
  console.error(error)
  process.exit(1)
})
