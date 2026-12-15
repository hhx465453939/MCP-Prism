//! 构建期保障：rust-embed 宏要求 `frontend/out` 在编译期存在。
//!
//! Next.js 15 静态导出（`output: 'export'`）产物落在 `frontend/out`；未构建时
//! 生成占位 `index.html`，让 `cargo build/test` 不依赖前端构建顺序也能通过。
//! 真正的面板产物以 `pnpm --dir frontend build` 覆盖该目录。

use std::path::Path;

fn main() {
    let out = Path::new("frontend/out");
    if !out.is_dir() {
        std::fs::create_dir_all(out).expect("create frontend/out placeholder dir");
    }
    if !out.join("index.html").exists() {
        std::fs::write(
            out.join("index.html"),
            r#"<!doctype html>
<html lang="en">
  <head><meta charset="utf-8"><title>MCP Prism Studio · not built</title></head>
  <body style="font-family:system-ui;background:#09090B;color:#FAFAFA;display:grid;place-items:center;height:100vh;margin:0">
    <div style="text-align:center">
      <h1 style="font-weight:600">MCP Prism Studio</h1>
      <p style="color:#A1A1AA">Next.js console not built. Run pnpm --dir frontend build.</p>
    </div>
  </body>
</html>
"#,
        )
        .expect("write placeholder index.html");
        println!(
            "cargo:warning=frontend/out 未构建，已生成占位 index.html（cd frontend && pnpm install && pnpm build）"
        );
    }
    println!("cargo:rerun-if-changed=frontend/out");
    println!("cargo:rerun-if-changed=frontend/out/index.html");
    println!("cargo:rerun-if-changed=build.rs");
}
