import { resolve } from 'node:path'
import { defineConfig, loadEnv } from 'vite'
import { createVitePlugins } from './build/plugins'

// https://vitejs.dev/config/
export default defineConfig(({ mode }) => {
  // 根据当前工作目录中的 `mode` 加载 .env 文件
  const env = loadEnv(mode, __dirname, '') as ImportMetaEnv
  // 开发期把同源请求转发到 LingSense 后端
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
      // Vite 默认只接受 localhost 与 IP 作为 Host，经 IDE 预览域名 / WSL 主机名访问时
      // 会先被拦成 403（Blocked request）；开发期放开 Host 白名单，避免登录页打不开。
      allowedHosts: true,
      proxy: Object.fromEntries(
        proxyPrefixes.map(prefix => [
          prefix,
          {
            target: proxyTarget,
            changeOrigin: true,
            // 实时通道经 /api 升级：开启 WebSocket 代理，并把握手 Origin 改写到后端目标源，
            // 使本地开发同源握手通过后端 Origin 校验。
            ws: prefix === '/api',
            rewriteWsOrigin: prefix === '/api',
          },
        ]),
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
