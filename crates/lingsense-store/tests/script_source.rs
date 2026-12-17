//! 文件库脚本来源集成测试：目录路径解析、最新记录选择、对象读取与错误场景。
//!
//! 默认忽略，需要本地 PostgreSQL 与 MinIO 与访问凭据：
//! `cargo test -p lingsense-store --test script_source -- --ignored`

use std::time::Duration;

use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::script_source::{
    ScriptPackageSnapshot, ScriptPackageSource, ScriptPackageSourceError,
};
use lingsense_store::{
    BlobClient, Database, FileLibraryScriptSource, SysAuditEntry, SysFileFolder, SysFileInput,
    SysFileRepository, WorkspaceScope, file_object_key, pending_object_key,
};
use sqlx::Connection;

const DEFAULT_URL: &str = "postgres://lemon:lemon@localhost:5432/lingsense";

fn database_url() -> String {
    std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned())
}

fn ids() -> IdGenerator {
    use std::sync::OnceLock;

    static IDS: OnceLock<IdGenerator> = OnceLock::new();
    IDS.get_or_init(|| IdGenerator::new(0).expect("valid node id"))
        .clone()
}

fn next_id() -> SnowflakeId {
    ids().next_id()
}

fn unique_hash() -> String {
    format!("{:064x}", next_id().as_i64())
}

async fn blob_client() -> BlobClient {
    let endpoint =
        std::env::var("S3_ENDPOINT").unwrap_or_else(|_| "http://localhost:9000".to_owned());
    let bucket = std::env::var("S3_BUCKET").unwrap_or_else(|_| "lingsense".to_owned());
    let access_key = std::env::var("S3_ACCESS_KEY").expect("需要 S3_ACCESS_KEY");
    let secret_key = std::env::var("S3_SECRET_KEY").expect("需要 S3_SECRET_KEY");
    BlobClient::connect(
        &endpoint,
        &bucket,
        &access_key,
        &secret_key,
        Duration::from_secs(5),
    )
    .await
    .expect("连接 MinIO 失败")
}

/// 文件库脚本来源测试夹具：持有数据库与对象存储连接并负责清理测试数据。
struct Fixture {
    database: Database,
    blob: BlobClient,
    workspace_id: SnowflakeId,
    url: String,
    folder_ids: Vec<SnowflakeId>,
    object_keys: Vec<String>,
    audit: SysAuditEntry,
}

impl Fixture {
    async fn new(prefix: &str) -> Self {
        let url = database_url();
        let database = Database::connect(&url, 5, ids())
            .await
            .expect("创建连接池失败");
        database.migrate().await.expect("迁移失败");
        let blob = blob_client().await;
        let workspace_id = WorkspaceScope::bootstrap().workspace_id();
        let audit = SysAuditEntry::new("test", format!("{prefix}.{}", next_id()));
        Self {
            database,
            blob,
            workspace_id,
            url,
            folder_ids: Vec::new(),
            object_keys: Vec::new(),
            audit,
        }
    }

