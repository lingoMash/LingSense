# 会话安全管控链路审查报告

- 审查对象：LingSense 会话与认证链路（会话签发 / 会话过期 / 免登录 URL 白名单 / 非法请求与未认证请求处理）
- 审查日期：2026-12-14
- 审查方式：静态代码审查（Rust 后端 `crates/`、前端 `web/`、部署 `docker/`、配置 `config/`），按 OWASP Top 10:2025 与 ASVS 5.0 口径核对；未启动服务做实请求重放
- 结论：链路主干设计正确（不透明令牌 + Redis 哈希存储 + 失败关闭 + 每请求回查用户状态），**存在 1 个高危、4 个中危、4 个低危、2 个提示项**。高危项是登录失败限流可被请求头伪造绕过，会直接击穿唯一的抗自动化控制。

严重度口径沿用 OWASP 审查口径：Critical = 未认证即可接管或批量数据泄露；High = 已认证越权，或未认证即可击穿关键防护；Medium = 需要特定前置条件或不常见路径；Low = 无已证实利用路径的纵深缺口；Info = 加固建议。

---

## 一、链路地图

请求进入后的信任边界与校验点：

```
HTTP 请求
  └─ request_id::layer        读/生成 x-request-id（校验字符集，见 crates/lingsense-api/src/request_id.rs:65）
       └─ whitelist::layer    运维端点直通 → 白名单直通 → 否则必须 Bearer，认证后把 Principal 注入 extensions
            │                 （crates/lingsense-api/src/whitelist.rs:83）
            └─ envelope::layer  /api/v1 成功响应统一包 { code, data, requestId }
                 └─ handler  Authenticated / ScopedPrincipal 提取器二次认证 + require_permission 权限码
```

关键事实：

- 网关（Gate）只做"是否已登录"，**不做权限判定**；权限判定在 handler 里的 `require_permission`。
- 提取器不信任 extensions 里的主体之外的任何东西，且 extensions 缺失时会自己再认证一次 —— 这正是白名单误配不会直接变成越权的原因（见 F7）。
- 会话存储在 Redis，键 `lingsense:session:{sha256(token)}`，值为主体的 JSON 快照；用户会话索引 `lingsense:user_sessions:{user_id}`（SET）。
- 令牌为 32 字节 `OsRng` 随机数 + base64url，仅在 Redis 存 SHA-256 摘要（crates/lingsense-auth/src/service_impl.rs:549-560）。
- `authenticate` 每次请求都会回查 Postgres 的 `user` 与 `authz_version`，用户不存在/停用即删会话并拒绝（crates/lingsense-auth/src/service_impl.rs:359-428）。
- 前端令牌存 `localStorage` 的 `accessToken`，请求时注入 `Authorization` 头；401 时清本地并跳登录页。

业务 handler 认证覆盖率（实际统计）：`system.rs` 40/40、`file.rs` 8/8、`log.rs` 2/2、`scripts.rs` 2/2、`ui.rs` 2/2 均使用 `Authenticated` 或 `ScopedPrincipal`；无认证的 handler 仅 `health` / `metrics` / `openapi` 三个运维端点。

---

## 二、结论摘要

| 编号 | 严重度 | 标题 | 可利用性 |
|---|---|---|---|
| F1 | **High** | 登录失败限流可被 `X-Forwarded-For` 伪造绕过 | 未认证远程，直接可打 |
| F2 | Medium | 登录标识无长度上限，未认证即可膨胀 Redis 键 | 未认证远程，直接可打 |
| F3 | Medium | 会话撤销不完整（索引 TTL 收缩 / 撤销竞态 / 失败静默） | 需长短会话混用等确定条件 |
| F4 | Medium | 账号枚举（停用账号 403 + 登录耗时差异） | 未认证远程 |
| F5 | Medium | 访问令牌长期驻留 `localStorage` | 需 XSS / 恶意脚本为前提 |
| F6 | Low | `/spike/chat` 绕过统一鉴权闸门，账目落到 bootstrap 工作区 | 需已认证且持有 `sys_chat_use` |
| F7 | Low | 免登录 URL 白名单模式无校验，`*` 可关闭闸门 | 取决于运维配置 |
| F8 | Low | 缺空闲超时、重新认证与并发会话上限 | 令牌泄露后放大影响 |
| F9 | Low | 响应头缺 `WWW-Authenticate` / `Cache-Control: no-store` / `Retry-After` | 低 |
| F10 | Low | 运维端点未认证且回显存储错误文本 | 未认证远程 |
| F11 | Info | 密码策略未对齐 ASVS 5.0 L1（弱口令库 / 泄露口令） | 加固建议 |
| F12 | Info | 开发编排内固定明文凭据 | 仅开发环境 |

