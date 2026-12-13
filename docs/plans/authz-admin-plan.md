# 后台权限管控开发计划

> 状态：**待审批**（审批通过后才进入实现）
> 日期：2026-12-13
> 范围：P1 身份与权限（扩展版）
> 关联：[PLAN.md](../../PLAN.md) · [AGENTS.md](../../AGENTS.md) · UI 草图：[authz-admin-ui.html](./authz-admin-ui.html)

## 1. 目标

把当前「免登录 + 固定四角色」的管理台升级为可交付给团队使用的后台权限体系：

1. 身份：用户名（支持中文）、昵称、部门、岗位、角色、状态；初始密码来自参数管理。
2. 授权：动态角色 + 菜单/按钮权限 + 数据范围；超级管理员免授权、拥有全部权限。
3. 导航：前端不再写死系统菜单，菜单与按钮均由后端按当前用户权限下发。
4. 管理面：用户、部门、角色、岗位、字典、参数、菜单七个管理模块的完整 CRUD。
5. 安全底线：登录会话、密码哈希、越权拦截、超级管理员保护、写操作审计、乐观锁并发控制。

### 1.1 完成判据

- 新环境启动后存在唯一可用的初始超级管理员，可登录并进入管理台。
- 新建中文用户名（如 `张伟`）+ 昵称的用户，使用参数中的初始密码登录成功。
- 两个权限不同的账号登录后，看到不同菜单与按钮；直接调用无权限 API 返回 `403`。
- 角色授权变更后无需重新登录即可生效（授权版本号驱动快照刷新）。
- 每次管理写操作都有审计记录；版本冲突返回 `409`；停用/重置密码后旧会话立即失效。
- 生产构建不存在免登录入口；前端菜单、按钮、字典均来自后端。

## 2. 范围

### 2.1 做

| 分类 | 内容 |
|---|---|
| 身份与会话 | 登录、登出、`/me`、修改密码、不透明令牌 + Redis 会话、登录失败限流 |
| 用户管理 | 列表/详情/新增/编辑/删除/启停/重置密码；部门、角色、岗位、超级管理员标记 |
| 部门管理 | 树形 CRUD、部门类型（字典）、父子移动、删除保护、数据范围引用 |
| 角色管理 | 动态角色 CRUD、菜单/按钮授权、数据范围（全部/自定义/本部门/本部门及下级/仅本人） |
| 岗位管理 | 岗位 CRUD、职责说明（必填，供后续提示词匹配）、用户多岗位关联（岗位不承载权限） |
| 字典管理 | 字典类型 + 字典项 CRUD、运行时字典读取、状态标签渲染 |
| 参数管理 | 参数 CRUD、系统参数保护、密钥值脱敏、初始密码参数 |
| 菜单管理 | 目录/页面/按钮三类节点 CRUD、权限码维护、系统菜单保护 |
| 导航与按钮 | `/api/v1/ui/navigation` 合并数据库菜单与脚本页面；`/me` 下发权限码；前端 `v-permission` |
| 治理 | 写操作同事务审计、乐观锁、`authz_version` 触发器、超级管理员保护、双语和毫秒时间戳 |

### 2.2 不做（本期）

- SSO / OAuth / LDAP / 短信验证码 / 邮箱找回密码。
- 多租户 SaaS；继续保留单工作区 `workspace_id` 维度。
- 数据范围下沉到所有业务表：本期只作用于「用户列表」；部门树作为基础资料全量可见。
- 岗位职责的提示词匹配消费：本期只完成职责说明的存储、展示与校验，匹配逻辑在下一阶段实现。
- 自定义页面组件市场：菜单只能引用前端已注册的组件路径；自定义组件仍走脚本页面。
- 字典多语言（遵循 AGENTS 10：字典 `label` 当前单语言）。
- 强制首次改密、密码历史、密码过期策略。
- 审计日志查询页面（已有 `sys_audit_logs`，查询页后续接入）。
- 移动端适配。

## 3. 现状与差距

| 能力 | 现状 | 本期处理 |
|---|---|---|
| 用户 | `sys_users` 已有中文 `username` / `display_name`，无部门、无超级管理员标记 | 重命名昵称、增加部门/超级管理员/版本；补 `@` 禁止约束 |
| 角色 | `sys_member_roles.role` 与 `sys_role_tools.role` 是固定四值 CHECK | 新建 `sys_roles`，关联表改 `role_id`，迁移旧值 |
| 权限单元 | 工具码（脚本 ID / `sys_*`） | 统一为「权限码」，菜单页/按钮/工具共用同一套码 |
| 菜单 | 系统脚本注册 + 前端 `staticRoutes` 写死 | 数据库菜单 + 脚本菜单合并，按权限过滤 |
| 登录 | 契约存在，无实现；前端 `VITE_AUTH_BYPASS` 免登录 | 实现 opaque token + Redis 会话，移除免登录 |
| 数据范围 | 仅文档与 `scopes_json` 占位 | 角色数据范围 + 用户列表过滤，多角色并集 |
| 字典/参数/部门/岗位 | 无 | 新建表与管理 API |
| 审计 | `sys_audit_logs` 与 Repository 已有 | 管理写操作全部同事务写入 |

## 4. 关键设计决策

### D1 权限单元统一为权限码（tool code）

- 沿用 `ToolCode` 约束：1–64 个 ASCII 小写字母/数字/`_`/`-`，字母开头；`sys_` 前缀保留平台；`*` 仅用于角色授权通配。
- 每个页面菜单有读权限码；每个按钮有独立操作码；脚本页面继续用脚本 ID 作为工具码。
- 角色权限 = `sys_role_menus` 中页面/按钮权限码 ∪ `sys_role_tools` 中工具码；取并集。
- 这样「按钮显隐」与「API 拦截」使用同一个码，不存在两套命名。

### D2 超级管理员是账号标记，不是角色

- `sys_users.is_super_admin = true` 的账号：
  - 授权判定直接放行，不查角色与授权；
  - 数据范围视为「全部」；
  - 菜单返回全部启用节点，`/me.permissions` 返回 `["*"]`；
  - 不参与角色授权配置。
- 非超级管理员不得编辑、停用、删除超级管理员，不得重置其密码，不得授予/撤销超级管理员标记。
- 系统必须保留至少一个启用状态的超级管理员；变更时在数据库事务内锁定工作区行后校验。

