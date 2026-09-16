import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'

// dev 时代理到 8787（MCP/API/metrics）；产物 embed 后与 Rust 服务同源，无需代理
export default defineConfig({
  plugins: [vue()],
  server: {
    port: 5173,
    proxy: {
      '/api': 'http://127.0.0.1:8787',
      '/mcp': 'http://127.0.0.1:8787',
      '/metrics': 'http://127.0.0.1:8787',
    },
  },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
  },
})
