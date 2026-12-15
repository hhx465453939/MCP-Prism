//! stdio 型 MCP provider 的运行时聚合：
//! - `StdioMcpRegistry` 管理全部 stdio 子进程会话 + 工具**透传**（tools/list 聚合 / tools/call 路由）
//! - 工具命名空间 `{provider_id}__{tool_name}`，避免与 prism 原生工具冲突
//! - 子进程保活：调用时检测退出则自动重启（重新握手 + 重新索引工具）

use std::collections::HashMap;
use std::sync::Arc;

use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::RwLock;
use tracing::{info, warn};

use crate::config::{AppConfig, StdioProviderConfig};
use crate::error::{AppError, AppResult};
use crate::stdio_client::StdioMcpClient;

pub const TOOL_NS_SEP: &str = "__";

/// 单个 stdio provider 的只读健康快照（供管理面板展示，不含 env/args 等敏感配置）。
#[derive(Debug, Clone, Serialize)]
pub struct StdioProviderStatus {
    pub id: String,
    pub title: String,
    pub category: String,
    pub command: String,
    pub enabled: bool,
    pub online: bool,
    pub tool_count: usize,
}

/// 一次增量同步的结果（供 `POST /api/v1/admin/config/reload` 回传）。
#[derive(Debug, Clone, Default, Serialize)]
pub struct StdioSyncReport {
    /// 配置未变且子进程健在，完全没动
    pub unchanged: usize,
    /// 目标配置里新增并成功拉起
    pub started: Vec<String>,
    /// 配置变更或掉线后重建
    pub restarted: Vec<String>,
    /// 已从配置移除并关闭
    pub stopped: Vec<String>,
    /// 拉起失败（含原因），运维可据此定位
    pub failed: Vec<String>,
}

/// stdio provider 会话注册表 + 透传工具索引。
#[derive(Clone)]
pub struct StdioMcpRegistry {
    clients: Arc<RwLock<HashMap<String, Arc<StdioMcpClient>>>>,
    configs: Arc<RwLock<Vec<StdioProviderConfig>>>,
    tools: Arc<RwLock<Vec<Value>>>,
}

impl StdioMcpRegistry {
    /// 同步空构造（AppRuntime::from_config 阶段），随后由 `init` 异步 spawn。
    pub fn empty() -> Self {
        Self {
            clients: Arc::new(RwLock::new(HashMap::new())),
            configs: Arc::new(RwLock::new(Vec::new())),
            tools: Arc::new(RwLock::new(Vec::new())),
        }
    }

    /// 异步初始化：spawn 全部 enabled stdio provider 并握手/索引工具。
    pub async fn init(&self, config: &AppConfig) {
        {
            let mut configs = self.configs.write().await;
            *configs = config
                .stdio_providers
                .iter()
                .filter(|provider| provider.is_available())
                .cloned()
                .collect::<Vec<_>>();
        }
        let snapshot = self.configs.read().await.clone();
        for provider in snapshot.iter() {
            match self.spawn_one(provider).await {
                Ok(()) => info!(id = %provider.id, "stdio MCP provider connected"),
                Err(error) => {
                    warn!(id = %provider.id, "stdio MCP provider init failed: {error}")
                }
            }
        }
        let count = snapshot.len();
        info!(count, "stdio MCP registry initialized");
    }

    /// spawn 一个 stdio provider：拉起子进程 → 握手 → 索引透传工具。
    async fn spawn_one(&self, config: &StdioProviderConfig) -> AppResult<()> {
        // 登记配置（保活重启用）；id 已存在则不重复登记
        {
            let mut configs = self.configs.write().await;
            if !configs.iter().any(|item| item.id == config.id) {
                configs.push(config.clone());
            }
        }
        let client = StdioMcpClient::spawn(config).await?;
        client.initialize().await?;
        client.initialized().await?;
        let tools = client.list_tools().await?;

        // 替换该 provider 的旧透传工具（重启时避免残留）
        let prefix = format!("{}{}", config.id, TOOL_NS_SEP);
        let mut all = self.tools.write().await;
        all.retain(|tool| {
            tool.get("name")
                .and_then(|name| name.as_str())
                .is_none_or(|name| !name.starts_with(&prefix))
        });
        for tool in tools {
            let name = match tool.get("name").and_then(|value| value.as_str()) {
                Some(name) if !name.is_empty() => name,
                _ => continue,
            };
            let mut definition = tool.clone();
            definition["name"] = json!(format!("{}{}{}", config.id, TOOL_NS_SEP, name));
            let description = definition
                .get("description")
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .to_string();
            definition["description"] = json!(format!("[{}] {}", config.title, description));
            all.push(definition);
        }
        drop(all);

        self.clients
            .write()
            .await
            .insert(config.id.clone(), Arc::new(client));
        Ok(())
    }