### D3 动态角色替换固定枚举

- 新建 `sys_roles`，`is_system = true` 的内置角色：`admin`（系统管理员）、`operator`（运维）、`member`（业务成员）、`viewer`（只读）。
- 内置角色不可删除、编码不可改；`admin` 角色的授权只允许超级管理员修改。
- 旧 `sys_member_roles.role` / `sys_role_tools.role` 文本值迁移为 `role_id`，迁移完成后删除旧列。

### D4 部门与岗位

- 一个用户归属一个部门（`sys_users.dept_id`，可空）；一个用户可挂多个岗位（`sys_user_positions`）。
- 岗位只用于组织展示与筛选，不承载任何权限；避免「角色 + 岗位」双授权来源。
- 部门树维护：父部门存在、禁止环、禁止把部门挂到自己的后代；删除前必须无子部门、无用户。

### D5 数据范围按角色合并

- 角色字段 `data_scope`：`all` / `custom` / `dept` / `dept_and_children` / `self`。
- 多角色取并集；任一角色为 `all` 时不附加行级条件。
- 范围条件由 `lingsense-auth` 唯一生成，一次请求内生成一次，Repository 只消费，不重新生成。
- 本期仅用户列表使用；部门树、角色、菜单等系统资料不按数据范围裁剪。
- 角色数据范围、角色菜单、成员角色、部门移动都会递增 `sys_workspaces.authz_version`，驱动会话快照刷新。

### D6 初始密码来自参数

- 系统参数键：`sys.user.init_password`，`is_system = true`、`is_secret = true`。
- 新建用户未填写密码时读取该参数；参数缺失或不符合密码策略时创建失败（`400`，`details.field = sys.user.init_password`）。
- 重置密码同样支持「留空 = 使用参数初始密码」。
- 密码策略：8–64 字符，至少一个字母和一个数字，禁止空白；Argon2id 存储。

### D7 用户名与昵称

- 用户名：Unicode NFC，1–64 字符，禁止空白、控制字符与 `@`（用于区分邮箱登录）；大小写不敏感唯一。
- 昵称：1–80 字符，禁止控制字符；允许中文与空格；落库列由 `display_name` 重命名为 `nickname`。
- 登录标识支持用户名或邮箱；审计 actor 仍使用 `user:{id}`，避免改名影响审计。

### D8 导航 = 数据库菜单 + 脚本菜单

- 数据库菜单（`sys_menus`）管理平台内置页面、目录与按钮；按钮不生成路由。
- 脚本菜单继续由系统脚本在启动时注册，作为只读虚拟节点合并进导航，按脚本工具码过滤。
- 导航响应扩展：页面节点允许 `componentPath`（平台页面）或 `script`（脚本页面）二选一；菜单树按权限裁剪后返回。
- 前端用 `import.meta.glob` 的组件注册表解析 `componentPath`；未知路径回退 404 并告警。
- 登录后落点由后端菜单首项计算，不再依赖固定 `VITE_HOME_PATH`。

### D9 认证实现

- opaque token + Redis 会话，不用 JWT：32 字节随机令牌，客户端持有原值，Redis 只存 SHA-256 哈希。
- 会话值保存 `Principal` 快照、会话 ID、过期时间、授权版本；`authz_version` 落后时重载角色与权限并刷新快照。
- 登出、踢人、改密、重置密码、停用、删除用户必须撤销目标会话；认证链路 Redis 故障时失败关闭（fail closed）。
- 登录失败按「用户名 + IP」滑动窗口限流（默认 5 次 / 15 分钟）；失败审计不记录密码。

### D10 迁移策略

- 迁移只前进：先建表与加列，再回填旧角色值，最后删除旧列与旧约束。
- 开发期允许重置数据；迁移内不依赖数据库函数生成实体 ID，种子使用固定 ID 并注明来源。
- 与现有 `sys_` 前缀、雪花 ID、`timestamptz`、毫秒时间戳契约保持一致。

## 5. 数据模型

### 5.1 新增表

#### `sys_departments` 部门

| 列 | 类型 | 约束/说明 |
|---|---|---|
| `id` | bigint PK | 雪花 ID |
| `workspace_id` | bigint | FK `sys_workspaces` ON DELETE CASCADE |
| `parent_id` | bigint NULL | FK 本表 ON DELETE RESTRICT |
| `ancestors` | text NOT NULL | 祖先 ID 路径，便于子树查询 |
| `dept_type` | text NOT NULL | 部门类型；取值来自字典 `sys_dept_type`（如 `group` / `subsidiary` / `department` / `project_team`） |
| `name` | text NOT NULL | 中文名，1–80 |
| `name_en` | text NULL | 英文名 |
| `sort` | int NOT NULL | 默认 0 |
| `status` | text NOT NULL | `active` / `disabled` |
| `is_system` | boolean NOT NULL | 根部门为 true，不可删除 |
| `version` | bigint NOT NULL | 乐观锁，默认 1 |
| `created_at` / `updated_at` | timestamptz | UTC |

约束与索引：同父级下 `lower(name)` 唯一；`parent_id <> id`；`(workspace_id, parent_id)` 索引；环检测在事务内用递归 CTE 校验；`dept_type` 在写入时校验必须命中启用的 `sys_dept_type` 字典项。

#### `sys_roles` 角色

| 列 | 类型 | 约束/说明 |
|---|---|---|
| `id` | bigint PK | 雪花 ID |
| `workspace_id` | bigint | FK CASCADE |
| `code` | text NOT NULL | 1–32，`^[a-z][a-z0-9_-]*$`，建后不可改 |
| `name` / `name_en` | text | 中文必填，英文可空 |
| `sort` | int | 默认 0 |
| `data_scope` | text | `all` / `custom` / `dept` / `dept_and_children` / `self`，默认 `self` |
| `status` | text | `active` / `disabled` |
| `is_system` | boolean | 内置角色保护 |
| `version` | bigint | 乐观锁 |
| `created_at` / `updated_at` | timestamptz | UTC |

唯一约束：`(workspace_id, code)`。

#### `sys_role_menus` 角色-菜单授权

`(workspace_id, role_id, menu_id, created_at)`，主键前三列；`role_id` FK `sys_roles` CASCADE，`menu_id` FK `sys_menus` CASCADE。

