//! OpenAPI 骨架。
//!
//! Swagger UI 在 S12 接入鉴权后只对管理员开放；当前只输出机器可读的 JSON。

use axum::Json;
use utoipa::OpenApi;

/// 平台 API 文档。
#[derive(OpenApi)]
#[openapi(
    info(
        title = "LingSense API",
        version = "0.1.0",
        description = "业务 API 统一响应：成功 { code, data, requestId }，失败 { code, error_code, message, requestId, retryable }；路径中的 200 body 描述 data 内容"
    ),
    paths(
        crate::health::healthz,
        crate::health::readyz,
        crate::auth::login,
        crate::auth::logout,
        crate::auth::me,
        crate::auth::change_password,
        crate::crypto::public_key,
        crate::ui::navigation,
        crate::ui::dict_items,
        crate::log::list_audit_logs,
        crate::log::list_login_logs,
        crate::online::list,
        crate::online::kick_session,
        crate::online::kick_user,
        crate::infra::snapshot,
        crate::file::list,
        crate::file::list_folders,
        crate::file::get_file,
        crate::file::delete_file,
        crate::file::download,
        crate::file::check,
        crate::file::upload,
        crate::file::create_folder,
        crate::file::rename_folder,
        crate::file::delete_folder,
        crate::system::list_users,
        crate::system::get_user,
        crate::system::create_user,
        crate::system::list_user_role_options,
        crate::system::list_user_dept_options,
        crate::system::update_user,
        crate::system::update_user_status,
        crate::system::reset_user_password,
        crate::system::delete_user,
        crate::system::list_departments,
        crate::system::create_department,
        crate::system::update_department,
        crate::system::delete_department,
        crate::system::list_positions,
        crate::system::create_position,
        crate::system::update_position,
        crate::system::delete_position,
        crate::system::list_roles,
        crate::system::list_all_roles,
        crate::system::get_role,
        crate::system::create_role,
        crate::system::update_role,
        crate::system::grant_role,
        crate::system::delete_role,
        crate::system::list_dict_types,
        crate::system::create_dict_type,
        crate::system::update_dict_type,
        crate::system::delete_dict_type,
        crate::system::list_dict_items,
        crate::system::create_dict_item,
        crate::system::update_dict_item,
        crate::system::delete_dict_item,
        crate::system::list_parameters,
        crate::system::create_parameter,
        crate::system::update_parameter,
        crate::system::delete_parameter,
        crate::system::list_menus,
        crate::system::create_menu,
        crate::system::update_menu,
        crate::system::delete_menu,
        crate::tools::list_tools,
        crate::tools::tool_stats,
        crate::tools::tool_tree,
        crate::tools::register_tool,
        crate::tools::update_tool_status,
        crate::tools::list_available_tools,
        crate::tools::invoke_tool,
        crate::scripts::list,
        crate::scripts::invoke,
        crate::scripts::schema,
        crate::scripts::reload,
        crate::scripts::delete_script,
        crate::script_files::get_files,
        crate::script_files::save_files,
        crate::script_scaffold::scaffold,
        crate::script_pages::list,
        crate::script_pages::options,
        crate::script_pages::create,
        crate::script_pages::update,
        crate::script_pages::offline,
        crate::test_cases::stores,
        crate::test_cases::run_graph,
        crate::test_cases::run_vector,
        crate::test_cases::run_search,
    ),
    components(schemas(
        crate::crypto::CryptoPublicKeyDto,
        crate::envelope::ApiSuccessEnvelope,
        lingsense_core::error::ErrorEnvelope,
        lingsense_core::error::ErrorCode,
        crate::health::Health,
        crate::health::Readiness,
        crate::health::Checks,
        crate::health::CheckResult,
        crate::health::ProbeState,
        crate::auth::LoginPayload,
        crate::auth::LoginResponse,
        crate::auth::MeResponse,
        crate::auth::UserSnapshot,
        crate::auth::RoleDto,
        crate::auth::ChangePasswordPayload,
        crate::ui::NavigationResponse,
        crate::ui::MenuDto,
        crate::ui::PageDto,
        crate::ui::ScriptPageDto,
        crate::ui::InputDto,
        crate::ui::DictItemDto,
        crate::file::FileDto,
        crate::file::FolderDto,
        crate::file::UploadResponse,
        crate::file::CheckPayload,
        crate::file::CheckResponse,
        crate::file::CreateFolderPayload,
        crate::file::RenameFolderPayload,
        crate::query::PageResponse<crate::file::FileDto>,
        crate::log::AuditLogDto,
        crate::log::LoginLogDto,
        crate::query::PageResponse<crate::log::AuditLogDto>,
        crate::query::PageResponse<crate::log::LoginLogDto>,
        crate::online::OnlineSessionDto,
        crate::query::PageResponse<crate::online::OnlineSessionDto>,
        crate::infra::InfrastructureSnapshot,
        crate::infra::HostSnapshot,
        crate::infra::CpuSnapshot,
        crate::infra::MemorySnapshot,
        crate::infra::LoadSnapshot,
        crate::infra::DiskSnapshot,
        crate::infra::DependencyStatus,
        crate::infra::DependencyName,
        crate::system::RoleBrief,
        crate::system::PositionBrief,
        crate::system::UserDto,
        crate::system::CreateUserPayload,
        crate::system::UpdateUserPayload,
        crate::system::UserStatusPayload,
        crate::system::ResetPasswordPayload,
        crate::system::DepartmentDto,
        crate::system::DepartmentPayload,
        crate::system::PositionDto,
        crate::system::PositionPayload,
        crate::system::RoleDto,
        crate::system::RoleDetailDto,
        crate::system::RolePayload,
        crate::system::RoleGrantPayload,
        crate::system::DictTypeDto,
        crate::system::DictTypePayload,
        crate::system::DictItemDto,
        crate::system::DictItemPayload,
        crate::system::ParameterDto,
        crate::system::ParameterPayload,
        crate::system::MenuDto,
        crate::system::MenuPayload,
        crate::query::PageResponse<crate::system::UserDto>,
        crate::query::PageResponse<crate::system::PositionDto>,
        crate::query::PageResponse<crate::system::RoleDto>,
        crate::query::PageResponse<crate::system::DictTypeDto>,
        crate::query::PageResponse<crate::system::ParameterDto>,
        crate::tools::ToolDto,
        crate::tools::ToolGroupStatDto,
        crate::tools::ToolGroupDto,
        crate::tools::RegisterToolPayload,
        crate::tools::ToolStatusPayload,
        crate::tools::InvokeToolPayload,
        crate::query::PageResponse<crate::tools::ToolDto>,
        crate::scripts::ScriptListResponse,
        crate::scripts::ScriptInfo,
        crate::scripts::InvokeScriptRequest,
        crate::scripts::InvokeScriptResponse,
        crate::scripts::SchemaPreviewRequest,
        crate::scripts::SchemaPreviewResponse,
        crate::scripts::ScriptLogInfo,
        crate::script_files::ScriptFilesResponse,
        crate::script_files::ScriptFileContent,
        crate::script_files::SaveScriptFilesPayload,
        crate::script_files::SaveScriptFilesResponse,
        crate::script_scaffold::ScaffoldScriptPayload,
        crate::script_scaffold::ScaffoldScriptResponse,
        crate::script_scaffold::ScaffoldPermissions,
        crate::script_scaffold::ScaffoldTable,
        crate::script_scaffold::ScaffoldColumn,
        crate::script_pages::ScriptPageDto,
        crate::script_pages::PublishScriptPagePayload,
        crate::script_pages::UpdateScriptPagePayload,
        crate::script_pages::ScriptPageStatusPayload,
        crate::script_pages::DirectoryOptionDto,
        crate::script_pages::ScriptPageOptionsResponse,
        crate::test_cases::StoreStatus,
        crate::test_cases::StoreStatusResponse,
        crate::test_cases::GraphDemoRequest,
        crate::test_cases::GraphDemoResponse,
        crate::test_cases::VectorDemoRequest,
        crate::test_cases::VectorDemoResponse,
        crate::test_cases::VectorDemoHit,
        crate::test_cases::SearchDemoRequest,
        crate::test_cases::SearchDemoResponse,
    ))
)]
pub struct ApiDoc;

