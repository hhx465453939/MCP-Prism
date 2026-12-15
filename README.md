# MCP Prism

<p align="center">
  <img src="materials/mcp-prism-logo.png" alt="MCP Prism logo — a beam of light refracted into a spectrum of information sources" width="420">
</p>

<p align="center">
  <strong>One URL + one API key for dozens of MCP tool servers</strong><br/>
  <em>Smart Gateway · Next.js 15 Studio Console · single Rust binary · self-update from GitHub Releases</em>
</p>

<p align="center">
  <a href="README.zh-CN.md">中文文档</a> · <b>English</b>
</p>

---

## What's new in v0.2.0

| Feature | What it gives you |
|---|---|
| **1 URL + 1 API Key Smart Gateway** | Every client connects to `http://<host>:8787/mcp` with one token. Token profiles decide how much of the catalog is exposed: `smart` (4 meta-tools + pinned hot tools), `scoped` (a curated provider pack), or `full` (every tool, legacy behaviour). |
| **Next.js 15 Studio Console** | Five focused workspaces (`Overview & Quick Connect`, `Servers & Tools`, `Access & Keys`, `Activity & Cache`, `Settings & Updates`) with `⌘K`, dark/light themes and a one-click Try-Tool drawer. Static-exported and embedded into the Rust binary — **zero Node runtime in production**. |
| **`mcp-prism doctor`** | One command checks bind addresses, listener reachability, `/health`, provider readiness and firewall hints (copy-paste commands; it never edits your firewall). |
| **GitHub Release self-update** | `mcp-prism update --check / --apply / --rollback` with mirror fallback, proxy awareness, strict SHA-256 verification, atomic swap and `.prev` rollback. One-line `scripts/install.sh` for Linux/macOS. |
| **Connect snippets** | `mcp-prism connect [client]` (and `GET /api/v1/admin/connect-snippets`) generates ready-to-paste configs for OpenClaw (`mcporter` / `openclaw.json`), Claude Code, Cursor, Codex, Cherry Studio and Antigravity. |
| **Transport-correct upstreams** | Streamable-HTTP `Mcp-Session-Id` persistence; `fallback_url` fires **only** on transport/5xx failures (never on JSON-RPC application/ACL errors); optional per-provider TLS-skip for private-network primaries, while fallbacks stay verified. |
| **Backwards compatible** | Existing `/mcp/{provider_id}` endpoints, `config/prism/*.json`, `.env` keys and old `tokens.json` entries keep working. A token without a `profile` defaults to `full`. |

---

## Where it fits: infrastructure for agent farms

MCP Prism is the **tool & data plane** of a multi-agent system. It answers one question:
*which external capabilities do my agents share, and how do they reach them safely?*

