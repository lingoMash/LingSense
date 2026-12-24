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
        version = "0.2.0",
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
        crate::realtime::issue_ticket,
        crate::message::list_messages,
        crate::message::unread_count,
        crate::message::mark_read,
        crate::message::read_all,
        crate::inbox::send_message,
        crate::inbox::list_recipients,
        crate::notification::list_notifications,
        crate::notification::unread_count,
        crate::notification::mark_read,
        crate::notification::read_all,
        crate::todo::list_todos,
        crate::todo::open_count,
        crate::todo::complete_todo,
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
        crate::schedule::list_schedules,
        crate::schedule::get_schedule,
        crate::model::list_providers,
        crate::model::list_connections,
        crate::model::create_connection,
        crate::model::update_connection,
        crate::model::delete_connection,
        crate::model::update_connection_status,
        crate::model::probe_connection,
        crate::model::list_models,
        crate::model::create_model,
        crate::model::update_model,
        crate::model::delete_model,
        crate::model::update_model_status,
        crate::model::probe_model,
        crate::model::probe_all_models,
        crate::model_business::list_businesses,
        crate::model_business::create_business,
        crate::model_business::update_business,
        crate::model_business::delete_business,
        crate::model_business::update_business_status,
        crate::model_invoke::invoke_model,
        crate::knowledge::list_bases,
        crate::knowledge::create_base,
        crate::knowledge::update_base,
        crate::knowledge::delete_base,
        crate::knowledge::list_categories,
        crate::knowledge::create_category,
        crate::knowledge::update_category,
        crate::knowledge::delete_category,
        crate::knowledge::list_documents,
        crate::knowledge::upload_document,
        crate::knowledge::get_document,
        crate::knowledge::download_document,
        crate::knowledge::delete_document,
        crate::knowledge::batch_delete_documents,
        crate::knowledge::reparse_document,
        crate::knowledge::get_settings,
        crate::knowledge::list_model_options,
        crate::knowledge::list_dept_options,
        crate::knowledge::update_settings,
        crate::knowledge::search_knowledge,
        crate::knowledge::list_vocabulary,
        crate::knowledge::create_vocabulary,
        crate::knowledge::update_vocabulary,
        crate::knowledge::delete_vocabulary,
        crate::knowledge::tokenize_vocabulary,
        crate::schedule::create_schedule,
        crate::schedule::update_schedule,
        crate::schedule::delete_schedule,
        crate::schedule::update_schedule_status,
        crate::schedule::run_schedule,
        crate::schedule::list_schedule_runs,
        crate::schedule::get_schedule_run,
        crate::schedule::list_schedule_targets,
        crate::schedule::preview_schedule,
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
        crate::realtime::WsTicketResponse,
        crate::message::MessageDto,
        crate::message::UnreadCountResponse,
        crate::message::MarkReadResponse,
        crate::message::ReadAllResponse,
        crate::query::PageResponse<crate::message::MessageDto>,
        crate::inbox::SendInboxPayload,
        crate::inbox::RecipientsPayload,
        crate::inbox::SendInboxResponse,
        crate::inbox::RecipientOptionDto,
        crate::notification::NotificationDto,
        crate::notification::NotificationUnreadCountResponse,
        crate::notification::NotificationMarkReadResponse,
        crate::notification::NotificationReadAllResponse,
        crate::query::PageResponse<crate::notification::NotificationDto>,
        crate::todo::TodoDto,
        crate::todo::TodoOpenCountResponse,
        crate::todo::TodoCompleteResponse,
        crate::query::PageResponse<crate::todo::TodoDto>,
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
        crate::schedule::ScheduleDto,
        crate::schedule::SchedulePayload,
        crate::schedule::ScheduleStatusPayload,
        crate::schedule::SchedulePreviewPayload,
        crate::schedule::SchedulePreviewResponse,
        crate::schedule::ScheduleManualRunResponse,
        crate::schedule::ScheduleRunDto,
        crate::schedule::ScheduleScriptTarget,
        crate::schedule::ScheduleBuiltinTarget,
        crate::schedule::ScheduleTargetResponse,
        crate::query::PageResponse<crate::schedule::ScheduleDto>,
        crate::query::PageResponse<crate::schedule::ScheduleRunDto>,
        crate::model::ModelProviderOptionDto,
        crate::model::ModelConnectionProbeDto,
        crate::model::ModelConnectionDto,
        crate::model::ModelConnectionPayload,
        crate::model::ModelConnectionStatusPayload,
        crate::query::PageResponse<crate::model::ModelConnectionDto>,
        crate::model::ModelProbeDto,
        crate::model::ModelDto,
        crate::model::ModelCreatePayload,
        crate::model::ModelUpdatePayload,
        crate::model::ModelStatusPayload,
        crate::query::PageResponse<crate::model::ModelDto>,
        crate::model_business::ModelBusinessDto,
        crate::model_business::ModelBusinessPayload,
        crate::model_business::ModelBusinessStatusPayload,
        crate::query::PageResponse<crate::model_business::ModelBusinessDto>,
        crate::model_invoke::ModelInvokePayload,
        crate::model_invoke::ModelChatInvokeInput,
        crate::model_invoke::ModelChatInvokeImage,
        crate::model_invoke::ModelEmbeddingInvokeInput,
        crate::model_invoke::ModelFileInvokeInput,
        crate::model_invoke::ModelInvokeOutput,
        crate::model_invoke::ModelToolCallDto,
        crate::model_invoke::ModelUsageDto,
        crate::model_invoke::ModelInvokeResponse,
        crate::knowledge::KnowledgeBaseDto,
        crate::knowledge::KnowledgeBaseCreatePayload,
        crate::knowledge::KnowledgeBaseUpdatePayload,
        crate::query::PageResponse<crate::knowledge::KnowledgeBaseDto>,
        crate::knowledge::KnowledgeCategoryDto,
        crate::knowledge::KnowledgeCategoryCreatePayload,
        crate::knowledge::KnowledgeCategoryUpdatePayload,
        crate::knowledge::KnowledgeDocumentDto,
        crate::query::PageResponse<crate::knowledge::KnowledgeDocumentDto>,
        crate::knowledge::KnowledgeChunkDto,
        crate::knowledge::KnowledgeEntityDto,
        crate::knowledge::KnowledgeRelationDto,
        crate::knowledge::KnowledgeDocumentDetailDto,
        crate::knowledge::KnowledgeDocumentBatchDeletePayload,
        crate::knowledge::KnowledgeDocumentBatchDeleteResultDto,
        crate::knowledge::KnowledgeDocumentBatchDeleteDto,
        crate::knowledge::KnowledgeSettingsDto,
        crate::knowledge::KnowledgeSettingsPayload,
        crate::knowledge::KnowledgeModelOptionDto,
        crate::knowledge::KnowledgeModelOptionsDto,
        crate::knowledge::KnowledgeDepartmentOptionDto,
        crate::knowledge::KnowledgeSearchPayload,
        crate::knowledge::KnowledgeSearchHitDto,
        crate::knowledge::KnowledgeVocabularyEntryDto,
        crate::knowledge::KnowledgeVocabularyCreatePayload,
        crate::knowledge::KnowledgeVocabularyUpdatePayload,
        crate::knowledge::KnowledgeTokenizePayload,
        crate::knowledge::KnowledgeTokenizeResultDto,
        crate::query::PageResponse<crate::knowledge::KnowledgeVocabularyEntryDto>,
        crate::model_probe::ModelProbeSummary,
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
    fn documents_schedule_endpoints() {
        let document = ApiDoc::openapi();
        for path in [
            "/api/v1/system/schedules",
            "/api/v1/system/schedules/{id}",
            "/api/v1/system/schedules/{id}/status",
            "/api/v1/system/schedules/{id}/run",
            "/api/v1/system/schedules/{id}/runs",
            "/api/v1/system/schedules/{id}/runs/{runId}",
            "/api/v1/system/schedules/targets",
            "/api/v1/system/schedules/preview",
        ] {
            assert!(
                document.paths.paths.contains_key(path),
                "缺少定时任务接口：{path}"
            );
        }
        let components = document.components.as_ref().expect("应包含定时任务 DTO");
        for schema in [
            "ScheduleDto",
            "SchedulePayload",
            "ScheduleStatusPayload",
            "SchedulePreviewPayload",
            "SchedulePreviewResponse",
            "ScheduleManualRunResponse",
            "ScheduleRunDto",
            "ScheduleTargetResponse",
        ] {
            assert!(
                components.schemas.contains_key(schema),
                "缺少定时任务 DTO：{schema}"
            );
        }
    }

    #[test]
    fn documents_model_access_endpoints() {
        let document = ApiDoc::openapi();
        for path in [
            "/api/v1/model/providers",
            "/api/v1/model/connections",
            "/api/v1/model/connections/{id}",
            "/api/v1/model/connections/{id}/status",
            "/api/v1/model/connections/{id}/probe",
            "/api/v1/model/models",
            "/api/v1/model/models/{id}",
            "/api/v1/model/models/{id}/status",
            "/api/v1/model/models/{id}/probe",
            "/api/v1/model/probe",
            "/api/v1/model/businesses",
            "/api/v1/model/businesses/{id}",
            "/api/v1/model/businesses/{id}/status",
            "/api/v1/model/invoke",
        ] {
            assert!(
                document.paths.paths.contains_key(path),
                "缺少模型管理接口：{path}"
            );
        }
        let businesses = &document.paths.paths["/api/v1/model/businesses"];
        assert!(businesses.get.is_some(), "业务编码列表接口应为 GET");
        assert!(businesses.post.is_some(), "业务编码创建接口应为 POST");
        let business_item = &document.paths.paths["/api/v1/model/businesses/{id}"];
        assert!(business_item.put.is_some(), "业务编码更新接口应为 PUT");
        assert!(
            business_item.delete.is_some(),
            "业务编码删除接口应为 DELETE"
        );
        let business_status = &document.paths.paths["/api/v1/model/businesses/{id}/status"];
        assert!(business_status.put.is_some(), "业务编码启停接口应为 PUT");
        let invoke = &document.paths.paths["/api/v1/model/invoke"];
        assert!(invoke.post.is_some(), "模型统一调用接口应为 POST");
        let connections = &document.paths.paths["/api/v1/model/connections"];
        assert!(connections.get.is_some(), "连接列表接口应为 GET");
        assert!(connections.post.is_some(), "连接创建接口应为 POST");
        let connection_item = &document.paths.paths["/api/v1/model/connections/{id}"];
        assert!(connection_item.put.is_some(), "连接更新接口应为 PUT");
        assert!(connection_item.delete.is_some(), "连接删除接口应为 DELETE");
        let status = &document.paths.paths["/api/v1/model/connections/{id}/status"];
        assert!(status.put.is_some(), "连接启停接口应为 PUT");
        let probe = &document.paths.paths["/api/v1/model/connections/{id}/probe"];
        assert!(probe.post.is_some(), "连接探活接口应为 POST");
        let models = &document.paths.paths["/api/v1/model/models"];
        assert!(models.get.is_some(), "模型列表接口应为 GET");
        assert!(models.post.is_some(), "模型创建接口应为 POST");
        let model_item = &document.paths.paths["/api/v1/model/models/{id}"];
        assert!(model_item.put.is_some(), "模型更新接口应为 PUT");
        assert!(model_item.delete.is_some(), "模型删除接口应为 DELETE");
        let model_status = &document.paths.paths["/api/v1/model/models/{id}/status"];
        assert!(model_status.put.is_some(), "模型启停接口应为 PUT");
        let model_probe = &document.paths.paths["/api/v1/model/models/{id}/probe"];
        assert!(model_probe.post.is_some(), "模型探活接口应为 POST");
        let batch_probe = &document.paths.paths["/api/v1/model/probe"];
        assert!(batch_probe.post.is_some(), "批量巡检接口应为 POST");
        let components = document.components.as_ref().expect("应包含模型管理 DTO");
        for schema in [
            "ModelProviderOptionDto",
            "ModelConnectionProbeDto",
            "ModelConnectionDto",
            "ModelConnectionPayload",
            "ModelConnectionStatusPayload",
            "ModelProbeDto",
            "ModelDto",
            "ModelCreatePayload",
            "ModelUpdatePayload",
            "ModelStatusPayload",
            "ModelProbeSummary",
            "ModelBusinessDto",
            "ModelBusinessPayload",
            "ModelBusinessStatusPayload",
            "ModelInvokePayload",
            "ModelChatInvokeInput",
            "ModelChatInvokeImage",
            "ModelEmbeddingInvokeInput",
            "ModelFileInvokeInput",
            "ModelInvokeOutput",
            "ModelToolCallDto",
            "ModelUsageDto",
            "ModelInvokeResponse",
        ] {
            assert!(
                components.schemas.contains_key(schema),
                "缺少模型管理 DTO：{schema}"
            );
        }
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
    fn documents_personal_message_endpoints() {
        let document = ApiDoc::openapi();
        for path in [
            "/api/v1/messages",
            "/api/v1/messages/unread-count",
            "/api/v1/messages/{id}/read",
            "/api/v1/messages/read-all",
        ] {
            assert!(
                document.paths.paths.contains_key(path),
                "缺少个人消息接口：{path}"
            );
        }
        assert!(
            document.paths.paths["/api/v1/messages"].get.is_some(),
            "个人消息列表接口应为 GET"
        );
        assert!(
            document.paths.paths["/api/v1/messages/unread-count"]
                .get
                .is_some(),
            "未读数接口应为 GET"
        );
        assert!(
            document.paths.paths["/api/v1/messages/{id}/read"]
                .post
                .is_some(),
            "单条已读接口应为 POST"
        );
        assert!(
            document.paths.paths["/api/v1/messages/read-all"]
                .post
                .is_some(),
            "全部已读接口应为 POST"
        );
        let components = document.components.as_ref().expect("应包含个人消息 DTO");
        for schema in [
            "MessageDto",
            "UnreadCountResponse",
            "MarkReadResponse",
            "ReadAllResponse",
            "PageResponse_MessageDto",
        ] {
            assert!(
                components.schemas.contains_key(schema),
                "缺少个人消息 DTO：{schema}"
            );
        }
    }

    #[test]
    fn documents_unified_send_and_notification_endpoints() {
        let document = ApiDoc::openapi();
        for path in [
            "/api/v1/messages/send",
            "/api/v1/messages/recipients",
            "/api/v1/notifications",
            "/api/v1/notifications/unread-count",
            "/api/v1/notifications/{id}/read",
            "/api/v1/notifications/read-all",
        ] {
            assert!(
                document.paths.paths.contains_key(path),
                "缺少统一发送或通知接口：{path}"
            );
        }
        assert!(
            document.paths.paths["/api/v1/messages/send"].post.is_some(),
            "统一发送接口应为 POST"
        );
        assert!(
            document.paths.paths["/api/v1/messages/recipients"]
                .get
                .is_some(),
            "成员选择接口应为 GET"
        );
        assert!(
            document.paths.paths["/api/v1/notifications"].get.is_some(),
            "通知列表接口应为 GET"
        );
        assert!(
            document.paths.paths["/api/v1/notifications/{id}/read"]
                .post
                .is_some(),
            "通知单条已读接口应为 POST"
        );
        assert!(
            document.paths.paths["/api/v1/notifications/read-all"]
                .post
                .is_some(),
            "通知全部已读接口应为 POST"
        );
        let components = document
            .components
            .as_ref()
            .expect("应包含统一发送与通知 DTO");
        for schema in [
            "SendInboxPayload",
            "RecipientsPayload",
            "SendInboxResponse",
            "RecipientOptionDto",
            "NotificationDto",
            "NotificationUnreadCountResponse",
            "NotificationMarkReadResponse",
            "NotificationReadAllResponse",
            "PageResponse_NotificationDto",
        ] {
            assert!(
                components.schemas.contains_key(schema),
                "缺少统一发送或通知 DTO：{schema}"
            );
        }
    }

    #[test]
    fn documents_todo_endpoints() {
        let document = ApiDoc::openapi();
        for path in [
            "/api/v1/todos",
            "/api/v1/todos/open-count",
            "/api/v1/todos/{id}/complete",
        ] {
            assert!(
                document.paths.paths.contains_key(path),
                "缺少待办接口：{path}"
            );
        }
        assert!(
            document.paths.paths["/api/v1/todos"].get.is_some(),
            "待办列表接口应为 GET"
        );
        assert!(
            document.paths.paths["/api/v1/todos/open-count"]
                .get
                .is_some(),
            "未完成待办数接口应为 GET"
        );
        assert!(
            document.paths.paths["/api/v1/todos/{id}/complete"]
                .post
                .is_some(),
            "待办完成接口应为 POST"
        );
        let components = document.components.as_ref().expect("应包含待办 DTO");
        for schema in [
            "TodoDto",
            "TodoOpenCountResponse",
            "TodoCompleteResponse",
            "PageResponse_TodoDto",
        ] {
            assert!(
                components.schemas.contains_key(schema),
                "缺少待办 DTO：{schema}"
            );
        }
    }

    #[test]
    fn documents_realtime_ticket_endpoint() {
        let document = ApiDoc::openapi();
        assert!(
            document.paths.paths.contains_key("/api/v1/ws/tickets"),
            "缺少实时通道换票接口"
        );
        let components = document.components.as_ref().expect("应包含实时通道 DTO");
        assert!(
            components.schemas.contains_key("WsTicketResponse"),
            "缺少换票响应 DTO"
        );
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

    #[test]
    fn documents_knowledge_endpoints() {
        let document = ApiDoc::openapi();
        for path in [
            "/api/v1/knowledge/bases",
            "/api/v1/knowledge/bases/{id}",
            "/api/v1/knowledge/bases/{id}/categories",
            "/api/v1/knowledge/categories/{id}",
            "/api/v1/knowledge/bases/{id}/documents",
            "/api/v1/knowledge/documents",
            "/api/v1/knowledge/documents/batch-delete",
            "/api/v1/knowledge/documents/{id}",
            "/api/v1/knowledge/documents/{id}/download",
            "/api/v1/knowledge/documents/{id}/reparse",
            "/api/v1/knowledge/settings",
            "/api/v1/knowledge/model-options",
            "/api/v1/knowledge/dept-options",
            "/api/v1/knowledge/search",
            "/api/v1/knowledge/vocabulary",
            "/api/v1/knowledge/vocabulary/{id}",
            "/api/v1/knowledge/vocabulary/tokenize",
        ] {
            assert!(
                document.paths.paths.contains_key(path),
                "缺少知识库接口：{path}"
            );
        }
        let components = document.components.as_ref().expect("应包含知识库 DTO");
        for schema in [
            "KnowledgeBaseDto",
            "KnowledgeCategoryDto",
            "KnowledgeDocumentDto",
            "KnowledgeDocumentDetailDto",
            "KnowledgeDocumentBatchDeletePayload",
            "KnowledgeDocumentBatchDeleteResultDto",
            "KnowledgeDocumentBatchDeleteDto",
            "KnowledgeSettingsDto",
            "KnowledgeModelOptionsDto",
            "KnowledgeSearchHitDto",
            "KnowledgeVocabularyEntryDto",
            "KnowledgeTokenizePayload",
            "KnowledgeTokenizeResultDto",
        ] {
            assert!(
                components.schemas.contains_key(schema),
                "缺少知识库 DTO：{schema}"
            );
        }
        let batch_delete = &document.paths.paths["/api/v1/knowledge/documents/batch-delete"];
        assert!(batch_delete.post.is_some(), "批量删除接口应为 POST");
        let download = &document.paths.paths["/api/v1/knowledge/documents/{id}/download"];
        assert!(download.get.is_some(), "文档下载接口应为 GET");
    }
}
