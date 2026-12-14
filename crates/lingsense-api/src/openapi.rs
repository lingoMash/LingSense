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
        crate::ui::navigation,
        crate::ui::dict_items,
        crate::log::list_audit_logs,
        crate::log::list_login_logs,
        crate::online::list,
        crate::online::kick_session,
        crate::online::kick_user,
        crate::file::list,
        crate::file::list_folders,
        crate::file::get_file,
        crate::file::delete_file,
        crate::file::download,
        crate::file::check,
        crate::file::upload,
        crate::file::create_folder,
        crate::scripts::list,
        crate::scripts::invoke,
    ),
    components(schemas(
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
        crate::query::PageResponse<crate::file::FileDto>,
        crate::log::AuditLogDto,
        crate::log::LoginLogDto,
        crate::query::PageResponse<crate::log::AuditLogDto>,
        crate::query::PageResponse<crate::log::LoginLogDto>,
        crate::online::OnlineSessionDto,
        crate::query::PageResponse<crate::online::OnlineSessionDto>,
        crate::scripts::ScriptListResponse,
        crate::scripts::ScriptInfo,
        crate::scripts::InvokeScriptRequest,
        crate::scripts::InvokeScriptResponse,
        crate::scripts::ScriptLogInfo,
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
    fn documents_file_library_endpoints() {
        let document = ApiDoc::openapi();
        for path in [
            "/api/v1/files",
            "/api/v1/files/check",
            "/api/v1/files/folders",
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
        assert!(document.components.is_some(), "应包含文件库 DTO");
    }
}
