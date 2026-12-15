//! 静态访问令牌（CHG-20261204 Token Gateway）。
//!
//! 与 `auth.rs` 的 HMAC wrapped key **双轨并存**：wrapped key 面向需要过期语义的
//! 程序化签发；本模块面向运维场景——不透明长串，可直接放 URL，可随时轮换，
//! 且**撤销状态持久化**（重启不复活）。
//!
//! 设计要点（见 SPEC ADR-01 / ADR-02）：
//! - 不透明随机串，校验用常数时间比较，不做自包含签名。
//! - 落盘 `config/prism/tokens.json`（0600），temp + rename 原子替换。
//! - 明文只存本地文件；对外列表接口一律掩码。

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};

use chrono::{SecondsFormat, Utc};
use rand::RngCore;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

/// 令牌的工具暴露形态（CHG-20261215-M1 / ADR-2）。
///
/// - `Full`：与旧版 `/mcp` 行为一致，直接暴露全部聚合工具（默认；100% 兼容旧 tokens.json）。
/// - `Scoped`：只直接暴露 `allowed_providers` 选中的 provider 工具（精选服务包）。
/// - `Smart`：仅暴露 4 个紧凑元工具（`prism_list_servers` / `prism_search_tools` /
///   `prism_describe_tool` / `prism_call_tool`）+ `pinned_tools` 置顶热工具（≤ `max_direct_tools`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ExposureMode {
    Smart,
    Scoped,
#[default]
    Full,
}

impl ExposureMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Smart => "smart",
            Self::Scoped => "scoped",
            Self::Full => "full",
        }
    }

    pub fn parse(value: &str) -> AppResult<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "smart" => Ok(Self::Smart),
            "scoped" => Ok(Self::Scoped),
            "full" => Ok(Self::Full),
            other => Err(AppError::Validation(format!(
                "unknown exposure mode: {other} (expected smart|scoped|full)"
            ))),
        }
    }
}

fn default_max_direct_tools() -> usize {
    15
}

/// 每个令牌独立的暴露配置（`tokens.json` 的 `profile` 字段，`#[serde(default)]` 向后兼容）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenProfile {
    #[serde(default)]
    pub exposure_mode: ExposureMode,
    /// `None` = 不限制（全部 provider）；`Some([...])` = 仅允许列出的 provider id。
    #[serde(default)]
    pub allowed_providers: Option<Vec<String>>,
    /// Smart 模式下额外直接暴露的置顶热工具（完整工具名，如 `pubmed__search`）。
    #[serde(default)]
    pub pinned_tools: Vec<String>,
    /// Smart 模式下 pinned 工具数量上限（默认 15；0 视作默认值）。
    #[serde(default = "default_max_direct_tools")]
    pub max_direct_tools: usize,
    /// 每令牌每分钟调用上限（仅对 MCP `tools/call` 计数；`None` = 不额外限流）。
    #[serde(default)]
    pub rate_limit_rpm: Option<u32>,
}

impl Default for TokenProfile {
    fn default() -> Self {
        Self {
            exposure_mode: ExposureMode::Full,
            allowed_providers: None,
            pinned_tools: Vec::new(),
            max_direct_tools: default_max_direct_tools(),
            rate_limit_rpm: None,
        }
    }
}

impl TokenProfile {
    /// 生效的 pinned 上限（0 → 默认 15；最大 50 防呆）。
    pub fn effective_max_direct_tools(&self) -> usize {
        if self.max_direct_tools == 0 {
            default_max_direct_tools()
        } else {
            self.max_direct_tools.min(50)
        }
    }

    /// provider 是否被该令牌允许。`builtin` 始终允许（具体跨 provider 内置工具在调用层再约束）。
    pub fn allows_provider(&self, provider: &str) -> bool {
        match &self.allowed_providers {
            None => true,
            Some(list) => provider == "builtin" || list.iter().any(|item| item == provider),
        }
    }
}