---

## 三、详细发现

### F1 [High] 登录失败限流可被 `X-Forwarded-For` 伪造绕过（CWE-307, OWASP A07:2025）

**Location:** `crates/lingsense-api/src/auth.rs:360-383`、`crates/lingsense-auth/src/service_impl.rs:195-208`、`service_impl.rs:265-282`

**Path:** `POST /api/v1/auth/login`（默认白名单，免登录）→ `client_info()` 从 `X-Forwarded-For` 取**第一个**值、缺失时取 `X-Real-IP` → `max_failures_key()` 把该值拼成 `lingsense:login_fail:{workspace}:{identifier}:{ip}` → 每次请求换一个伪造 IP 即得到一个全新计数桶 → `failures > login_max_failures` 永不成立。

**Impact:** 未认证远程攻击者对任意已知账号做无限次口令猜测，唯一生效的抗自动化控制被完全绕过；同时每个请求都会触发一次 Postgres 用户查询（命中账号后还有 Argon2 验算），形成放大效应。此外登录日志 `client_ip` 可任意伪造，审计追溯失真（A09:2025）。

部署侧加剧因素：`docker/compose.yaml` 未包含任何反向代理，服务直接监听并对宿主发布端口，`X-Forwarded-For` 完全由客户端控制；即使前置了代理，取**第一个**值仍是客户端可控值（代理是追加而非覆盖）。

**Fix:** 只信任代理链。

```rust
// 1) 路由改为带 ConnectInfo，拿到真实对端地址
axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())

// 2) 仅当对端属于可信代理时才解析 XFF，并从右向左跳过可信跳
fn client_ip(peer: SocketAddr, headers: &HeaderMap, trusted: &[IpNet]) -> IpAddr {
    if !trusted.iter().any(|net| net.contains(&peer.ip())) {
        return peer.ip(); // 非可信来源：忽略一切转发头
    }
    headers.get_all("x-forwarded-for").iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter_map(|s| s.trim().parse::<IpAddr>().ok())
        .rfind(|ip| !trusted.iter().any(|net| net.contains(ip)))
        .unwrap_or(peer.ip())
}
```

同时把 `server.trusted_proxies` 加入配置（默认空 = 全部忽略转发头），并考虑对 `identifier` 维度单独加限流（当前只按 IP+账号组合计数，攻击者换 IP 即重置）。

**Confidence:** Confirmed（代码路径直接；未做运行时复现）

**状态：已修复。** 新增 `server.trusted_proxies`（默认空 = 忽略一切转发头）与 `crates/lingsense-api/src/client_ip.rs`：只有 TCP 对端属于可信代理时才解析 `X-Forwarded-For`，并从右向左跳过可信跳取第一个不可信地址；对端地址来自 `ConnectInfo<SocketAddr>`（`main.rs` 改用 `into_make_service_with_connect_info`）。配置非法时启动即失败；修复后限流键中的 IP 不再由客户端决定。

---

### F2 [Medium] 登录标识无长度上限，未认证即可膨胀 Redis 键（CWE-400, OWASP A06:2025）

**Location:** `crates/lingsense-api/src/auth.rs:125-138`（`LoginPayload` 无任何长度/字符集校验）、`crates/lingsense-auth/src/service_impl.rs:195-208,252-269`

**Path:** 未认证 `POST /api/v1/auth/login`，`identifier` 只判空、不判长度 → 拼进 Redis 键后 `INCR` + `EXPIRE 900`。axum 默认请求体上限 2 MiB，因此单次请求即可创建一个 MB 级、存活 15 分钟的键；换不同 `identifier` 连续发送即可无上限堆积键。

