//! 文件库 API：目录、文件上传 / 预检 / 下载与元数据。
//!
//! 上传为单文件接口，批量由前端组件逐文件并发调用；
//! 内容按 SHA-256 内容寻址并跨记录共享对象；每次上传在目标目录新建文件记录。

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::multipart::{Field, Multipart, MultipartError, MultipartRejection};
use axum::extract::{Extension, Path, State};
use axum::http::HeaderValue;
use axum::http::StatusCode;
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use axum::response::Response;
use axum::routing::{get, post, put};
use lingsense_auth::{Principal, ToolCode};
use lingsense_core::error::ErrorCode;
use lingsense_core::i18n::Locale;
use lingsense_core::id::SnowflakeId;
use lingsense_core::time::to_millis;
use lingsense_store::{
    StoreError, SysAuditEntry, SysFile, SysFileFolder, SysFileInput, SysFileRepository,
    WorkspaceScope, WriteResult, file_object_key, pending_object_key,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;

use crate::AppState;
use crate::auth::{Authenticated, require_permission};
use crate::error::{ApiError, ApiJson};
use crate::locale::RequestLocale;
use crate::query::{ApiQuery, ListQuery, PageResponse};
use crate::request_id::RequestId;

/// 文件库路由。
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/files", get(list).post(upload))
        .route("/api/v1/files/check", post(check))
        .route(
            "/api/v1/files/folders",
            get(list_folders).post(create_folder),
        )
        .route(
            "/api/v1/files/folders/{id}",
            put(rename_folder).delete(delete_folder),
        )
        .route("/api/v1/files/{id}", get(get_file).delete(delete_file))
        .route("/api/v1/files/{id}/download", get(download))
}

/// 文件元数据 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FileDto {
    /// 文件 ID；业务字段保存该值。
    pub id: SnowflakeId,
    /// 所属目录；`null` 表示根目录。
    pub folder_id: Option<SnowflakeId>,
    /// 首次上传的原始文件名。
    pub original_name: String,
    /// 字节数。
    pub size_bytes: i64,
    /// 首次上传声明的 MIME 类型。
    pub content_type: Option<String>,
    /// 内容 SHA-256（小写十六进制）。
    pub hash: String,
    /// 上传者昵称。
    pub uploader_name: Option<String>,
    /// 创建时间（毫秒）。
    pub created_at: i64,
}

impl From<SysFile> for FileDto {
    fn from(file: SysFile) -> Self {
        Self {
            id: file.id,
            folder_id: file.folder_id,
            original_name: file.original_name,
            size_bytes: file.size_bytes,
            content_type: file.content_type,
            hash: file.hash,
            uploader_name: file.uploader_name,
            created_at: to_millis(file.created_at),
        }
    }
}

/// 目录 DTO。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FolderDto {
    /// 目录 ID。
    pub id: SnowflakeId,
    /// 上级目录；`null` 表示根目录。
    pub parent_id: Option<SnowflakeId>,
    /// 目录名称。
    pub name: String,
    /// 创建时间（毫秒）。
    pub created_at: i64,
}

impl From<SysFileFolder> for FolderDto {
    fn from(folder: SysFileFolder) -> Self {
        Self {
            id: folder.id,
            parent_id: folder.parent_id,
            name: folder.name,
            created_at: to_millis(folder.created_at),
        }
    }
}

/// 上传结果；`deduplicated` 表示复用了工作区已有同内容对象。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UploadResponse {
    /// 文件元数据。
    pub file: FileDto,
    /// 是否复用了同内容的对象内容（文件记录始终新建于目标目录）。
    pub deduplicated: bool,
}

/// 上传前 hash 预检请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CheckPayload {
    /// 客户端计算的 SHA-256（十六进制）。
    pub hash: String,
}

/// 上传前 hash 预检结果。
#[derive(Debug, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CheckResponse {
    /// 当前工作区是否已存在该内容。
    pub exists: bool,
    /// 命中时的文件元数据。
    pub file: Option<FileDto>,
}

/// 新建目录请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateFolderPayload {
    /// 目录名称。
    pub name: String,
    /// 上级目录；缺省为根目录。
    #[serde(default)]
    pub parent_id: Option<SnowflakeId>,
}

/// 重命名目录请求。
#[derive(Debug, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RenameFolderPayload {
    /// 新目录名称。
    pub name: String,
}

