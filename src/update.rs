//! GitHub Releases 自更新引擎（CHG-20261215 M4 / ADR-6）。
//!
//! 流程：检查 GitHub Releases → 选择平台资产（`latest.json` 优先，否则按命名 +
//! `SHA256SUMS`）→ 镜像/代理回退下载 → 严格 SHA-256 校验 → 解包 → 原子替换
//! （旧二进制备份为 `<bin>.prev`）→ 可选 `systemd --user` 重启；`rollback` 反向恢复。
//!
//! 所有网络/文件逻辑都接受显式参数（[`UpdateOptions`]）；环境变量只在
//! [`UpdateOptions::from_env`] 这一层读取，便于测试注入 mock feed、镜像和临时二进制路径。
//! 任何校验失败都不会触碰现有二进制。

use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tracing::{info, warn};

use crate::{
    config::{env_bool, env_first},
    error::{AppError, AppResult},
};

/// GitHub 仓库（`owner/repo`）。
pub const GITHUB_REPO: &str = "hhx465453939/MCP-Prism";
/// 默认 GitHub Releases latest 接口；可用 `MCP_PRISM_UPDATE_FEED` 覆盖（测试/镜像）。
pub const DEFAULT_FEED_URL: &str =
    "https://api.github.com/repos/hhx465453939/MCP-Prism/releases/latest";
/// 默认 GitHub 下载镜像（逗号/空白分隔，可用 `MCP_PRISM_GH_MIRRORS` / `GH_MIRRORS` 覆盖）。
pub const DEFAULT_MIRRORS: [&str; 2] = ["https://ghfast.top", "https://hk.gh-proxy.com"];
/// `systemd --user` 服务名（可用 `MCP_PRISM_RESTART_SERVICE` 覆盖）。
pub const DEFAULT_RESTART_SERVICE: &str = "mcp-prism.service";
/// 默认被动检查周期：6 小时（可用 `MCP_PRISM_UPDATE_CHECK_INTERVAL_SECS` 覆盖，0 关闭）。
pub const DEFAULT_CHECK_INTERVAL_SECS: u64 = 6 * 60 * 60;
/// 发布清单资产名。
pub const LATEST_JSON_ASSET: &str = "latest.json";
/// 校验和资产名。
pub const SHA256SUMS_ASSET: &str = "SHA256SUMS";

// ---------------------------------------------------------------------------
// 环境变量（顶层包装；测试直接注入 UpdateOptions）
// ---------------------------------------------------------------------------

/// `MCP_PRISM_UPDATE_DISABLED=true` 时完全禁用自更新（不检查、不下载、不自动应用）。
pub fn updates_disabled() -> bool {
    env_bool(&["MCP_PRISM_UPDATE_DISABLED"]).unwrap_or(false)
}

/// `MCP_PRISM_AUTO_UPDATE=true` 时被动检查发现更新后自动应用（默认只缓存）。
pub fn auto_update_enabled() -> bool {
    env_bool(&["MCP_PRISM_AUTO_UPDATE"]).unwrap_or(false)
}

/// 被动检查周期（秒），默认 21600；`MCP_PRISM_UPDATE_CHECK_INTERVAL_SECS=0` 关闭。
pub fn default_check_interval_secs() -> u64 {
    env_first(&["MCP_PRISM_UPDATE_CHECK_INTERVAL_SECS"])
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_CHECK_INTERVAL_SECS)
}

/// Release feed URL：`MCP_PRISM_UPDATE_FEED` 覆盖，默认 GitHub API latest。
pub fn default_feed_url() -> String {
    env_first(&["MCP_PRISM_UPDATE_FEED"]).unwrap_or_else(|| DEFAULT_FEED_URL.to_string())
}

/// 重启服务名：`MCP_PRISM_RESTART_SERVICE` 覆盖，默认 `mcp-prism.service`。
pub fn default_restart_service() -> String {
    env_first(&["MCP_PRISM_RESTART_SERVICE"])
        .unwrap_or_else(|| DEFAULT_RESTART_SERVICE.to_string())
}

/// GitHub 镜像链：`MCP_PRISM_GH_MIRRORS` > `GH_MIRRORS`，逗号/空白分隔；默认 ghfast + hk.gh-proxy。
pub fn default_mirrors() -> Vec<String> {
    match env_first(&["MCP_PRISM_GH_MIRRORS", "GH_MIRRORS"]) {
        Some(raw) => split_mirrors(&raw),
        None => DEFAULT_MIRRORS.iter().map(|item| (*item).to_string()).collect(),
    }
}

fn split_mirrors(raw: &str) -> Vec<String> {
    raw.split(|character: char| character == ',' || character.is_whitespace())
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

/// 出站代理：`MCP_PRISM_HTTPS_PROXY` > `HTTPS_PROXY` > `ALL_PROXY`（含小写常见写法）。
pub fn default_proxy() -> Option<String> {
    env_first(&[
        "MCP_PRISM_HTTPS_PROXY",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
    ])
}

/// 当前二进制路径：`MCP_PRISM_BIN_PATH` 覆盖，默认 `current_exe()`。
pub fn default_binary_path() -> PathBuf {
    env_first(&["MCP_PRISM_BIN_PATH"])
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_exe().unwrap_or_else(|_| PathBuf::from("mcp-prism")))
}

// ---------------------------------------------------------------------------
// 目标平台与资产命名
// ---------------------------------------------------------------------------

