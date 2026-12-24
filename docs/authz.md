# Authorization Model & Permission Codes

## 1. Model

- **Permission unit**: permission code (tool code). Pages, buttons, and script tools share one code space.
- **Roles**: dynamic roles; a user may hold multiple roles and permissions are unioned.
- **Grant sources**:
  - `sys_role_menus`: page/button permission codes;
  - `sys_role_tools`: script tool codes and `sys_*` tool codes;
  - super administrator accounts skip role grants and own every permission.
- **Data scope**: configured per role (`all` / `custom` / `dept` / `dept_and_children` / `self`) and unioned across roles; when any role is `all`, no row-level predicate is added. Read endpoints clip rows by scope; writing a user also requires the target department to be within scope (no extra check when the department is unchanged).
- **Department write scope**: creating a department requires its parent to be within scope (root departments only for `all` scope); renaming, enabling/disabling, and sorting require the target department to be within scope; moving a department requires its entire subtree to be within scope (a move rewrites `ancestors` for all descendants); built-in system departments can only be maintained by a super administrator. Out-of-scope targets return 404; out-of-scope parents or moves return 403. Department reads stay full-list, and the API returns a `manageable` flag derived from the same scope so the frontend can control available actions.
- **Common data-permission columns**: business tables subject to row-level clipping record `created_dept_id` / `created_by` / `updated_by` as needed, filled from the operator context on write; tables that do not reference them have no such columns. The user domain is implemented first.
- **Authorization version**: changes to roles, grant relations, department moves, or menu permissions increment `sys_workspaces.authz_version`; sessions refresh their snapshot on the next request.

## 2. Super Administrator

- Accounts with `sys_users.is_super_admin = true` bypass role grants; their permission snapshot is `*` and their data scope is all.
- Non-super administrators cannot edit, disable, or delete a super administrator, nor reset its password.
- The system must keep at least one enabled super administrator; changes are validated inside a transaction.

## 3. Permission Code Catalog

| Module | Page / Read | Button / Write |
|---|---|---|
| Users | `sys_user_read` | `sys_user_create`, `sys_user_update`, `sys_user_delete`, `sys_user_status`, `sys_user_reset_password` |
| Departments | `sys_dept_read` | `sys_dept_create`, `sys_dept_update`, `sys_dept_delete` |
| Roles | `sys_role_read` | `sys_role_create`, `sys_role_update`, `sys_role_delete`, `sys_role_grant` |
| Positions | `sys_position_read` | `sys_position_create`, `sys_position_update`, `sys_position_delete` |
| Dictionaries | `sys_dict_read` | `sys_dict_create`, `sys_dict_update`, `sys_dict_delete` |
| Parameters | `sys_param_read` | `sys_param_create`, `sys_param_update`, `sys_param_delete` |
| Menus | `sys_menu_read` | `sys_menu_create`, `sys_menu_update`, `sys_menu_delete` |
| Files | `sys_file_read` | `sys_file_upload`, `sys_file_folder_create`, `sys_file_delete` |
| Online users | `sys_online_read` | `sys_online_kick` |
| Scheduled tasks | `sys_schedule_read` | `sys_schedule_create`, `sys_schedule_update`, `sys_schedule_delete`, `sys_schedule_status`, `sys_schedule_run` |
| In-app messaging | — | `sys_message_send` |
| Models | `sys_model_read` | `sys_model_connection_create`, `sys_model_connection_update`, `sys_model_connection_delete`, `sys_model_connection_status`, `sys_model_connection_probe`, `sys_model_create`, `sys_model_update`, `sys_model_delete`, `sys_model_status`, `sys_model_probe`, `sys_model_business_create`, `sys_model_business_update`, `sys_model_business_delete`, `sys_model_business_status`, `sys_model_invoke` |
| Knowledge base | `kb_read` | `kb_create`, `kb_update`, `kb_delete`, `kb_category_create`, `kb_category_update`, `kb_category_delete`, `kb_document_upload`, `kb_document_delete`, `kb_document_reparse`, `kb_settings_update`, `kb_vocabulary_update` |
| Platform | `sys_workspace_read`, `sys_script_read`, `sys_package_read`, `sys_audit_read`, `sys_status_read`, `sys_infra_read` | `sys_workspace_manage`, `sys_package_publish`, `sys_chat_use` |

Script tool codes use the script ID directly; invoking `POST /api/v1/scripts/{id}/invoke` requires the permission code equal to that script ID.

## 4. API Conventions

- Authentication: `Authorization: Bearer <opaque-token>`.
- Insufficient permission: `403` with error envelope `code = "forbidden"` and `details.tool` set to the missing permission code.
- Unauthenticated / expired session: `401`.
- Login failure rate limit: `429` with `details.retryAfterMs`.
- Version conflict: `409`; validation failure: `400`.

## 5. Menus and Buttons

- Database menus (`sys_menus`) manage platform pages, directories, and buttons; buttons only carry permission codes and do not generate routes.
- Script menus are registered by system scripts and merged into navigation as read-only virtual nodes.
- `GET /api/v1/ui/navigation` returns the menus and pages visible to the current user; `GET /api/v1/me` returns the permission code array.
- `GET /api/v1/system/users/role-options` returns roles the current operator may assign (role permission codes must not exceed the operator's own grants), for the user form; requires `sys_user_read`, not `sys_role_read`.
- `GET /api/v1/system/users/dept-options` returns department options within the current operator's data scope, for the user form and filters; ancestors outside the scope are lifted to the root node; requires `sys_user_read`.
- Frontend `v-permission` and backend `require_permission` share the same permission code.

## 6. Built-in Roles

| Code | Name | Data scope | Notes |
|---|---|---|---|
| `admin` | System administrator | All | Owns every menu and `*` tool code; grants can only be changed by a super administrator |
| `operator` | Operations | All | System page read permissions by default |
| `member` | Member | Own department and children | No menus by default; script pages become visible once their tool codes are granted |
| `viewer` | Read-only guest | Self only | No menus by default; script pages become visible once their tool codes are granted |

## 7. Initial Password

- Parameter key: `sys.user.init_password` (system parameter, secret, masked in the UI).
- Used when creating a user or resetting a password with an empty value; if the parameter is missing or violates the password policy the request returns `400`.
- Password policy: 8–64 characters, at least one letter and one digit, no whitespace; stored as an Argon2id hash.

## 8. Login-Free URL Whitelist

- Config item `auth.url_whitelist`: entries are request path patterns where `*` matches any character sequence; multiple entries are allowed, e.g. `["/api/v1/auth/login", "/api/v1/order/*", "/api/v1/biz/*"]`.
- Matching only inspects the request path, ignoring host, scheme, and query string; matching is case-sensitive.
- Requests matching the whitelist skip the login-state check; all other requests must carry a valid Bearer token. The authenticated principal is injected into request extensions and reused directly by extractors without touching session storage again.
- The whitelist only exempts the login-state check and never grants an identity; endpoints that require an identity or permission code still reject at authentication or `require_permission` even when the path is whitelisted.
- `/healthz`, `/readyz`, `/metrics`, and `/api-docs/openapi.json` are operational endpoints and are not gated by the whitelist.