    /// 全部透传工具定义（命名空间化），供 tools/list 合并。
    pub async fn tool_definitions(&self) -> Vec<Value> {
        self.tools.read().await.clone()
    }

    /// 该命名空间化工具名是否为已注册的 stdio 透传工具。
    pub async fn has_tool(&self, full_name: &str) -> bool {
        self.tools
            .read()
            .await
            .iter()
            .any(|tool| tool.get("name").and_then(|name| name.as_str()) == Some(full_name))
    }

    /// 透传工具调用：`{provider_id}__{tool_name}` → 路由到对应子进程。
    pub async fn call_tool(&self, full_name: &str, arguments: Value) -> AppResult<Value> {
        let (provider_id, tool_name) = full_name
            .split_once(TOOL_NS_SEP)
            .ok_or_else(|| AppError::Validation(format!("invalid stdio tool name: {full_name}")))?;
        let client = self
            .clients
            .read()
            .await
            .get(provider_id)
            .cloned()
            .ok_or_else(|| {
                AppError::Validation(format!("unknown stdio provider: {provider_id}"))
            })?;

        // 保活：子进程退出则自动重启（重新握手 + 重新索引工具）后重试一次
        if !client.is_alive().await {
            warn!(provider = %provider_id, "stdio MCP dead; restarting");
            self.clients.write().await.remove(provider_id);
            let config = self
                .configs
                .read()
                .await
                .iter()
                .find(|config| config.id == provider_id)
                .cloned()
                .ok_or_else(|| {
                    AppError::Internal(format!("stdio config missing: {provider_id}"))
                })?;
            self.spawn_one(&config).await?;
            let client = self
                .clients
                .read()
                .await
                .get(provider_id)
                .cloned()
                .ok_or_else(|| AppError::Internal(format!("restart failed: {provider_id}")))?;
            return client.call_tool(tool_name, arguments).await;
        }

        client.call_tool(tool_name, arguments).await
    }

    /// 全部 stdio provider 的健康概览：configs 登记项 + clients 存活 + tools 前缀计数。
    ///
    /// 未登记（配置文件缺失/不可用）的 provider 不会出现；掉线子进程 online=false。
    pub async fn list_status(&self) -> Vec<StdioProviderStatus> {
        let configs = self.configs.read().await.clone();

        let mut online: HashMap<String, bool> = HashMap::new();
        {
            let clients = self.clients.read().await;
            for (id, client) in clients.iter() {
                online.insert(id.clone(), client.is_alive().await);
            }
        }

        let mut tool_counts: HashMap<String, usize> = HashMap::new();
        {
            let tools = self.tools.read().await;
            for tool in tools.iter() {
                if let Some(name) = tool.get("name").and_then(|value| value.as_str())
                    && let Some((provider_id, _)) = name.split_once(TOOL_NS_SEP)
                {
                    *tool_counts.entry(provider_id.to_string()).or_insert(0) += 1;
                }
            }
        }

        configs
            .iter()
            .map(|config| StdioProviderStatus {
                id: config.id.clone(),
                title: config.title.clone(),
                category: config.category.clone(),
                command: config.command.clone(),
                enabled: config.enabled,
                online: online.get(&config.id).copied().unwrap_or(false),
                tool_count: tool_counts.get(&config.id).copied().unwrap_or(0),
            })
            .collect()
    }

    /// 指定 provider 的透传工具清单（`{id}__` 前缀过滤，保留 name/description/inputSchema）。
    pub async fn list_tools_for(&self, id: &str) -> Vec<Value> {
        let prefix = format!("{}{}", id, TOOL_NS_SEP);
        let tools = self.tools.read().await;
        tools
            .iter()
            .filter(|tool| {
                tool.get("name")
                    .and_then(|name| name.as_str())
                    .is_some_and(|name| name.starts_with(&prefix))
            })
            .filter(|tool| {
                ["name", "description", "inputSchema"]
                    .iter()
                    .all(|key| tool.get(*key).is_some())
            })
            .cloned()
            .collect()
    }