**Impact:** 会话与限流共用同一 Redis 实例（`main.rs:57-76`）。Redis 内存被打满后会话读写失败，`AuthError::Unavailable` → HTTP 500 → 全站登录态失效（失败关闭，属正确行为但被转成拒绝服务）。同一路径也污染限流键空间。

**Fix:** 在 `LoginPayload` 入口做正向校验，并让键定长。

```rust
if payload.identifier.chars().count() > 128 { /* invalid_arguments */ }
// 键里用摘要而不是原文
let key = format!("lingsense:login_fail:{workspace}:{digest}:{ip}",
                  digest = hex(sha256(identifier.trim().to_lowercase())));
```

`password` 同样加上限（如 1..=128），避免超长输入进入 Argon2。

**Confidence:** Confirmed

---

### F3 [Medium] 会话撤销不完整（CWE-613, OWASP A07:2025）

**Location:** `crates/lingsense-auth/src/session.rs:70-121`、`crates/lingsense-store/src/redis.rs:92-108`、`crates/lingsense-auth/src/service_impl.rs:517-523`、`crates/lingsense-api/src/system.rs:1505-1520`

四条独立成因，后果都是"改密 / 重置密码后旧会话仍然可用"：

1. **索引 TTL 被短会话收缩（确定性，无需故障）**：`SessionStore::store` 先 `SET session EX ttl`，再 `SADD` 索引并 `EXPIRE` 索引为**本次** `ttl`。用户先用"记住我"（30 天）登录，之后普通登录一次（12 小时），索引 TTL 被重置为 12 小时；12 小时后索引整体过期，而那条 30 天会话键仍然存活。此时改密触发 `revoke_user` → `SMEMBERS` 返回空集 → 受影响会话数为 0 → 旧令牌继续有效近 30 天。
2. **未索引会话**：`store` 的两步非原子，若 `SADD` 失败（Redis 瞬时错误），登录虽返回 500，但会话键已写入且没有任何索引指向它，此后任何撤销操作都找不到它，只能等 TTL。
3. **撤销竞态**：`revoke_user` = `SMEMBERS` → 逐个 `DEL` → `DEL 索引`。并发的登录可能在这三步之间写入新会话键，随后索引被删除，该会话永久失去索引。
4. **失败静默（管理端）**：`revoke_user_sessions` 失败只打 `warn!`，接口照常返回成功（如 `system.rs:1253/1308/1369/1417` 的停用、重置密码、删除用户）。管理员会误认为会话已失效。

**Impact:** 令牌被盗（或设备遗失）后，即使改密或管理员重置密码，攻击者会话仍可长期存活。**注意**：停用/删除用户不受影响 —— `authenticate` 每请求回查 `users.find` 与 `status`，这条兜底是有效的；受影响的专门是"改密后应失效"这条语义。

**Fix:** 用单调递增的会话纪元替代"枚举撤销"，并修正索引 TTL。

```rust
// sys_users 增加 session_epoch BIGINT NOT NULL DEFAULT 0
// 登录：把 epoch 写进 Principal；改密/重置密码/停用/删除时 epoch += 1
if principal.session_epoch() != users.session_epoch(user_id).await? {
    self.sessions.remove(&token_hash, user_id).await?;
    return Err(AuthError::SessionRevoked);
}

// 索引 TTL 取最大值，避免被短会话收缩（或在 RedisOps 里封装 “EXPIRE 取 max”）
let current: u64 = ttl_of(key).await.unwrap_or(0);
set_add(key, member, current.max(ttl_seconds));

// revoke_user 用 Lua/MULTI 原子化；管理端撤销失败必须返回错误而不是仅记日志
```

**Confidence:** Confirmed（成因 1、4 可直接从代码读出；成因 2、3 需故障或并发才命中）

**状态：已修复（按"Redis 即权威"落地）。** ①把会话失效的权威完全收敛到 Redis：`SessionStore::store` / `remove` / `revoke_user` 改为 Lua 原子脚本（`crates/lingsense-auth/src/session.rs`），会话键、用户会话索引与全局在线索引三步同生同灭，不存在"会话在、索引丢"的中间态；②新增全局在线索引 `lingsense:online_sessions`，读取时顺带剔除已失效成员，索引不会再因短会话写入而被收缩；③`change_password` 恢复为"撤销失败即上抛"，不再允许改密成功而旧会话仍可用；④数据库侧不再参与会话判定（`session_epoch` 方案已回退）。在线会话列表与强制下线复用同一套 Redis 数据，见 `crates/lingsense-api/src/online.rs` 与 `GET /api/v1/system/online-sessions`。