#### `sys_role_depts` 角色自定义数据范围

`(workspace_id, role_id, dept_id, created_at)`，主键前三列；`data_scope = custom` 时生效。

#### `sys_menus` 菜单

| 列 | 类型 | 约束/说明 |
|---|---|---|
| `id` | bigint PK | 雪花 ID |
| `workspace_id` | bigint | FK CASCADE |
| `parent_id` | bigint NULL | FK 本表 RESTRICT |
| `type` | text | `dir` / `page` / `button` |
| `name` / `name_en` | text | 菜单名称，中文必填 |
| `path` | text NULL | 目录/页面路由，`/` 开头 |
| `component` | text NULL | 页面组件路径，如 `/system/user/index.vue` |
| `permission` | text NULL | 权限码，页面与按钮必填 |
| `icon` | text NULL | Iconify 名 |
| `sort` | int | 默认 0 |
| `visible` | boolean | 默认 true |
| `status` | text | `active` / `disabled` |
| `keep_alive` | boolean | 默认 false |
| `is_system` | boolean | 内置菜单保护 |
| `version` | bigint | 乐观锁 |
| `created_at` / `updated_at` | timestamptz | UTC |

约束：
- 类型语义 CHECK：`dir` 无组件；`page` 必须有 `path` + `component` + `permission`；`button` 必须有 `permission`，且无 `path` / `component`。
- 部分唯一索引：`(workspace_id, permission) WHERE permission IS NOT NULL`；`(workspace_id, path) WHERE path IS NOT NULL`。
- 禁止环；按钮必须挂在 `page` 或 `dir` 下（应用层校验）。

#### `sys_positions` 岗位

`id`、`workspace_id`、`code`（唯一，`^[a-z][a-z0-9_-]*$`）、`name`、`name_en`、`responsibility`（职责说明，必填，1–2000 字符）、`sort`、`status`、`version`、时间戳。`responsibility` 本期只存储与展示，下一阶段提示词匹配直接消费该字段。

#### `sys_user_positions` 用户-岗位

`(workspace_id, user_id, position_id, created_at)`，主键前三列；用户删除级联，岗位删除 RESTRICT（有用户时拒绝）。

#### `sys_dict_types` / `sys_dict_items` 字典

- `sys_dict_types`：`id`、`workspace_id`、`code`（唯一）、`name`、`status`、`is_system`、`remark`、`version`、时间戳。
- `sys_dict_items`：`id`、`workspace_id`、`type_id`、`label`、`value`、`tag_type`（`default`/`info`/`success`/`warning`/`error`）、`sort`、`status`、`is_system`、`version`、时间戳；`(workspace_id, type_id, value)` 唯一。
- 遵循 AGENTS 10：字典 `label` 本期单语言，不新增 `label_en`。

#### `sys_parameters` 参数

`id`、`workspace_id`、`key`（`^[a-z][a-z0-9._-]{1,63}$`，唯一）、`name`、`value`、`value_type`（`string`/`number`/`boolean`/`json`）、`is_system`、`is_secret`、`remark`、`version`、时间戳。

### 5.2 修改现有表

| 表 | 变更 |
|---|---|
| `sys_users` | `display_name` → `nickname`；新增 `dept_id`、`is_super_admin`、`version`；`status` 增加 `active/disabled` CHECK；用户名增加禁止 `@` 约束 |
| `sys_memberships` | 删除未使用的 `scopes_json`（数据范围改由角色承载） |
| `sys_member_roles` | `role text` → `role_id bigint`，回填后删除旧列与 CHECK |
| `sys_role_tools` | `role text` → `role_id bigint`，回填后删除旧列与 CHECK |

### 5.3 授权版本触发器

保留并扩展 `sys_bump_authz_version()`：

- 现有：`sys_member_roles`、`sys_role_tools`。
- 新增：`sys_role_menus`、`sys_role_depts`、`sys_roles`（`data_scope`/`status` 变化）、`sys_departments`（移动/停用）、`sys_menus`（权限码/状态/删除）。
- 效果：任何授权相关变更都会递增 `sys_workspaces.authz_version`，会话在下次请求时重载快照。

### 5.4 种子数据

| 数据 | 内容 |
|---|---|
| 根部门 | `总部`（固定 ID，`is_system = true`，`dept_type = group`） |
| 内置角色 | `admin`（全部数据）、`operator`（全部数据）、`member`（本部门及下级）、`viewer`（仅本人） |
| 菜单 | `LingSense` 目录（平台状态、Spike 对话）、`系统管理` 目录 + 7 个页面 + 对应按钮节点；`扩展脚本` 目录仍由系统脚本注册，不写入 `sys_menus` |
| 角色授权 | `admin` 拥有全部菜单与 `*` 工具码；`operator` 拥有全部系统页面的读权限；`member` / `viewer` 不默认授予系统管理菜单 |
| 字典 | `sys_common_status`、`sys_user_status`、`sys_dept_type`（集团 `group`、子公司 `subsidiary`、部门 `department`、项目组 `project_team`）、`sys_menu_type`、`sys_data_scope`、`sys_position_status` |
| 参数 | `sys.user.init_password` = `LingSense@2026`（系统参数、密钥、页面脱敏） |
| 超级管理员 | 启动时按引导逻辑创建，不在迁移中写死密码哈希 |

### 5.5 迁移文件

1. `crates/lingsense-store/migrations/20261213000500_authz_admin_tables.sql`
   - 建表、加列、回填角色关联、删除旧列与旧约束、部分唯一索引、CHECK、触发器。
2. `crates/lingsense-store/migrations/20261213000600_authz_admin_seed.sql`
   - 固定 ID 种子：根部门、内置角色、菜单/按钮、字典、参数、`admin` 角色菜单授权。
   - 固定 ID 来源注释：节点 1023、纪元后首个毫秒的保留序列段，避开运行时雪花 ID。

## 6. 权限模型与权限码目录

### 6.1 Principal 快照

在现有 `lingsense-auth::Principal` 基础上增加：

- `is_super_admin: bool`
- `dept_id: Option<SnowflakeId>`
- `positions: Vec<SnowflakeId>`（仅展示，不参与判定）
- `roles: Vec<RoleRef>`（动态角色摘要：`id` / `code` / `name`；替换固定四值 `Role` 枚举）
- `permissions: ToolCodeSet`（角色菜单权限码 ∪ 角色工具码；超级管理员为 `*`）
- `data_scope: Option<DataScope>`（多角色合并后的范围）