Running many agents at once (**an agent farm**) breaks down when every agent re-implements
provider plumbing: separate API keys, duplicated tool lists, per-agent rate limits, no shared
observability. The fix is architectural — split the control plane in two, and pair with
[Magpie](https://github.com/yetone/magpie):

| Layer | Project | Responsibility |
|---|---|---|
| **Model / LLM plane** | [**Magpie**](https://github.com/yetone/magpie) | Model routing, provider keys, quotas, fallback — one gateway for LLM traffic |
| **Tool / data plane** | **MCP Prism** (this repo) | MCP server aggregation, tool surface, upstream credentials, caching, rate limits |

Magpie manages *which model thinks*; MCP Prism manages *which tools it can act with*.
Agents then hold **no provider credentials and no duplicated tool configuration** —
adding the tenth agent costs almost nothing.

### Recommended setup (best practice)

1. **Deploy Magpie** for LLM traffic. Configure models, keys and fallbacks once.
2. **Deploy MCP Prism** for tool/data traffic. Configure upstream sources and credentials once.
3. **Point every agent** (OpenClaw, Claude Code, Cursor, Codex, Cherry Studio, Antigravity,
   your own runtime) at **`http://<host>:8787/mcp` with one Prism token**.
4. **Scale out**: new agents inherit the full tool capability immediately — one URL, one key,
   no per-agent credential or tool wiring.

> Both gateways bind to loopback by default. Expose them deliberately (reverse proxy +
> authentication), and keep upstream credentials on the server side only.

---

## The Smart Gateway: 1 URL + 1 API Key

A Prism token carries a server-side **exposure profile** (`config/prism/tokens.json`, field
`profile`). The same endpoint and the same token change the tool surface without touching any
client config:

| `exposure_mode` | `tools/list` on `/mcp` and `/mcp/sse` | Best for |
|---|---|---|
| **`smart`** (recommended) | 4 compact meta-tools — `prism_list_servers`, `prism_search_tools`, `prism_describe_tool`, `prism_call_tool` — plus up to `pinned_tools` (default ≤15) hot tools | Agents that should keep tool context small but still reach every allowed provider |
| **`scoped`** | Only the tools of `allowed_providers`, listed directly | Curated packs (e.g. finance-only or research-only agents) |
| **`full`** | The entire allowed catalog (the legacy aggregate surface) | Existing clients that expect every tool listed / lazy tool search on the client side |

- **Search & describe:** `prism_search_tools` ranks the live catalog with BM25/weighted keyword
  matching (`query`, optional `server`, `limit`); `prism_describe_tool` returns the **verbatim**
  upstream `description` and `inputSchema`; `prism_call_tool` forwards arguments faithfully and
  attributes the call in the call log.
- **ACL everywhere:** `allowed_providers` is enforced during discovery, description and
  execution — a hidden or non-allowed provider cannot be searched, called, or side-stepped.
- **Pinned tools:** list hot tool names (for example `pubmed__search`) in `pinned_tools` to
  expose them directly alongside the four meta-tools.
- **Legacy per-provider endpoints are untouched:** `http://<host>:8787/mcp/{provider_id}` keeps
  original tool names and behaviour, so migration can be gradual.

Minimal client config (any MCP client that supports Streamable HTTP):

```json
{
  "mcpServers": {
    "prism": {
      "url": "http://<host>:8787/mcp",
      "headers": { "Authorization": "Bearer <token>" }
    }
  }
}
```

Or let Prism write the snippet for you:

```bash
mcp-prism connect cursor --host <host> --token-id <token-id>
mcp-prism connect openclaw-mcporter --host <host> --token-id <token-id>
```

Supported snippet targets: `openclaw-mcporter`, `openclaw-json`, `claude-code`, `cursor`,
`codex`, `cherry-studio`, `antigravity`. The same snippets are available from the Studio
Console's **Quick Connect** card and `GET /api/v1/admin/connect-snippets`.

---

## Next.js 15 Studio Console

The admin panel is a **Next.js 15 static export** (`frontend/out/`) embedded into the Rust
binary with `rust-embed`; the production host needs **no Node.js**.

| Workspace | Route | Highlights |
|---|---|---|
| **Overview & Quick Connect** | `/` | KPI strip, Quick Connect card (token + host selector + 6 client snippets + 1-click copy), server health strip, update banner |
| **Servers & Tools** | `/servers` | Unified `stdio` + `remote` + `builtin` table, probe / restart / logs drawer, add-or-edit modal, Tool Explorer with an interactive **Try-Tool** drawer |
| **Access & Keys** | `/keys` | Client token cards (masked token, exposure mode, provider scope, last used), profile editor (mode, allowed servers, pinned tools), rotate with grace, revoke; admin tokens & wrapped keys tab |
| **Activity & Cache** | `/activity` | Live auto-refreshing call log with filters, cache stats (hit rate, prewarm/invalidate), lightweight latency sparklines |
| **Settings & Updates** | `/settings` | Software Update card (check / apply / rollback, mirrors, release notes), Network & Reachability (`doctor` output + firewall snippet), Credential Vault status (masked), Hot Reload, Stack Export/Import |

- **`⌘K`** opens the command palette for jumping to servers, tools and actions.
- **Dark / Light** theme toggle persisted in `localStorage`; `Inter` + `JetBrains Mono`,
  monochrome-with-emerald-accent studio aesthetic (no navy "admin dashboard" look).
- Open `http://<host>:10950`; sign in with an admin token. `MCP_PRISM_ADMIN_PORT=0` disables
  the panel listener.

---

## `mcp-prism doctor`

```bash
mcp-prism doctor          # human-readable report
mcp-prism doctor --json   # machine-readable (same shape as GET /api/v1/admin/doctor)
```

It checks config loading, bind addresses and listener reachability (MCP `8787`, panel
`10950`), `/health`, provider counts/readiness, and prints **copy-paste firewall hints**
when bound beyond loopback. It **never modifies firewall rules**.

Typical output checks whether the process is reachable from the address it advertises — the
fastest way to tell "panel timeout" from "service down".

---

## Self-update from GitHub Releases

Releases are built by GitHub Actions for `x86_64-unknown-linux-gnu`,
`aarch64-unknown-linux-gnu`, `aarch64-apple-darwin` and `x86_64-pc-windows-msvc`, with
`SHA256SUMS` and `latest.json` assets.

```bash
# one-line installer (Linux / macOS; verifies SHA-256, optional systemd --user unit)
curl -fsSL https://raw.githubusercontent.com/hhx465453939/MCP-Prism/main/scripts/install.sh | bash

# or with a mirror / explicit options
curl -fsSL https://raw.githubusercontent.com/hhx465453939/MCP-Prism/main/scripts/install.sh \
  | bash -s -- --mirror https://ghfast.top

# installed binary: check / apply / roll back
mcp-prism update --check
mcp-prism update --apply
mcp-prism update --rollback
```

- Checks the GitHub Releases feed (`MCP_PRISM_UPDATE_FEED` overrides it for mirrors/tests).
- Downloads through the primary URL or a configured mirror chain (`MCP_PRISM_GH_MIRRORS` /
  `GH_MIRRORS`), honouring proxy settings, and **aborts if SHA-256 does not match**.
- Atomic swap: download → verify → unpack to `<bin>.new` → keep `<bin>.prev` → rename into place.
  `--rollback` restores the exact previous bytes; `--force` allows re-applying the same version.
- `MCP_PRISM_AUTO_UPDATE=true` (default `false`) enables background apply; otherwise the 6-hour
  passive check only caches release metadata for the console banner and never restarts silently.
- The Console's **Settings & Updates** card exposes **Check Now**, **Update & Restart** and
  **Rollback to Previous**; `systemd --user` restarts are graceful (see `docs/DEPLOYMENT.md`).

---

## Why: the problems it solves

If you run AI agents (OpenClaw, Claude Code, Cursor, Claude Desktop, or your own runtime), you
have probably hit these walls:

| Pain | What it looks like | Cost |
|---|---|---|
| **Tool explosion** | 10 MCP servers ⇒ 100+ tool definitions in the prompt | Token burn, diluted model attention, higher latency |
| **Scattered credentials** | One API key per server, duplicated across client configs | One leaked config compromises everything; rotation means editing N places |
| **Configuration drift** | Multiple machines and agents each configured separately | Adding one source means N edits; version skew causes weird behaviour |
| **Transport mismatch** | stdio / SSE / streamable-http, each with its own quirks | Switching clients means fighting compatibility bugs |
| **Runaway quotas** | Many paid sources, quotas tracked nowhere | One source gets throttled (429) while others sit idle |
| **No observability** | Failures only visible in client logs | You cannot tell which source is slow, timing out, or rate-limited |

| Pain | What MCP Prism does |
|---|---|
| Tool explosion | Smart profile exposes 4 meta-tools + pinned tools on `/mcp`; `scoped` and `full` available per token; legacy `/mcp/{id}` stays intact |
| Scattered credentials | Upstream keys live only in the server's `.env`; clients get one Prism token |
| Configuration drift | One stdio provider list + one remote server list; change once, apply everywhere |
| Transport mismatch | One protocol outward (streamable HTTP + SSE); internally adapts stdio subprocesses and remote endpoints (including `Mcp-Session-Id` and transport-only fallback) |
| Runaway quotas | Per-provider RPM, per-token/per-client RPM (including per-token `rate_limit_rpm`), and response caching |
| No observability | `/health`, `/metrics`, `/api/v1/admin/*`, `mcp-prism doctor`, and the embedded Studio Console |

> **Design invariant — tool fidelity.** When proxying upstream tools, the original `description`
> and `inputSchema` are preserved verbatim (only a source prefix may be added). Aggregation must
> never make downstream agents misuse a tool.

---

## Deploy in 5 minutes

> `$PRISM_HOME` stands for your install directory; replace it with your actual path.

### 1. Install

**Option A — prebuilt release (recommended):**

```bash
curl -fsSL https://raw.githubusercontent.com/hhx465453939/MCP-Prism/main/scripts/install.sh | bash
```

The installer picks the release asset for your platform, verifies the SHA-256, installs the
binary, and (optionally) sets up a `systemd --user` unit. See `scripts/install.sh --help`.

**Option B — build from source:**

| Requirement | Version | Purpose |
|---|---|---|
| Rust | stable 1.80+ | Build the service |
| Git | any | Fetch the source |
| Node.js + pnpm | Node 20+, pnpm 9+ | Build the embedded Next.js console (`frontend/out/`) |

```bash
export PRISM_HOME=/opt/mcp-prism
sudo mkdir -p "$PRISM_HOME" && sudo chown "$USER":"$USER" "$PRISM_HOME"
git clone https://github.com/hhx465453939/MCP-Prism.git "$PRISM_HOME"
cd "$PRISM_HOME"

pnpm --dir frontend install
pnpm --dir frontend build          # Next.js static export -> frontend/out/
CARGO_BUILD_JOBS=2 cargo build --release   # embed frontend/out/ into the binary
```

> On 8 GB RAM hosts, build the frontend and Rust sequentially and keep `CARGO_BUILD_JOBS=2`.
> If `frontend/out/` is missing, the build still succeeds with a placeholder page; the MCP/API
> service is unaffected.

### 2. Configure

```bash
cd "$PRISM_HOME"
cp .env.example .env

# Generate the two required secrets (never ship the example values)
H1=$(openssl rand -hex 32); H2=$(openssl rand -hex 32)
sed -i "s|^MCP_PRISM_HMAC_SECRET=.*|MCP_PRISM_HMAC_SECRET=$H1|" .env
sed -i "s|^MCP_PRISM_ENCRYPTION_KEY=.*|MCP_PRISM_ENCRYPTION_KEY=$H2|" .env

# Fill in only the upstream keys you actually own; unset providers become unavailable
```

Every option — server settings, token profiles, both provider formats (stdio JSON / remote),
proxy and timeout handling, `update`, `doctor`, caching — is documented in
**[`docs/CONFIGURATION.md`](docs/CONFIGURATION.md)**.

### 3. Run and verify

```bash
cd "$PRISM_HOME"
./target/release/mcp-prism serve
```

In another shell:

```bash
./target/release/mcp-prism doctor     # bind / listen / health / providers / firewall hints
curl -s http://127.0.0.1:8787/health  # expect {"status":"ok",...}
```

Open `http://<host>:10950` for the Studio Console (sign in with an admin token — on first start
with an empty token store one admin token is printed once to the log; read it from
`config/prism/tokens.json` or run `mcp-prism token list --reveal`).

### 4. Create a smart token and connect a client

```bash
# create a client token with the Smart profile (pin optional hot tools)
mcp-prism token create --kind client --label cursor-smart \
  --mode smart --pin pubmed__search

# print a ready-to-paste snippet for your client
mcp-prism connect cursor --host <host> --token-id <token-id>
```

Full token-profile flags (`--providers`, `--pin`, `--max-direct-tools`,
`--rate-limit-rpm`) are listed in `docs/CONFIGURATION.md` and `mcp-prism token create --help`.

### 5. Run as a systemd --user service (start on boot)

```bash
mkdir -p ~/.config/systemd/user
# Write ~/.config/systemd/user/mcp-prism.service (full unit in docs/DEPLOYMENT.md)
systemctl --user daemon-reload
systemctl --user enable --now mcp-prism
loginctl enable-linger "$USER"     # start at boot without an interactive login
```

A system-wide unit (`/etc/systemd/system/mcp-prism.service`) is also supported; see
`docs/DEPLOYMENT.md` for the full unit templates and firewall steps.

### 6. Upgrade

```bash
mcp-prism update --check       # compare current version with the latest GitHub Release
mcp-prism update --apply       # verify SHA-256, atomically swap binary, keep .prev
mcp-prism update --rollback    # restore .prev if needed
```

---

## Architecture

```text
Agent (MCP client) ── 1 URL + 1 token ──► http://<host>:8787/mcp
                                              │
                    ┌─────────────────────────▼─────────────────────────┐
                    │  MCP Prism (Rust, single binary)                  │
                    │  auth / TokenProfile / smart gateway / routing    │
                    │  adapters (stdio + remote) / cache / rate limit   │
                    │  embedded Next.js 15 Studio Console (:10950)      │
                    └─────────────────────────┬─────────────────────────┘
                                              │ multiple upstream APIs / MCP endpoints
                                              ▼
                    External sources (search / finance / academic / maps / government / social …)
```

Optional LLM-assisted routing only decides **where to query**; upstream payloads are merged and
returned directly, never re-generated by the routing model — lower latency, lower cost, no lossy
re-compression.

## Documentation

| Document | Contents |
|---|---|
| [`docs/CONFIGURATION.md`](docs/CONFIGURATION.md) | Every setting, `TokenProfile` fields, both provider formats, `fallback_url`/TLS-skip semantics, `doctor` & `update` env vars, troubleshooting |
| [`docs/DEPLOYMENT.md`](docs/DEPLOYMENT.md) | Release install / `install.sh`, `systemd --user`, firewall hints, Next.js panel asset verification, self-update on multiple hosts, container deployment |
| [`AGENTS.md`](AGENTS.md) · [`CLAUDE.md`](CLAUDE.md) | Architecture rules and conventions for contributors/AI agents |

## License

See [LICENSE](LICENSE).