/// 编译期目标三元组（与 Release workflow 的 matrix 对齐）。
pub fn compile_target() -> &'static str {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "x86_64-unknown-linux-gnu"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "aarch64-unknown-linux-gnu"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "aarch64-apple-darwin"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "x86_64-apple-darwin"
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        "x86_64-pc-windows-msvc"
    } else {
        "unknown-unknown-unknown"
    }
}

/// 当前目标：`MCP_PRISM_TARGET` 覆盖（测试/交叉发布），否则编译期平台。
pub fn current_target() -> String {
    env_first(&["MCP_PRISM_TARGET"]).unwrap_or_else(|| compile_target().to_string())
}

/// Windows 目标使用 `.zip`，其余平台使用 `.tar.gz`。
pub fn asset_extension(target: &str) -> &'static str {
    if target.contains("windows") {
        "zip"
    } else {
        "tar.gz"
    }
}

/// 去掉 `v` 前缀并 trim：`v0.2.1` → `0.2.1`。
pub fn normalize_version(version: &str) -> String {
    let trimmed = version.trim();
    trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed)
        .to_string()
}

/// 资产命名：`mcp-prism-v{ver}-{target}.tar.gz`（Windows `.zip`）。
pub fn asset_name(version: &str, target: &str) -> String {
    let version = normalize_version(version);
    format!(
        "mcp-prism-v{version}-{target}.{}",
        asset_extension(target)
    )
}

/// GitHub Release 资产下载 URL（不经镜像的原始地址）。
pub fn asset_download_url(version: &str, target: &str) -> String {
    let version = normalize_version(version);
    let asset = asset_name(&version, target);
    format!("https://github.com/{GITHUB_REPO}/releases/download/v{version}/{asset}")
}

// ---------------------------------------------------------------------------
// SemVer（不引入新 crate）
// ---------------------------------------------------------------------------

/// 解析后的语义化版本；`pre` 为 pre-release 标识符列表（空 = 正式版）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Vec<String>,
}

impl SemVer {
    fn precedence_cmp(&self, other: &Self) -> std::cmp::Ordering {
        let core = (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch));
        if core != std::cmp::Ordering::Equal {
            return core;
        }
        match (self.pre.is_empty(), other.pre.is_empty()) {
            (true, true) => std::cmp::Ordering::Equal,
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            (false, false) => {
                for (left, right) in self.pre.iter().zip(other.pre.iter()) {
                    let ordering = compare_prerelease_identifier(left, right);
                    if ordering != std::cmp::Ordering::Equal {
                        return ordering;
                    }
                }
                self.pre.len().cmp(&other.pre.len())
            }
        }
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.precedence_cmp(other)
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease_identifier(left: &str, right: &str) -> std::cmp::Ordering {
    match (left.parse::<u64>(), right.parse::<u64>()) {
        (Ok(left), Ok(right)) => left.cmp(&right),
        (Ok(_), Err(_)) => std::cmp::Ordering::Less,
        (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
        (Err(_), Err(_)) => left.cmp(right),
    }
}

/// 解析 semver：支持 `v` 前缀、`pre-release`、`+build`（build 不参与比较）。
pub fn parse_semver(input: &str) -> Option<SemVer> {
    let trimmed = input.trim();
    let without_prefix = normalize_version(trimmed);
    let without_prefix = without_prefix.trim();
    if without_prefix.is_empty() {
        return None;
    }
    let core_and_pre = match without_prefix.split_once('+') {
        Some((left, build)) => {
            if build.is_empty() {
                return None;
            }
            left
        }
        None => without_prefix,
    };
    let (core, pre_raw) = match core_and_pre.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (core_and_pre, None),
    };
    let mut parts = core.split('.');
    let major = parse_numeric_component(parts.next()?)?;
    let minor = parse_numeric_component(parts.next()?)?;
    let patch = parse_numeric_component(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    let mut pre = Vec::new();
    if let Some(pre_raw) = pre_raw {
        if pre_raw.is_empty() {
            return None;
        }
        for identifier in pre_raw.split('.') {
            if identifier.is_empty()
                || !identifier
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '-')
            {
                return None;
            }
            pre.push(identifier.to_string());
        }
    }
    Some(SemVer {
        major,
        minor,
        patch,
        pre,
    })
}

fn parse_numeric_component(value: &str) -> Option<u64> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if value.len() > 1 && value.starts_with('0') {
        return None;
    }
    value.parse::<u64>().ok()
}

/// 候选版本是否比当前版本新（解析失败视为不更新）。
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_semver(candidate), parse_semver(current)) {
        (Some(candidate), Some(current)) => candidate > current,
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// SHA-256 与清单解析
// ---------------------------------------------------------------------------

/// 字节串的 SHA-256（小写 hex）。
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn sha256_file(path: &Path) -> AppResult<String> {
    let mut file = fs::File::open(path)
        .map_err(|error| AppError::Internal(format!("open {}: {error}", path.display())))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| AppError::Internal(format!("read {}: {error}", path.display())))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// 规范化 SHA-256 hex（64 位十六进制，小写）；不合法返回 `None`。
pub fn normalize_sha256(raw: &str) -> Option<String> {
    let value = raw.trim();
    let value = value.strip_prefix("sha256:").unwrap_or(value);
    if value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Some(value.to_ascii_lowercase())
    } else {
        None
    }
}

/// 解析 `SHA256SUMS` 文本（`<hex>  <filename>`，允许 `*filename` 二进制标记与 `#` 注释）。
pub fn parse_sha256sums(text: &str) -> BTreeMap<String, String> {
    let mut sums = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let (Some(hash), Some(name)) = (parts.next(), parts.next()) else {
            continue;
        };
        let Some(hash) = normalize_sha256(hash) else {
            continue;
        };
        let name = name.trim_start_matches('*').trim();
        if name.is_empty() {
            continue;
        }
        sums.insert(name.to_string(), hash);
    }
    sums
}

