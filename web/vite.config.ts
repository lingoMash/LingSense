import { resolve } from 'node:path'
import { defineConfig, loadEnv } from 'vite'
import { createVitePlugins } from './build/plugins'

// https://vitejs.dev/config/
export default defineConfig(({ mode }) => {
  // 根据当前工作目录中的 `mode` 加载 .env 文件
  const env = loadEnv(mode, __dirname, '') as ImportMetaEnv
  // 开发期把同源请求转发到 LingSense 后端；生产由 Rust 单二进制同源提供（PLAN §8.5）
  const proxyTarget = env.VITE_API_TARGET || 'http://127.0.0.1:8088'
  const proxyPrefixes = ['/api', '/healthz', '/readyz', '/spike', '/metrics', '/api-docs']

  return {
    base: env.VITE_BASE_URL,
    plugins: createVitePlugins(env),
    resolve: {
      alias: {
        '@': resolve(__dirname, 'src'),
      },
    },
    server: {
      host: '0.0.0.0',
      proxy: Object.fromEntries(
        proxyPrefixes.map(prefix => [prefix, { target: proxyTarget, changeOrigin: true }]),
      ),
    },
    build: {
      target: 'esnext',
      reportCompressedSize: false, // 启用/禁用 gzip 压缩大小报告
    },
    optimizeDeps: {
      include: ['echarts', 'md-editor-v3', 'quill'],
    },
  }
})
