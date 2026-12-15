//! 管理面板静态资源 embed：将 Next.js 15 静态导出产物 `frontend/out` 编译期嵌入。
//!
//! - `frontend/out` 缺失（未跑 `pnpm --dir frontend build`）时，`build.rs` 生成占位
//!   `index.html`，`spa_index` 返回占位说明，避免 cargo 编译失败或运行时黑屏。
//! - Next.js 静态导出包含 `index.html`、清洁路由 `.html`（如 `servers.html` /
//!   `servers/index.html`）与 `/_next/static/*` 哈希资源；由 `server.rs` 的 SPA
//!   fallback 路由统一解析并附带正确 MIME / 缓存头。
//! - 生产单二进制零 Node 运行时（ADR-4）。

use rust_embed::RustEmbed;
use std::borrow::Cow;

#[derive(RustEmbed)]
#[folder = "frontend/out"]
struct Assets;

/// 面板 SPA 首页 HTML（未构建时为占位说明）。
pub fn spa_index() -> String {
    match Assets::get("index.html") {
        Some(file) => String::from_utf8_lossy(&file.data).into_owned(),
        None => placeholder_html(),
    }
}

fn placeholder_html() -> String {
    r#"<!doctype html>
<html lang="en">
  <head><meta charset="utf-8"><title>MCP Prism Studio · not built</title></head>
  <body style="font-family:system-ui,-apple-system,Segoe UI,sans-serif;background:#09090B;color:#FAFAFA;display:grid;place-items:center;height:100vh;margin:0">
    <div style="text-align:center;max-width:520px">
      <h1 style="font-weight:600;letter-spacing:-0.02em">MCP Prism Studio</h1>
      <p style="color:#A1A1AA">The Next.js 15 console has not been built yet.</p>
      <pre style="background:#18181B;border:1px solid #27272A;padding:14px 18px;border-radius:8px;color:#10B981;display:inline-block;text-align:left">pnpm --dir frontend install
pnpm --dir frontend build</pre>
      <p style="color:#71717A;font-size:13px">Rebuild the Rust binary to embed frontend/out.</p>
    </div>
  </body>
</html>
"#
    .to_string()
}

/// 读取嵌入资源（相对 `frontend/out` 根的路径）。
///
/// rust-embed 返回的 `Cow`：release 为零拷贝内嵌数据，debug 走磁盘读取。
pub fn asset(file: &str) -> Option<Cow<'static, [u8]>> {
    Assets::get(file.trim_start_matches('/')).map(|content| content.data)
}

/// 是否存在已构建的真实面板（`index.html` 存在；占位页存在时也算 true，见下方 helper）。
pub fn has_built_frontend() -> bool {
    Assets::get("index.html").is_some()
}

/// 已构建的 Next.js 面板是否带 `/_next/` 产物（用于区分占位页与真实构建）。
pub fn is_next_build() -> bool {
    asset_paths()
        .iter()
        .any(|path| path.starts_with("_next/static/"))
}

/// 列出全部嵌入资源路径（测试/诊断用）。
pub fn asset_paths() -> Vec<String> {
    Assets::iter().map(|path| path.into_owned()).collect()
}

/// 找一个指定前缀的嵌入资源（例如 `_next/static/`），供冒烟测试断言。
pub fn first_asset_with_prefix(prefix: &str) -> Option<String> {
    asset_paths().into_iter().find(|path| path.starts_with(prefix))
}

/// 清洁路由解析：`servers` → `servers.html` 或 `servers/index.html`。
pub fn resolve_route_html(path: &str) -> Option<String> {
    let trimmed = path.trim_start_matches('/').trim_end_matches('/');
    if trimmed.is_empty() {
        return Some(spa_index());
    }
    for candidate in [
        format!("{trimmed}.html"),
        format!("{trimmed}/index.html"),
        format!("{trimmed}.txt"),
    ] {
        if let Some(data) = Assets::get(&candidate) {
            return Some(String::from_utf8_lossy(&data.data).into_owned());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spa_index_always_returns_html() {
        let html = spa_index();
        assert!(html.contains("<html") || html.contains("<!doctype"));
    }

    #[test]
    fn asset_lookup_is_consistent() {
        if has_built_frontend() {
            assert!(asset("index.html").is_some());
        }
        // 未构建时为占位页（无 _next 资源），绝不 panic。
        assert!(resolve_route_html("/").is_some());
    }

    #[test]
    fn placeholder_has_no_legacy_navy_color() {
        if !is_next_build() {
            assert!(!spa_index().to_ascii_uppercase().contains("0F1B26"));
        }
    }
}