同时移除 `Role::default_tools()` 固定映射与 `ToolCodeSet::from_roles()`；角色默认工具码改由迁移种子与角色授权数据提供。

`Authorizer::decide` 顺序：

1. 超级管理员 → `Allow`。
2. 工作区不一致 → `Deny(WorkspaceMismatch)`。
3. 权限码缺失 → `Deny(MissingTool)`。
4. 其他 → `Allow`。

### 6.2 权限码目录

| 模块 | 读（页面） | 写（按钮/API） |
|---|---|---|
| 用户 | `sys_user_read` | `sys_user_create`、`sys_user_update`、`sys_user_delete`、`sys_user_status`、`sys_user_reset_password` |
| 部门 | `sys_dept_read` | `sys_dept_create`、`sys_dept_update`、`sys_dept_delete` |
| 角色 | `sys_role_read` | `sys_role_create`、`sys_role_update`、`sys_role_delete`、`sys_role_grant` |
| 岗位 | `sys_position_read` | `sys_position_create`、`sys_position_update`、`sys_position_delete` |
| 字典 | `sys_dict_read` | `sys_dict_create`、`sys_dict_update`、`sys_dict_delete` |
| 参数 | `sys_param_read` | `sys_param_create`、`sys_param_update`、`sys_param_delete` |
| 菜单 | `sys_menu_read` | `sys_menu_create`、`sys_menu_update`、`sys_menu_delete` |
| 平台（已有） | `sys_workspace_read`、`sys_script_read`、`sys_package_read`、`sys_audit_read`、`sys_status_read` | `sys_workspace_manage`、`sys_package_publish`、`sys_chat_use` |

说明：

- `sys_user_manage` 被细粒度码取代，本期删除该常量与种子引用；若实现时发现外部引用，保留为只读兼容码并在 `docs/authz.md` 标注弃用。
- 脚本工具码仍为脚本 ID；脚本调用先校验脚本 ID 权限码，再校验通道 `exposure`。

### 6.3 菜单与按钮种子结构

```text
LingSense
├── 平台状态            /lingsense/status      sys_status_read
└── Spike 对话          /lingsense/chat        sys_chat_use
扩展脚本（脚本注册的虚拟菜单）
系统管理                /system
├── 用户管理            /system/user          sys_user_read
│   ├── 新增用户（按钮）                       sys_user_create
│   ├── 编辑用户（按钮）                       sys_user_update
│   ├── 删除用户（按钮）                       sys_user_delete
│   ├── 启停用户（按钮）                       sys_user_status
│   └── 重置密码（按钮）                       sys_user_reset_password
├── 部门管理            /system/dept          sys_dept_read
├── 角色管理            /system/role          sys_role_read
├── 岗位管理            /system/position      sys_position_read
├── 字典管理            /system/dict          sys_dict_read
├── 参数管理            /system/param         sys_param_read
└── 菜单管理            /system/menu          sys_menu_read
```

### 6.4 数据范围

| 取值 | 含义 | 用户列表条件 |
|---|---|---|
| `all` | 全部数据 | 无额外条件 |
| `custom` | 自定义部门 | `dept_id IN (sys_role_depts)` |
| `dept` | 本部门 | `dept_id = 当前用户部门` |
| `dept_and_children` | 本部门及下级 | `dept_id IN (递归子树)` |
| `self` | 仅本人 | `user_id = 当前用户` |

多角色合并：任一 `all` → `all`；否则各角色条件 OR。停用角色不参与权限与数据范围合并。生成一次后随请求下传。

### 6.5 超级管理员保护规则

1. 只有超级管理员可以授予或撤销 `is_super_admin`。
2. 非超级管理员对超级管理员的编辑、停用、删除、重置密码一律 `403`。
3. 变更超级管理员标记、停用、删除时，在同一事务内锁定工作区行并统计剩余启用超级管理员，结果必须 ≥ 1。
4. 超级管理员账号不参与角色授权；其会话快照权限为 `["*"]`。
5. 启动时若不存在启用的超级管理员，按引导配置创建；创建过程使用数据库事务 + advisory lock 防并发。

## 7. 后端设计

### 7.1 分层与职责

| 模块 | 职责 |
|---|---|
| `lingsense-core` | 配置新增 `[auth]`；时间转换与错误码沿用；不引入业务表类型 |
| `lingsense-auth` | `Principal` 扩展、密码策略与 Argon2 哈希、数据范围生成、`Authorizer`、`AuthService` 实现 |
| `lingsense-store` | 新增用户/部门/角色/岗位/菜单/字典/参数 Repository；Redis 会话存储；聚合写操作在 Repository 内开启事务并写审计 |
| `lingsense-api` | 认证 extractor、权限断言、管理 API、导航组装、OpenAPI |
| `lingsense-server` | 组装 `AuthService`、启动引导超级管理员、路由挂载、配置校验 |

依赖方向：`api → auth → store → core`；`store` 不依赖 `auth`，数据范围入参由 API 转换为 store 查询条件。

### 7.2 认证流程

1. `POST /api/v1/auth/login`：
   - 按用户名（小写比较）或邮箱查用户；
   - 校验状态与密码（未知用户也执行一次假哈希，降低枚举差异）；
   - 失败计数 +1，超过阈值返回 `429`；
   - 生成令牌，写 Redis 会话与用户会话集合，写审计 `auth.login`；
   - 返回 `accessToken`、`expiresAt`、`user`、`roles`、`permissions`。
2. 受保护请求：`Authorization: Bearer <token>` → 哈希查 Redis → 得到 `Principal`；若 `authz_version` 落后则重载并更新快照。
3. `POST /api/v1/auth/logout`：删除当前会话。
4. `GET /api/v1/me`：返回用户、部门、岗位、角色、权限码、超级管理员标记、数据范围描述。
5. `POST /api/v1/auth/change-password`：校验旧密码、校验新密码策略、更新哈希、撤销该用户全部会话、审计。
6. `401` 统一清理前端令牌并跳转登录；`403` 保留错误码供前端提示。

### 7.3 API 清单

所有路径前缀 `/api/v1`；请求/响应 `camelCase`；ID 为字符串；时间为毫秒时间戳。

#### 认证与界面