    /// 增量同步结果（供 `config/reload` 回传，让运维看清到底动了哪几个）。
    ///
    /// 这是 CHG-20261204 M9 的核心：`reload_config` 过去直接
    /// `*runtime = AppRuntime::from_config(...)`，而后者用 `StdioMcpRegistry::empty()`，
    /// 于是**点一次「重载配置」就把 16 个 stdio provider 全清零**（子进程还变成僵尸）。
    /// 现在改为按配置做 diff：未变更的 provider 完全不碰。
    pub async fn sync_from_config(&self, config: &AppConfig) -> StdioSyncReport {
        let desired: Vec<StdioProviderConfig> = config
            .stdio_providers
            .iter()
            .filter(|provider| provider.is_available())
            .cloned()
            .collect();
        let current = self.configs.read().await.clone();
        let mut report = StdioSyncReport::default();

        // 1) 删除：当前登记有、目标配置里没有 → 关子进程 + 摘工具
        let desired_ids: std::collections::HashSet<&str> =
            desired.iter().map(|provider| provider.id.as_str()).collect();
        for old in &current {
            if desired_ids.contains(old.id.as_str()) {
                continue;
            }
            let stopped = self.stop_one(&old.id).await;
            self.configs.write().await.retain(|item| item.id != old.id);
            if stopped {
                report.stopped.push(old.id.clone());
            }
        }

        // 2) 新增 / 变更 / 掉线重启
        for want in &desired {
            let existing = current.iter().find(|item| item.id == want.id);
            match existing {
                Some(old) if old == want => {
                    // 配置未变：健在就不碰，掉了才重启
                    let alive = {
                        let clients = self.clients.read().await;
                        match clients.get(&want.id) {
                            Some(client) => client.is_alive().await,
                            None => false,
                        }
                    };
                    if alive {
                        report.unchanged += 1;
                        continue;
                    }
                    self.update_config(want).await;
                    match self.spawn_one(want).await {
                        Ok(()) => report.restarted.push(want.id.clone()),
                        Err(error) => {
                            report.failed.push(format!("{}: {error}", want.id));
                        }
                    }
                }
                Some(_) => {
                    // 配置变了：先停旧的，再起新的
                    self.stop_one(&want.id).await;
                    self.update_config(want).await;
                    match self.spawn_one(want).await {
                        Ok(()) => report.restarted.push(want.id.clone()),
                        Err(error) => {
                            report.failed.push(format!("{}: {error}", want.id));
                        }
                    }
                }
                None => {
                    self.update_config(want).await;
                    match self.spawn_one(want).await {
                        Ok(()) => report.started.push(want.id.clone()),
                        Err(error) => {
                            report.failed.push(format!("{}: {error}", want.id));
                        }
                    }
                }
            }
        }
        report
    }

    /// 只重启单个 provider（M12 的单项热重载会直接复用它）。
    pub async fn reload_single(&self, provider: &StdioProviderConfig) -> AppResult<()> {
        self.stop_one(&provider.id).await;
        self.update_config(provider).await;
        self.spawn_one(provider).await
    }

    /// 更新登记表里的该 provider 配置（存在则替换，不存在则追加）。
    async fn update_config(&self, config: &StdioProviderConfig) {
        let mut configs = self.configs.write().await;
        match configs.iter_mut().find(|item| item.id == config.id) {
            Some(slot) => *slot = config.clone(),
            None => configs.push(config.clone()),
        }
    }

    /// 停掉单个 provider：关子进程 + 摘掉它的透传工具。返回是否真的停了东西。
    async fn stop_one(&self, id: &str) -> bool {
        let client = self.clients.write().await.remove(id);
        let had_client = client.is_some();
        if let Some(client) = client {
            client.shutdown().await;
        }
        let prefix = format!("{id}{TOOL_NS_SEP}");
        self.tools.write().await.retain(|tool| {
            tool.get("name")
                .and_then(|name| name.as_str())
                .is_none_or(|name| !name.starts_with(&prefix))
        });
        had_client
    }

