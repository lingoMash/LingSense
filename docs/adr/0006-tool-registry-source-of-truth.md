# ADR-0006 注册表以 PG 为事实源，跨实例发布靠指针与广播

- 状态：Accepted
- 日期：2026-12-12
- Owner：lm_mmmmm
- 关联：PLAN §13-21、§13-22、§4.1、§4.6、§4.7、§6
- 取代：合并原 ADR-0006（注册表事实源）与 ADR-0007（跨实例发布与回滚）

## 上下文

这两件事必须一起决定，分开写会留下"事实源改了但传播没改"的缝。

其一，v0.1 同时存在两条加载路径：仓库里的 `business/`、`services/` 目录，以及发布后写入 `tool_versions` 的记录。`notify` 监听目录做热更新，生产发布又走入库。两者谁优先、builtin 包如何进入运行态，都没有定义。

其二，发布后所有实例必须在可接受时间内使用同一版本。只靠 NATS 广播，丢一次消息就永久不一致；每次调用查 PG 又太贵；run 内还需要版本稳定——否则一轮对话里换了实现，行为无法解释。

## 决策

**事实源**

1. PG 是唯一事实源：`tool_versions` / `service_versions` 不可变；`tools.current_version_id` / `services.current_version_id` 是激活指针。
2. `business/`、`services/` 只作两种用途：开发模式的热更新目录；首次启动或显式 `seed` 的种子来源。seed 按 `sha256` 幂等，已存在的同 hash 版本不重复写入。
3. 生产模式禁用 `notify`；发布只能走 `publish` API/CLI，二者调用同一 service 层，不允许直接写库。
4. 版本不可变：任何修改必须升版本；包内多个工具共享同一版本。
5. 仓库目录与运行态不一致时以 PG 为准，由 `lingsense tool check --registry` 报告差异。

**发布与回滚**

6. 发布是单事务：写版本记录 → 更新 `current_version_id` → `UPDATE platform_state SET registry_version = registry_version + 1`。
7. 提交后广播 `registry.published`；实例收到后重新加载注册表。
8. 实例本地缓存 `(Registry, registry_version)`；run 启动与每个 step 边界比对 PG 指针（本地 5s 缓存），落后则重新加载。
9. run 在启动时捕获 `resolved_tools_json`（精确版本），运行期间不换版本；新 run 用新版本。
10. 回滚 = 把 `current_version_id` 指回旧版本并 bump epoch；不删除历史版本。

## 后果

- 正向：版本可复现、可回滚、可审计；多实例看到同一份数据；广播丢失由轮询兜底；run 行为可解释；内置包与业务包走同一条加载路径。
- 负向：开发与生产的加载行为不同，需要文档与检查命令；发布必须经过服务端（离线环境要提供 `tool publish --file`）；发布后 5s 内可能短暂版本不一致（run 固定版本，影响可控）；每个 run/step 多一次轻量查询（有缓存）；绕过 service 层直接改库会让指针失配。
- 复核信号：出现"改文件期望生效"的事故；出现同一 run 内工具版本漂移（设计上不应发生，出现即 bug）；离线/边缘部署需求；registry 读取成为热点。

## 备选与不采用理由

- 文件系统为事实源：多实例无法原子一致，回滚依赖部署。
- 只广播不轮询：丢消息后实例永久停在旧版本。
- 每次调用读 PG：高频路径上的额外延迟不可接受。
- Redis 为注册表：不持久，重启即丢，违反"PG 为事实源"。
- 仅 GitOps：没有运行时管理台与即时回滚能力。
- 发布即全局停机：可用性代价过高。

## 复核时点

M2 发布流程与跨实例一致性验收时；M3 多实例发布演练时；出现离线部署需求时。