| 方法 | 路径 | 权限 | 说明 |
|---|---|---|---|
| POST | `/auth/login` | 公开 | 登录 |
| POST | `/auth/logout` | 登录态 | 登出 |
| GET | `/me` | 登录态 | 当前用户快照 |
| POST | `/auth/change-password` | 登录态 | 修改自己的密码 |
| GET | `/ui/navigation` | 登录态 | 合并并过滤后的菜单/页面 |
| GET | `/ui/dicts/{code}` | 登录态 | 运行时字典项 |

#### 用户

| 方法 | 路径 | 权限码 |
|---|---|---|
| GET | `/system/users` | `sys_user_read` |
| GET | `/system/users/{id}` | `sys_user_read` |
| POST | `/system/users` | `sys_user_create` |
| PUT | `/system/users/{id}` | `sys_user_update` |
| DELETE | `/system/users/{id}` | `sys_user_delete` |
| PUT | `/system/users/{id}/status` | `sys_user_status` |
| PUT | `/system/users/{id}/password` | `sys_user_reset_password` |

要点：

- 列表支持 `keyword`（用户名/昵称）、`status`、`deptId`、`page`、`pageSize`；返回部门名、角色标签、岗位标签。
- 创建：`username`、`nickname`、`email?`、`deptId?`、`roleIds`、`positionIds`、`status`、`password?`、`isSuperAdmin?`；密码缺省读参数。
- 更新：带 `version`；用户名不可修改；`isSuperAdmin` 仅超级管理员可传。
- 删除：禁止删除自己；禁止删除最后一个启用超级管理员；撤销目标全部会话。
- 重置密码：`password?`，缺省读参数；撤销目标全部会话；非超级管理员不可操作超级管理员。

#### 部门 / 岗位

| 方法 | 路径 | 权限码 |
|---|---|---|
| GET | `/system/departments` | `sys_dept_read` |
| POST/PUT/DELETE | `/system/departments[/{id}]` | `sys_dept_create` / `sys_dept_update` / `sys_dept_delete` |
| GET | `/system/positions` | `sys_position_read` |
| POST/PUT/DELETE | `/system/positions[/{id}]` | `sys_position_create` / `sys_position_update` / `sys_position_delete` |

要点：部门返回扁平列表（含 `parentId`、`ancestors`、`deptType`）由前端组树；`deptType` 必须命中启用的 `sys_dept_type` 字典项；移动部门时校验环；删除时校验子部门与用户引用；岗位返回 `responsibility`，创建/更新时必填；岗位删除时校验用户引用。

#### 角色

| 方法 | 路径 | 权限码 |
|---|---|---|
| GET | `/system/roles` | `sys_role_read` |
| GET | `/system/roles/all` | `sys_role_read` |
| GET | `/system/roles/{id}` | `sys_role_read` |
| POST | `/system/roles` | `sys_role_create` |
| PUT | `/system/roles/{id}` | `sys_role_update` |
| DELETE | `/system/roles/{id}` | `sys_role_delete` |
| PUT | `/system/roles/{id}/permissions` | `sys_role_grant` |

要点：

- 详情包含 `menuIds`、`dataScope`、`deptIds`。
- 授权接口一次提交 `menuIds` + `dataScope` + `deptIds`，同一事务替换关联并写审计；`dataScope = custom` 时至少选择一个部门。
- 非超级管理员只能授予自己拥有的权限码，且不能修改 `admin` 内置角色授权；防止越权提权。
- 内置角色不可删除，编码不可改；有成员引用时删除返回 `409`。

#### 字典 / 参数 / 菜单

| 方法 | 路径 | 权限码 |
|---|---|---|
| GET | `/system/dict/types` | `sys_dict_read` |
| POST/PUT/DELETE | `/system/dict/types[/{id}]` | `sys_dict_create` / `sys_dict_update` / `sys_dict_delete` |
| GET | `/system/dict/types/{code}/items` | `sys_dict_read` |
| POST/PUT/DELETE | `/system/dict/items[/{id}]` | `sys_dict_create` / `sys_dict_update` / `sys_dict_delete` |
| GET | `/system/parameters` | `sys_param_read` |
| POST/PUT/DELETE | `/system/parameters[/{id}]` | `sys_param_create` / `sys_param_update` / `sys_param_delete` |
| GET | `/system/menus` | `sys_menu_read` |
| POST/PUT/DELETE | `/system/menus[/{id}]` | `sys_menu_create` / `sys_menu_update` / `sys_menu_delete` |

要点：

- 字典类型编码不可修改；系统字典类型不可删除；`sys_dept_type` 字典项被部门引用时禁止删除或停用（返回 `409`），其他字典项删除前不做引用校验（本期允许级联）。
- 参数系统键不可删除、键不可改；`sys_` 系统参数仅超级管理员可修改；密钥值列表返回 `******`，更新时省略值表示不变。
- 菜单：系统菜单不可删除、权限码不可改，且仅超级管理员可编辑；非系统菜单可维护；页面组件路径必须来自前端注册表（后端只校验格式，前端渲染时校验存在性）。

### 7.4 审计事件

| 动作 | action |
|---|---|
| 登录成功/失败/登出 | `auth.login` / `auth.login_failed` / `auth.logout` |
| 修改密码 | `auth.change_password` |
| 用户增删改/启停/重置密码 | `system.user.create` / `update` / `delete` / `status` / `reset_password` |
| 部门/岗位/字典/参数/菜单 | `system.<module>.create` / `update` / `delete` |
| 角色授权 | `system.role.grant` |

审计 detail 记录变更字段的前后值（密码、令牌、密钥值永不记录），并与业务写在同一数据库事务内。

### 7.5 并发与事务

- 所有可变实体带 `version`；更新 SQL 带 `AND version = $n`，受影响行数不为 1 返回 `409`。
- 用户创建/更新（含角色、岗位关联）与审计在同一事务；角色授权（菜单、数据范围、部门）与审计在同一事务；删除与审计在同一事务。
- 超级管理员不变量变更前锁定工作区行（`SELECT ... FOR UPDATE`），事务内校验。
- 层级数据（部门、菜单）的环检测与子树更新在同一事务内用递归 CTE 完成；不使用应用层锁。
- 会话存储故障时认证失败关闭；授权变更通过 `authz_version` 兜底，不依赖 Redis 通知。