---

### F4 [Medium] 账号枚举：停用账号返回 403 且错误文案不同（CWE-204/208, OWASP A07:2025）

**Location:** `crates/lingsense-auth/src/error.rs:56-69`、`crates/lingsense-auth/src/service_impl.rs:286-322`

**Path:** 登录结果经 `AuthError::code()` 映射：不存在账号与密码错误都是 `Unauthorized`(401)，但 `AccountDisabled` 映射为 `Forbidden`(403)。攻击者用一组候选账号各试一次即可区分"不存在 / 存在且停用 / 存在且密码错"。

**补充时序差：** 账号不存在时直接返回（不执行 Argon2），存在但密码错时要跑一次 Argon2id 验算，响应时间差可达数十毫秒，可在不依赖状态码差异的情况下枚举。

**Fix:** 登录路径把 `AccountDisabled` 归并为与 `InvalidCredentials` 相同的 401 与相同文案（真实原因只写登录日志 `reason`），并对不存在的账号对固定假散列执行一次 `verify_password` 以对齐耗时。

**Confidence:** Confirmed（状态码差异）；Likely（时序差异需实测确认幅度）

---

### F5 [Medium] 访问令牌长期驻留 `localStorage`（CWE-522, OWASP A07:2025）

**Location:** `web/src/utils/storage.ts:13-20`、`web/src/store/auth.ts:15,47`、`web/src/service/http/alova.ts:26-28`、`web/src/service/http/handle.ts:79-84`

**Path:** 登录成功后 `local.set('accessToken', …)`（默认 7 天本地过期），此后每个请求从 `localStorage` 读取并注入 `Authorization`。任一 XSS、被投毒的第三方依赖或浏览器扩展都能直接读走令牌，而令牌在后端最长可活 30 天。

**Impact:** 令牌窃取即等于完整账号接管（后端无 MFA、无会话绑定、无并发会话上限，见 F8）。利用前提是存在脚本注入面，因此按"需前置条件"定级 Medium 而非 High。

**Fix:** 改为 `HttpOnly + Secure + SameSite=Lax` 的会话 Cookie（需同步补 CSRF：双提交令牌或 `Origin`/`Sec-Fetch-Site` 校验），或保留 Bearer 但改为内存态 + 短期刷新令牌。无论选哪种，都建议补 `Content-Security-Policy` 并对第三方依赖做完整性锁定。当前用 Bearer 头、不用 Cookie，**不存在 CSRF 面**，这是现状的一个正面属性，改造时不要退回"Cookie 无 CSRF 防护"的组合。

**Confidence:** Confirmed（存储位置）；利用需 XSS 前提

---

### F6 [Low] `/spike/chat` 绕过统一鉴权闸门，用量账目落到 bootstrap 工作区（OWASP A01:2025 / A09:2025）

**Location:** `crates/lingsense-server/src/main.rs:192`、`crates/lingsense-server/src/spike.rs:41-47,64-81,192-208`

**Path:** axum 的 `Router::layer` 只作用于**调用 layer 时已注册**的路由；`lingsense_api::router(state).merge(spike::router(spike_state))` 在 layer 之后合并，因此 `/spike/chat` 既不经过白名单闸门，也不经过统一信封与请求体提取器。该端点自己解析 `Authorization` 头并调用 `authenticate` + `RbacAuthorizer`（`sys_chat_use`），**认证与授权本身是正确的**，问题在一致性：第二条认证路径、绕过统一日志/审计、且 `record_usage` 固定用 `WorkspaceScope::bootstrap()` 与 `actor_id: None` 落库。

**Impact:** 已认证用户即可调用；跨工作区计费/用量串账，无法归责到具体主体；无配额与限流（LLM06 Unbounded Consumption 的相邻风险）。

**Fix:** 把该路由注册进 `lingsense_api::router` 以便复用 `Authenticated` / `require_permission` / 信封 / 审计；或按注释约定在正式 run 通道上线时删除。

**Confidence:** Confirmed

---