fn lookup_checksum<'a>(sums: &'a BTreeMap<String, String>, filename: &str) -> Option<&'a str> {
    if let Some(hash) = sums.get(filename) {
        return Some(hash.as_str());
    }
    let basename = filename.rsplit('/').next().unwrap_or(filename);
    sums.get(basename).map(String::as_str)
}

// ---------------------------------------------------------------------------
// 镜像链与 HTTP
// ---------------------------------------------------------------------------

/// 为 GitHub URL 生成候选下载地址：先每个镜像的 `{mirror}/https://github.com/...`，最后原始 URL。
/// 非 GitHub URL 不做镜像改写。
pub fn mirror_candidate_urls(url: &str, mirrors: &[String]) -> Vec<String> {
    let mut candidates = Vec::new();
    let is_github = url.starts_with("https://github.com/") || url.starts_with("http://github.com/");
    if is_github {
        for mirror in mirrors {
            let mirror = mirror.trim().trim_end_matches('/');
            if mirror.is_empty() {
                continue;
            }
            let candidate = format!("{mirror}/{url}");
            if !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
    }
    if !candidates.iter().any(|candidate| candidate == url) {
        candidates.push(url.to_string());
    }
    candidates
}

/// 构建更新器 HTTP 客户端（UA 必需；显式代理或显式直连，避免环境代理隐式干扰）。
pub fn build_http_client(options: &UpdateOptions) -> AppResult<Client> {
    let mut builder = Client::builder()
        .user_agent(format!("mcp-prism-updater/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300));
    match options
        .proxy
        .as_deref()
        .map(str::trim)
        .filter(|proxy| !proxy.is_empty())
    {
        Some(proxy) => {
            builder = builder.proxy(reqwest::Proxy::all(proxy)?);
        }
        None => {
            builder = builder.no_proxy();
        }
    }
    Ok(builder.build()?)
}

/// 依次尝试候选 URL，返回第一个 2xx 响应的 body；全部失败时汇总错误。
pub async fn download_first_success(client: &Client, candidates: &[String]) -> AppResult<Vec<u8>> {
    let mut failures = Vec::new();
    for candidate in candidates {
        match client.get(candidate).send().await {
            Ok(response) => {
                let status = response.status();
                if status.is_success() {
                    match response.bytes().await {
                        Ok(bytes) => return Ok(bytes.to_vec()),
                        Err(error) => failures.push(format!("{candidate}: {error}")),
                    }
                } else {
                    failures.push(format!("{candidate}: HTTP {status}"));
                }
            }
            Err(error) => failures.push(format!("{candidate}: {error}")),
        }
    }
    Err(AppError::Http(format!(
        "all download candidates failed: {}",
        failures.join("; ")
    )))
}

async fn fetch_bytes(client: &Client, url: &str, mirrors: &[String]) -> AppResult<Vec<u8>> {
    let candidates = mirror_candidate_urls(url, mirrors);
    download_first_success(client, &candidates).await
}

// ---------------------------------------------------------------------------
// Release 解析
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
struct ReleaseInfo {
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    assets: Vec<ReleaseAsset>,
}

#[derive(Debug, Clone, Deserialize)]
struct ReleaseAsset {
    #[serde(default)]
    name: String,
    #[serde(default)]
    browser_download_url: String,
}

#[derive(Debug, Clone, Deserialize)]
struct LatestManifest {
    #[serde(default)]
    version: String,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    assets: BTreeMap<String, LatestManifestAsset>,
}

#[derive(Debug, Clone, Deserialize)]
struct LatestManifestAsset {
    #[serde(default)]
    filename: String,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    sha256: String,
}

#[derive(Debug, Clone)]
struct ResolvedRelease {
    version: String,
    notes: Option<String>,
    release_url: Option<String>,
    asset_name: String,
    download_url: String,
    sha256: Option<String>,
    #[allow(dead_code)]
    checksum_source: Option<String>,
}

fn find_sha256sums_asset(release: &ReleaseInfo) -> Option<&ReleaseAsset> {
    release.assets.iter().find(|asset| {
        let name = asset.name.trim();
        name.eq_ignore_ascii_case(SHA256SUMS_ASSET)
            || name.eq_ignore_ascii_case("SHA256SUMS.txt")
            || name.to_ascii_uppercase().starts_with("SHA256SUMS")
    })
}

fn resolve_manifest_asset_url(
    manifest_url: Option<&str>,
    release: &ReleaseInfo,
    tag: &str,
    filename: &str,
) -> String {
    if let Some(url) = manifest_url.map(str::trim).filter(|url| {
        url.starts_with("https://") || url.starts_with("http://")
    }) {
        return url.to_string();
    }
    if let Some(asset) = release.assets.iter().find(|asset| asset.name == filename)
        && !asset.browser_download_url.trim().is_empty()
    {
        return asset.browser_download_url.trim().to_string();
    }
    format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}/{filename}")
}

async fn resolve_release(client: &Client, options: &UpdateOptions) -> AppResult<ResolvedRelease> {
    let feed_bytes = fetch_bytes(client, &options.feed_url, &options.mirrors).await?;
    let release: ReleaseInfo = serde_json::from_slice(&feed_bytes)
        .map_err(|error| AppError::Provider(format!("invalid release feed JSON: {error}")))?;
    let tag = release.tag_name.trim();
    if tag.is_empty() {
        return Err(AppError::Provider(
            "release feed has no tag_name".to_string(),
        ));
    }
    let tag_version = normalize_version(tag);
    if parse_semver(&tag_version).is_none() {
        return Err(AppError::Provider(format!(
            "release tag {tag:?} is not a valid semver version"
        )));
    }
    let release_url = release
        .html_url
        .clone()
        .filter(|url| !url.trim().is_empty())
        .or_else(|| Some(format!("https://github.com/{GITHUB_REPO}/releases/tag/{tag}")));
    let release_notes = release.body.clone().filter(|body| !body.trim().is_empty());

    // 1) 优先 latest.json（release 资产）：包含 version/notes/逐 target 的 filename/url/sha256。
    if let Some(manifest_asset) = release
        .assets
        .iter()
        .find(|asset| asset.name.trim().eq_ignore_ascii_case(LATEST_JSON_ASSET))
    {
        match fetch_bytes(
            client,
            &manifest_asset.browser_download_url,
            &options.mirrors,
        )
        .await
        {
            Ok(bytes) => match serde_json::from_slice::<LatestManifest>(&bytes) {
                Ok(manifest) => {
                    if let Some(entry) = manifest.assets.get(&options.target) {
                        let manifest_version = normalize_version(&manifest.version);
                        let version = if parse_semver(&manifest_version).is_some() {
                            manifest_version
                        } else {
                            tag_version.clone()
                        };
                        if let Some(sha256) = normalize_sha256(&entry.sha256) {
                            let filename = if entry.filename.trim().is_empty() {
                                asset_name(&version, &options.target)
                            } else {
                                entry.filename.trim().to_string()
                            };
                            let download_url = resolve_manifest_asset_url(
                                entry.url.as_deref(),
                                &release,
                                tag,
                                &filename,
                            );
                            let notes = manifest
                                .notes
                                .clone()
                                .filter(|notes| !notes.trim().is_empty())
                                .or_else(|| release_notes.clone());
                            return Ok(ResolvedRelease {
                                version,
                                notes,
                                release_url,
                                asset_name: filename,
                                download_url,
                                sha256: Some(sha256),
                                checksum_source: Some(LATEST_JSON_ASSET.to_string()),
                            });
                        }
                        warn!(
                            target = %options.target,
                            "latest.json entry has invalid sha256; falling back to SHA256SUMS"
                        );
                    } else {
                        warn!(
                            target = %options.target,
                            "latest.json has no entry for target; falling back to SHA256SUMS"
                        );
                    }
                }
                Err(error) => {
                    warn!(error = %error, "latest.json parse failed; falling back to SHA256SUMS");
                }
            },
            Err(error) => {
                warn!(error = %error, "latest.json download failed; falling back to SHA256SUMS");
            }
        }
    }

    // 2) 经典路径：按命名匹配资产 + SHA256SUMS 校验来源。
    let version = tag_version;
    let filename = asset_name(&version, &options.target);
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name == filename)
        .ok_or_else(|| {
            let available: Vec<&str> = release
                .assets
                .iter()
                .map(|asset| asset.name.as_str())
                .collect();
            AppError::Provider(format!(
                "release {tag} has no asset {filename} for target {}; available: {}",
                options.target,
                available.join(", ")
            ))
        })?;
    let download_url = asset.browser_download_url.trim();
    if download_url.is_empty() {
        return Err(AppError::Provider(format!(
            "release asset {filename} has no browser_download_url"
        )));
    }

    let mut sha256 = None;
    let mut checksum_source = None;
    if let Some(sums_asset) = find_sha256sums_asset(&release) {
        let bytes = fetch_bytes(
            client,
            &sums_asset.browser_download_url,
            &options.mirrors,
        )
        .await?;
        let text = String::from_utf8_lossy(&bytes);
        let sums = parse_sha256sums(&text);
        if let Some(hash) = lookup_checksum(&sums, &filename) {
            sha256 = Some(hash.to_string());
            checksum_source = Some(sums_asset.name.clone());
        }
    }

    Ok(ResolvedRelease {
        version,
        notes: release_notes,
        release_url,
        asset_name: filename,
        download_url: download_url.to_string(),
        sha256,
        checksum_source,
    })
}

// ---------------------------------------------------------------------------
// 公开数据类型
// ---------------------------------------------------------------------------

/// 自更新状态（缓存于 [`UpdateManager`]，供 Web 面板/CLI 读取）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UpdateStatus {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub release_notes: Option<String>,
    pub release_url: Option<String>,
    pub checked_at: Option<String>,
    pub last_error: Option<String>,
    pub binary_path: String,
    pub can_rollback: bool,
    pub auto_update: bool,
}