/// 分页读取指定目录下的文件；`folderId` 缺省表示根目录。
#[utoipa::path(
    get,
    path = "/api/v1/files",
    tag = "files",
    params(
        ("folderId" = Option<String>, Query, description = "目录 ID；缺省为根目录"),
        ("keyword" = Option<String>, Query, description = "文件名关键字"),
        ("page" = Option<i64>, Query, description = "页码"),
        ("pageSize" = Option<i64>, Query, description = "每页数量")
    ),
    responses((status = 200, description = "文件分页", body = PageResponse<FileDto>))
)]
pub async fn list(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<Json<PageResponse<FileDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_FILE_READ)?;
    let folder_id = query.snowflake_filter(&request_id, locale, "folderId")?;
    let keyword = query.filter("keyword");
    let page = query.page_params();
    let repo = SysFileRepository::new(&state.database, &scope(&principal));
    let (files, total) = repo
        .list_files(folder_id, keyword, page)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(PageResponse::new(
        files.into_iter().map(FileDto::from).collect(),
        total,
        page,
    )))
}

/// 读取当前工作区的全部目录。
#[utoipa::path(
    get,
    path = "/api/v1/files/folders",
    tag = "files",
    responses((status = 200, description = "目录列表", body = Vec<FolderDto>))
)]
pub async fn list_folders(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
) -> Result<Json<Vec<FolderDto>>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_FILE_READ)?;
    let repo = SysFileRepository::new(&state.database, &scope(&principal));
    let folders = repo
        .list_folders()
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(folders.into_iter().map(FolderDto::from).collect()))
}

/// 读取单个文件元数据。
#[utoipa::path(
    get,
    path = "/api/v1/files/{id}",
    tag = "files",
    params(("id" = String, Path, description = "文件 ID")),
    responses((status = 200, description = "文件元数据", body = FileDto))
)]
pub async fn get_file(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<FileDto>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_FILE_READ)?;
    let repo = SysFileRepository::new(&state.database, &scope(&principal));
    let file = repo
        .find_file(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    Ok(Json(FileDto::from(file)))
}

/// 删除文件：仅当无其它记录引用同内容时清理对象存储内容。
#[utoipa::path(
    delete,
    path = "/api/v1/files/{id}",
    tag = "files",
    params(("id" = String, Path, description = "文件 ID")),
    responses((status = 200, description = "删除成功"))
)]
pub async fn delete_file(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<Value>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_FILE_DELETE)?;
    let repo = SysFileRepository::new(&state.database, &scope(&principal));
    let file = repo
        .find_file(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    if let Some(folder_id) = file.folder_id {
        let folder_path = repo
            .folder_path(folder_id)
            .await
            .map_err(|error| map_store(&request_id, locale, error))?
            .ok_or_else(|| not_found(&request_id, locale))?;
        ensure_publish_permission(
            &request_id,
            locale,
            &principal,
            state.script_publish_folder.as_deref(),
            &folder_path,
        )?;
    }
    let audit = audit(
        &principal,
        "system.file.delete",
        format!("file:{id}"),
        json!({}),
    );
    let result = repo
        .delete_file(id, &audit, async |object_key| {
            state.blob.delete(object_key).await
        })
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(_) => Ok(Json(json!({ "ok": true }))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 下载文件内容；文件名按 RFC 5987 编码，避免中文丢失。
#[utoipa::path(
    get,
    path = "/api/v1/files/{id}/download",
    tag = "files",
    params(("id" = String, Path, description = "文件 ID")),
    responses((status = 200, description = "文件二进制内容"))
)]
pub async fn download(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Response, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_FILE_READ)?;
    let repo = SysFileRepository::new(&state.database, &scope(&principal));
    let file = repo
        .find_file(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    let blob = match state.blob.download(&file.object_key).await {
        Ok(blob) => blob,
        Err(StoreError::BlobNotFound(detail)) => {
            tracing::error!(file_id = %file.id, object_key = %file.object_key, error = %detail, "file object is missing");
            return Err(not_found(&request_id, locale));
        }
        Err(error) => return Err(map_store(&request_id, locale, error)),
    };
    Ok(download_response(
        blob,
        file.content_type.as_deref(),
        &file.original_name,
    ))
}

/// 由对象流构造带下载头的二进制响应（Content-Type / Content-Length / RFC 5987 文件名）。
pub(crate) fn download_response(
    blob: lingsense_store::BlobDownload,
    content_type: Option<&str>,
    original_name: &str,
) -> Response {
    let mut response = Response::new(Body::from_stream(blob.stream));
    let headers = response.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_str(content_type.unwrap_or("application/octet-stream"))
            .unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream")),
    );
    headers.insert(
        CONTENT_LENGTH,
        HeaderValue::from_str(&blob.size.to_string())
            .unwrap_or_else(|_| HeaderValue::from_static("0")),
    );
    headers.insert(
        CONTENT_DISPOSITION,
        HeaderValue::from_str(&content_disposition(original_name))
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    response
}