/// 输出 OpenAPI JSON。
pub async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(ApiDoc::openapi())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documents_online_session_endpoints() {
        let document = ApiDoc::openapi();
        for path in [
            "/api/v1/system/online-sessions",
            "/api/v1/system/online-sessions/{session_id}/kick",
            "/api/v1/system/online-sessions/by-user/{user_id}/kick",
        ] {
            assert!(
                document.paths.paths.contains_key(path),
                "缺少在线会话接口：{path}"
            );
        }
    }

    #[test]
    fn documents_infrastructure_monitor_endpoint() {
        let document = ApiDoc::openapi();
        let path = &document.paths.paths["/api/v1/system/infrastructure"];
        assert!(path.get.is_some(), "基础设施监控接口应为 GET");
        let components = document
            .components
            .as_ref()
            .expect("应包含基础设施监控 DTO");
        for schema in [
            "InfrastructureSnapshot",
            "HostSnapshot",
            "CpuSnapshot",
            "MemorySnapshot",
            "LoadSnapshot",
            "DiskSnapshot",
            "DependencyStatus",
            "DependencyName",
        ] {
            assert!(
                components.schemas.contains_key(schema),
                "缺少基础设施监控 DTO：{schema}"
            );
        }
    }

    #[test]
    fn documents_log_query_endpoints() {
        let document = ApiDoc::openapi();
        for path in ["/api/v1/system/audit-logs", "/api/v1/system/login-logs"] {
            assert!(
                document.paths.paths.contains_key(path),
                "缺少日志查询接口：{path}"
            );
        }
        assert!(
            document.paths.paths["/api/v1/system/audit-logs"]
                .get
                .is_some(),
            "操作日志接口应为 GET"
        );
    }

    #[test]
    fn documents_test_case_endpoints() {
        let document = ApiDoc::openapi();
        for path in [
            "/api/v1/tests/stores",
            "/api/v1/tests/graph",
            "/api/v1/tests/vector",
            "/api/v1/tests/search",
        ] {
            assert!(
                document.paths.paths.contains_key(path),
                "缺少测试用例接口：{path}"
            );
        }
    }

    #[test]
    fn documents_system_admin_endpoints() {
        let document = ApiDoc::openapi();
        for path in [
            "/api/v1/system/users",
            "/api/v1/system/users/role-options",
            "/api/v1/system/users/dept-options",
            "/api/v1/system/users/{id}",
            "/api/v1/system/users/{id}/status",
            "/api/v1/system/users/{id}/password",
            "/api/v1/system/departments",
            "/api/v1/system/departments/{id}",
            "/api/v1/system/positions",
            "/api/v1/system/positions/{id}",
            "/api/v1/system/roles",
            "/api/v1/system/roles/all",
            "/api/v1/system/roles/{id}",
            "/api/v1/system/roles/{id}/permissions",
            "/api/v1/system/dict/types",
            "/api/v1/system/dict/types/{id}",
            "/api/v1/system/dict/types/{code}/items",
            "/api/v1/system/dict/items",
            "/api/v1/system/dict/items/{id}",
            "/api/v1/system/parameters",
            "/api/v1/system/parameters/{id}",
            "/api/v1/system/menus",
            "/api/v1/system/menus/{id}",
        ] {
            assert!(
                document.paths.paths.contains_key(path),
                "缺少系统管理接口：{path}"
            );
        }

        let users = &document.paths.paths["/api/v1/system/users"];
        assert!(users.get.is_some(), "用户列表接口应为 GET");
        assert!(users.post.is_some(), "用户创建接口应为 POST");

        let user_item = &document.paths.paths["/api/v1/system/users/{id}"];
        assert!(user_item.get.is_some(), "用户详情接口应为 GET");
        assert!(user_item.put.is_some(), "用户更新接口应为 PUT");
        assert!(user_item.delete.is_some(), "用户删除接口应为 DELETE");

        let role_item = &document.paths.paths["/api/v1/system/roles/{id}"];
        assert!(role_item.get.is_some(), "角色详情接口应为 GET");
        assert!(role_item.put.is_some(), "角色更新接口应为 PUT");
        assert!(role_item.delete.is_some(), "角色删除接口应为 DELETE");

        let components = document.components.as_ref().expect("应包含系统管理 DTO");
        for schema in [
            "UserDto",
            "CreateUserPayload",
            "DepartmentDto",
            "PositionDto",
            "RoleDetailDto",
            "DictTypeDto",
            "DictItemDto",
            "ParameterDto",
            "MenuDto",
        ] {
            assert!(
                components.schemas.contains_key(schema),
                "缺少系统管理 DTO：{schema}"
            );
        }
        // 与 ui / auth 同名的 DTO 以 `system.` 前缀区分，避免互相覆盖。
        for schema in ["system.RoleDto", "system.DictItemDto", "system.MenuDto"] {
            assert!(
                components.schemas.contains_key(schema),
                "缺少系统管理限定名 DTO：{schema}"
            );
        }
    }

    #[test]
    fn documents_tool_management_endpoints() {
        let document = ApiDoc::openapi();
        for path in [
            "/api/v1/system/tools",
            "/api/v1/system/tools/stats",
            "/api/v1/system/tools/tree",
            "/api/v1/system/tools/{id}/status",
            "/api/v1/tools",
            "/api/v1/tools/{tool_id}/invoke",
        ] {
            assert!(
                document.paths.paths.contains_key(path),
                "缺少工具接口：{path}"
            );
        }
        let tools = &document.paths.paths["/api/v1/system/tools"];
        assert!(tools.get.is_some(), "工具列表接口应为 GET");
        assert!(tools.post.is_some(), "工具注册接口应为 POST");
        let stats = &document.paths.paths["/api/v1/system/tools/stats"];
        assert!(stats.get.is_some(), "工具统计接口应为 GET");
        let tree = &document.paths.paths["/api/v1/system/tools/tree"];
        assert!(tree.get.is_some(), "工具树接口应为 GET");
        let status = &document.paths.paths["/api/v1/system/tools/{id}/status"];
        assert!(status.put.is_some(), "工具启停接口应为 PUT");
        let available = &document.paths.paths["/api/v1/tools"];
        assert!(available.get.is_some(), "可调用工具清单接口应为 GET");
        let invoke = &document.paths.paths["/api/v1/tools/{tool_id}/invoke"];
        assert!(invoke.post.is_some(), "工具调用接口应为 POST");
        let components = document.components.as_ref().expect("应包含工具 DTO");
        for schema in [
            "ToolDto",
            "ToolGroupStatDto",
            "ToolGroupDto",
            "RegisterToolPayload",
            "ToolStatusPayload",
            "InvokeToolPayload",
        ] {
            assert!(
                components.schemas.contains_key(schema),
                "缺少工具 DTO：{schema}"
            );
        }
    }

    #[test]
    fn documents_script_page_endpoints() {
        let document = ApiDoc::openapi();
        for path in [
            "/api/v1/scripts",
            "/api/v1/scripts/{id}",
            "/api/v1/scripts/{id}/invoke",
            "/api/v1/scripts/{id}/schema",
            "/api/v1/scripts/{id}/files",
            "/api/v1/scripts/reload",
            "/api/v1/scripts/scaffold",
            "/api/v1/script-pages",
            "/api/v1/script-pages/options",
            "/api/v1/script-pages/{id}",
            "/api/v1/script-pages/{id}/offline",
        ] {
            assert!(
                document.paths.paths.contains_key(path),
                "缺少脚本功能页面接口：{path}"
            );
        }
        let components = document
            .components
            .as_ref()
            .expect("应包含脚本功能页面 DTO");
        for schema in [
            "SchemaPreviewRequest",
            "SchemaPreviewResponse",
            "script_pages.ScriptPageDto",
            "PublishScriptPagePayload",
            "UpdateScriptPagePayload",
            "ScriptPageStatusPayload",
            "ScriptPageOptionsResponse",
            "ScaffoldScriptPayload",
            "ScaffoldScriptResponse",
            "ScaffoldPermissions",
            "ScaffoldTable",
            "ScaffoldColumn",
            "ScriptFilesResponse",
            "ScriptFileContent",
            "SaveScriptFilesPayload",
            "SaveScriptFilesResponse",
        ] {
            assert!(
                components.schemas.contains_key(schema),
                "缺少脚本功能页面 DTO：{schema}"
            );
        }
        let files = &document.paths.paths["/api/v1/scripts/{id}/files"];
        assert!(files.get.is_some(), "脚本包文件读取接口应为 GET");
        assert!(files.put.is_some(), "脚本包文件保存接口应为 PUT");
    }

    #[test]
    fn documents_file_library_endpoints() {
        let document = ApiDoc::openapi();
        for path in [
            "/api/v1/files",
            "/api/v1/files/check",
            "/api/v1/files/folders",
            "/api/v1/files/folders/{id}",
            "/api/v1/files/{id}",
            "/api/v1/files/{id}/download",
        ] {
            assert!(
                document.paths.paths.contains_key(path),
                "缺少文件库接口：{path}"
            );
        }
        let file_item = &document.paths.paths["/api/v1/files/{id}"];
        assert!(file_item.delete.is_some(), "文件接口应支持删除");
        let folder_item = &document.paths.paths["/api/v1/files/folders/{id}"];
        assert!(folder_item.put.is_some(), "目录接口应支持重命名");
        assert!(folder_item.delete.is_some(), "目录接口应支持删除");
        assert!(document.components.is_some(), "应包含文件库 DTO");
    }
}