/// `--apply` / `--rollback` / 管理 API 的返回结果。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UpdateApplyResult {
    pub ok: bool,
    pub from: String,
    pub to: String,
    pub message: String,
    pub restarting: bool,
}

/// 一次检查的完整结果（含选中的资产生成信息，供 CLI `--check` 展示）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseCheck {
    pub status: UpdateStatus,
    pub target: String,
    pub asset_name: Option<String>,
    pub download_url: Option<String>,
    pub sha256: Option<String>,
}

/// 更新后的重启策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestartMode {
    /// 不尝试重启（测试 / 仅落盘）。
    None,
    /// 同步执行 `systemctl --user try-restart <service>`（CLI `update --apply`）。
    Blocking,
    /// spawn 延迟 1 秒后 `systemctl --user restart <service>`（Web 管理 API）。
    Deferred,
}

/// 更新引擎的显式配置（环境变量由 [`UpdateOptions::from_env`] 读取）。
#[derive(Debug, Clone)]
pub struct UpdateOptions {
    pub feed_url: String,
    pub mirrors: Vec<String>,
    pub target: String,
    pub binary_path: PathBuf,
    pub current_version: String,
    pub proxy: Option<String>,
    pub restart_service: String,
    pub restart_mode: RestartMode,
    pub dry_run: bool,
    pub auto_update: bool,
    pub disabled: bool,
}