/// PATCH 令牌 profile 的增量补丁；`allowed_providers`/`rate_limit_rpm` 支持显式 `null` 清空。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TokenProfilePatch {
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub exposure_mode: Option<ExposureMode>,
    #[serde(default, deserialize_with = "double_option")]
    pub allowed_providers: Option<Option<Vec<String>>>,
    #[serde(default)]
    pub pinned_tools: Option<Vec<String>>,
    #[serde(default)]
    pub max_direct_tools: Option<usize>,
    #[serde(default, deserialize_with = "double_option")]
    pub rate_limit_rpm: Option<Option<u32>>,
}

fn double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    Ok(Some(Option::<T>::deserialize(deserializer)?))
}

/// 一次 MCP 请求携带的调用方访问上下文（handle/process 共用）。
#[derive(Debug, Clone, Default)]
pub struct McpAccess {
    pub token_id: Option<String>,
    pub token_label: Option<String>,
    pub profile: TokenProfile,
}

impl McpAccess {
    pub fn from_identity(identity: Option<&TokenIdentity>) -> Self {
        match identity {
            Some(identity) => Self {
                token_id: Some(identity.id.clone()),
                token_label: Some(identity.label.clone()),
                profile: identity.profile.clone(),
            },
            None => Self::default(),
        }
    }
}

/// 令牌类别：admin 可访问管理端点，client 只能访问 MCP / 业务端点。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TokenKind {
    Admin,
    Client,
}

impl TokenKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Client => "client",
        }
    }

    pub fn parse(value: &str) -> AppResult<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "admin" => Ok(Self::Admin),
            "client" => Ok(Self::Client),
            other => Err(AppError::Validation(format!(
                "unknown token kind: {other} (expected admin|client)"
            ))),
        }
    }
}

/// 令牌记录（落盘结构）。`token` 为明文，仅存于本机 0600 文件。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenRecord {
    pub id: String,
    pub label: String,
    pub kind: TokenKind,
    pub token: String,
    pub created_at: String,
    #[serde(default)]
    pub revoked: bool,
    #[serde(default)]
    pub last_used_at: Option<String>,
    /// 宽限期截止时刻（仅轮换产生）。此时间之前，即使 `revoked=true` 仍视为有效，
    /// 用于舰队换 key 的零 401 平滑过渡（CHG-20261204 M10 / M13）。
    #[serde(default)]
    pub grace_until: Option<String>,
    /// 每令牌暴露配置（CHG-20261215 M1）。旧记录缺省 → Full + 不限制（零破坏）。
    #[serde(default)]
    pub profile: TokenProfile,
}

impl TokenRecord {
    /// 对外展示用的掩码形式：保留前缀与末 4 位。
    pub fn masked(&self) -> String {
        mask_token(&self.token)
    }
}

/// 对外（列表接口）的令牌视图：不含明文 token。
#[derive(Debug, Clone, Serialize)]
pub struct TokenView {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub token_masked: String,
    pub created_at: String,
    pub revoked: bool,
    pub last_used_at: Option<String>,
    pub grace_until: Option<String>,
    pub profile: TokenProfile,
}

impl From<&TokenRecord> for TokenView {
    fn from(record: &TokenRecord) -> Self {
        Self {
            id: record.id.clone(),
            label: record.label.clone(),
            kind: record.kind.as_str().to_string(),
            token_masked: record.masked(),
            created_at: record.created_at.clone(),
            revoked: record.revoked,
            last_used_at: record.last_used_at.clone(),
            grace_until: record.grace_until.clone(),
            profile: record.profile.clone(),
        }
    }
}

/// 一次校验通过的调用方身份。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenIdentity {
    pub id: String,
    pub label: String,
    pub kind: TokenKind,
    pub profile: TokenProfile,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoreFile {
    version: u32,
    tokens: Vec<TokenRecord>,
}

/// 令牌库：内存持有 + 落盘持久化。
pub struct TokenStore {
    path: PathBuf,
    inner: Mutex<Vec<TokenRecord>>,
    /// 上次看到的文件 mtime（秒）。用于让 CLI 在**另一个进程**里改的文件
    /// 被 serve 进程感知到，实现「CLI 改完不重启服务」（M10）。
    last_mtime: Mutex<u64>,
}