/// 上传前预检：按 SHA-256 判断当前工作区是否已有同内容文件。
#[utoipa::path(
    post,
    path = "/api/v1/files/check",
    tag = "files",
    request_body = CheckPayload,
    responses((status = 200, description = "预检结果", body = CheckResponse))
)]
pub async fn check(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<CheckPayload>,
) -> Result<Json<CheckResponse>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_FILE_UPLOAD)?;
    let hash =
        normalize_hash(&payload.hash).ok_or_else(|| invalid_field(&request_id, locale, "hash"))?;
    let repo = SysFileRepository::new(&state.database, &scope(&principal));
    let file = repo
        .find_file_by_hash(&hash)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(CheckResponse {
        exists: file.is_some(),
        file: file.map(FileDto::from),
    }))
}

/// 上传单个文件；`folderId` 通过查询参数指定，缺省为根目录。
#[utoipa::path(
    post,
    path = "/api/v1/files",
    tag = "files",
    params(("folderId" = Option<String>, Query, description = "目标目录 ID；缺省为根目录")),
    request_body(content = String, content_type = "multipart/form-data", description = "字段 file 为文件内容"),
    responses((status = 200, description = "上传结果", body = UploadResponse))
)]
pub async fn upload(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiQuery(query): ApiQuery<ListQuery>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<Json<UploadResponse>, ApiError> {
    require_permission(&request_id, locale, &principal, ToolCode::SYS_FILE_UPLOAD)?;
    let folder_id = query.snowflake_filter(&request_id, locale, "folderId")?;
    let workspace = scope(&principal);
    let repo = SysFileRepository::new(&state.database, &workspace);
    if let Some(folder_id) = folder_id {
        let folder_path = repo
            .folder_path(folder_id)
            .await
            .map_err(|error| map_store(&request_id, locale, error))?
            .ok_or_else(|| not_found(&request_id, locale))?;
        ensure_publish_permission(
            &request_id,
            locale,
            &principal,
            state.script_publish_folder.as_deref(),
            &folder_path,
        )?;
    }
    let mut multipart =
        multipart.map_err(|_| invalid_reason(&request_id, locale, "invalid_multipart"))?;
    let mut incoming: Option<IncomingFile> = None;
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|error| multipart_error(&request_id, locale, error))?
    {
        let field_name = field.name().map(str::to_owned);
        if field_name.as_deref() != Some("file") {
            drain_field(&mut field)
                .await
                .map_err(|error| multipart_error(&request_id, locale, error))?;
            continue;
        }
        if incoming.is_some() {
            return Err(invalid_reason(&request_id, locale, "multiple_files"));
        }
        let original_name = field
            .file_name()
            .and_then(sanitize_file_name)
            .ok_or_else(|| invalid_field(&request_id, locale, "file"))?;
        let content_type = sanitize_content_type(field.content_type());
        let pending_key = pending_object_key(
            workspace.workspace_id(),
            state.database.id_generator().next_id(),
        );
        let mut writer = state
            .blob
            .writer(&pending_key)
            .await
            .map_err(|error| map_store(&request_id, locale, error))?;
        let (size, hash) = match read_file(
            &mut field,
            &mut writer,
            state.max_upload_bytes,
            &request_id,
            locale,
        )
        .await
        {
            Ok(value) => value,
            Err(error) => {
                writer.abort().await;
                let _ = state.blob.delete(&pending_key).await;
                return Err(error);
            }
        };
        if let Err(error) = writer.finish().await {
            let _ = state.blob.delete(&pending_key).await;
            return Err(map_store(&request_id, locale, error));
        }
        incoming = Some(IncomingFile {
            original_name,
            content_type,
            size,
            hash,
            pending_key,
        });
    }
    let Some(incoming) = incoming else {
        return Err(invalid_field(&request_id, locale, "file"));
    };
    let IncomingFile {
        original_name,
        content_type,
        size,
        hash,
        pending_key,
    } = incoming;
    let object_key = file_object_key(workspace.workspace_id(), &hash);
    let size_bytes = match i64::try_from(size) {
        Ok(value) => value,
        Err(_) => {
            let _ = state.blob.delete(&pending_key).await;
            return Err(ApiError::new(
                &request_id,
                ErrorCode::PayloadTooLarge,
                locale,
            ));
        }
    };
    let entry = audit(
        &principal,
        "system.file.upload",
        format!("file:{hash}"),
        json!({
            "name": original_name.clone(),
            "sizeBytes": size_bytes,
            "hash": hash.clone(),
            "folderId": folder_id,
        }),
    );
    let write = repo
        .create_file(
            SysFileInput {
                folder_id,
                hash,
                size_bytes,
                content_type,
                original_name,
                object_key: object_key.clone(),
            },
            &entry,
            async |content_reused| {
                if content_reused && state.blob.exists(&object_key).await? {
                    return Ok(());
                }
                state.blob.copy(&pending_key, &object_key).await
            },
        )
        .await;
    let _ = state.blob.delete(&pending_key).await;
    let write = write.map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(UploadResponse {
        file: FileDto::from(write.file),
        deduplicated: write.content_reused,
    }))
}