    fn repository(&self) -> SysFileRepository<'_> {
        SysFileRepository::new(&self.database, &WorkspaceScope::new(self.workspace_id))
    }

    fn source(&self, folder_path: &str) -> FileLibraryScriptSource {
        FileLibraryScriptSource::new(
            self.database.clone(),
            self.blob.clone(),
            self.workspace_id,
            folder_path,
            tokio::runtime::Handle::current(),
        )
    }

    async fn create_folder(&mut self, name: &str, parent_id: Option<SnowflakeId>) -> SysFileFolder {
        let folder = self
            .repository()
            .create_folder(name, parent_id, &self.audit)
            .await
            .expect("创建目录失败");
        self.folder_ids.push(folder.id);
        folder
    }

    async fn upload_text(&mut self, folder_id: SnowflakeId, name: &str, hash: &str, text: &str) {
        self.upload_bytes(folder_id, name, hash, text.as_bytes())
            .await;
    }

    async fn upload_bytes(&mut self, folder_id: SnowflakeId, name: &str, hash: &str, bytes: &[u8]) {
        let pending = pending_object_key(self.workspace_id, next_id());
        let mut writer = self.blob.writer(&pending).await.expect("打开上传失败");
        writer.write(bytes).await.expect("写入待上传内容失败");
        writer.finish().await.expect("完成上传失败");
        let object_key = file_object_key(self.workspace_id, hash);
        let reused = {
            let scope = WorkspaceScope::new(self.workspace_id);
            let repository = SysFileRepository::new(&self.database, &scope);
            let blob = &self.blob;
            let write = repository
                .create_file(
                    SysFileInput {
                        folder_id: Some(folder_id),
                        hash: hash.to_owned(),
                        size_bytes: i64::try_from(bytes.len()).expect("文件大小超出范围"),
                        content_type: Some("text/plain".to_owned()),
                        original_name: name.to_owned(),
                        object_key: object_key.clone(),
                    },
                    &self.audit,
                    async |content_reused| {
                        if content_reused {
                            return Ok(());
                        }
                        blob.copy(&pending, &object_key).await
                    },
                )
                .await
                .expect("脚本文件落库失败");
            write.content_reused
        };
        let _ = self.blob.delete(&pending).await;
        if !reused {
            self.object_keys.push(object_key);
        }
    }

    async fn cleanup(self) {
        let mut connection = sqlx::PgConnection::connect(&self.url)
            .await
            .expect("直连 PostgreSQL 失败");
        for folder_id in self.folder_ids.iter().rev() {
            sqlx::query("DELETE FROM sys_files WHERE workspace_id = $1 AND folder_id = $2")
                .bind(self.workspace_id.as_i64())
                .bind(folder_id.as_i64())
                .execute(&mut connection)
                .await
                .expect("清理脚本文件失败");
            sqlx::query("DELETE FROM sys_file_folders WHERE workspace_id = $1 AND id = $2")
                .bind(self.workspace_id.as_i64())
                .bind(folder_id.as_i64())
                .execute(&mut connection)
                .await
                .expect("清理目录失败");
        }
        sqlx::query("DELETE FROM sys_audit_logs WHERE action = $1")
            .bind(&self.audit.action)
            .execute(&mut connection)
            .await
            .expect("清理审计失败");
        for object_key in &self.object_keys {
            let _ = self.blob.delete(object_key).await;
        }
    }
}

async fn load_source(
    source: FileLibraryScriptSource,
) -> Result<Vec<ScriptPackageSnapshot>, ScriptPackageSourceError> {
    tokio::task::spawn_blocking(move || source.load_packages())
        .await
        .expect("脚本来源装载任务失败")
}

async fn ensure_folder(
    repository: &SysFileRepository<'_>,
    segments: &[String],
    action: &str,
) -> SysFileFolder {
    repository
        .ensure_folder_path(segments, |_name, _parent_id| {
            SysAuditEntry::new("test", action.to_owned())
        })
        .await
        .expect("确保目录链失败")
}

