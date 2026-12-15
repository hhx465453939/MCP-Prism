#!/usr/bin/env bash
# MCP Prism installer / updater (CHG-20261215 M4 / ADR-6).
#
# Quick install (Linux / macOS; Windows via Git Bash):
#   curl -fsSL https://raw.githubusercontent.com/hhx465453939/MCP-Prism/main/scripts/install.sh | bash
#   bash scripts/install.sh [options]
#
# Options:
#   --version <ver>|latest   Release version to install (default: latest)
#   --mirror <url>           GitHub mirror prefix; repeatable, defaults to ghfast.top + hk.gh-proxy.com
#   --dir <install_dir>      Install directory (default: ~/.local/bin)
#   --systemd                Force installing/enabling the systemd --user unit
#   --no-systemd             Do not install the systemd --user unit
#   --dry-run                Print the plan without downloading or writing anything
#   -h, --help               Show this help
#
# Environment:
#   MCP_PRISM_GH_MIRRORS / GH_MIRRORS   Comma/space separated mirror prefixes
#   MCP_PRISM_UPDATE_FEED               Release API URL used to resolve "latest"
#   MCP_PRISM_PORT / MCP_PRISM_ADMIN_PORT   Ports shown in the firewall hint (default 8787 / 10950)

set -euo pipefail

REPO="hhx465453939/MCP-Prism"
DEFAULT_FEED="https://api.github.com/repos/${REPO}/releases/latest"
DEFAULT_MIRRORS="https://ghfast.top https://hk.gh-proxy.com"
SERVICE_NAME="mcp-prism.service"

VERSION="latest"
INSTALL_DIR="${HOME}/.local/bin"
SYSTEMD_MODE="auto"
DRY_RUN="false"
MIRROR_ARGS=""

usage() {
  cat <<'EOF'
MCP Prism installer / updater

Usage:
  install.sh [--version <ver>|latest] [--mirror <url>]... [--dir <install_dir>]
             [--systemd | --no-systemd] [--dry-run] [--help]

Options:
  --version <ver>|latest   Release version to install (default: latest)
  --mirror <url>           GitHub mirror prefix (repeatable; default: ghfast.top, hk.gh-proxy.com)
  --dir <install_dir>      Install directory (default: ~/.local/bin)
  --systemd                Force installing/enabling the systemd --user unit
  --no-systemd             Do not install the systemd --user unit
  --dry-run                Print the plan without downloading or writing anything
  -h, --help               Show this help

Environment:
  MCP_PRISM_GH_MIRRORS / GH_MIRRORS   Mirror prefixes (comma or whitespace separated)
  MCP_PRISM_UPDATE_FEED               Release API URL for "latest" resolution
  MCP_PRISM_PORT / MCP_PRISM_ADMIN_PORT   Ports shown in the firewall hint (8787 / 10950)
EOF
}

log() { printf '[install] %s\n' "$*"; }
warn() { printf '[install] WARN: %s\n' "$*" >&2; }
die() {
  printf '[install] ERROR: %s\n' "$*" >&2
  exit 1
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)
      [[ $# -ge 2 ]] || die "--version requires a value"
      VERSION="$2"
      shift 2
      ;;
    --version=*)
      VERSION="${1#*=}"
      shift
      ;;
    --mirror)
      [[ $# -ge 2 ]] || die "--mirror requires a value"
      MIRROR_ARGS="${MIRROR_ARGS} $2"
      shift 2
      ;;
    --mirror=*)
      MIRROR_ARGS="${MIRROR_ARGS} ${1#*=}"
      shift
      ;;
    --dir)
      [[ $# -ge 2 ]] || die "--dir requires a value"
      INSTALL_DIR="$2"
      shift 2
      ;;
    --dir=*)
      INSTALL_DIR="${1#*=}"
      shift
      ;;
    --systemd)
      SYSTEMD_MODE="on"
      shift
      ;;
    --no-systemd)
      SYSTEMD_MODE="off"
      shift
      ;;
    --dry-run)
      DRY_RUN="true"
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      usage >&2
      die "unknown argument: $1"
      ;;
  esac
done

case "$INSTALL_DIR" in
  "~")
    INSTALL_DIR="${HOME}"
    ;;
  "~/"*)
    INSTALL_DIR="${HOME}/${INSTALL_DIR#~/}"
    ;;
esac
INSTALL_DIR="${INSTALL_DIR%/}"
[[ -n "$INSTALL_DIR" ]] || die "install directory must not be empty"

resolve_mirrors() {
  local raw="${MIRROR_ARGS}"
  if [[ -z "${raw// /}" ]]; then
    raw="${MCP_PRISM_GH_MIRRORS:-${GH_MIRRORS:-}}"
  fi
  if [[ -z "${raw// /}" ]]; then
    raw="${DEFAULT_MIRRORS}"
  fi
  raw="${raw//,/ }"
  printf '%s' "$raw"
}
MIRRORS="$(resolve_mirrors)"

