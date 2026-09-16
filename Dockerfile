# 面板前端构建阶段（Vue3 + Vite → dist/）
FROM node:22-bookworm-slim AS frontend-builder
WORKDIR /app/frontend
COPY frontend/package.json frontend/pnpm-lock.yaml frontend/pnpm-workspace.yaml ./
RUN npm install -g pnpm@12
COPY frontend/ ./
RUN pnpm install --frozen-lockfile && pnpm build

# Rust 构建阶段（rust-embed 在编译期吸收 frontend/dist）
FROM rust:1.98-bookworm AS builder
WORKDIR /app

COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY build.rs ./
COPY --from=frontend-builder /app/frontend/dist ./frontend/dist

RUN cargo build --release

FROM debian:bookworm-slim
WORKDIR /app

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /app/target/release/mcp-prism /usr/local/bin/mcp-prism
COPY .env.example /app/.env.example

EXPOSE 8787 10950

CMD ["mcp-prism", "serve"]
