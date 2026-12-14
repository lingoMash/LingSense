#!/usr/bin/env node
/**
 * LingSense 前后端启停脚本（单一入口，开发模式）。
 *
 * 用法：
 *   node scripts/dev.mjs start   [all|backend|frontend]
 *   node scripts/dev.mjs stop    [all|backend|frontend]
 *   node scripts/dev.mjs restart [all|backend|frontend]
 *   node scripts/dev.mjs status  [all|backend|frontend]
 *
 * 环境变量：
 *   BIND_ADDR        后端监听地址，默认沿用 config/default.toml（0.0.0.0:8088）
 *   FRONTEND_PORT    前端开发端口，默认 9980
 *   LINGSENSE_RUN    运行目录，默认 <仓库>/.run（PID 与日志）
 *
 * 后台进程的 PID 与日志写入 .run/，stop 会结束整个进程树。
 */
import { spawn, spawnSync } from 'node:child_process'
import fs from 'node:fs'
import net from 'node:net'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url))
const ROOT = path.dirname(SCRIPT_DIR)
const WEB_DIR = path.join(ROOT, 'web')
const RUN_DIR = path.resolve(ROOT, process.env.LINGSENSE_RUN || '.run')
const LOG_DIR = path.join(RUN_DIR, 'logs')

const BACKEND = 'backend'
const FRONTEND = 'frontend'
const TARGETS = [BACKEND, FRONTEND]

const HELP = `LingSense 启停脚本（开发模式）

用法：
  node scripts/dev.mjs start   [all|backend|frontend]
  node scripts/dev.mjs stop    [all|backend|frontend]
  node scripts/dev.mjs restart [all|backend|frontend]
  node scripts/dev.mjs status  [all|backend|frontend]

示例：
  node scripts/dev.mjs start all       启动后端与前端
  node scripts/dev.mjs stop backend    停止后端
  node scripts/dev.mjs restart frontend
  node scripts/dev.mjs status

环境变量：
  BIND_ADDR        后端监听地址（默认沿用配置文件）
  FRONTEND_PORT    前端开发端口（默认 9980）
  LINGSENSE_RUN    运行目录（默认 .run）

PID 与日志位于 ${path.relative(ROOT, RUN_DIR)}/，日志可用任意工具持续查看。`

const [action = 'help', rawTarget = 'all'] = process.argv.slice(2)

if (action === 'help' || action === '--help' || action === '-h') {
  console.log(HELP)
  process.exit(0)
}

if (!['start', 'stop', 'restart', 'status'].includes(action)) {
  console.error(`未知操作：${action}\n`)
  console.log(HELP)
  process.exit(1)
}

let targets
try {
  targets = resolveTargets(rawTarget)
}
catch (error) {
  console.error(`${error.message}\n`)
  console.log(HELP)
  process.exit(1)
}

fs.mkdirSync(LOG_DIR, { recursive: true })

const backendPort = resolveBackendPort()
const frontendPort = resolveFrontendPort()

// 直接启动 Vite：避免 pnpm/cmd 包装进程退出导致 PID 失准，stop 可精确结束进程树。
const VITE_BIN = path.join(WEB_DIR, 'node_modules', 'vite', 'bin', 'vite.js')
const COMMANDS = {
  [BACKEND]: {
    label: '后端',
    file: 'cargo',
    args: ['run', '-p', 'lingsense-server'],
    display: 'cargo run -p lingsense-server',
    cwd: ROOT,
    log: path.join(LOG_DIR, 'backend.log'),
    url: `http://127.0.0.1:${backendPort}`,
  },
  [FRONTEND]: {
    label: '前端',
    file: process.execPath,
    args: [VITE_BIN, '--mode', 'dev', '--port', String(frontendPort), '--strictPort'],
    display: `vite --mode dev --port ${frontendPort} --strictPort`,
    cwd: WEB_DIR,
    log: path.join(LOG_DIR, 'frontend.log'),
    url: `http://127.0.0.1:${frontendPort}`,
  },
}

switch (action) {
  case 'start':
    await startTargets(targets)
    break
  case 'stop':
    await stopTargets([...targets].reverse())
    break
  case 'restart':
    await stopTargets([...targets].reverse())
    await startTargets(targets)
    break
  case 'status':
    printStatus(targets)
    break
}

/** 归一化目标参数：all / backend / frontend 及常用别名。 */
function resolveTargets(value) {
  const normalized = String(value || 'all').trim().toLowerCase()
  if (normalized === 'all')
    return [...TARGETS]
  if (['backend', 'api', 'server'].includes(normalized))
    return [BACKEND]
  if (['frontend', 'web', 'ui'].includes(normalized))
    return [FRONTEND]
  throw new Error(`未知目标：${value}`)
}

/** 后端端口：从 BIND_ADDR 读取，缺省与 config/default.toml 一致。 */
function resolveBackendPort() {
  const bind = (process.env.BIND_ADDR || '').trim()
  if (!bind)
    return 8088
  const port = Number(bind.split(':').at(-1))
  return Number.isInteger(port) && port > 0 ? port : 8088
}

/** 前端端口：默认 9980，与 web/package.json 的 dev 脚本一致。 */
function resolveFrontendPort() {
  const port = Number(process.env.FRONTEND_PORT || 9980)
  return Number.isInteger(port) && port > 0 ? port : 9980
}

/** 探测本机端口是否已被占用，用于启动前给出明确提示。 */
function isPortInUse(port) {
  return new Promise((resolve) => {
    const socket = net.connect({ host: '127.0.0.1', port })
    const finish = (value) => {
      socket.destroy()
      resolve(value)
    }
    socket.setTimeout(800)
    socket.once('connect', () => finish(true))
    socket.once('timeout', () => finish(false))
    socket.once('error', () => finish(false))
  })
}