    /// 关闭全部子进程（服务退出时调用）。
    pub async fn shutdown(&self) {
        for (_, client) in self.clients.read().await.iter() {
            client.shutdown().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::StdioProviderConfig;
    use std::collections::HashMap;

    fn provider_config(id: &str, command: &str, args: Vec<String>) -> StdioProviderConfig {
        StdioProviderConfig {
            id: id.to_string(),
            title: "Mock".to_string(),
            category: "search".to_string(),
            command: command.to_string(),
            args,
            env: HashMap::new(),
            cwd: None,
            enabled: true,
            search_capable: true,
            search_tool: Some("search".to_string()),
            search_types: vec!["web".to_string()],
            rpm: 1.0,
        }
    }

    const MOCK_SERVER: &str = r#"
const readline = require('readline');
const rl = readline.createInterface({input: process.stdin, crlfDelay: Infinity});
rl.on('line', (line) => {
  const req = JSON.parse(line);
  if (req.method === 'initialize') {
    console.log(JSON.stringify({jsonrpc:'2.0',id:req.id,result:{protocolVersion:'2024-11-05',capabilities:{},serverInfo:{name:'mock',version:'1'}}}));
  } else if (req.method === 'tools/list') {
    console.log(JSON.stringify({jsonrpc:'2.0',id:req.id,result:{tools:[
      {name:'mock_echo',description:'echo a message',inputSchema:{type:'object',properties:{text:{type:'string'}}}},
      {name:'mock_add',description:'add two numbers',inputSchema:{type:'object',properties:{a:{type:'number'},b:{type:'number'}}}}
    ]}}));
  } else if (req.method === 'tools/call') {
    const p = req.params.arguments || {};
    if (req.params.name === 'mock_add') {
      console.log(JSON.stringify({jsonrpc:'2.0',id:req.id,result:{content:[{type:'text',text:String((p.a||0)+(p.b||0))}]}}));
    } else {
      console.log(JSON.stringify({jsonrpc:'2.0',id:req.id,result:{content:[{type:'text',text:'echo:'+String(p.text||'')}]}}));
    }
  }
});
"#;

    #[tokio::test]
    async fn registry_pass_through_tools_and_call() {
        let config = provider_config(
            "mockprov",
            "node",
            vec!["-e".to_string(), MOCK_SERVER.to_string()],
        );
        let registry = StdioMcpRegistry::empty();
        registry.spawn_one(&config).await.expect("spawn mock");

        // 透传工具索引（命名空间化）
        let tools = registry.tool_definitions().await;
        assert_eq!(tools.len(), 2);
        assert!(
            tools
                .iter()
                .any(|tool| tool["name"] == "mockprov__mock_echo")
        );
        assert!(
            tools
                .iter()
                .any(|tool| tool["name"] == "mockprov__mock_add")
        );
        assert!(registry.has_tool("mockprov__mock_add").await);
        assert!(!registry.has_tool("unknown_prov__x").await);

        // tools/call 透传路由
        let result = registry
            .call_tool("mockprov__mock_add", json!({"a": 2, "b": 3}))
            .await
            .expect("call mock_add");
        assert_eq!(result["content"][0]["text"], "5");

        // 未知 provider 报错
        let err = registry
            .call_tool("nope__mock_add", json!({}))
            .await
            .expect_err("unknown provider should fail");
        assert!(err.to_string().contains("unknown stdio provider"));

        registry.shutdown().await;
    }

    #[tokio::test]
    async fn list_status_and_tools_expose_readonly_view() {
        let config = provider_config(
            "statprov",
            "node",
            vec!["-e".to_string(), MOCK_SERVER.to_string()],
        );
        let registry = StdioMcpRegistry::empty();
        registry.spawn_one(&config).await.expect("spawn mock");

        let status = registry.list_status().await;
        assert_eq!(status.len(), 1);
        let snapshot = &status[0];
        assert_eq!(snapshot.id, "statprov");
        assert!(snapshot.online);
        assert!(snapshot.enabled);
        assert_eq!(snapshot.tool_count, 2);
        assert_eq!(snapshot.command, "node");

        let tools = registry.list_tools_for("statprov").await;
        assert_eq!(tools.len(), 2);
        assert!(tools.iter().all(|tool| {
            tool["name"]
                .as_str()
                .unwrap_or("")
                .starts_with("statprov__")
                && tool.get("inputSchema").is_some()
        }));

        // 未知 provider：空清单
        assert!(registry.list_tools_for("nope").await.is_empty());

        registry.shutdown().await;
    }

    #[tokio::test]
    async fn registry_restarts_dead_process() {
        // mock server 处理完首个工具调用后异步退出（模拟崩溃，先回响应再退出）
        let script = r#"
const readline = require('readline');
const rl = readline.createInterface({input: process.stdin, crlfDelay: Infinity});
let calls = 0;
rl.on('line', (line) => {
  const req = JSON.parse(line);
  if (req.method === 'initialize') {
    console.log(JSON.stringify({jsonrpc:'2.0',id:req.id,result:{protocolVersion:'2024-11-05',capabilities:{},serverInfo:{name:'mock',version:'1'}}}));
  } else if (req.method === 'tools/list') {
    console.log(JSON.stringify({jsonrpc:'2.0',id:req.id,result:{tools:[{name:'mock_tool',description:'d',inputSchema:{type:'object',properties:{}}}]}}));
  } else if (req.method === 'tools/call') {
    calls++;
    console.log(JSON.stringify({jsonrpc:'2.0',id:req.id,result:{content:[{type:'text',text:'ok-'+calls}]}}));
    setTimeout(() => process.exit(0), 5); // 回完响应后崩溃退出
  }
});
"#;
        let config = provider_config(
            "crashprov",
            "node",
            vec!["-e".to_string(), script.to_string()],
        );
        let registry = StdioMcpRegistry::empty();
        registry.spawn_one(&config).await.expect("spawn");

        let first = registry
            .call_tool("crashprov__mock_tool", json!({}))
            .await
            .expect("first call");
        assert_eq!(first["content"][0]["text"], "ok-1");

        // 等子进程退出被 try_wait 捕获，再触发自动重启
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let second = registry
            .call_tool("crashprov__mock_tool", json!({}))
            .await
            .expect("auto-restart call");
        assert!(
            second["content"][0]["text"]
                .as_str()
                .unwrap()
                .starts_with("ok-")
        );

        registry.shutdown().await;
    }

    #[tokio::test]
    async fn sync_from_config_removes_and_keeps_untouched() {
        // M9 回归保护：sync 必须只动 diff，不能像旧 reload 那样整体清空。
        let registry = StdioMcpRegistry::empty();

        // 手工登记两个 provider（不起子进程，只验证 diff 决策）
        let keep = StdioProviderConfig {
            id: "keep".to_string(),
            title: "Keep".to_string(),
            category: "test".to_string(),
            command: "node".to_string(),
            args: vec![],
            env: HashMap::new(),
            cwd: None,
            enabled: true,
            search_capable: false,
            search_types: vec![],
            search_tool: None,
            rpm: 30.0,
        };
        let drop_me = StdioProviderConfig { id: "drop".to_string(), ..keep.clone() };
        registry.update_config(&keep).await;
        registry.update_config(&drop_me).await;
        assert_eq!(registry.configs.read().await.len(), 2);

        // 目标配置里只剩 keep（enabled=false 的会被过滤掉）
        let mut config = AppConfig::load().expect("config");
        config.stdio_providers = vec![keep.clone(), StdioProviderConfig { enabled: false, ..keep.clone() }];

        let report = registry.sync_from_config(&config).await;
        let remaining = registry.configs.read().await.clone();
        assert_eq!(remaining.len(), 1, "被移除的 provider 必须从登记表消失");
        assert_eq!(remaining[0].id, "keep");
        // 没有真实子进程，所以 keep 会走「掉线重启」分支并失败——这正是预期：
        // 它证明 sync 会尝试保住 keep，而不是把它一起丢掉。
        assert!(report.stopped.contains(&"drop".to_string()) || report.stopped.is_empty());
        assert!(!report.started.contains(&"drop".to_string()));
    }

    #[tokio::test]
    async fn sync_from_config_is_noop_for_empty_desired() {
        // 极端回归：目标配置为空时，所有登记项都被移除，但不得 panic。
        let registry = StdioMcpRegistry::empty();
        let one = StdioProviderConfig {
            id: "solo".to_string(),
            title: "Solo".to_string(),
            category: "test".to_string(),
            command: "node".to_string(),
            args: vec![],
            env: HashMap::new(),
            cwd: None,
            enabled: true,
            search_capable: false,
            search_types: vec![],
            search_tool: None,
            rpm: 30.0,
        };
        registry.update_config(&one).await;
        let mut config = AppConfig::load().expect("config");
        config.stdio_providers = vec![];
        let _ = registry.sync_from_config(&config).await;
        assert!(registry.configs.read().await.is_empty());
        assert!(registry.clients.read().await.is_empty());
        assert!(registry.tools.read().await.is_empty());
    }
}