/// Agent 工具上传：与 multipart 上传共用目录保护、内容去重、大小限制与审计规则，内容以字节传入。
#[allow(clippy::too_many_arguments)]
pub(crate) async fn upload_bytes(
    state: &AppState,
    principal: &Principal,
    request_id: &RequestId,
    locale: Locale,
    folder_id: Option<SnowflakeId>,
    original_name: &str,
    content_type: Option<&str>,
    bytes: &[u8],
) -> Result<UploadResponse, ApiError> {
    require_permission(request_id, locale, principal, ToolCode::SYS_FILE_UPLOAD)?;
    let workspace = scope(principal);
    let repo = SysFileRepository::new(&state.database, &workspace);
    if let Some(folder_id) = folder_id {
        let folder_path = repo
            .folder_path(folder_id)
            .await
            .map_err(|error| map_store(request_id, locale, error))?
            .ok_or_else(|| not_found(request_id, locale))?;
        ensure_publish_permission(
            request_id,
            locale,
            principal,
            state.script_publish_folder.as_deref(),
            &folder_path,
        )?;
    }
    let original_name = sanitize_file_name(original_name)
        .ok_or_else(|| invalid_field(request_id, locale, "fileName"))?;
    let content_type = sanitize_content_type(content_type);
    let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if size > state.max_upload_bytes {
        return Err(
            ApiError::new(request_id, ErrorCode::PayloadTooLarge, locale)
                .with_details(json!({ "maxBytes": state.max_upload_bytes })),
        );
    }
    let size_bytes = i64::try_from(size).map_err(|_| {
        ApiError::new(request_id, ErrorCode::PayloadTooLarge, locale)
            .with_details(json!({ "maxBytes": state.max_upload_bytes }))
    })?;
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let hash = hex_lower(hasher.finalize().as_slice());
    let pending_key = pending_object_key(
        workspace.workspace_id(),
        state.database.id_generator().next_id(),
    );
    let mut writer = state
        .blob
        .writer(&pending_key)
        .await
        .map_err(|error| map_store(request_id, locale, error))?;
    if let Err(error) = writer.write(bytes).await {
        writer.abort().await;
        let _ = state.blob.delete(&pending_key).await;
        return Err(map_store(request_id, locale, error));
    }
    if let Err(error) = writer.finish().await {
        let _ = state.blob.delete(&pending_key).await;
        return Err(map_store(request_id, locale, error));
    }
    let object_key = file_object_key(workspace.workspace_id(), &hash);
    let entry = audit(
        principal,
        "system.file.upload",
        format!("file:{hash}"),
        json!({
            "name": original_name.clone(),
            "sizeBytes": size_bytes,
            "hash": hash.clone(),
            "folderId": folder_id,
        }),
    );
    let write = repo
        .create_file(
            SysFileInput {
                folder_id,
                hash,
                size_bytes,
                content_type,
                original_name,
                object_key: object_key.clone(),
            },
            &entry,
            async |content_reused| {
                if content_reused && state.blob.exists(&object_key).await? {
                    return Ok(());
                }
                state.blob.copy(&pending_key, &object_key).await
            },
        )
        .await;
    let _ = state.blob.delete(&pending_key).await;
    let write = write.map_err(|error| map_store(request_id, locale, error))?;
    Ok(UploadResponse {
        file: FileDto::from(write.file),
        deduplicated: write.content_reused,
    })
}