### F7 [Low] 免登录 URL 白名单模式无校验，`*` 可关闭闸门（CWE-183, OWASP A05:2025）

**Location:** `crates/lingsense-api/src/whitelist.rs:33-63,131-160`、`config/default.toml:81-85`

**Path:** `UrlWhitelist::new` 只做 trim 与去空；`glob_match` 中 `*` 匹配任意字符序列（含 `/`）。因此配置成 `"*"`、`"/api/*"` 或带尾随 `*` 的条目会覆盖远大于预期的路径集合；启动期没有拒绝、没有告警指标。

**Impact:** 闸门被静默关闭。**但已核实这不会直接变成越权**：全部业务 handler 都用 `Authenticated` / `ScopedPrincipal` 自行认证（`system.rs` 40/40、`file.rs` 8/8、`log.rs` 2/2、`scripts.rs` 2/2、`ui.rs` 2/2），白名单命中只意味着"少一次闸门预认证"，handler 仍会拒绝无效令牌。因此定级 Low：风险集中在配置事故与心智负担，而非已证实越权。

**Fix:** 启动期校验白名单：拒绝裸 `*`、拒绝无字面前缀的模式、拒绝会匹配运维端点的条目；更彻底的做法是要求白名单条目必须命中已注册路由（启动期比对路由表），并对白名单命中数打点告警。

**Confidence:** Confirmed（行为）；可利用性取决于配置

---

### F8 [Low] 会话生命周期缺空闲超时、重新认证与并发会话上限（OWASP A07:2025，ASVS 5.0 V7）

**Location:** `crates/lingsense-auth/src/service.rs:22-43`、`config/default.toml:74-77`

**Impact:** 普通会话 12 小时、记住我 30 天，均为**固定绝对有效期**：无空闲超时、无滑动续期、无敏感操作前重新认证、无并发会话上限与会话列表。令牌一旦泄露，攻击窗口可达 30 天，且用户无法自助发现或踢出其他会话（`kick_out` 只有管理端入口）。

**Fix:** 增加空闲超时（读时滑动 TTL，同时保留绝对上限）；对改密、授权变更等敏感操作要求重新输入口令；提供"我的会话列表 + 单会话登出"接口并可选并发上限。

**Confidence:** Confirmed

---

### F9 [Low] 响应头缺安全语义

**Location:** `crates/lingsense-api/src/whitelist.rs:112-114`、`crates/lingsense-api/src/auth.rs:239-246`、`crates/lingsense-api/src/auth.rs:115-117`

- 401 响应没有 `WWW-Authenticate: Bearer`，不符合 RFC 6750 的挑战语义。
- 登录响应体含明文令牌，但没有 `Cache-Control: no-store`，理论上可被中间层缓存。
- 429 只把 `retryAfterMs` 放进 `details`，没有标准 `Retry-After` 头，客户端与网关无法按协议退避。

**Fix:** 三条头部各补一行即可，属于低成本加固。

**Confidence:** Confirmed

---

### F10 [Low] 运维端点未认证，`/readyz` 回显存储错误文本（OWASP A01:2025 / A09:2025）

**Location:** `crates/lingsense-api/src/whitelist.rs:24,126-128`、`crates/lingsense-api/src/lib.rs:79-83`、`crates/lingsense-api/src/health.rs:244-254`

**Impact:** `/metrics` 暴露运行指标；`/api-docs/openapi.json` 暴露完整接口面（含全部管理端路由），便于未认证踩点；`/readyz` 的 `detail` 直接放 `err.to_string()`，可能带出数据库/对象存储的主机、端口、库名等内部信息。

**Fix:** 运维端点拆到独立监听地址或内网；若必须同端口，加 ops token 守卫；`detail` 只写日志，对外返回固定枚举值。

**Confidence:** Confirmed

---

### F11 [Info] 密码策略未对齐 ASVS 5.0 L1（非漏洞）

**Location:** `crates/lingsense-auth/src/password.rs:10-29`

现状：8–64 字符、禁止空白、必须含字母与数字。ASVS 5.0 的 L1 建议是"最少 8 位（推荐 15+）、不做组合规则、允许任意字符与粘贴、并拦截常见弱口令库"。当前要求组合规则反而降低熵利用效率，且没做 top-3000 弱口令与泄露口令校验。哈希算法本身正确（Argon2id + 随机盐）。