detect_target() {
  local os arch
  os="$(uname -s)"
  arch="$(uname -m)"
  case "$os" in
    Linux) os="linux" ;;
    Darwin) os="darwin" ;;
    MINGW*|MSYS*|CYGWIN*) os="windows" ;;
    *) die "unsupported OS: ${os} (supported: Linux, macOS, Windows via Git Bash)" ;;
  esac
  case "$arch" in
    x86_64|amd64) arch="x86_64" ;;
    aarch64|arm64) arch="aarch64" ;;
    *) die "unsupported CPU architecture: ${arch}" ;;
  esac
  case "${os}-${arch}" in
    linux-x86_64) printf '%s' "x86_64-unknown-linux-gnu" ;;
    linux-aarch64) printf '%s' "aarch64-unknown-linux-gnu" ;;
    darwin-aarch64) printf '%s' "aarch64-apple-darwin" ;;
    windows-x86_64) printf '%s' "x86_64-pc-windows-msvc" ;;
    *) die "unsupported platform: ${os}/${arch} (prebuilt: linux x86_64/aarch64, macOS arm64, Windows x86_64)" ;;
  esac
}

normalize_version() {
  local value="$1"
  value="${value#v}"
  value="${value#V}"
  printf '%s' "$value"
}

resolve_latest() {
  local feed="${MCP_PRISM_UPDATE_FEED:-${DEFAULT_FEED}}"
  local body tag
  command -v curl >/dev/null 2>&1 || die "curl is required to resolve the latest release"
  log "resolving latest release from ${feed}"
  body="$(curl -fsSL --retry 3 --retry-delay 1 --connect-timeout 15 --max-time 60 "$feed" 2>/dev/null || true)"
  [[ -n "$body" ]] || die "failed to fetch release metadata from ${feed}; pass --version <ver> or set MCP_PRISM_UPDATE_FEED"
  tag="$(printf '%s\n' "$body" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | sed -n '1p')"
  [[ -n "$tag" ]] || die "could not parse tag_name from ${feed}"
  normalize_version "$tag"
}

VERSION="$(normalize_version "$VERSION")"
if [[ "$VERSION" == "latest" || -z "$VERSION" ]]; then
  VERSION="$(resolve_latest)"
fi
[[ -n "$VERSION" ]] || die "could not determine a release version"
case "$VERSION" in
  *[!0-9A-Za-z.+-]*) die "invalid version string: ${VERSION}" ;;
esac
TAG="v${VERSION}"

TARGET="$(detect_target)"
case "$TARGET" in
  *windows*)
    ARCHIVE_EXT="zip"
    BIN_NAME="mcp-prism.exe"
    ;;
  *)
    ARCHIVE_EXT="tar.gz"
    BIN_NAME="mcp-prism"
    ;;
esac

ASSET="mcp-prism-v${VERSION}-${TARGET}.${ARCHIVE_EXT}"
RELEASE_BASE="https://github.com/${REPO}/releases/download/${TAG}"
ASSET_URL="${RELEASE_BASE}/${ASSET}"
SUMS_URL="${RELEASE_BASE}/SHA256SUMS"
DEST="${INSTALL_DIR}/${BIN_NAME}"

if [[ "$DRY_RUN" == "true" ]]; then
  log "dry-run: no files will be downloaded or written"
  printf '  target:      %s\n' "$TARGET"
  printf '  version:     %s (tag %s)\n' "$VERSION" "$TAG"
  printf '  asset:       %s\n' "$ASSET"
  printf '  asset URL:   %s\n' "$ASSET_URL"
  printf '  sums URL:    %s\n' "$SUMS_URL"
  printf '  mirrors:     %s\n' "${MIRRORS:-<none>}"
  printf '  install dir: %s\n' "$INSTALL_DIR"
  printf '  binary:      %s\n' "$DEST"
  printf '  systemd:     %s\n' "$SYSTEMD_MODE"
  exit 0
fi

command -v curl >/dev/null 2>&1 || die "curl is required"
command -v tar >/dev/null 2>&1 || die "tar is required"

TMP_DIR=""
cleanup() {
  if [[ -n "${TMP_DIR}" && -d "${TMP_DIR}" ]]; then
    rm -rf "${TMP_DIR}"
  fi
}
trap cleanup EXIT
TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/mcp-prism-install.XXXXXX")"
mkdir -p "${TMP_DIR}/extract"

candidate_urls() {
  local url="$1" mirror out=""
  for mirror in $MIRRORS; do
    mirror="${mirror%/}"
    [[ -n "$mirror" ]] || continue
    out="${out} ${mirror}/${url}"
  done
  out="${out} ${url}"
  printf '%s' "$out"
}

download_with_fallback() {
  local url="$1" output="$2" candidates candidate
  candidates="$(candidate_urls "$url")"
  for candidate in $candidates; do
    if curl -fL --retry 4 --retry-delay 2 --retry-connrefused --connect-timeout 15 --max-time 600 -o "$output" "$candidate" 2>/dev/null; then
      if [[ -s "$output" ]]; then
        log "downloaded $(basename "$output") via ${candidate}"
        return 0
      fi
    fi
    warn "download failed: ${candidate}"
    rm -f "$output"
  done
  return 1
}

