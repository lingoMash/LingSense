# 权限模型与权限码目录

> 状态：随 P1 后台权限管控实现落地。计划见 [plans/authz-admin-plan.md](./plans/authz-admin-plan.md)。

## 1. 模型

- **权限单元**：权限码（tool code）。页面、按钮、脚本工具共用同一套码。
- **角色**：动态角色；一个用户可持有多个角色，权限取并集。
- **授权来源**：
  - `sys_role_menus`：页面/按钮权限码；
  - `sys_role_tools`：脚本工具码与 `sys_*` 工具码；
  - 超级管理员账号跳过授权，拥有全部权限。
- **数据范围**：配置在角色上（`all` / `custom` / `dept` / `dept_and_children` / `self`），多角色取并集；任一角色为 `all` 时不附加行级条件。
- **数据权限公共字段**：参与行级裁剪的业务表按需记录 `created_dept_id` / `created_by` / `updated_by`，由写入链路从操作者上下文填充；未引用的表不建列，首期用户域已落地。
- **授权版本**：角色、授权关联、部门移动、菜单权限变化时递增 `sys_workspaces.authz_version`，会话在下次请求时刷新快照。

## 2. 超级管理员

- `sys_users.is_super_admin = true` 的账号不参与角色授权，权限快照为 `*`，数据范围为全部。
- 非超级管理员不得编辑、停用、删除超级管理员，不得重置其密码。
- 系统必须保留至少一个启用的超级管理员；变更在事务内校验。

## 3. 权限码目录

| 模块 | 页面 / 读 | 按钮 / 写 |
|---|---|---|
| 用户 | `sys_user_read` | `sys_user_create`、`sys_user_update`、`sys_user_delete`、`sys_user_status`、`sys_user_reset_password` |
| 部门 | `sys_dept_read` | `sys_dept_create`、`sys_dept_update`、`sys_dept_delete` |
| 角色 | `sys_role_read` | `sys_role_create`、`sys_role_update`、`sys_role_delete`、`sys_role_grant` |
| 岗位 | `sys_position_read` | `sys_position_create`、`sys_position_update`、`sys_position_delete` |
| 字典 | `sys_dict_read` | `sys_dict_create`、`sys_dict_update`、`sys_dict_delete` |
| 参数 | `sys_param_read` | `sys_param_create`、`sys_param_update`、`sys_param_delete` |
| 菜单 | `sys_menu_read` | `sys_menu_create`、`sys_menu_update`、`sys_menu_delete` |
| 文件 | `sys_file_read` | `sys_file_upload`、`sys_file_folder_create` |
| 平台 | `sys_workspace_read`、`sys_script_read`、`sys_package_read`、`sys_audit_read`、`sys_status_read` | `sys_workspace_manage`、`sys_package_publish`、`sys_chat_use` |

脚本工具码直接使用脚本 ID；调用 `/api/v1/scripts/{id}/invoke` 需要拥有对应脚本 ID 的权限码。

## 4. 接口约定

- 鉴权：`Authorization: Bearer <opaque-token>`。
- 权限不足：`403`，错误信封 `code = "forbidden"`，`details.tool` 为缺失权限码。
- 未认证/会话过期：`401`。
- 登录失败限流：`429`，`details.retryAfterMs`。
- 版本冲突：`409`；参数/类型校验失败：`400`。

## 5. 菜单与按钮

- 数据库菜单（`sys_menus`）管理平台页面、目录与按钮；按钮只承载权限码，不生成路由。
- 脚本菜单由系统脚本注册，作为只读虚拟节点合并进导航。
- `GET /api/v1/ui/navigation` 返回当前用户可见菜单与页面；`GET /api/v1/me` 返回权限码数组。
- 前端 `v-permission` 与后端 `require_permission` 使用同一权限码。

## 6. 内置角色

| 编码 | 名称 | 数据范围 | 说明 |
|---|---|---|---|
| `admin` | 系统管理员 | 全部 | 拥有全部菜单与 `*` 工具码；授权仅超级管理员可改 |
| `operator` | 运维 | 全部 | 默认拥有系统页面读权限 |
| `member` | 业务成员 | 本部门及下级 | 默认仅 LingSense 平台页面 |
| `viewer` | 只读访客 | 仅本人 | 默认仅平台状态 |

## 7. 初始密码

- 参数键：`sys.user.init_password`（系统参数、密钥、页面脱敏）。
- 新建用户或重置密码留空时读取该参数；参数缺失或不符合密码策略时返回 `400`。
- 密码策略：8–64 字符，至少一个字母与一个数字，禁止空白；Argon2id 存储。