impl TokenStore {
    /// 从 `path` 加载；文件不存在时建空库且**不立即写盘**。
    pub fn load(path: impl Into<PathBuf>) -> AppResult<Self> {
        let path = path.into();
        let records = if path.exists() {
            let raw = fs::read_to_string(&path).map_err(|err| {
                AppError::Config(format!("read token store {}: {err}", path.display()))
            })?;
            if raw.trim().is_empty() {
                Vec::new()
            } else {
                serde_json::from_str::<StoreFile>(&raw)
                    .map_err(|err| {
                        AppError::Config(format!("parse token store {}: {err}", path.display()))
                    })?
                    .tokens
            }
        } else {
            Vec::new()
        };
        let stamp = fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|dur| dur.as_secs())
            .unwrap_or(0);
        Ok(Self {
            path,
            inner: Mutex::new(records),
            last_mtime: Mutex::new(stamp),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 无任何令牌时生成一枚 admin 级 bootstrap 令牌，返回明文供调用方打印一次。
    /// 已存在令牌时不做事（返回 None），避免每次重启发新令牌。
    pub fn bootstrap_admin(&self, label: &str) -> AppResult<Option<String>> {
        {
            let guard = self.lock()?;
            if !guard.is_empty() {
                return Ok(None);
            }
        }
        let record = new_record(label.to_string(), TokenKind::Admin);
        let plaintext = record.token.clone();
        {
            let mut guard = self.lock()?;
            guard.push(record);
        }
        self.persist()?;
        Ok(Some(plaintext))
    }

    /// 新建令牌，返回（视图，明文）。明文仅此一次出现在响应里。
    pub fn issue(&self, label: String, kind: TokenKind) -> AppResult<(TokenView, String)> {
        self.issue_with_profile(label, kind, TokenProfile::default())
    }

    /// 新建带 profile 的令牌。
    pub fn issue_with_profile(
        &self,
        label: String,
        kind: TokenKind,
        profile: TokenProfile,
    ) -> AppResult<(TokenView, String)> {
        if label.trim().is_empty() {
            return Err(AppError::Validation("label must not be empty".to_string()));
        }
        let mut record = new_record(label.trim().to_string(), kind);
        record.profile = normalized_profile(profile);
        let plaintext = record.token.clone();
        let view = TokenView::from(&record);
        {
            let mut guard = self.lock()?;
            guard.push(record);
        }
        self.persist()?;
        Ok((view, plaintext))
    }

    /// 轮换：旧记录置 revoked 并追加同名同类别新记录。返回新明文。
    ///
    /// `grace_seconds > 0` 时给旧令牌留宽限期（新旧同时有效），
    /// 便于「先发新 key → 同步各客户端 → 旧的再死」的零 401 过渡。
    pub fn rotate_with_grace(
        &self,
        id: &str,
        grace_seconds: u64,
    ) -> AppResult<(TokenView, String)> {
        let mut guard = self.lock()?;
        let (label, kind, profile) = {
            let found = guard
                .iter_mut()
                .find(|record| record.id == id)
                .ok_or_else(|| AppError::Validation(format!("unknown token id: {id}")))?;
            if found.revoked {
                return Err(AppError::Validation(format!(
                    "token {id} already revoked; create a new one instead"
                )));
            }
            found.revoked = true;
            if grace_seconds > 0 {
                let until = now_epoch().saturating_add(grace_seconds);
                found.grace_until = Some(epoch_to_rfc3339(until));
            }
            (found.label.clone(), found.kind, found.profile.clone())
        };
        let mut record = new_record(label, kind);
        record.profile = profile;
        let plaintext = record.token.clone();
        let view = TokenView::from(&record);
        guard.push(record);
        drop(guard);
        self.persist()?;
        Ok((view, plaintext))
    }

    /// 兼容旧调用：无宽限期轮换。
    pub fn rotate(&self, id: &str) -> AppResult<(TokenView, String)> {
        self.rotate_with_grace(id, 0)
    }

    /// 撤销（幂等）。返回撤销后的视图。
    pub fn revoke(&self, id: &str) -> AppResult<TokenView> {
        let mut guard = self.lock()?;
        let found = guard
            .iter_mut()
            .find(|record| record.id == id)
            .ok_or_else(|| AppError::Validation(format!("unknown token id: {id}")))?;
        found.revoked = true;
        let view = TokenView::from(&*found);
        drop(guard);
        self.persist()?;
        Ok(view)
    }

    /// 更新令牌的 label / profile（PATCH /api/v1/admin/tokens/{id}）。
    ///
    /// 只允许改未撤销的令牌；`allowed_providers: Some(None)` 表示恢复为不限制。
    pub fn update_profile(
        &self,
        id: &str,
        patch: &TokenProfilePatch,
    ) -> AppResult<TokenView> {
        self.refresh_from_disk()?;
        let mut guard = self.lock()?;
        let record = guard
            .iter_mut()
            .find(|record| record.id == id)
            .ok_or_else(|| AppError::Validation(format!("unknown token id: {id}")))?;
        if record.revoked {
            return Err(AppError::Validation(format!(
                "token {id} is revoked and can no longer be edited"
            )));
        }
        if let Some(label) = &patch.label {
            let trimmed = label.trim();
            if trimmed.is_empty() {
                return Err(AppError::Validation("label must not be empty".to_string()));
            }
            record.label = trimmed.to_string();
        }
        if let Some(mode) = patch.exposure_mode {
            record.profile.exposure_mode = mode;
        }
        if let Some(allowed) = &patch.allowed_providers {
            record.profile.allowed_providers = allowed.clone();
        }
        if let Some(pinned) = &patch.pinned_tools {
            record.profile.pinned_tools = pinned.clone();
        }
        if let Some(max_direct) = patch.max_direct_tools {
            record.profile.max_direct_tools = max_direct;
        }
        if let Some(rate_limit) = &patch.rate_limit_rpm {
            record.profile.rate_limit_rpm = *rate_limit;
        }
        let view = TokenView::from(&*record);
        drop(guard);
        self.persist()?;
        Ok(view)
    }

    /// 当前**真正可用**的 admin 级令牌数量（已撤销且过了宽限期的不算）。
    ///
    /// 用于「禁止撤销最后一枚 admin」的自锁保护。
    pub fn active_admin_count(&self) -> AppResult<usize> {
        self.refresh_from_disk()?;
        let now = now_epoch();
        let guard = self.lock()?;
        Ok(guard
            .iter()
            .filter(|record| record.kind == TokenKind::Admin)
            .filter(|record| !record.revoked || within_grace(record, now))
            .count())
    }

    /// 若磁盘文件比内存新（CLI 在别的进程里改过），重新加载。
    ///
    /// 这就是 M10 的「CLI 改完无需重启服务」：轮询 mtime，变了就整体重载。
    pub fn refresh_from_disk(&self) -> AppResult<()> {
        let Ok(meta) = fs::metadata(&self.path) else {
            return Ok(());
        };
        let Ok(modified) = meta.modified() else {
            return Ok(());
        };
        let stamp = modified
            .duration_since(std::time::UNIX_EPOCH)
            .map(|dur| dur.as_secs())
            .unwrap_or(0);
        {
            let mut last = self.last_mtime.lock().map_err(|_| {
                AppError::Internal("token store mtime lock poisoned".to_string())
            })?;
            if *last == stamp {
                return Ok(());
            }
            *last = stamp;
        }
        let raw = match fs::read_to_string(&self.path) {
            Ok(raw) => raw,
            Err(_) => return Ok(()),
        };
        if raw.trim().is_empty() {
            return Ok(());
        }
        let Ok(parsed) = serde_json::from_str::<StoreFile>(&raw) else {
            return Ok(());
        };
        let mut guard = self.lock()?;
        *guard = parsed.tokens;
        Ok(())
    }

    pub fn list(&self) -> AppResult<Vec<TokenView>> {
        self.refresh_from_disk()?;
        let guard = self.lock()?;
        Ok(guard.iter().map(TokenView::from).collect())
    }

    /// 取指定令牌的明文（仅内部管理端点/CLI 片段生成使用，绝不暴露给非 admin）。
    pub fn plaintext_for(&self, id: &str) -> AppResult<Option<String>> {
        self.refresh_from_disk()?;
        let guard = self.lock()?;
        Ok(guard
            .iter()
            .find(|record| record.id == id)
            .map(|record| record.token.clone()))
    }

    /// 取第一枚仍有效（未撤销）的 client 令牌记录，供 connect 片段默认选择。
    pub fn first_active_client(&self) -> AppResult<Option<TokenRecord>> {
        self.refresh_from_disk()?;
        let guard = self.lock()?;
        Ok(guard
            .iter()
            .find(|record| record.kind == TokenKind::Client && !record.revoked)
            .cloned())
    }

    /// 校验明文令牌：必须存在、未撤销、字节相等（常数时间）。
    ///
    /// 命中时刷新 `last_used_at`（不落盘，避免每请求一次 IO；
    /// 下次 persist 时顺带写入，属可接受的弱一致）。
    pub fn verify(&self, presented: &str) -> AppResult<Option<TokenIdentity>> {
        if presented.is_empty() {
            return Ok(None);
        }
        // 舰队链路（M13）会在轮换时要求「新旧都活一会儿」，这里必须先刷新磁盘视图，
        // 否则 CLI 在另一个进程里写的宽限期对 serv 进程不可见。
        self.refresh_from_disk()?;

        let now_epoch = now_epoch();
        let mut guard = self.lock()?;
        // 遍历全部候选后再判定，避免早退泄漏时序。
        let mut matched: Option<usize> = None;
        for (index, record) in guard.iter().enumerate() {
            if record.revoked && !within_grace(record, now_epoch) {
                continue;
            }
            if constant_time_eq(record.token.as_bytes(), presented.as_bytes()) {
                matched = Some(index);
            }
        }
        let Some(index) = matched else {
            return Ok(None);
        };
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        let record = &mut guard[index];
        record.last_used_at = Some(now);
        Ok(Some(TokenIdentity {
            id: record.id.clone(),
            label: record.label.clone(),
            kind: record.kind,
            profile: record.profile.clone(),
        }))
    }

    fn lock(&self) -> AppResult<std::sync::MutexGuard<'_, Vec<TokenRecord>>> {
        self.inner
            .lock()
            .map_err(|_| AppError::Internal("token store lock poisoned".to_string()))
    }

    /// temp + rename 原子写盘，权限 0600。
    fn persist(&self) -> AppResult<()> {
        let guard = self.lock()?;
        let payload = StoreFile {
            version: 1,
            tokens: guard.clone(),
        };
        drop(guard);

        if let Some(parent) = self.path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent).map_err(|err| {
                AppError::Internal(format!("create token dir {}: {err}", parent.display()))
            })?;
        }
        let body = serde_json::to_string_pretty(&payload)?;
        let temp = self.path.with_extension("json.tmp");
        {
            let mut options = fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&temp).map_err(|err| {
                AppError::Internal(format!("open temp token file {}: {err}", temp.display()))
            })?;
            file.write_all(body.as_bytes())
                .and_then(|_| file.write_all(b"\n"))
                .and_then(|_| file.sync_all())
                .map_err(|err| AppError::Internal(format!("write token file: {err}")))?;
        }
        fs::rename(&temp, &self.path).map_err(|err| {
            AppError::Internal(format!(
                "rename token file {} -> {}: {err}",
                temp.display(),
                self.path.display()
            ))
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }
}