impl UpdateOptions {
    /// 从环境变量读取全部选项（唯一读取 env 的入口）。
    pub fn from_env() -> Self {
        Self {
            feed_url: default_feed_url(),
            mirrors: default_mirrors(),
            target: current_target(),
            binary_path: default_binary_path(),
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            proxy: default_proxy(),
            restart_service: default_restart_service(),
            restart_mode: RestartMode::Deferred,
            dry_run: false,
            auto_update: auto_update_enabled(),
            disabled: updates_disabled(),
        }
    }
}

impl Default for UpdateOptions {
    fn default() -> Self {
        Self::from_env()
    }
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

// ---------------------------------------------------------------------------
// 检查
// ---------------------------------------------------------------------------

/// 检查更新并返回完整结果（网络/解析失败返回 `Err`，不做缓存）。
pub async fn check_release(options: &UpdateOptions) -> AppResult<ReleaseCheck> {
    if options.disabled {
        return Err(AppError::Validation(
            "updates are disabled by MCP_PRISM_UPDATE_DISABLED".to_string(),
        ));
    }
    let client = build_http_client(options)?;
    let resolved = resolve_release(&client, options).await?;
    let update_available = is_newer(&resolved.version, &options.current_version);
    let status = UpdateStatus {
        current_version: options.current_version.clone(),
        latest_version: Some(resolved.version.clone()),
        update_available,
        release_notes: resolved.notes.clone(),
        release_url: resolved.release_url.clone(),
        checked_at: Some(now_rfc3339()),
        last_error: None,
        binary_path: options.binary_path.to_string_lossy().into_owned(),
        can_rollback: prev_path(&options.binary_path).exists(),
        auto_update: options.auto_update,
    };
    Ok(ReleaseCheck {
        status,
        target: options.target.clone(),
        asset_name: Some(resolved.asset_name),
        download_url: Some(resolved.download_url),
        sha256: resolved.sha256,
    })
}

/// 检查更新，只返回 [`UpdateStatus`]。
pub async fn check_update(options: &UpdateOptions) -> AppResult<UpdateStatus> {
    Ok(check_release(options).await?.status)
}

// ---------------------------------------------------------------------------
// 路径与原子替换辅助
// ---------------------------------------------------------------------------

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut raw = path.as_os_str().to_os_string();
    raw.push(suffix);
    PathBuf::from(raw)
}

fn prev_path(binary: &Path) -> PathBuf {
    with_suffix(binary, ".prev")
}

fn ensure_parent_dir(binary: &Path) -> AppResult<()> {
    if let Some(parent) = binary.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|error| AppError::Internal(format!("create {}: {error}", parent.display())))?;
    }
    Ok(())
}

fn remove_if_exists(path: &Path) -> AppResult<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(AppError::Internal(format!(
            "remove {}: {error}",
            path.display()
        ))),
    }
}

#[cfg(unix)]
fn set_executable(path: &Path) -> AppResult<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .map_err(|error| AppError::Internal(format!("chmod 0755 {}: {error}", path.display())))
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) -> AppResult<()> {
    Ok(())
}

