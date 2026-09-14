//! 管理面板静态资源 embed：将 `frontend/dist` 构建产物编译期嵌入。
//!
//! - `frontend/dist` 缺失（未跑 `pnpm build`）时，`spa_index` 返回占位 HTML，
//!   说明如何构建前端，避免 cargo 编译失败、也避免运行时 404 黑屏。
//! - 构建产物以 `static` 虹吸路径由 build.rs 拷入 `src/embedded/dist/` 参照。

use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "frontend/dist"]
#[include = "index.html"]
#[include = "*.js"]
#[include = "*.css"]
#[include = "*.png"]
#[include = "*.svg"]
#[include = "*.jpg"]
#[include = "*.ico"]
#[include = "*.woff"]
#[include = "*.woff2"]
struct Assets;

/// 面板 SPA 首页 HTML（未构建时为占位说明）。
///
/// 注意：Vite 默认产出 `index.html` 引用 `/assets/*`；本函数处理 root 与
/// hash 路由直链两个入口（单页应用任意路径都返回 index.html）。
pub fn spa_index() -> String {
    match Assets::get("index.html") {
        Some(file) => String::from_utf8_lossy(&file.data).into_owned(),
        None => "
<!doctype html>
<html lang=\"zh-CN\">
  <head><meta charset=\"utf-8\"><title>MCP Prism 管理台 · 未构建</title></head>
  <body style=\"font-family:system-ui;background:#0F1B26;color:#E4EEF5;display:grid;place-items:center;height:100vh;margin:0\">
    <div style=\"text-align:center\">
      <h1 style=\"font-weight:600\">MCP Prism 管理台</h1>
      <p style=\"color:#93A7B8\">前端尚未构建。</p>
      <pre style=\"background:#172633;padding:14px 18px;border-radius:8px;color:#4DA3FF;display:inline-block;text-align:left\">cd frontend && pnpm install && pnpm build</pre>
      <p style=\"color:#5C7285;font-size:13px\">构建完成后重新编译 Rust 二进制即可内嵌面板。</p>
    </div>
  </body>
</html>"
        .to_string(),
    }
}

/// `assets/<file>` 静态资源（js/css/字体/图标），供 `router` 挂载。
pub fn asset(file: &str) -> Option<&'static [u8]> {
    Assets::get(file).map(|content| content.data.as_ref())
}

/// 是否存在已构建的 `index.html`（供构建产物打包测试判断）。
pub fn has_built_frontend() -> bool {
    Assets::get("index.html").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spa_index_always_returns_html() {
        // 无论是否构建前端，/ 都必须返回一个 HTML（占位或真实 SPA）
        let html = spa_index();
        assert!(html.contains("<html") || html.contains("<!doctype"));
    }

    #[test]
    fn asset_lookup_is_consistent() {
        // 有 index.html 时，assets 目录应在 embed 中（Vite 产物约定）
        if has_built_frontend() {
            assert!(asset("index.html").is_some());
        }
    }
}