### 7.6 配置新增

`config/default.toml` 增加：

```toml
[auth]
session_ttl_minutes = 720
remember_ttl_days = 30
login_max_failures = 5
login_failure_window_minutes = 15
```

环境变量：`AUTH_SESSION_TTL_MINUTES`、`AUTH_REMEMBER_TTL_DAYS`、`BOOTSTRAP_ADMIN_USERNAME`、`BOOTSTRAP_ADMIN_PASSWORD`。

### 7.7 启动引导超级管理员

1. 迁移完成后检查是否存在启用超级管理员。
2. 不存在时创建：
   - 用户名：`BOOTSTRAP_ADMIN_USERNAME`，缺省 `admin`；
   - 密码：`BOOTSTRAP_ADMIN_PASSWORD`，缺省读取参数 `sys.user.init_password`；
   - 昵称：`超级管理员`；部门：根部门；`is_super_admin = true`。
3. 使用事务 + `pg_advisory_xact_lock(hashtext('lingsense.bootstrap.admin'))` 防多实例并发重复创建。
4. 启动日志打印 `bootstrap super admin created; change the password immediately`（不打印密码）。

### 7.8 依赖新增

- Rust：`argon2`、`rand`、`sha2`、`base64`、`unicode-normalization`；测试基准按需增加 `criterion`。
- 前端：无新增运行时依赖，沿用 Naive UI / pro-naive-ui / alova。

## 8. 前端设计

### 8.1 信息架构

- 登录页：沿用现有卡片式登录；账号占位改为「用户名 / 邮箱」，增加错误提示与登录失败次数提示。
- 登录后布局沿用 `ProLayout`（竖向侧边栏、60px 顶栏、45px 页签、40px 页脚）。
- 动态菜单：`系统管理` 目录 + 7 个页面；`LingSense` 目录保留平台状态、Spike 对话；`扩展脚本` 继续由脚本注册。
- 页面统一结构：筛选卡片（`n-card` + `n-form` inline/grid）→ 表格卡片（工具栏 + `n-data-table` + 分页）→ 抽屉/弹窗表单。
- 所有用户可见文案走 i18n；菜单名称使用后端按语言本地化的 `name` / `name_en`。

### 8.2 登录与会话

- `useAuthStore` 增加 `permissions: string[]`、`isSuperAdmin`、`roles`、`user`。
- Guard：无令牌 → 登录页；有令牌但无用户快照 → `GET /me`；失败清理并跳登录。
- 登录成功后拉取导航、重建动态路由，跳转到菜单首项。
- `401` 拦截：清理令牌、重置路由与页签、跳转登录；`403` 显示统一无权限提示。
- 移除 `VITE_AUTH_BYPASS` 分支与 `bootstrapDevSession()`；`.env.dev` 同步删除。

### 8.3 菜单与按钮渲染

- `/api/v1/ui/navigation` 返回的 `menus` / `pages` 直接生成路由与侧边栏；`dir` 生成目录，`page` 生成路由。
- `pages[].componentPath` 走 `import.meta.glob('@/views/**/*.vue')` 解析；`script` 页面继续走通用脚本宿主。
- `/me.permissions` 写入 auth store；`usePermission().hasPermission(code)` 与 `v-permission` 改为权限码判定，超级管理员直接放行。
- 页签、面包屑、菜单高亮沿用现有逻辑，仅数据源改为后端菜单。

### 8.4 字典

- 新增 `useDictStore`：按字典编码缓存 `{label, value, tagType, status}`；首次读取调用 `/ui/dicts/{code}`。
- 页面状态列、状态下拉、菜单类型、数据范围统一走字典；字典项更新后可手动刷新缓存。
- 状态标签颜色由 `tagType` 映射 Naive UI `n-tag` 类型。

### 8.5 页面规格

#### 用户管理 `/system/user`

- 筛选：用户名/昵称关键字、状态、部门（树选择）、角色；搜索/重置。
- 工具栏：新增用户（`sys_user_create`）。
- 表格列：用户名（中文）、昵称、部门、角色（标签）、岗位（标签）、状态（开关）、超级管理员（标签）、创建时间、操作。
- 行操作：编辑（`sys_user_update`）、重置密码（`sys_user_reset_password`）、删除（`sys_user_delete`）。
- 抽屉表单：用户名、昵称、邮箱、部门、角色多选、岗位多选、状态、初始密码（占位提示「留空使用参数中的初始密码」）、超级管理员开关（仅超级管理员可见）。
- 保护：超级管理员行对非超级管理员禁用编辑/删除/重置密码，并显示提示。

#### 部门管理 `/system/dept`

- 筛选：部门名称、部门类型（字典 `sys_dept_type`）、状态。
- 工具栏：新增部门（`sys_dept_create`）。
- 树形表格列：部门名称、类型（字典标签）、英文名、排序、状态、创建时间、操作。
- 行操作：新增子部门、编辑、删除（`sys_dept_update` / `sys_dept_delete`）。
- 抽屉表单：上级部门（树选择）、部门类型（下拉，必填，来源字典）、名称、英文名、排序、状态。

#### 角色管理 `/system/role`

- 筛选：角色名称/编码、状态。
- 工具栏：新增角色（`sys_role_create`）。
- 表格列：角色名称、编码、数据范围（字典标签）、状态、创建时间、操作。
- 行操作：编辑（`sys_role_update`）、菜单权限（`sys_role_grant`）、删除（`sys_role_delete`）。
- 角色表单：名称、编码（内置角色禁用）、排序、状态、数据范围；选择「自定义」时展开部门树多选，部门树上方提供「父子联动」与「展开/折叠」两个开关（仅控制选择联动与树展开状态，不落库）。
- 菜单权限弹窗：左侧菜单/按钮树（目录、页面、按钮三类标签），支持全选/展开/父子联动；右侧显示已选权限码与数据范围；保存调用授权接口。
- 内置 `admin` 角色的授权按钮仅超级管理员可用。

#### 岗位管理 `/system/position`

- 筛选：岗位编码/名称、状态。
- 表格列：岗位编码、名称、英文名、职责说明（截断展示）、排序、状态、创建时间、操作。
- 抽屉表单：编码（建后不可改）、名称、英文名、职责说明（必填，文本域，1–2000 字符）、排序、状态。
- 说明：职责说明供下一阶段提示词匹配使用，本期只存储、展示与校验。