/// 该记录当前是否处于「已撤销但宽限期内仍有效」的状态。
fn within_grace(record: &TokenRecord, now_epoch: u64) -> bool {
    let Some(until) = record.grace_until.as_deref() else {
        return false;
    };
    match chrono::DateTime::parse_from_rfc3339(until) {
        Ok(at) => (at.timestamp().max(0) as u64) > now_epoch,
        Err(_) => false,
    }
}

fn epoch_to_rfc3339(epoch: u64) -> String {
    chrono::DateTime::from_timestamp(epoch as i64, 0)
        .unwrap_or_else(Utc::now)
        .to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn now_epoch() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|dur| dur.as_secs())
        .unwrap_or(0)
}

fn new_record(label: String, kind: TokenKind) -> TokenRecord {
    let mut bytes = [0u8; 24];
    rand::rng().fill_bytes(&mut bytes);
    TokenRecord {
        id: format!("tok_{}", &hex::encode(random_bytes())[..12]),
        label,
        kind,
        token: format!("prism_{}_{}", kind.as_str(), hex::encode(bytes)),
        created_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        revoked: false,
        last_used_at: None,
        grace_until: None,
        profile: TokenProfile::default(),
    }
}

/// 归一化 profile（pinned 去重去空、上限截断、模式约束）。
fn normalized_profile(mut profile: TokenProfile) -> TokenProfile {
    let mut seen = std::collections::HashSet::new();
    profile.pinned_tools = profile
        .pinned_tools
        .into_iter()
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty() && seen.insert(item.clone()))
        .take(50)
        .collect();
    if let Some(list) = &mut profile.allowed_providers {
        let mut seen = std::collections::HashSet::new();
        *list = list
            .iter()
            .map(|item| item.trim().to_string())
            .filter(|item| !item.is_empty() && seen.insert(item.clone()))
            .collect();
    }
    if profile.max_direct_tools == 0 {
        profile.max_direct_tools = default_max_direct_tools();
    }
    profile
}