/// Agent 工具读取文件：复用元数据读取与对象存储下载，返回文件元数据与原始字节。
pub(crate) async fn read_bytes(
    state: &AppState,
    principal: &Principal,
    request_id: &RequestId,
    locale: Locale,
    id: SnowflakeId,
    max_bytes: u64,
) -> Result<(FileDto, Vec<u8>), ApiError> {
    require_permission(request_id, locale, principal, ToolCode::SYS_FILE_READ)?;
    let repo = SysFileRepository::new(&state.database, &scope(principal));
    let file = repo
        .find_file(id)
        .await
        .map_err(|error| map_store(request_id, locale, error))?
        .ok_or_else(|| not_found(request_id, locale))?;
    if u64::try_from(file.size_bytes).unwrap_or(u64::MAX) > max_bytes {
        return Err(
            ApiError::new(request_id, ErrorCode::PayloadTooLarge, locale)
                .with_details(json!({ "maxBytes": max_bytes })),
        );
    }
    let bytes = match state.blob.download_bytes(&file.object_key, max_bytes).await {
        Ok(bytes) => bytes,
        Err(StoreError::BlobNotFound(detail)) => {
            tracing::error!(file_id = %file.id, object_key = %file.object_key, error = %detail, "file object is missing");
            return Err(not_found(request_id, locale));
        }
        Err(error) => return Err(map_store(request_id, locale, error)),
    };
    Ok((FileDto::from(file), bytes))
}

/// 新建目录；仅根目录与已有目录下可建，同级名称不区分大小写唯一。
#[utoipa::path(
    post,
    path = "/api/v1/files/folders",
    tag = "files",
    request_body = CreateFolderPayload,
    responses((status = 200, description = "目录已创建", body = FolderDto))
)]
pub async fn create_folder(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    ApiJson(payload): ApiJson<CreateFolderPayload>,
) -> Result<Json<FolderDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_FILE_FOLDER_CREATE,
    )?;
    let name = validate_folder_name(&payload.name)
        .ok_or_else(|| invalid_field(&request_id, locale, "name"))?;
    let repo = SysFileRepository::new(&state.database, &scope(&principal));
    let mut folder_path = match payload.parent_id {
        Some(parent_id) => repo
            .folder_path(parent_id)
            .await
            .map_err(|error| map_store(&request_id, locale, error))?
            .ok_or_else(|| not_found(&request_id, locale))?,
        None => Vec::new(),
    };
    folder_path.push(name.clone());
    ensure_publish_permission(
        &request_id,
        locale,
        &principal,
        state.script_publish_folder.as_deref(),
        &folder_path,
    )?;
    let entry = audit(
        &principal,
        "system.file.folder.create",
        format!("folder:{name}"),
        json!({ "name": name, "parentId": payload.parent_id }),
    );
    let folder = repo
        .create_folder(&name, payload.parent_id, &entry)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    Ok(Json(FolderDto::from(folder)))
}

/// 重命名目录；同级名称不区分大小写唯一。
#[utoipa::path(
    put,
    path = "/api/v1/files/folders/{id}",
    tag = "files",
    params(("id" = String, Path, description = "目录 ID")),
    request_body = RenameFolderPayload,
    responses(
        (status = 200, description = "目录已重命名", body = FolderDto),
        (status = 404, description = "目录不存在"),
        (status = 409, description = "同级目录重名")
    )
)]
pub async fn rename_folder(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
    ApiJson(payload): ApiJson<RenameFolderPayload>,
) -> Result<Json<FolderDto>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_FILE_FOLDER_UPDATE,
    )?;
    let name = validate_folder_name(&payload.name)
        .ok_or_else(|| invalid_field(&request_id, locale, "name"))?;
    let repo = SysFileRepository::new(&state.database, &scope(&principal));
    let current_path = repo
        .folder_path(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    let mut renamed_path = current_path.clone();
    renamed_path.pop();
    renamed_path.push(name.clone());
    let reserved = state.script_publish_folder.as_deref();
    ensure_publish_permission(&request_id, locale, &principal, reserved, &current_path)?;
    ensure_publish_permission(&request_id, locale, &principal, reserved, &renamed_path)?;
    let entry = audit(
        &principal,
        "system.file.folder.update",
        format!("folder:{id}"),
        json!({ "name": name }),
    );
    let result = repo
        .rename_folder(id, &name, &entry)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(folder) => Ok(Json(FolderDto::from(folder))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 删除空目录；存在子目录或文件时返回 409。
#[utoipa::path(
    delete,
    path = "/api/v1/files/folders/{id}",
    tag = "files",
    params(("id" = String, Path, description = "目录 ID")),
    responses(
        (status = 200, description = "目录已删除"),
        (status = 404, description = "目录不存在"),
        (status = 409, description = "目录非空")
    )
)]
pub async fn delete_folder(
    State(state): State<AppState>,
    Authenticated(principal): Authenticated,
    Extension(request_id): Extension<RequestId>,
    RequestLocale(locale): RequestLocale,
    Path(id): Path<SnowflakeId>,
) -> Result<Json<Value>, ApiError> {
    require_permission(
        &request_id,
        locale,
        &principal,
        ToolCode::SYS_FILE_FOLDER_DELETE,
    )?;
    let repo = SysFileRepository::new(&state.database, &scope(&principal));
    let folder_path = repo
        .folder_path(id)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?
        .ok_or_else(|| not_found(&request_id, locale))?;
    ensure_publish_permission(
        &request_id,
        locale,
        &principal,
        state.script_publish_folder.as_deref(),
        &folder_path,
    )?;
    let entry = audit(
        &principal,
        "system.file.folder.delete",
        format!("folder:{id}"),
        json!({}),
    );
    let result = repo
        .delete_folder(id, &entry)
        .await
        .map_err(|error| map_store(&request_id, locale, error))?;
    match result {
        WriteResult::Ok(_) => Ok(Json(json!({ "ok": true }))),
        WriteResult::NotFound => Err(not_found(&request_id, locale)),
        WriteResult::Conflict => Err(conflict(&request_id, locale)),
    }
}

