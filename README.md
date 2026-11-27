# MCP Prism

<p align="center">
  <img src="materials/mcp-prism-logo.png" alt="MCP Prism logo — a beam of light refracted into a spectrum of information sources" width="420">
</p>

<p align="center">
  <strong>A Rust MCP gateway that turns dozens of tool servers into one clean endpoint</strong><br/>
  <em>Tool-faithful passthrough · centralized credentials · context-efficient tool exposure</em>
</p>

<p align="center">
  <a href="README.zh-CN.md">中文文档</a> · <b>English</b>
</p>

---

## Where it fits: infrastructure for agent farms

MCP Prism is the **tool & data plane** of a multi-agent system. It answers one question:
*which external capabilities do my agents share, and how do they reach them safely?*

Running many agents at once (**an agent farm**) breaks down when every agent re-implements
provider plumbing: separate API keys, duplicated tool lists, per-agent rate limits, no shared
observability. The fix is architectural — split the control plane in two:

| Layer | Project | Responsibility |
|---|---|---|
| **Model / LLM integration** | [**Magpie**](https://github.com/yetone/magpie) | Model routing, provider keys, quotas, fallback — one gateway for LLM traffic |
| **Tool / data plane** | **MCP Prism** (this repo) | MCP server aggregation, tool surface, upstream data credentials, caching, rate limits |

Magpie manages *which model thinks*; MCP Prism manages *which tools it can act with*.
Agents then hold **no provider credentials and no duplicated tool configuration** —
adding the tenth agent costs almost nothing.

### Recommended setup (best practice)

1. **Deploy Magpie** for LLM traffic. Configure models, keys and fallbacks once.
2. **Deploy MCP Prism** for tool/data traffic. Configure upstream sources and credentials once.
3. **Point every agent** (Cursor, Claude Code, your own runtime) at both gateways.
4. **Scale out**: new agents inherit the full model and tool capability immediately —
   no per-agent credential or tool wiring.

> Both gateways bind to loopback by default. Expose them deliberately (reverse proxy +
> authentication), and keep upstream credentials on the server side only.

---

## Why: the problems it solves

If you run AI agents (Cursor, Claude Code, Claude Desktop, or your own runtime), you have probably hit these walls:

| Pain | What it looks like | Cost |
|---|---|---|
| **Tool explosion** | 10 MCP servers ⇒ 100+ tool definitions in the prompt | Token burn, diluted model attention, higher latency |
| **Scattered credentials** | One API key per server, duplicated across client configs | One leaked or committed config compromises everything; rotation means editing N places |
| **Configuration drift** | Multiple machines and agents each configured separately | Adding one data source means N edits; version skew causes weird behavior |
| **Transport mismatch** | stdio / SSE / streamable-http, each with its own quirks | Switching clients means fighting compatibility bugs |
| **Runaway quotas** | Many paid sources, quotas tracked nowhere | One source gets throttled (429) while others sit idle |
| **No observability** | Failures only visible in client logs | You cannot tell which source is slow, timing out, or rate-limited |

**The idea:** collapse all the "each client solves it itself" problems into **one server-side concern**.

| Pain | What MCP Prism does |
|---|---|
| Tool explosion | Two tool surfaces: **per-provider** (`/mcp/{id}` exposes only that source's tools) and **aggregate** (`/mcp`, for clients that support lazy loading / tool search) |
| Scattered credentials | Upstream keys live only in the server's `.env`; clients get a single wrapped key |
| Configuration drift | One stdio provider list + one remote server list; change once, apply everywhere |
| Transport mismatch | One protocol outward (streamable HTTP); internally it adapts stdio subprocesses and remote endpoints |
| Runaway quotas | Per-provider RPM, per-client RPM, and response caching |
| No observability | `/health`, `/metrics`, `/api/v1/admin/*`, plus a built-in admin console |

> **Design invariant — tool fidelity.** When proxying upstream tools, the original `description` and `inputSchema` are preserved verbatim (only a source prefix may be added). Aggregation must never make downstream agents misuse a tool.

## Deploy (5 minutes, copy-paste ready)

> `$PRISM_HOME` stands for your install directory; replace it with your actual path.

### 1. Prerequisites

| Requirement | Version | Purpose |
|---|---|---|
| Rust | stable 1.80+ | Build the service |
| Git | any | Fetch the source |
| Node.js | 18+ | **Optional**, only to build the admin console |

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"
rustc --version && cargo --version
```

### 2. Fetch and build

```bash
export PRISM_HOME=/opt/mcp-prism
sudo mkdir -p "$PRISM_HOME" && sudo chown "$USER":"$USER" "$PRISM_HOME"
git clone <your-repo-url> "$PRISM_HOME"
cd "$PRISM_HOME"
cargo build --release -j2      # keep -j2 on low-memory machines
```

### 3. Configure

```bash
cd "$PRISM_HOME"
cp .env.example .env

# Generate the two required secrets (never ship the example values)
H1=$(openssl rand -hex 32); H2=$(openssl rand -hex 32)
sed -i "s|^MCP_PRISM_HMAC_SECRET=.*|MCP_PRISM_HMAC_SECRET=$H1|" .env
sed -i "s|^MCP_PRISM_ENCRYPTION_KEY=.*|MCP_PRISM_ENCRYPTION_KEY=$H2|" .env

# Fill in only the upstream keys you actually own; unset providers simply become unavailable
```

Every option — server settings, both provider formats (stdio JSON / remote base64), proxy and timeout handling, caching — is documented in **[`docs/CONFIGURATION.md`](docs/CONFIGURATION.md)**.

### 4. Verify by hand first

```bash
cd "$PRISM_HOME"
./target/release/mcp-prism serve
```

In another shell:

```bash
curl -s http://127.0.0.1:8787/health    # expect {"status":"ok",...}
```

Stop it with `Ctrl-C`; next step runs it as a service.

### 5. Run as a systemd service (start on boot)

```bash
sudo tee /etc/systemd/system/mcp-prism.service > /dev/null <<'EOF'
[Unit]
Description=MCP Prism unified MCP gateway
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
WorkingDirectory=/opt/mcp-prism
ExecStart=/opt/mcp-prism/target/release/mcp-prism serve
# Interpreters used by stdio providers must be on PATH, or spawn fails with ENOENT
Environment=PATH=/usr/local/bin:/usr/bin:/bin:/usr/local/sbin:/usr/sbin:/sbin
Environment=HOME=/root
TimeoutStartSec=180
Restart=always
# Restart quickly after a crash: the port is bound before provider init,
# so a fresh start is reachable within milliseconds (CHG-20261126).
RestartSec=3
# Reap stdio child processes together with the service
KillMode=control-group
StandardOutput=journal
StandardError=journal

[Install]
WantedBy=multi-user.target
EOF

sudo systemctl daemon-reload
sudo systemctl enable --now mcp-prism
```

Prefer running as your own user (safer than root)? Use a **user-level** service:

```bash
mkdir -p ~/.config/systemd/user
# Put the same [Unit]/[Service]/[Install] blocks into ~/.config/systemd/user/mcp-prism.service,
# adjusting WorkingDirectory / ExecStart / HOME to your own paths.
systemctl --user daemon-reload
systemctl --user enable --now mcp-prism
loginctl enable-linger "$USER"     # required so the user service starts at boot without login
```

### 6. Confirm service and autostart

```bash
systemctl status mcp-prism --no-pager     # use --user for a user-level service
systemctl is-enabled mcp-prism            # expect: enabled
curl -s http://127.0.0.1:8787/health
journalctl -u mcp-prism -f                # follow logs
```

> The port starts listening **immediately** on boot; provider initialisation still takes tens of seconds
> (stdio children are handshaked sequentially, remote endpoints enumerated concurrently) but it happens
> *after* the bind, so connections made during that window queue in the kernel listen backlog and are
> served once init completes. Clients see a slow first response, not `ECONNREFUSED` / `fetch failed`.
> Client-side request timeout should therefore be >= 90s (e.g. 120s). Note that nothing is served
> from that backlog until init finishes — the first request may simply wait, it will not get a partial
> `tools/list`. If a provider fails to come up, it shows as `unavailable` after init rather than
> blocking the whole surface.

### 7. Connect a client

Two tool surfaces are available; pick by client capability:

| Endpoint | Tool naming | Use when |
|---|---|---|
| `http://127.0.0.1:8787/mcp/{provider_id}` | **Original names**, e.g. `pubmed_search` | Your client addresses tools as `server → tool`, or you want a small tool set per source |
| `http://127.0.0.1:8787/mcp` | `{provider}__{tool}` (aggregate) | Your client supports lazy loading / tool search and you want everything at once |

```json
{
  "mcpServers": {
    "prism-pubmed": { "url": "http://127.0.0.1:8787/mcp/pubmed" },
    "prism-all":    { "url": "http://127.0.0.1:8787/mcp" }
  }
}
```

> With `MCP_PRISM_REQUIRE_CLIENT_KEY=true`, issue a key via `/api/v1/admin/wrapped-keys` first and send it in the request headers (see `docs/DEPLOYMENT.md`).

### 8. Upgrade

```bash
cd "$PRISM_HOME" && git pull && cargo build --release -j2
sudo systemctl restart mcp-prism   # or: systemctl --user restart mcp-prism
```

## Architecture

```text
Agent (MCP client)
        │  MCP over HTTP
        ▼
┌──────────────────────────────────────────────┐
│  MCP Prism (Rust, single binary)             │
│  auth · rate limit · routing · adapters · cache│
└──────────────────────────────────────────────┘
        │  multiple upstream APIs / MCP endpoints
        ▼
External sources (search / finance / academic / maps / government / social …)
```

Optional LLM-assisted routing only decides **where to query**; upstream payloads are merged and returned directly, never re-generated by the routing model — lower latency, lower cost, no lossy re-compression.

## Documentation

| Document | Contents |
|---|---|
| [`docs/CONFIGURATION.md`](docs/CONFIGURATION.md) | Every setting, both provider formats, proxy/timeout pitfalls, troubleshooting table |
| [`docs/DEPLOYMENT.md`](docs/DEPLOYMENT.md) | Deployment details, admin console, operational notes |
| [`AGENTS.md`](AGENTS.md) · [`CLAUDE.md`](CLAUDE.md) | Architecture rules and conventions for contributors/AI agents |

## License

See [LICENSE](LICENSE).