fn random_bytes() -> [u8; 8] {
    let mut bytes = [0u8; 8];
    rand::rng().fill_bytes(&mut bytes);
    bytes
}

fn mask_token(token: &str) -> String {
    let (prefix, rest) = match token.match_indices('_').next_back() {
        Some((index, _)) => (&token[..=index], &token[index + 1..]),
        None => ("", token),
    };
    if rest.chars().count() <= 4 {
        return format!("{prefix}{rest}");
    }
    let tail: String = rest
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{prefix}…{tail}")
}

/// 常数时间比较：与长度无关的累计差异，避免早退。
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> (TokenStore, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "prism-tok-{}-{}",
            std::process::id(),
            hex::encode(random_bytes())
        ));
        let path = dir.join("tokens.json");
        (TokenStore::load(&path).expect("load"), path)
    }

    #[test]
    fn boot_once() {
        let (store, _p) = tmp();
        assert!(store.bootstrap_admin("boot").expect("boot").is_some());
        assert!(store.bootstrap_admin("boot").expect("boot2").is_none());
    }

    #[test]
    fn issue_verify_persist() {
        let (store, path) = tmp();
        let (view, plain) = store.issue("c1".into(), TokenKind::Client).expect("issue");
        assert_eq!(view.kind, "client");
        let who = store.verify(&plain).expect("v").expect("hit");
        assert_eq!(who.label, "c1");
        let again = TokenStore::load(&path).expect("reload");
        assert!(again.verify(&plain).expect("v2").is_some());
    }

    #[test]
    fn rotate_kills_old() {
        let (store, path) = tmp();
        let (view, old) = store.issue("rot".into(), TokenKind::Client).expect("issue");
        let (_v2, new) = store.rotate(&view.id).expect("rotate");
        assert_ne!(old, new);
        assert!(store.verify(&old).expect("a").is_none());
        assert!(store.verify(&new).expect("b").is_some());
        let again = TokenStore::load(&path).expect("reload");
        assert!(again.verify(&old).expect("c").is_none());
        assert!(again.verify(&new).expect("d").is_some());
    }

    #[test]
    fn revoke_masks() {
        let (store, _p) = tmp();
        let (view, plain) = store.issue("rev".into(), TokenKind::Admin).expect("issue");
        let rows = store.list().expect("list");
        let leaks = rows.iter().any(|r| r.token_masked.contains(&plain));
        assert!(!leaks, "list must mask");
        store.revoke(&view.id).expect("r1");
        store.revoke(&view.id).expect("r2");
        assert!(store.verify(&plain).expect("v").is_none());
    }

    #[test]
    fn bad_token_misses() {
        let (store, _p) = tmp();
        store.issue("known".into(), TokenKind::Client).expect("issue");
        let bogus = format!("{}{}", concat!("prism_", "client_"), "zz".repeat(12));
        assert!(store.verify(&bogus).expect("v").is_none());
    }

    #[test]
    fn mask_shape() {
        let sample = format!("{}{}", concat!("prism_", "client_"), "qq".repeat(12));
        let out = mask_token(&sample);
        assert!(out.starts_with(concat!("prism_", "client_")));
        assert!(out.ends_with("qqqq"));
    }

    #[test]
    fn cteq() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
    }
}