/// 上传过程中已接收的文件；对象先落在临时键，落定后复制到内容键。
struct IncomingFile {
    original_name: String,
    content_type: Option<String>,
    size: u64,
    hash: String,
    pending_key: String,
}

/// 流式读取 multipart 文件字段：同步计算 SHA-256 并写入对象存储。
async fn read_file(
    field: &mut Field<'_>,
    writer: &mut lingsense_store::BlobWriter,
    max_bytes: u64,
    request_id: &RequestId,
    locale: Locale,
) -> Result<(u64, String), ApiError> {
    let mut hasher = Sha256::new();
    let mut size: u64 = 0;
    loop {
        let chunk = field
            .chunk()
            .await
            .map_err(|error| multipart_error(request_id, locale, error))?;
        let Some(chunk) = chunk else {
            break;
        };
        size = size.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
        if size > max_bytes {
            return Err(
                ApiError::new(request_id, ErrorCode::PayloadTooLarge, locale)
                    .with_details(json!({ "maxBytes": max_bytes })),
            );
        }
        hasher.update(&chunk);
        writer
            .write(&chunk)
            .await
            .map_err(|error| map_store(request_id, locale, error))?;
    }
    Ok((size, hex_lower(hasher.finalize().as_slice())))
}

/// 丢弃不认识的 multipart 字段，保证后续字段可继续读取。
async fn drain_field(field: &mut Field<'_>) -> Result<(), MultipartError> {
    while field.chunk().await?.is_some() {}
    Ok(())
}

/// multipart 解析错误映射：超限返回 413，其余按参数错误处理。
fn multipart_error(request_id: &RequestId, locale: Locale, error: MultipartError) -> ApiError {
    if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
        ApiError::new(request_id, ErrorCode::PayloadTooLarge, locale)
            .with_details(json!({ "reason": "payload_too_large" }))
    } else {
        tracing::debug!(detail = %error.body_text(), "multipart request rejected");
        invalid_reason(request_id, locale, "invalid_multipart")
    }
}

/// 校验并归一化 SHA-256：去空白、转小写，必须是 64 位十六进制。
fn normalize_hash(raw: &str) -> Option<String> {
    let hash = raw.trim().to_ascii_lowercase();
    if hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Some(hash)
    } else {
        None
    }
}

/// 从客户端文件名中取 basename，拒绝空名、控制字符与超长名称。
fn sanitize_file_name(raw: &str) -> Option<String> {
    let name = raw.rsplit(['/', '\\']).next().unwrap_or(raw).trim();
    let length = name.chars().count();
    if length == 0 || length > 255 || name.chars().any(char::is_control) {
        return None;
    }
    Some(name.to_owned())
}

/// 校验目录名称：去首尾空白，1–120 字符，禁止路径分隔符与控制字符。
fn validate_folder_name(raw: &str) -> Option<String> {
    let name = raw.trim();
    let length = name.chars().count();
    if length == 0
        || length > 120
        || name.chars().any(char::is_control)
        || name.contains(['/', '\\'])
    {
        return None;
    }
    Some(name.to_owned())
}

