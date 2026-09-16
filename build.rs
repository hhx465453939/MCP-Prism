//! 构建期保障：rust-embed 宏要求 `frontend/dist` 在编译期存在。
//!
//! 前端未构建（`frontend/dist` 缺失）时生成占位 index.html，
//! 让 `cargo build` 不依赖前端构建顺序也能通过；占位页由
//! `src/embedded.rs` 的 `Assets::get("index.html")` 兜底渲染。
//! 真正的面板产物以 `cd frontend && pnpm install && pnpm build` 覆盖该目录。

use std::path::Path;

fn main() {
    let dist = Path::new("frontend/dist");
    if !dist.is_dir() {
        std::fs::create_dir_all(dist).expect("create frontend/dist placeholder dir");
        std::fs::write(
            dist.join("index.html"),
            r#"<!doctype html>
<html lang="zh-CN">
  <head><meta charset="utf-8"><title>MCP Prism 管理台 · 未构建</title></head>
  <body style="font-family:system-ui;background:#0F1B26;color:#E4EEF5;display:grid;place-items:center;height:100vh;margin:0">
    <div style="text-align:center">
      <h1 style="font-weight:600">MCP Prism 管理台</h1>
      <p style="color:#93A7B8">前端尚未构建。</p>
      <pre style="background:#172633;padding:14px 18px;border-radius:8px;color:#4DA3FF;display:inline-block;text-align:left">cd frontend && pnpm install && pnpm build</pre>
      <p style="color:#5C7285;font-size:13px">构建完成后重新编译 Rust 二进制即可内嵌面板。</p>
    </div>
  </body>
</html>
"#,
        )
        .expect("write placeholder index.html");
        println!(
            "cargo:warning=frontend/dist 未构建，已生成占位 index.html（cd frontend && pnpm install && pnpm build）"
        );
    }
    println!("cargo:rerun-if-changed=frontend/dist");
    println!("cargo:rerun-if-changed=build.rs");
}