async function startTargets(list) {
  for (const target of list) {
    if (isRunning(readRecord(target))) {
      console.log(`${COMMANDS[target].label}已在运行（PID ${readRecord(target).pid}），跳过启动。`)
      continue
    }
    await start(target)
  }
}

async function start(target) {
  const spec = COMMANDS[target]
  if (target === FRONTEND && !fs.existsSync(VITE_BIN)) {
    console.error('前端依赖未安装：请先在 web 目录执行 pnpm install。')
    process.exitCode = 1
    return
  }
  const port = target === BACKEND ? backendPort : frontendPort
  if (await isPortInUse(port)) {
    console.error(`${spec.label}端口 ${port} 已被占用，请先停止占用该端口的进程。`)
    process.exitCode = 1
    return
  }
  const record = readRecord(target)
  if (record)
    removeRecord(target)

  fs.appendFileSync(spec.log, `\n===== ${new Date().toISOString()} 启动 ${spec.display} =====\n`)
  const logFd = fs.openSync(spec.log, 'a')
  const child = spawn(spec.file, spec.args, {
    cwd: spec.cwd,
    detached: true,
    stdio: ['ignore', logFd, logFd],
    windowsHide: true,
    env: process.env,
  })
  fs.closeSync(logFd)
  child.once('error', (error) => {
    console.error(`${spec.label}启动失败：${error.message}`)
    removeRecord(target)
    process.exitCode = 1
  })
  child.unref()

  writeRecord(target, {
    pid: child.pid,
    target,
    command: spec.display,
    cwd: spec.cwd,
    log: path.relative(ROOT, spec.log),
    startedAt: new Date().toISOString(),
  })

  // 命令缺失或参数错误会立刻退出，稍等片刻给出明确提示。
  await sleep(800)
  if (!isAlive(child.pid)) {
    console.error(`${spec.label}启动失败，请查看日志：${spec.log}`)
    removeRecord(target)
    process.exitCode = 1
    return
  }
  console.log(`${spec.label}已启动（PID ${child.pid}）：${spec.url}`)
  console.log(`  日志：${spec.log}`)
}

async function stopTargets(list) {
  for (const target of list)
    await stop(target)
}

async function stop(target) {
  const spec = COMMANDS[target]
  const record = readRecord(target)
  if (!record) {
    console.log(`${spec.label}未在运行。`)
    return
  }
  if (!isAlive(record.pid)) {
    console.log(`${spec.label}进程已退出，清理 PID 记录。`)
    removeRecord(target)
    return
  }
  console.log(`${spec.label}停止中（PID ${record.pid}）...`)
  if (!await killTree(record.pid)) {
    console.error(`${spec.label}停止失败，请手动结束 PID ${record.pid}。`)
    process.exitCode = 1
    return
  }
  removeRecord(target)
  console.log(`${spec.label}已停止。`)
}

function printStatus(list) {
  for (const target of list) {
    const spec = COMMANDS[target]
    const record = readRecord(target)
    if (!record) {
      console.log(`${spec.label}：未运行`)
      continue
    }
    if (!isAlive(record.pid)) {
      console.log(`${spec.label}：未运行（清理残留 PID ${record.pid}）`)
      removeRecord(target)
      continue
    }
    console.log(
      `${spec.label}：运行中（PID ${record.pid}，启动于 ${record.startedAt}，${spec.url}）`,
    )
    console.log(`  日志：${path.join(ROOT, record.log)}`)
  }
}

/** 读取 PID 记录；文件缺失或损坏时返回 null。 */
function readRecord(target) {
  const file = recordFile(target)
  if (!fs.existsSync(file))
    return null
  try {
    // IDE 可能以 UTF-8 BOM 重写运行记录，解析前先去掉 BOM。
    return JSON.parse(fs.readFileSync(file, 'utf8').replace(/^\uFEFF/, ''))
  }
  catch {
    return null
  }
}

function writeRecord(target, record) {
  fs.writeFileSync(recordFile(target), `${JSON.stringify(record, null, 2)}\n`)
}

function removeRecord(target) {
  try {
    fs.rmSync(recordFile(target), { force: true })
  }
  catch {
    // 清理失败不影响主流程
  }
}

function recordFile(target) {
  return path.join(RUN_DIR, `${target}.json`)
}

/** 进程是否存在；无权限探测时按存在处理，避免误判。 */
function isAlive(pid) {
  if (!Number.isInteger(pid) || pid <= 0)
    return false
  try {
    process.kill(pid, 0)
    return true
  }
  catch (error) {
    return error.code === 'EPERM'
  }
}

function isRunning(record) {
  return Boolean(record && isAlive(record.pid))
}

/** 结束整个进程树：Windows 用 taskkill /T，POSIX 结束独立进程组。 */
async function killTree(pid) {
  if (process.platform === 'win32') {
    spawnSync('taskkill', ['/PID', String(pid), '/T', '/F'], { stdio: 'ignore' })
    return await waitForExit(pid, 8_000)
  }

  signalGroup(pid, 'SIGTERM')
  if (await waitForExit(pid, 8_000))
    return true
  signalGroup(pid, 'SIGKILL')
  return await waitForExit(pid, 3_000)
}

function signalGroup(pid, signal) {
  try {
    process.kill(-pid, signal)
  }
  catch {
    try {
      process.kill(pid, signal)
    }
    catch {
      // 进程已退出
    }
  }
}

async function waitForExit(pid, timeoutMs) {
  const deadline = Date.now() + timeoutMs
  while (Date.now() < deadline) {
    if (!isAlive(pid))
      return true
    await sleep(150)
  }
  return !isAlive(pid)
}

function sleep(ms) {
  return new Promise(resolve => setTimeout(resolve, ms))
}