/// 解包临时目录（Drop 时清理）。
struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn create(prefix: &str) -> AppResult<Self> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "mcp-prism-{prefix}-{}-{nanos}-{sequence}",
            std::process::id()
        ));
        fs::create_dir_all(&path)
            .map_err(|error| AppError::Internal(format!("create {}: {error}", path.display())))?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn run_extract_tool(mut command: Command, label: &str) -> Result<(), String> {
    match command.output() {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => Err(format!(
            "{label} exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )),
        Err(error) => Err(format!("{label} failed to spawn: {error}")),
    }
}

fn ps_quote(path: &Path) -> String {
    path.to_string_lossy().replace('\'', "''")
}

fn extract_archive(archive: &Path, dest: &Path, is_zip: bool) -> AppResult<()> {
    if !is_zip {
        let mut command = Command::new("tar");
        command.arg("-xzf").arg(archive).arg("-C").arg(dest);
        return run_extract_tool(command, "tar -xzf").map_err(|error| {
            AppError::Internal(format!("failed to extract {}: {error}", archive.display()))
        });
    }

    let mut errors = Vec::new();
    if cfg!(windows) {
        let mut tar = Command::new("tar");
        tar.arg("-xf").arg(archive).arg("-C").arg(dest);
        match run_extract_tool(tar, "tar -xf") {
            Ok(()) => return Ok(()),
            Err(error) => errors.push(error),
        }
        let script = format!(
            "Expand-Archive -Force -LiteralPath '{}' -DestinationPath '{}'",
            ps_quote(archive),
            ps_quote(dest)
        );
        let mut powershell = Command::new("powershell");
        powershell.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
        match run_extract_tool(powershell, "Expand-Archive") {
            Ok(()) => return Ok(()),
            Err(error) => errors.push(error),
        }
    } else {
        let mut unzip = Command::new("unzip");
        unzip.arg("-o").arg("-q").arg(archive).arg("-d").arg(dest);
        match run_extract_tool(unzip, "unzip") {
            Ok(()) => return Ok(()),
            Err(error) => errors.push(error),
        }
        let mut tar = Command::new("tar");
        tar.arg("-xf").arg(archive).arg("-C").arg(dest);
        match run_extract_tool(tar, "tar -xf") {
            Ok(()) => return Ok(()),
            Err(error) => errors.push(error),
        }
    }
    Err(AppError::Internal(format!(
        "failed to extract {}: {}",
        archive.display(),
        errors.join("; ")
    )))
}

fn find_binary(root: &Path, expected: &str) -> Option<PathBuf> {
    let mut fallback = None;
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                if depth < 4 {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if name == expected {
                return Some(path);
            }
            if name == "mcp-prism" || name == "mcp-prism.exe" {
                fallback = Some(path);
            }
        }
    }
    fallback
}

/// 备份现有二进制为 `.prev`，再把 `.new` 原子换入。失败时尽力恢复原二进制。
fn atomic_replace(binary: &Path, new_binary: &Path) -> AppResult<()> {
    let prev = prev_path(binary);
    let had_existing = binary.exists();
    if had_existing {
        if prev.exists() {
            fs::remove_file(&prev).map_err(|error| {
                AppError::Internal(format!("remove stale backup {}: {error}", prev.display()))
            })?;
        }
        fs::rename(binary, &prev).map_err(|error| {
            AppError::Internal(format!(
                "backup {} -> {}: {error}",
                binary.display(),
                prev.display()
            ))
        })?;
    }
    match fs::rename(new_binary, binary) {
        Ok(()) => Ok(()),
        Err(error) => {
            if had_existing && prev.exists() && !binary.exists() {
                let _ = fs::rename(&prev, binary);
            }
            Err(AppError::Internal(format!(
                "install {} -> {}: {error}",
                new_binary.display(),
                binary.display()
            )))
        }
    }
}

fn install_verified_archive(
    download_path: &Path,
    asset_name: &str,
    options: &UpdateOptions,
) -> AppResult<()> {
    let temp = TempDir::create("unpack")?;
    let archive_path = temp.path().join(asset_name);
    fs::copy(download_path, &archive_path)
        .map_err(|error| AppError::Internal(format!("stage archive: {error}")))?;
    let extract_dir = temp.path().join("extract");
    fs::create_dir_all(&extract_dir)
        .map_err(|error| AppError::Internal(format!("create extract dir: {error}")))?;
    let is_zip = asset_name.ends_with(".zip");
    extract_archive(&archive_path, &extract_dir, is_zip)?;

    let expected = if options.target.contains("windows") {
        "mcp-prism.exe"
    } else {
        "mcp-prism"
    };
    let extracted = find_binary(&extract_dir, expected).ok_or_else(|| {
        AppError::Internal(format!(
            "archive {asset_name} does not contain {expected} (or mcp-prism fallback)"
        ))
    })?;
    let new_path = with_suffix(&options.binary_path, ".new");
    fs::copy(&extracted, &new_path).map_err(|error| {
        AppError::Internal(format!("write {}: {error}", new_path.display()))
    })?;
    set_executable(&new_path)?;
    let metadata = fs::metadata(&new_path)
        .map_err(|error| AppError::Internal(format!("stat {}: {error}", new_path.display())))?;
    if metadata.len() == 0 {
        let _ = fs::remove_file(&new_path);
        return Err(AppError::Internal(format!(
            "extracted binary for {asset_name} is empty"
        )));
    }
    atomic_replace(&options.binary_path, &new_path)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// 重启
// ---------------------------------------------------------------------------

fn manual_restart_note(service: &str) -> String {
    format!("restart required: `systemctl --user restart {service}` (or restart mcp-prism manually)")
}

/// `systemd --user` 是否可用（仅 Linux 且 user manager 可达）。
pub fn systemd_user_available() -> bool {
    #[cfg(target_os = "linux")]
    {
        Command::new("systemctl")
            .args(["--user", "show-environment"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

fn spawn_deferred_restart(service: String) {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let result = tokio::process::Command::new("systemctl")
            .args(["--user", "restart", &service])
            .status()
            .await;
        match result {
            Ok(status) if status.success() => {
                info!(%service, "deferred systemd restart completed");
            }
            Ok(status) => {
                warn!(%service, %status, "deferred systemd restart failed");
            }
            Err(error) => {
                warn!(%service, error = %error, "failed to spawn deferred systemd restart");
            }
        }
    });
}

fn apply_restart(options: &UpdateOptions) -> (bool, Option<String>) {
    match options.restart_mode {
        RestartMode::None => (false, Some(manual_restart_note(&options.restart_service))),
        RestartMode::Blocking => {
            if !systemd_user_available() {
                return (
                    false,
                    Some(manual_restart_note(&options.restart_service)),
                );
            }
            let mut command = Command::new("systemctl");
            command.args(["--user", "try-restart", &options.restart_service]);
            match command.status() {
                Ok(status) if status.success() => (
                    true,
                    Some(format!(
                        "restarted {} via systemd --user",
                        options.restart_service
                    )),
                ),
                Ok(status) => {
                    warn!(service = %options.restart_service, %status, "systemctl try-restart failed");
                    (
                        false,
                        Some(format!(
                            "systemd restart failed ({status}); {}",
                            manual_restart_note(&options.restart_service)
                        )),
                    )
                }
                Err(error) => {
                    warn!(error = %error, "failed to spawn systemctl");
                    (
                        false,
                        Some(format!(
                            "systemd restart failed ({error}); {}",
                            manual_restart_note(&options.restart_service)
                        )),
                    )
                }
            }
        }
        RestartMode::Deferred => {
            if !systemd_user_available() {
                return (
                    false,
                    Some(manual_restart_note(&options.restart_service)),
                );
            }
            spawn_deferred_restart(options.restart_service.clone());
            (
                true,
                Some(format!(
                    "restart of {} scheduled via systemd --user",
                    options.restart_service
                )),
            )
        }
    }
}

// ---------------------------------------------------------------------------
// 应用与回滚
// ---------------------------------------------------------------------------

/// 下载、校验、解包并原子替换二进制；`force` 允许在已是最新时重装。
pub async fn apply_update(
    options: &UpdateOptions,
    force: bool,
) -> AppResult<UpdateApplyResult> {
    if options.disabled {
        return Err(AppError::Validation(
            "updates are disabled by MCP_PRISM_UPDATE_DISABLED".to_string(),
        ));
    }
    let client = build_http_client(options)?;
    let resolved = resolve_release(&client, options).await?;
    let from = options.current_version.clone();
    let to = resolved.version.clone();
    let update_available = is_newer(&to, &from);
    if !update_available && !force {
        let message = format!(
            "already up to date (current {from}, latest {to}); use --force to reinstall"
        );
        return Ok(UpdateApplyResult {
            ok: false,
            from,
            to,
            message,
            restarting: false,
        });
    }
    if options.dry_run {
        let message = format!(
            "dry run: would update {from} -> {to} using {} ({})",
            resolved.asset_name, resolved.download_url
        );
        return Ok(UpdateApplyResult {
            ok: true,
            from,
            to,
            message,
            restarting: false,
        });
    }
    let expected = resolved.sha256.clone().ok_or_else(|| {
        AppError::Validation(format!(
            "no checksum available for {} (expected latest.json sha256 or SHA256SUMS entry); existing binary untouched",
            resolved.asset_name
        ))
    })?;

    let binary = &options.binary_path;
    ensure_parent_dir(binary)?;
    let download_path = with_suffix(binary, ".download");
    let new_path = with_suffix(binary, ".new");
    remove_if_exists(&download_path)?;
    remove_if_exists(&new_path)?;

    let archive_bytes = fetch_bytes(&client, &resolved.download_url, &options.mirrors)
        .await
        .map_err(|error| {
            AppError::Http(format!(
                "failed to download {}: {error}",
                resolved.asset_name
            ))
        })?;
    if archive_bytes.is_empty() {
        return Err(AppError::Http(format!(
            "downloaded empty archive for {}",
            resolved.asset_name
        )));
    }
    fs::write(&download_path, &archive_bytes)
        .map_err(|error| {
            AppError::Internal(format!("write {}: {error}", download_path.display()))
        })?;
    let actual = sha256_file(&download_path)?;
    if actual != expected {
        let _ = fs::remove_file(&download_path);
        return Err(AppError::Validation(format!(
            "sha256 mismatch for {}: expected {expected}, got {actual}; existing binary untouched",
            resolved.asset_name
        )));
    }

    let install_result = install_verified_archive(&download_path, &resolved.asset_name, options);
    let _ = fs::remove_file(&download_path);
    if let Err(error) = install_result {
        let _ = fs::remove_file(&new_path);
        return Err(error);
    }

    let (restarting, restart_note) = apply_restart(options);
    let mut message = if update_available {
        format!("updated mcp-prism from {from} to {to}")
    } else {
        format!("reinstalled mcp-prism {to}")
    };
    if let Some(note) = restart_note {
        message.push_str("; ");
        message.push_str(&note);
    }
    info!(%from, %to, asset = %resolved.asset_name, restarting, "mcp-prism binary updated");
    Ok(UpdateApplyResult {
        ok: true,
        from,
        to,
        message,
        restarting,
    })
}

/// 恢复 `<bin>.prev` 为当前二进制（反向原子替换）。
pub async fn rollback_update(options: &UpdateOptions) -> AppResult<UpdateApplyResult> {
    let binary = &options.binary_path;
    let prev = prev_path(binary);
    if !prev.exists() {
        return Err(AppError::Validation(format!(
            "no previous binary at {}; nothing to roll back",
            prev.display()
        )));
    }
    if options.dry_run {
        return Ok(UpdateApplyResult {
            ok: true,
            from: options.current_version.clone(),
            to: "previous".to_string(),
            message: format!(
                "dry run: would restore {} from {}",
                binary.display(),
                prev.display()
            ),
            restarting: false,
        });
    }

    let staged = with_suffix(binary, ".rollback");
    remove_if_exists(&staged)?;
    let had_current = binary.exists();
    if had_current {
        fs::rename(binary, &staged).map_err(|error| {
            AppError::Internal(format!(
                "stage current binary {}: {error}",
                binary.display()
            ))
        })?;
    }
    if let Err(error) = fs::rename(&prev, binary) {
        if had_current && staged.exists() && !binary.exists() {
            let _ = fs::rename(&staged, binary);
        }
        return Err(AppError::Internal(format!(
            "restore {} -> {}: {error}",
            prev.display(),
            binary.display()
        )));
    }
    if had_current {
        let _ = fs::remove_file(&staged);
    }

    let (restarting, restart_note) = apply_restart(options);
    let mut message = format!("rolled back {} to previous binary", binary.display());
    if let Some(note) = restart_note {
        message.push_str("; ");
        message.push_str(&note);
    }
    info!(rollback = true, restarting, "mcp-prism binary rolled back");
    Ok(UpdateApplyResult {
        ok: true,
        from: options.current_version.clone(),
        to: "previous".to_string(),
        message,
        restarting,
    })
}

// ---------------------------------------------------------------------------
// 进程内状态缓存与被动检查
// ---------------------------------------------------------------------------

/// 进程内自更新管理器（`Clone` 共享同一状态缓存）。
#[derive(Clone)]
pub struct UpdateManager {
    inner: Arc<UpdateManagerInner>,
}

struct UpdateManagerInner {
    status: RwLock<UpdateStatus>,
    options: UpdateOptions,
}

impl UpdateManager {
    /// 用显式配置创建管理器（测试/嵌入用）。
    pub fn new(options: UpdateOptions) -> Self {
        let status = UpdateStatus {
            current_version: options.current_version.clone(),
            latest_version: None,
            update_available: false,
            release_notes: None,
            release_url: None,
            checked_at: None,
            last_error: None,
            binary_path: options.binary_path.to_string_lossy().into_owned(),
            can_rollback: prev_path(&options.binary_path).exists(),
            auto_update: options.auto_update,
        };
        Self {
            inner: Arc::new(UpdateManagerInner {
                status: RwLock::new(status),
                options,
            }),
        }
    }

    /// 从环境变量读取配置创建管理器（`serve` 启动时用）。
    pub fn from_env() -> Self {
        Self::new(UpdateOptions::from_env())
    }

    /// 当前生效配置（只读）。
    pub fn options(&self) -> &UpdateOptions {
        &self.inner.options
    }

    fn read_status(&self) -> UpdateStatus {
        let mut status = match self.inner.status.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        status.can_rollback = prev_path(&self.inner.options.binary_path).exists();
        status
    }

    fn write_status(&self, update: impl FnOnce(&mut UpdateStatus)) {
        match self.inner.status.write() {
            Ok(mut guard) => update(&mut guard),
            Err(poisoned) => update(&mut poisoned.into_inner()),
        }
    }

    /// 返回缓存的状态（不触发网络）。
    pub fn status(&self) -> UpdateStatus {
        self.read_status()
    }

    /// 立即检查更新并刷新缓存；失败写入 `last_error`，不清掉上次已知的最新版本。
    pub async fn check_now(&self) -> UpdateStatus {
        if self.inner.options.disabled {
            return self.read_status();
        }
        match check_release(&self.inner.options).await {
            Ok(release) => {
                self.write_status(|status| {
                    *status = release.status;
                });
            }
            Err(error) => {
                let message = error.to_string();
                self.write_status(|status| {
                    status.checked_at = Some(now_rfc3339());
                    status.last_error = Some(message);
                });
            }
        }
        self.read_status()
    }

    /// 执行更新（Web 默认 `RestartMode::Deferred`：替换后延迟触发 systemd 重启）。
    pub async fn apply(&self, force: bool) -> AppResult<UpdateApplyResult> {
        let result = apply_update(&self.inner.options, force).await;
        match &result {
            Ok(applied) => {
                self.write_status(|status| {
                    status.checked_at = Some(now_rfc3339());
                    status.last_error = None;
                    status.update_available = false;
                    if applied.ok {
                        status.latest_version = Some(applied.to.clone());
                    }
                });
            }
            Err(error) => {
                let message = error.to_string();
                self.write_status(|status| {
                    status.checked_at = Some(now_rfc3339());
                    status.last_error = Some(message);
                });
            }
        }
        result
    }

    /// 回滚到 `.prev`。
    pub async fn rollback(&self) -> AppResult<UpdateApplyResult> {
        let result = rollback_update(&self.inner.options).await;
        match &result {
            Ok(_) => {
                self.write_status(|status| {
                    status.checked_at = Some(now_rfc3339());
                    status.last_error = None;
                    status.can_rollback = prev_path(&self.inner.options.binary_path).exists();
                });
            }
            Err(error) => {
                let message = error.to_string();
                self.write_status(|status| {
                    status.checked_at = Some(now_rfc3339());
                    status.last_error = Some(message);
                });
            }
        }
        result
    }
}

/// 启动被动检查任务：立即检查一次，之后每 `interval_secs` 秒检查一次；
/// `interval_secs == 0` 或 `MCP_PRISM_UPDATE_DISABLED=true` 时返回 `None`。
/// 仅缓存结果；只有 `MCP_PRISM_AUTO_UPDATE=true` 时才自动应用（同版本不重复自动安装）。
pub fn spawn_passive_checker(
    manager: UpdateManager,
    interval_secs: u64,
) -> Option<tokio::task::JoinHandle<()>> {
    if interval_secs == 0 || manager.options().disabled {
        return None;
    }
    let auto_update = manager.options().auto_update;
    let handle = tokio::spawn(async move {
        let mut auto_applied: Option<String> = None;
        loop {
            let status = manager.check_now().await;
            if auto_update
                && status.update_available
                && let Some(latest) = status.latest_version.clone()
                && auto_applied.as_deref() != Some(latest.as_str())
            {
                match manager.apply(false).await {
                    Ok(result) if result.ok => {
                        info!(from = %result.from, to = %result.to, "auto-update applied");
                        auto_applied = Some(result.to);
                    }
                    Ok(result) => {
                        info!(message = %result.message, "auto-update skipped");
                    }
                    Err(error) => {
                        warn!(error = %error, "auto-update failed");
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(interval_secs)).await;
        }
    });
    Some(handle)
}

/// 按环境变量 `MCP_PRISM_UPDATE_CHECK_INTERVAL_SECS` 启动被动检查任务（`serve` 便捷入口）。
pub fn spawn_passive_checker_from_env(
    manager: UpdateManager,
) -> Option<tokio::task::JoinHandle<()>> {
    spawn_passive_checker(manager, default_check_interval_secs())
}