**建议:** 改为长度优先 + 弱口令库比对（6.2.1 / 6.2.4 / 6.2.12），并把上限放宽到 128。这不是漏洞，只是与主流基线有差距。

---

### F12 [Info] 开发编排内固定明文凭据（非生产默认）

**Location:** `docker/compose.yaml:9-11,24,37`

Postgres `lemon/lemon`、Redis `123123`、NATS `lemon/lemon` 为明文固定口令，且端口发布到宿主。文件注释已声明"生产环境请用环境变量覆盖凭据"，但 Redis 口令同时就是会话存储的访问口令，照抄上线会直接危及会话完整性。建议改为 `.env` 必填并在启动时校验非默认值。

---

## 四、已确认有效的控制

这些点在实际核对中确认成立，改造时不应回退：

1. **令牌强度与存储**：32 字节 `OsRng`（256 bit）不透明令牌，Redis 只存 SHA-256 摘要，库泄露不等于令牌泄露。
2. **失败关闭**：Redis/Postgres 出错一律 `AuthError::Unavailable` → 500，不降级为匿名放行。
3. **双重过期判定**：Redis TTL + 会话负载内 `expires_at_ms`（`principal.rs:515-517`），过期即删键并返回 `SessionExpired`。
4. **每请求状态回查**：`authenticate` 每次都查用户存在性与 `status`，停用/删除用户即使会话未被撤销也无法继续访问（这正好覆盖了 F3 的停用/删除场景）。
5. **授权快照版本**：`authz_version` 变化即重建主体，角色/权限调整无需等会话过期。
6. **提取器独立认证**：业务 handler 不依赖闸门注入的主体，白名单误配不会直接导致越权（F7 因此降为 Low）。
7. **改密流程**：要求校验当前口令，成功后撤销该用户全部会话（完整性另见 F3）。
8. **令牌轮换**：登录即签发新令牌，不存在会话固定（session fixation）。
9. **路由枚举防护**：未认证请求在闸门处即被 401 拦截，`fallback`/`method_not_allowed` 都返回统一信封，不泄露路由是否存在。
10. **非法输入处理**：`x-request-id` 有字符集与长度白名单（防日志注入/响应头注入）；JSON 解析失败统一转 `invalid_arguments`，不透传框架纯文本；`from_store` 不向客户端透传存储内部消息（`error.rs:41-69`）。
11. **无 CSRF 面**：使用 `Authorization: Bearer` 而非 Cookie，跨站请求无法自动携带凭据。
12. **脚本权限码防伪**：`ToolCode::for_script` 拒绝 `sys_` 前缀，无法用脚本 ID 借道系统权限码。

---

## 五、修复优先级

1. **F1**（最高优先）：改用 `ConnectInfo` + 可信代理白名单；否则其余抗暴力破解措施全部无效。
2. **F3 + F2**：会话纪元 + 索引 TTL 取 max + 撤销失败显式报错；登录入参长度校验。
3. **F4**：统一登录失败的错误码与耗时，消除账号枚举。
4. **F6**：把 `/spike/chat` 收回到统一闸门内，或按计划删除。
5. **F5 / F8 / F7 / F9 / F10**：按迭代排期加固。
6. **F11 / F12**：随密码策略与部署文档调整。

---

## 六、未覆盖范围与建议补测

- 本次为静态审查，未启动服务做真实请求重放。建议为 F1、F3、F4 各补一条集成测试固化行为（伪造 XFF 的多次失败应仍被限流；记住我 + 普通登录混用后改密应使全部旧令牌 401；停用账号与错误口令应返回同一 401）。
- 未审查：Rhai 脚本沙箱边界（`crates/lingsense-rhai`）、文件上传内容类型与对象键校验（`crates/lingsense-api/src/file.rs`）、LLM 通道的提示注入与配额（`crates/lingsense-llm`、`/spike/chat`）、`lingsense-mcp` 的外部工具出入站治理 —— 属其他链路，建议单独排期。
- 未验证：Redis 与本项目其他缓存共用实例时的键空间隔离策略（当前会话键 `lingsense:session:*` 与业务缓存键前缀需确认不重叠，避免缓存批量失效误伤会话）。