/// 归一化 MIME 类型：去空白，拒绝空值、控制字符与超长文本。
fn sanitize_content_type(raw: Option<&str>) -> Option<String> {
    let value = raw?.trim();
    if value.is_empty() || value.len() > 255 || value.chars().any(char::is_control) {
        return None;
    }
    Some(value.to_owned())
}

/// 小写十六进制编码。
fn hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write;

    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(output, "{byte:02x}");
    }
    output
}

/// 生成同时兼容 ASCII 与 UTF-8 的下载头。
fn content_disposition(name: &str) -> String {
    let mut fallback = String::with_capacity(name.len());
    for character in name.chars() {
        if character.is_ascii()
            && !character.is_ascii_control()
            && character != '"'
            && character != '\\'
        {
            fallback.push(character);
        } else {
            fallback.push('_');
        }
    }
    if fallback.is_empty() {
        fallback.push_str("download");
    }
    let mut encoded = String::with_capacity(name.len() * 3);
    for byte in name.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                encoded.push(char::from(*byte));
            }
            _ => {
                use std::fmt::Write;
                let _ = write!(encoded, "%{byte:02X}");
            }
        }
    }
    format!("attachment; filename=\"{fallback}\"; filename*=UTF-8''{encoded}")
}

/// 目录路径是否与发布目录路径相交：相等、位于其子树内或为其祖先。
///
/// 空路径代表文件库根目录，不参与相交判定。
fn paths_intersect(folder: &[String], reserved: &[String]) -> bool {
    if folder.is_empty() || reserved.is_empty() {
        return false;
    }
    let common = folder.len().min(reserved.len());
    folder[..common]
        .iter()
        .zip(reserved)
        .all(|(left, right)| left.eq_ignore_ascii_case(right))
}

/// 目标或受影响目录与发布目录路径相交时要求 `sys_package_publish` 权限。
fn ensure_publish_permission(
    request_id: &RequestId,
    locale: Locale,
    principal: &Principal,
    reserved: Option<&[String]>,
    folder_path: &[String],
) -> Result<(), ApiError> {
    let Some(reserved) = reserved else {
        return Ok(());
    };
    if paths_intersect(folder_path, reserved) {
        require_permission(request_id, locale, principal, ToolCode::SYS_PACKAGE_PUBLISH)?;
    }
    Ok(())
}

fn scope(principal: &Principal) -> WorkspaceScope {
    WorkspaceScope::new(principal.workspace_id())
}

fn audit(
    principal: &Principal,
    action: &str,
    target: impl Into<String>,
    detail: Value,
) -> SysAuditEntry {
    SysAuditEntry::new(principal.subject().audit_actor(), action)
        .with_actor_context(principal.subject().actor_user_id(), principal.dept_id())
        .target(target)
        .detail(detail)
}

fn map_store(request_id: &RequestId, locale: Locale, error: StoreError) -> ApiError {
    ApiError::from_store(request_id, locale, error)
}

fn not_found(request_id: &RequestId, locale: Locale) -> ApiError {
    ApiError::new(request_id, ErrorCode::NotFound, locale)
}

fn conflict(request_id: &RequestId, locale: Locale) -> ApiError {
    ApiError::new(request_id, ErrorCode::Conflict, locale)
}

fn invalid_field(request_id: &RequestId, locale: Locale, field: &str) -> ApiError {
    ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
        .with_details(json!({ "field": field }))
}