#### 字典管理 `/system/dict`

- 左右分栏：左侧字典类型（搜索 + 列表 + 新增/编辑/删除），右侧当前类型的字典项表。
- 类型表单：编码（建后不可改）、名称、状态、备注。
- 字典项表单：标签、值、标签样式（default/info/success/warning/error）、排序、状态。
- 系统字典类型仅允许超级管理员删除。

#### 参数管理 `/system/param`

- 筛选：参数名称/键名。
- 表格列：参数名称、键名、参数值（密钥显示 `******`）、类型、系统内置、备注、更新时间、操作。
- 抽屉表单：名称、键名（系统参数禁用）、值（文本域，密钥输入切换）、类型、备注。
- 提示：`sys.user.init_password` 为新建用户的初始密码来源。

#### 菜单管理 `/system/menu`

- 筛选：菜单名称、状态。
- 树形表格列：菜单名称、类型（目录/页面/按钮标签）、路由、组件、权限码、图标、排序、可见、状态、操作。
- 行操作：新增子项、编辑、删除（系统菜单禁用删除与权限码修改）。
- 抽屉表单：上级菜单、类型（radio：目录/页面/按钮）、名称、英文名、路由、组件、权限码、图标（IconSelect）、排序、可见、状态、缓存。
- 类型联动：按钮隐藏路由/组件/图标字段；目录隐藏组件与权限码；页面全部展示。

### 8.6 i18n

新增命名空间（中英同步）：

- `system.user.*`、`system.dept.*`、`system.role.*`、`system.position.*`
- `system.dict.*`、`system.param.*`、`system.menu.*`、`system.common.*`
- `auth.*`（登录、登出、修改密码、会话过期、无权限）

菜单标题不新增 `route.*`：动态菜单直接使用后端本地化标题，沿用现有 `routeLabel` 规则（`menu-` / `page-` 前缀直接回退后端标题）。

### 8.7 UI 草图

见 [authz-admin-ui.html](./authz-admin-ui.html)：包含登录、用户、部门（部门类型）、角色（含授权弹窗与部门树双开关）、岗位（职责说明）、字典、参数、菜单 8 个界面，按当前 nova-admin / Naive UI 风格绘制，并标注关键交互与权限点。

## 9. 实施步骤

> 每个里程碑以「可验证结果」为完成标准；边写边测，每完成一步立即跑格式、静态检查与测试。

### M0 数据模型与迁移

- 新增两个迁移文件；实现校验函数（用户名、昵称、密码策略、权限码、路径、角色编码、参数键）。
- 扩展 store 实体与 Repository 骨架；添加 `authz_version` 触发器。
- 完成标准：全新库迁移成功；旧角色数据正确回填；单元测试覆盖约束与种子数量。

### M1 认证与会话

- 密码哈希与校验、令牌生成、Redis 会话存储、登录失败限流。
- `AuthService` 实现；`/auth/login`、`/auth/logout`、`/me`、`/auth/change-password`。
- 启动引导超级管理员；配置新增；移除开发期免登录。
- 完成标准：中文用户名登录、停用账号拒绝、登出/改密撤销会话、限流生效、会话故障 fail closed。

### M2 权限内核与导航

- `Principal` 扩展、数据范围生成、`RbacAuthorizer` 超级管理员放行。
- 导航组装：数据库菜单 + 脚本菜单合并、按权限过滤、按语言本地化；`/me` 权限快照。
- 脚本目录/调用接入权限码校验；`/spike/chat` 校验 `sys_chat_use`。
- 完成标准：不同角色菜单/按钮不同；越权调用 `403`；授权变更后无重新登录生效。

### M3 系统管理后端 API

- 七个模块 Repository（事务内写 + 审计 + 乐观锁）与 Handler。
- 超级管理员保护、系统菜单/参数保护、角色授权子集校验。
- 完成标准：CRUD、分页、筛选、409 冲突、审计、保护规则均有测试。

### M4 前端管理台

- 登录接入、auth store/guard、动态菜单、权限指令、字典 store。
- 七个管理页面与表单/抽屉/弹窗；i18n 双语。
- 完成标准：`pnpm lint`、`pnpm build` 通过；两种角色账号手工验收通过。

### M5 收口

- 集成测试与基准测试；`docs/authz.md`（权限模型与权限码目录）；更新 PLAN.md P1 状态与 README 登录说明。
- 完成标准：全量测试、clippy、fmt、前端 lint/build 全绿；无免登录入口。

### 文件改动地图

| 区域 | 主要文件 |
|---|---|
| 迁移 | `crates/lingsense-store/migrations/20261213000500_authz_admin_tables.sql`、`20261213000600_authz_admin_seed.sql` |
| 数据访问 | `crates/lingsense-store/src/repository/{user,dept,role,position,menu,dict,param,audit}.rs`、`repository/mod.rs`、`session.rs`、`lib.rs` |
| 认证内核 | `crates/lingsense-auth/src/{principal,authorizer,scope,password,service_impl}.rs`、`lib.rs`、`Cargo.toml` |
| HTTP 接入 | `crates/lingsense-api/src/{auth,system,ui}.rs`、`lib.rs`、`openapi.rs`、`error.rs` |
| 配置与启动 | `crates/lingsense-core/src/config.rs`、`config/default.toml`、`crates/lingsense-server/src/main.rs` |
| 前端认证 | `web/src/views/login/**`、`web/src/store/auth.ts`、`web/src/router/{guard,routes.static}.ts`、`web/src/service/api/auth.ts` |
| 前端权限 | `web/src/store/router/*`、`web/src/hooks/usePermission.ts`、`web/src/directives/permission.ts`、`web/src/store/dict.ts` |
| 前端管理页 | `web/src/views/system/{user,dept,role,position,dict,param,menu}/index.vue`、`web/src/service/api/system.ts` |
| 文案与文档 | `web/locales/{zh_CN,en_US}.json`、`docs/authz.md`、`PLAN.md`、`README` |

## 10. 测试计划

### 10.1 单元测试

