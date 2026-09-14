# 图谱工具使用指南（agent-reference/tooling.md · 项目级）

> 由 dev-host-init 生成（2026-09-14），属参考型数据：命中「图谱工具使用 / CLI 不可用 / Shell 或依赖构建故障」任务时读取，不常驻注入。
> 核心思想：**图谱先行 → 索引保障 → 兜底直读**。codebase-memory-mcp 的知识图谱已经是代码关系的结构化完整视图，查询图谱替代逐文件阅读，每少一次 `read` 调用就是约 **99% 的 token 节省**。

## CLI 速查（本机已装 codebase-memory-mcp）

```bash
# 1. 查已索引项目（后续查询的 project 参数用返回的 name 字段）
codebase-memory-mcp cli list_projects

# 2. 本仓库项目名（已索引）：E-Development-MCP-Prism
codebase-memory-mcp cli index_repository --repo-path E:/Development/MCP-Prism --mode full

# 3. 查询（推荐 stdin 写法）
echo '{"project":"E-Development-MCP-Prism","name_pattern":".*Standard.*","label":"Function"}' | codebase-memory-mcp cli search_graph
echo '{"project":"E-Development-MCP-Prism","function_name":"std","direction":"both"}' | codebase-memory-mcp cli trace_path
echo '{"project":"E-Development-MCP-Prism","query":"MATCH (f:Function) RETURN f.qualified_name LIMIT 5"}' | codebase-memory-mcp cli query_graph
```

## 场景 → 工具映射（必选路径）

| 你想知道 / 你要做的事 | 调用的 MCP 工具 |
|---|---|
| 这个项目整体结构？语言、包、入口、路由 | `get_architecture()` |
| 这个函数/类被谁调用了？ | `trace_path(function_name, direction="inbound")` |
| 这个函数调用了谁？ | `trace_path(function_name, direction="outbound")` |
| 找名字带 X 的函数/类/方法 | `search_graph(name_pattern=".*X.*", label=["Function","Class"])` |
| 两类代码之间的关系（继承/实现/调用） | `query_graph("MATCH (a)-[:INHERITS\|IMPLEMENTS\|CALLS]->(b) WHERE a.name = 'X'")` |
| 源码里搜关键词 | `search_code(pattern="TODO")` |
| 只记得功能不记得名字 | `search_graph(name_pattern)` → 必要时 `semantic_query` |
| 看某个函数/类的具体代码 | `get_code_snippet(qualified_name)` |
| 改了代码，影响范围？ | `detect_changes()` |
| 检查文件/路径有没有被索引 | `index_status` / `search_code(files)` |
| 获取索引统计（节点、边、标签） | `get_graph_schema()` |

## 强制执行顺序（三层 fallback 状态机）

```
Layer 1 — 图谱查询（必须优先）
   调用：search_graph / trace_path / get_code_snippet / query_graph / get_architecture
   项目未索引 / 索引过期？ → 走 Layer 2；完成后回到本层
   不满足 ↓（仅当图谱确实无法回答）→ 配置/文档/非代码文件可直接精准检索

Layer 2 — 索引保障（关键：重新 embedding，禁止跳过图谱直读）
   未索引：index_repository（repo_path=仓库根，模式 full/moderate/fast 按规模）
   过期（代码比索引新：未提交变更/本次会话新写/他人刚 push）：
        detect_changes 检查影响，或 index_repository 重新 embedding
   ⚠️ 完成后【必须回到 Layer 1 再查一次】——索引追上代码后通常就命中了
   ❌ 禁止"搜不到 → 跳过图谱 → 直接 read"（index 干废的根源）

Layer 3 — 直读兜底（final fallback，仅重索引后仍搜不到时）
   先 index_status 确认已索引 → search_code(files) 定位 → read(path) 行级
```

### 硬约束

- ❌ 不允许跳过 Layer 1 直接读/grep 代码文件（配置/文档/日志除外）
- ❌ 不允许索引建成后不查图谱直接读
- ❌ 不允许"搜不到就跳读"：空结果先查参数 → 参数无误则重新 embedding → 回图谱重查 → 仍无才兜底 read
- trace/search 返回空时，先查参数（拼写/label/方向/项目名）而不是立即 fallback

## 常见反例（禁止 🚫）

| ❌ 别这样做 | ✅ 应该这样做 |
|---|---|
| `read src/service.rs` 逐行读 | `get_code_snippet("provider_catalog")` / `trace_path` |
| `ls src/` 然后挨个读 | `get_architecture()` |
| `grep -r "provider_catalog" src/` | `search_code(pattern="provider_catalog")` |
| 用 `read` 看函数实现 | `get_code_snippet("issue_wrapped_key")` |
| 手动读 fileA→fileB 追调用链 | `trace_path("process_jsonrpc_request", depth=5)` |
| 搜不到说"没找到"然后放弃 | `search_graph` 确认 symbol 存在性，或 `search_code` 搜关键词 |

## 本地经验（MCP-Prism）

- 本仓库已索引（1808 节点 / 4183 边），元数据刚新鲜度与 git HEAD 绑定；改了代码要 `detect_changes` 或重索引后再查。
- `config/prism/stdio_providers.json` 未入库（`.gitignore` 不含但从未提交；由用户本地维护），图谱内无该文件，关于 stdio 配置内容直接 read 该 JSON。
- `src/server.rs` 路由集中在 `build_router`（一行一个 route）；索引该文件定位 handler 准确。