fn invalid_reason(request_id: &RequestId, locale: Locale, reason: &str) -> ApiError {
    ApiError::new(request_id, ErrorCode::InvalidArguments, locale)
        .with_details(json!({ "reason": reason }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_sha256_hex() {
        let hash = "0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF";
        assert_eq!(
            normalize_hash(&format!("  {hash}  ")),
            Some(hash.to_ascii_lowercase())
        );
        assert_eq!(normalize_hash("abc"), None);
        assert_eq!(normalize_hash(&"g".repeat(64)), None);
    }

    #[test]
    fn sanitizes_uploaded_file_names() {
        assert_eq!(
            sanitize_file_name("C:\\fakepath\\合同.pdf"),
            Some("合同.pdf".to_owned())
        );
        assert_eq!(sanitize_file_name("a/b.txt"), Some("b.txt".to_owned()));
        assert_eq!(sanitize_file_name("   "), None);
        assert_eq!(sanitize_file_name("bad\nname.txt"), None);
        assert_eq!(sanitize_file_name(&"x".repeat(256)), None);
    }

    #[test]
    fn validates_folder_names() {
        assert_eq!(validate_folder_name(" 财务  "), Some("财务".to_owned()));
        assert_eq!(validate_folder_name("a/b"), None);
        assert_eq!(validate_folder_name("a\\b"), None);
        assert_eq!(validate_folder_name(""), None);
        assert_eq!(validate_folder_name(&"x".repeat(121)), None);
    }

    #[test]
    fn sanitizes_content_types() {
        assert_eq!(
            sanitize_content_type(Some(" application/pdf ")),
            Some("application/pdf".to_owned())
        );
        assert_eq!(sanitize_content_type(Some("")), None);
        assert_eq!(sanitize_content_type(Some("text/\nplain")), None);
        assert_eq!(sanitize_content_type(Some(&"a".repeat(256))), None);
        assert_eq!(sanitize_content_type(None), None);
    }

    #[test]
    fn builds_rfc5987_content_disposition() {
        let header = content_disposition("合同.pdf");
        assert!(header.contains("filename=\"__.pdf\""));
        assert!(header.contains("filename*=UTF-8''%E5%90%88%E5%90%8C.pdf"));
        let header = content_disposition("report 2026.pdf");
        assert!(header.contains("filename=\"report 2026.pdf\""));
        assert!(header.contains("filename*=UTF-8''report%202026.pdf"));
    }

    #[test]
    fn encodes_hex_lowercase() {
        assert_eq!(hex_lower(&[0x00, 0x0f, 0xff]), "000fff");
    }

    fn test_principal(tools: &[&str]) -> Principal {
        use lingsense_auth::{Subject, ToolCodeSet, UserVisibility};

        let tools = tools
            .iter()
            .map(|code| ToolCode::parse((*code).to_owned()).expect("valid tool code"));
        Principal::new(
            Subject::User {
                id: SnowflakeId::from(7),
                username: "tester".to_owned(),
                nickname: "测试用户".to_owned(),
                email: None,
            },
            SnowflakeId::from(1),
            Vec::new(),
            Vec::new(),
            ToolCodeSet::from_tools(tools),
            UserVisibility::all(),
            false,
            None,
            1,
            SnowflakeId::from(2),
            "token-hash".to_owned(),
            i64::MAX,
        )
    }

    fn path(segments: &[&str]) -> Vec<String> {
        segments
            .iter()
            .map(|segment| (*segment).to_owned())
            .collect()
    }

    #[test]
    fn detects_reserved_folder_path_intersections() {
        let reserved = path(&["system", "script"]);
        let cases = [
            (path(&["system", "script"]), true),
            (path(&["System", "Script"]), true),
            (path(&["system", "script", "demo_echo"]), true),
            (path(&["system"]), true),
            (path(&["system", "other"]), false),
            (path(&["other", "script"]), false),
            (path(&["system", "scripting"]), false),
            (Vec::new(), false),
        ];
        for (folder, expected) in cases {
            assert_eq!(paths_intersect(&folder, &reserved), expected, "{folder:?}");
        }
    }

    #[test]
    fn publish_folder_writes_require_publish_permission() {
        let request_id = RequestId("req-file-guard".to_owned());
        let locale = Locale::ZhCn;
        let reserved = path(&["system", "script"]);
        let file_only = test_principal(&["sys_file_upload"]);
        let publisher = test_principal(&["sys_file_upload", "sys_package_publish"]);

        for folder in [
            path(&["system", "script"]),
            path(&["system", "script", "demo_echo"]),
            path(&["system"]),
        ] {
            let error = ensure_publish_permission(
                &request_id,
                locale,
                &file_only,
                Some(reserved.as_slice()),
                &folder,
            )
            .expect_err("缺少发布权限应被拒绝");
            assert_eq!(error.0.code, 403, "{folder:?}");
            assert_eq!(
                error
                    .0
                    .details
                    .as_ref()
                    .and_then(|details| details["tool"].as_str()),
                Some("sys_package_publish"),
                "{folder:?}"
            );
            assert!(
                ensure_publish_permission(
                    &request_id,
                    locale,
                    &publisher,
                    Some(reserved.as_slice()),
                    &folder,
                )
                .is_ok(),
                "{folder:?}"
            );
        }

        for folder in [path(&["other"]), path(&["system", "other"]), Vec::new()] {
            assert!(
                ensure_publish_permission(
                    &request_id,
                    locale,
                    &file_only,
                    Some(reserved.as_slice()),
                    &folder,
                )
                .is_ok(),
                "{folder:?}"
            );
        }
        assert!(
            ensure_publish_permission(
                &request_id,
                locale,
                &file_only,
                None,
                &path(&["system", "script"]),
            )
            .is_ok(),
            "未启用保护时应放行"
        );
    }
}