- 用户名：中文、大小写不敏感、`@`/空白/控制字符/超长拒绝；NFC 归一化。
- 昵称：中文与空格允许；控制字符拒绝。
- 密码：策略边界；Argon2 哈希可验证；错误密码拒绝。
- `ToolCode`：菜单权限码全部合法；`sys_` 前缀保护。
- 数据范围：五种类别、多角色并集、任一 `all` 短路。
- 授权：超级管理员放行；缺码拒绝；工作区不匹配拒绝。
- 菜单树：环、孤儿、按钮挂载、路径/权限码格式。
- 部门：部门类型必须命中启用的 `sys_dept_type` 字典项；父级环校验；同级重名拒绝。
- 岗位：职责说明必填、长度边界；缺失时返回 `400`。
- 参数：初始密码缺失/非法时的错误映射。
- 基准：`RbacAuthorizer::decide` 单次 < 1 µs（release，本机基线）。

### 10.2 集成测试（PostgreSQL + Redis）

- 迁移在空库与已有种子库上均成功；角色回填正确。
- 登录：中文用户名、邮箱、错误密码、停用、限流。
- 会话：登出、改密、重置密码、停用后旧令牌失效。
- 导航：超级管理员全量；受限角色仅授权节点；脚本页面按脚本工具码过滤。
- 用户列表数据范围：本部门、本部门及下级、自定义、仅本人、多角色并集。
- 超级管理员保护：非超级管理员编辑/停用/删除/改密 `403`；最后一个超级管理员不可移除。
- 角色授权：非超级管理员不能授予自己没有的权限码；`admin` 角色授权仅超级管理员。
- 并发：两个请求带相同版本更新，第二个返回 `409`。
- 审计：每个写操作产生一条同事务审计，敏感字段不落审计。
- 字典/参数：运行时读取启用项；参数脱敏；系统参数保护。
- 部门类型：停用/删除被部门引用的 `sys_dept_type` 字典项返回 `409`；非法类型值创建/更新部门返回 `400`。
- 岗位职责：创建/更新时缺失职责说明返回 `400`。

### 10.3 前端验收

- `pnpm lint`（ESLint + vue-tsc）与 `pnpm build` 通过。
- 两个账号手工验收：菜单差异、按钮差异、直接调 API 403、无权限路由 403。
- 中英切换后菜单标题即时切换；暗色模式下表格/抽屉可读。

### 10.4 提交门禁

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets
cargo test --workspace
pnpm --dir web lint
pnpm --dir web build
```

## 11. 验收场景

1. **首次启动**：空库启动自动创建超级管理员；使用 `admin` + 参数初始密码登录；日志提示尽快改密。
2. **中文身份**：创建用户 `张伟`，昵称 `老张`，部门「平台研发部」，角色「业务成员」，岗位「后端工程师」；不填密码；用 `张伟` + 参数密码登录成功。
3. **菜单/按钮**：新建角色「用户只读」，只授予用户管理页面与查询；该角色登录只见用户管理；「新增用户」按钮不渲染；直接 `POST /system/users` 返回 `403`。
4. **动态菜单**：在菜单管理新增目录/页面/按钮，给角色授权后刷新页面即出现，无需改前端代码、无需重启。
5. **数据范围**：角色设「本部门及下级」，用户列表只显示该部门及下级用户；再加一个「仅本人」角色，结果取并集。
6. **字典与参数**：新增字典项后用户页面状态标签即时可选；修改 `sys.user.init_password` 后新建用户默认密码变化。
7. **部门类型**：为「技术中心」选择类型「部门」，为「AI 平台项目组」选择「项目组」；停用被引用的「项目组」字典项返回 `409`。
8. **岗位职责**：新建岗位时不填职责说明无法保存；列表展示职责摘要，详情可查看完整内容。
9. **角色部门树**：角色数据范围选「自定义部门」后，部门树支持「父子联动」勾选与「展开/折叠」；切换仅影响树交互，不写入数据库。
10. **超级管理员保护**：普通管理员尝试编辑/停用/删除超级管理员均失败；超级管理员可编辑普通管理员。
11. **会话安全**：登出后旧令牌 401；停用用户后其现有会话立即失效；改密后其他会话失效。
12. **审计与并发**：每次写操作有审计；两个窗口同时编辑同一角色，后提交者收到 `409` 并提示刷新。
13. **构建**：`cargo` 与 `web` 全部门禁命令通过；生产构建无 `VITE_AUTH_BYPASS`。

## 12. 风险与待确认

| 风险/决策 | 说明 | 建议 |
|---|---|---|
| 固定四角色被动态角色替代 | 旧 `role` 文本列迁移为 `role_id`，开发期数据可重置 | 接受迁移，保留四个内置角色 |
| 超级管理员用账号标记而非角色 | 与「动态角色」解耦，避免角色被误删导致无超管 | 采用账号标记 |
| 数据范围首期只作用用户列表 | 控制范围，避免一次性改动所有业务查询 | 首期只作用用户列表，后续扩展 |
| 菜单只能引用已注册组件 | 防止管理员配置不存在的页面导致白屏 | 本期仅内置组件；自定义页面走脚本包（P2） |
| 初始密码默认值 | 参数种子 `LingSense@2026`，上线后应立即修改 | 接受；后续增加强制改密 |
| 移除免登录 | 开发也必须登录，影响现有开发习惯 | 接受；本地可用种子超管 |
| 系统菜单/参数保护 | 只有超级管理员可改系统菜单与 `sys_*` 参数 | 接受 |
| 岗位职责本期不参与匹配 | 只完成存储、展示与校验，匹配逻辑下一阶段接入 | 接受；字段设计已满足匹配输入 |
| Redis 故障 | 认证失败关闭，管理台不可登录 | 接受；Redis 已属基础依赖 |

### 审批清单

- [ ] 同意「权限码统一 + 角色菜单/工具并集」模型。
- [ ] 同意超级管理员为账号标记，并执行保护规则。
- [ ] 同意动态角色替换固定四角色，旧数据按迁移回填。
- [ ] 同意数据范围首期只作用于用户列表。
- [ ] 同意菜单组件仅限前端已注册路径。
- [ ] 同意初始密码参数键与默认值。
- [ ] 同意部门类型字典化（`sys_dept_type`）与岗位职责必填。
- [ ] 同意角色部门树提供「父子联动」「展开/折叠」开关（仅 UI 状态，不落库）。
- [ ] 同意移除开发期免登录。
- [ ] 同意本期「不做」清单。

审批通过后按 M0 → M5 顺序实施，每个里程碑单独提交并附验证结果。