sha256_of() {
  local file="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$file" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$file" | awk '{print $1}'
  else
    die "need sha256sum or shasum to verify downloads"
  fi
}

log "installing MCP Prism v${VERSION} (${TARGET}) into ${INSTALL_DIR}"
if ! download_with_fallback "$ASSET_URL" "${TMP_DIR}/${ASSET}"; then
  die "failed to download ${ASSET} from all mirrors and GitHub origin"
fi
if ! download_with_fallback "$SUMS_URL" "${TMP_DIR}/SHA256SUMS"; then
  die "failed to download SHA256SUMS; refusing to install an unverified binary"
fi

EXPECTED="$(awk -v name="$ASSET" '$2 == name || $2 == "*" name { print tolower($1); exit }' "${TMP_DIR}/SHA256SUMS")"
[[ -n "$EXPECTED" ]] || die "SHA256SUMS has no entry for ${ASSET}"
ACTUAL="$(sha256_of "${TMP_DIR}/${ASSET}" | tr 'A-F' 'a-f')"
if [[ "$ACTUAL" != "$EXPECTED" ]]; then
  die "sha256 mismatch for ${ASSET}: expected ${EXPECTED}, got ${ACTUAL}"
fi
log "sha256 verified: ${ACTUAL}"

if [[ "$ARCHIVE_EXT" == "zip" ]]; then
  if command -v unzip >/dev/null 2>&1 && unzip -q -o "${TMP_DIR}/${ASSET}" -d "${TMP_DIR}/extract" 2>/dev/null; then
    :
  elif tar -xf "${TMP_DIR}/${ASSET}" -C "${TMP_DIR}/extract" 2>/dev/null; then
    :
  else
    die "failed to extract ${ASSET} (need unzip or bsdtar)"
  fi
else
  tar -xzf "${TMP_DIR}/${ASSET}" -C "${TMP_DIR}/extract" || die "failed to extract ${ASSET}"
fi

FOUND="$(find "${TMP_DIR}/extract" -type f \( -name "mcp-prism" -o -name "mcp-prism.exe" \) -print -quit 2>/dev/null || true)"
if [[ -z "$FOUND" || ! -f "$FOUND" ]]; then
  die "archive ${ASSET} does not contain an mcp-prism binary"
fi

mkdir -p "$INSTALL_DIR"
if [[ -f "$DEST" ]]; then
  cp -p "$DEST" "${DEST}.prev"
  log "backed up existing binary to ${DEST}.prev"
fi
cp "$FOUND" "${DEST}.new"
chmod 0755 "${DEST}.new"
mv -f "${DEST}.new" "$DEST"
log "installed ${DEST}"

systemd_user_ready() {
  [[ "$(uname -s)" == "Linux" ]] || return 1
  command -v systemctl >/dev/null 2>&1 || return 1
  systemctl --user show-environment >/dev/null 2>&1
}

setup_systemd() {
  local unit_dir="${HOME}/.config/systemd/user"
  local unit="${unit_dir}/${SERVICE_NAME}"
  mkdir -p "$unit_dir"
  cat > "$unit" <<EOF
[Unit]
Description=MCP Prism unified MCP gateway
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
WorkingDirectory=%h
ExecStart="${DEST}" serve
EnvironmentFile=-%h/.config/mcp-prism/.env
Environment=PATH=%h/.local/bin:/usr/local/bin:/usr/bin:/bin
TimeoutStartSec=180
Restart=on-failure
RestartSec=3
KillMode=control-group

[Install]
WantedBy=default.target
EOF
  log "wrote systemd unit: ${unit}"
  systemctl --user daemon-reload
  systemctl --user enable --now "$SERVICE_NAME"
  systemctl --user try-restart "$SERVICE_NAME" || warn "try-restart failed; check 'systemctl --user status ${SERVICE_NAME}'"
  log "systemd --user service ${SERVICE_NAME} enabled"
}

case "$SYSTEMD_MODE" in
  off)
    log "skipping systemd --user unit (--no-systemd)"
    ;;
  on)
    if systemd_user_ready; then
      setup_systemd
    else
      warn "systemd --user is not available; skipping unit installation (--systemd requested)"
    fi
    ;;
  auto)
    if systemd_user_ready; then
      setup_systemd
    else
      log "systemd --user not detected; skipping unit installation (pass --systemd to force)"
    fi
    ;;
esac

PORT="${MCP_PRISM_PORT:-8787}"
ADMIN_PORT="${MCP_PRISM_ADMIN_PORT:-10950}"
cat <<EOF

[install] Done: ${DEST}
[install] Firewall hint (not modified automatically):
  MCP Prism listens on :${PORT} (MCP/API) and :${ADMIN_PORT} (admin panel) by default.
  Only allow private LAN ranges; never expose these ports to the public internet without
  token auth + TLS/reverse proxy. Example (ufw; replace <private-subnet> with your own LAN CIDR):
    sudo ufw allow from <private-subnet> to any port ${PORT} proto tcp
    sudo ufw allow from <private-subnet> to any port ${ADMIN_PORT} proto tcp
[install] Next: ${DEST} update --check
EOF