async fn add_script_root(fixture: &mut Fixture, label: &str) -> (String, SysFileFolder) {
    let root_name = format!("{label}-{}", next_id());
    let root = fixture.create_folder(&root_name, None).await;
    let script_root = fixture.create_folder("script", Some(root.id)).await;
    (format!("{root_name}/script"), script_root)
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL 与 MinIO 与访问凭据"]
async fn file_library_source_resolves_path_and_selects_latest_files() {
    let mut fixture = Fixture::new("script-source").await;
    let root_name = format!("script-source-{}", next_id());
    let root = fixture.create_folder(&root_name, None).await;
    let script_root = fixture.create_folder("script", Some(root.id)).await;
    let echo_folder = fixture
        .create_folder("demo_echo", Some(script_root.id))
        .await;
    let caller_folder = fixture
        .create_folder("demo_caller", Some(script_root.id))
        .await;
    let echo_segments = fixture
        .repository()
        .folder_path(echo_folder.id)
        .await
        .expect("读取目录路径失败")
        .expect("脚本目录应存在");
    assert_eq!(
        echo_segments,
        vec![
            root_name.clone(),
            "script".to_owned(),
            "demo_echo".to_owned()
        ]
    );
    assert!(
        fixture
            .repository()
            .folder_path(next_id())
            .await
            .expect("读取目录路径失败")
            .is_none()
    );

    let echo_manifest = "kind = \"script\"\nid = \"demo_echo\"\nname = \"回显\"\nversion = \"0.1.0\"\nload_order = 10\nexposure = [\"api\"]\n";
    let caller_manifest = "kind = \"script\"\nid = \"demo_caller\"\nname = \"调用方\"\nversion = \"0.1.0\"\nload_order = 0\nrequires = [\"demo_echo\"]\nexposure = [\"api\"]\n";
    let source_v1 = "fn run(ctx, args) { #{ version: 1 } }";
    let source_v2 = "fn run(ctx, args) { #{ version: 2 } }";
    let source_v2_hash = unique_hash();

    fixture
        .upload_text(
            echo_folder.id,
            "manifest.toml",
            &unique_hash(),
            echo_manifest,
        )
        .await;
    fixture
        .upload_text(echo_folder.id, "main.rhai", &unique_hash(), source_v1)
        .await;
    fixture
        .upload_text(echo_folder.id, "main.rhai", &source_v2_hash, source_v2)
        .await;
    fixture
        .upload_text(echo_folder.id, "notes.txt", &unique_hash(), "ignored")
        .await;
    fixture
        .upload_text(
            caller_folder.id,
            "manifest.toml",
            &unique_hash(),
            caller_manifest,
        )
        .await;
    fixture
        .upload_text(caller_folder.id, "main.rhai", &source_v2_hash, source_v2)
        .await;

    let folder_path = format!("{root_name}/script");
    let segments: Vec<String> = folder_path.split('/').map(str::to_owned).collect();
    let snapshot = fixture
        .repository()
        .script_folder_snapshot(&segments)
        .await
        .expect("读取脚本目录快照失败");
    assert_eq!(snapshot.len(), 2);
    assert_eq!(snapshot[0].name, "demo_caller");
    assert_eq!(snapshot[1].name, "demo_echo");
    let echo_main: Vec<_> = snapshot[1]
        .files
        .iter()
        .filter(|file| file.original_name == "main.rhai")
        .collect();
    assert_eq!(echo_main.len(), 1, "同名文件只保留一条最新记录");
    assert_eq!(
        echo_main[0].object_key,
        file_object_key(fixture.workspace_id, &source_v2_hash)
    );

    let packages = load_source(fixture.source(&folder_path))
        .await
        .expect("文件库来源装载失败");
    assert_eq!(packages.len(), 2);
    let echo_path = format!("{folder_path}/demo_echo");
    let echo = packages
        .iter()
        .find(|package| package.label == echo_path)
        .expect("应包含 demo_echo 脚本包");
    assert_eq!(echo.expected_id.as_deref(), Some("demo_echo"));
    assert_eq!(echo.manifest, echo_manifest);
    assert_eq!(echo.source, source_v2, "应取同名文件的最新记录");

    let caller_path = format!("{folder_path}/demo_caller");
    let caller = packages
        .iter()
        .find(|package| package.label == caller_path)
        .expect("应包含 demo_caller 脚本包");
    assert_eq!(caller.expected_id.as_deref(), Some("demo_caller"));
    assert_eq!(caller.manifest, caller_manifest);
    assert_eq!(caller.source, source_v2, "相同内容应共享对象内容");

    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL 与 MinIO 与访问凭据"]
async fn file_library_source_reads_latest_sql_file_and_reports_sql_errors() {
    let mut fixture = Fixture::new("script-source-sql").await;
    let (folder_path, script_root) = add_script_root(&mut fixture, "sql").await;

    let pkg = fixture
        .create_folder("demo_sql", Some(script_root.id))
        .await;
    let manifest = "kind = \"script\"\nid = \"demo_sql\"\nname = \"SQL\"\nversion = \"0.1.0\"\nsql = \"schema.sql\"\n";
    let source = "fn run(ctx, args) { #{} }";
    let sql_v1 = "CREATE TABLE IF NOT EXISTS demo_item (id bigint);";
    let sql_v2 = "CREATE TABLE IF NOT EXISTS demo_item (id bigint, name text);";
    fixture
        .upload_text(pkg.id, "manifest.toml", &unique_hash(), manifest)
        .await;
    fixture
        .upload_text(pkg.id, "main.rhai", &unique_hash(), source)
        .await;
    fixture
        .upload_text(pkg.id, "schema.sql", &unique_hash(), sql_v1)
        .await;
    fixture
        .upload_text(pkg.id, "schema.sql", &unique_hash(), sql_v2)
        .await;

    let packages = load_source(fixture.source(&folder_path))
        .await
        .expect("文件库来源装载失败");
    assert_eq!(packages.len(), 1);
    assert_eq!(
        packages[0].sql.as_deref(),
        Some(sql_v2),
        "应取 SQL 同名文件的最新记录"
    );

    let missing = fixture
        .create_folder("demo_missing_sql", Some(script_root.id))
        .await;
    let missing_manifest = "kind = \"script\"\nid = \"demo_missing_sql\"\nname = \"MissingSQL\"\nversion = \"0.1.0\"\nsql = \"schema.sql\"\n";
    fixture
        .upload_text(
            missing.id,
            "manifest.toml",
            &unique_hash(),
            missing_manifest,
        )
        .await;
    fixture
        .upload_text(missing.id, "main.rhai", &unique_hash(), source)
        .await;
    let error = load_source(fixture.source(&folder_path))
        .await
        .expect_err("缺少 SQL 文件应失败");
    assert!(
        matches!(error, ScriptPackageSourceError::Io { .. }),
        "{error:?}"
    );
    let message = error.to_string();
    assert!(message.contains("missing sql file"), "{message}");
    assert!(message.contains("schema.sql"), "{message}");

    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL 与 MinIO 与访问凭据"]
async fn file_library_source_reports_missing_and_invalid_content() {
    let mut fixture = Fixture::new("script-source-errors").await;

    let missing_path = format!("missing-{}/script", next_id());
    let error = load_source(fixture.source(&missing_path))
        .await
        .expect_err("缺失发布目录应失败");
    assert!(
        matches!(error, ScriptPackageSourceError::Unavailable { .. }),
        "{error:?}"
    );
    assert!(error.to_string().contains("does not exist"), "{error}");

    let (empty_path, _) = add_script_root(&mut fixture, "empty").await;
    let error = load_source(fixture.source(&empty_path))
        .await
        .expect_err("空发布目录应失败");
    assert!(
        matches!(error, ScriptPackageSourceError::Unavailable { .. }),
        "{error:?}"
    );
    assert!(
        error.to_string().contains("contains no script directories"),
        "{error}"
    );

    let (manifest_path, script_root) = add_script_root(&mut fixture, "missing-manifest").await;
    fixture
        .create_folder("demo_missing", Some(script_root.id))
        .await;
    let error = load_source(fixture.source(&manifest_path))
        .await
        .expect_err("缺少清单应失败");
    assert!(
        matches!(error, ScriptPackageSourceError::Manifest { .. }),
        "{error:?}"
    );
    let message = error.to_string();
    assert!(message.contains("demo_missing"), "{message}");
    assert!(message.contains("manifest.toml"), "{message}");

    let (source_path, script_root) = add_script_root(&mut fixture, "missing-source").await;
    let no_source = fixture
        .create_folder("demo_no_source", Some(script_root.id))
        .await;
    let manifest =
        "kind = \"script\"\nid = \"demo_no_source\"\nname = \"NoSource\"\nversion = \"0.1.0\"\n";
    fixture
        .upload_text(no_source.id, "manifest.toml", &unique_hash(), manifest)
        .await;
    let error = load_source(fixture.source(&source_path))
        .await
        .expect_err("缺少源码应失败");
    assert!(
        matches!(error, ScriptPackageSourceError::Io { .. }),
        "{error:?}"
    );
    let message = error.to_string();
    assert!(message.contains("demo_no_source"), "{message}");
    assert!(message.contains("main.rhai"), "{message}");

    let (big_path, script_root) = add_script_root(&mut fixture, "oversized").await;
    let big_folder = fixture
        .create_folder("demo_big", Some(script_root.id))
        .await;
    let big_manifest =
        "kind = \"script\"\nid = \"demo_big\"\nname = \"Big\"\nversion = \"0.1.0\"\n";
    fixture
        .upload_text(big_folder.id, "manifest.toml", &unique_hash(), big_manifest)
        .await;
    let oversized = "a".repeat(
        usize::try_from(lingsense_store::MAX_SCRIPT_FILE_BYTES).expect("上限转为 usize 失败") + 1,
    );
    fixture
        .upload_text(big_folder.id, "main.rhai", &unique_hash(), &oversized)
        .await;
    let error = load_source(fixture.source(&big_path))
        .await
        .expect_err("超出大小上限应失败");
    assert!(
        matches!(error, ScriptPackageSourceError::Io { .. }),
        "{error:?}"
    );
    assert!(error.to_string().contains("exceeding limit"), "{error}");

    let (binary_path, script_root) = add_script_root(&mut fixture, "non-utf8").await;
    let binary_folder = fixture
        .create_folder("demo_binary", Some(script_root.id))
        .await;
    let binary_manifest =
        "kind = \"script\"\nid = \"demo_binary\"\nname = \"Binary\"\nversion = \"0.1.0\"\n";
    fixture
        .upload_text(
            binary_folder.id,
            "manifest.toml",
            &unique_hash(),
            binary_manifest,
        )
        .await;
    fixture
        .upload_bytes(binary_folder.id, "main.rhai", &unique_hash(), &[0xff, 0xfe])
        .await;
    let error = load_source(fixture.source(&binary_path))
        .await
        .expect_err("非 UTF-8 源码应失败");
    assert!(
        matches!(error, ScriptPackageSourceError::Io { .. }),
        "{error:?}"
    );
    assert!(error.to_string().contains("not valid UTF-8"), "{error}");

    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL 与 MinIO 与访问凭据"]
async fn file_repository_ensures_folder_chain_and_reads_latest_file() {
    let mut fixture = Fixture::new("script-publish-folder").await;
    let root_name = format!("publish-{}", next_id());
    let segments = vec![
        root_name.clone(),
        "script".to_owned(),
        "demo_pkg".to_owned(),
    ];
    let action = fixture.audit.action.clone();
    let folder = ensure_folder(&fixture.repository(), &segments, &action).await;
    assert_eq!(folder.name, "demo_pkg");

    let folders = fixture
        .repository()
        .list_folders()
        .await
        .expect("列出目录失败");
    let root = folders
        .iter()
        .find(|item| item.name == root_name && item.parent_id.is_none())
        .expect("应创建根目录");
    let script = folders
        .iter()
        .find(|item| item.name == "script" && item.parent_id == Some(root.id))
        .expect("应创建 script 目录");
    let package = folders
        .iter()
        .find(|item| item.name == "demo_pkg" && item.parent_id == Some(script.id))
        .expect("应创建脚本目录");
    assert_eq!(package.id, folder.id);
    fixture.folder_ids.extend([root.id, script.id, package.id]);

    let path = fixture
        .repository()
        .folder_path(folder.id)
        .await
        .expect("读取目录路径失败")
        .expect("脚本目录应存在");
    assert_eq!(path, segments);

    let existing = ensure_folder(&fixture.repository(), &segments, &action).await;
    assert_eq!(existing.id, folder.id, "已存在的目录链应整体复用");

    let upper = vec![
        root_name.to_ascii_uppercase(),
        "SCRIPT".to_owned(),
        "DEMO_PKG".to_owned(),
    ];
    let reused = ensure_folder(&fixture.repository(), &upper, &action).await;
    assert_eq!(reused.id, folder.id, "同级目录名不区分大小写匹配");
    assert_eq!(reused.name, "demo_pkg", "复用时应保留既有目录名");

    assert!(
        fixture
            .repository()
            .latest_file_in_folder(folder.id, "manifest.toml")
            .await
            .expect("读取最新记录失败")
            .is_none()
    );
    let first_hash = unique_hash();
    fixture
        .upload_text(
            folder.id,
            "manifest.toml",
            &first_hash,
            "kind = \"script\"\nid = \"demo_pkg\"\n",
        )
        .await;
    let first = fixture
        .repository()
        .latest_file_in_folder(folder.id, "manifest.toml")
        .await
        .expect("读取最新记录失败")
        .expect("应有 manifest 记录");
    assert_eq!(first.hash, first_hash);
    let second_hash = unique_hash();
    fixture
        .upload_text(
            folder.id,
            "manifest.toml",
            &second_hash,
            "kind = \"script\"\nid = \"demo_pkg\"\nname = \"V2\"\n",
        )
        .await;
    let second = fixture
        .repository()
        .latest_file_in_folder(folder.id, "manifest.toml")
        .await
        .expect("读取最新记录失败")
        .expect("应有 manifest 记录");
    assert_eq!(second.hash, second_hash, "应返回同名文件的最新记录");
    assert_ne!(second.id, first.id);
    assert!(
        fixture
            .repository()
            .latest_file_in_folder(folder.id, "main.rhai")
            .await
            .expect("读取最新记录失败")
            .is_none()
    );

    fixture.cleanup().await;
}
