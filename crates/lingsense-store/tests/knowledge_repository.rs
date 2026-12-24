//! 知识库仓储集成测试（默认忽略，需要本地 PostgreSQL）：
//! `DATABASE_URL=postgres://lemon:lemon@localhost:5432/lingsense \
//!  cargo test -p lingsense-store --test knowledge_repository -- --ignored`

use std::sync::OnceLock;

use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::page::PageParams;
use lingsense_store::{
    Database, KbBaseInput, KbCategoryInput, KbChunkInput, KbDocumentInput, KbRepository,
    KbVocabularyInput, StoreError, SysAuditEntry, WorkspaceScope, WriteResult,
};
use sqlx::Connection;

const DEFAULT_URL: &str = "postgres://lemon:lemon@localhost:5432/lingsense";

fn database_url() -> String {
    std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_URL.to_owned())
}

fn ids() -> IdGenerator {
    static IDS: OnceLock<IdGenerator> = OnceLock::new();
    IDS.get_or_init(|| IdGenerator::new(0).expect("valid node id"))
        .clone()
}

fn next_id() -> SnowflakeId {
    ids().next_id()
}

async fn cleanup_knowledge_workspace(
    connection: &mut sqlx::PgConnection,
    workspace_id: SnowflakeId,
) {
    for statement in [
        "DELETE FROM kb_settings WHERE workspace_id = $1",
        "DELETE FROM kb_vocabulary_entries WHERE workspace_id = $1",
        "DELETE FROM kb_bases WHERE workspace_id = $1",
        "DELETE FROM sys_audit_logs WHERE workspace_id = $1",
        "DELETE FROM sys_departments WHERE workspace_id = $1",
        "DELETE FROM sys_workspaces WHERE id = $1",
    ] {
        sqlx::query(statement)
            .bind(workspace_id.as_i64())
            .execute(&mut *connection)
            .await
            .expect("清理知识库测试工作区失败");
    }
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn knowledge_repository_manages_bases_categories_documents_and_settings() {
    let url = database_url();
    let database = Database::connect(&url, 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    let workspace_id = next_id();
    let mut connection = sqlx::PgConnection::connect(&url)
        .await
        .expect("直连 PostgreSQL 失败");
    sqlx::query("INSERT INTO sys_workspaces (id, name) VALUES ($1, $2)")
        .bind(workspace_id.as_i64())
        .bind("knowledge")
        .execute(&mut connection)
        .await
        .expect("创建测试工作区失败");
    let scope = WorkspaceScope::new(workspace_id);
    let repository = KbRepository::new(&database, &scope);
    let audit = SysAuditEntry::new("test", "test.knowledge");

    let root_dept = next_id();
    let child_dept = next_id();
    sqlx::query(
        "INSERT INTO sys_departments (id, workspace_id, dept_type, name)
         VALUES ($1, $2, 'department', '总部')",
    )
    .bind(root_dept.as_i64())
    .bind(workspace_id.as_i64())
    .execute(&mut connection)
    .await
    .expect("创建根部门失败");
    sqlx::query(
        "INSERT INTO sys_departments (id, workspace_id, parent_id, ancestors, dept_type, name)
         VALUES ($1, $2, $3, $4, 'department', '子部门')",
    )
    .bind(child_dept.as_i64())
    .bind(workspace_id.as_i64())
    .bind(root_dept.as_i64())
    .bind(root_dept.to_string())
    .execute(&mut connection)
    .await
    .expect("创建子部门失败");

    let base_input = |name: &str| KbBaseInput {
        name: name.to_owned(),
        description: "desc".to_owned(),
        owner_dept_id: root_dept,
        read_scope: "dept_and_children".to_owned(),
        object_prefix: "knowledge/test/产品资料/".to_owned(),
    };
    let base = repository
        .create_base(base_input(" 产品资料 "), &audit)
        .await
        .expect("创建知识库失败");
    assert_eq!(base.name, "产品资料");
    assert_eq!(base.owner_dept_name.as_deref(), Some("总部"));
    assert!(matches!(
        repository.create_base(base_input("产品资料"), &audit).await,
        Err(StoreError::Conflict(_))
    ));

    let (_, no_dept_total) = repository
        .list_readable_bases(None, false, None, &[], PageParams::new(None, None))
        .await
        .expect("无部门列表失败");
    assert_eq!(no_dept_total, 0);
    let (visible, child_total) = repository
        .list_readable_bases(
            None,
            false,
            Some(child_dept),
            &[root_dept],
            PageParams::new(None, None),
        )
        .await
        .expect("子部门列表失败");
    assert_eq!(child_total, 1);
    assert_eq!(visible[0].id, base.id);

    let parent = repository
        .create_category(
            KbCategoryInput {
                knowledge_base_id: base.id,
                parent_id: None,
                name: "手册".to_owned(),
                object_prefix: "knowledge/test/产品资料/手册/".to_owned(),
            },
            &audit,
        )
        .await
        .expect("创建分类失败");
    let child = repository
        .create_category(
            KbCategoryInput {
                knowledge_base_id: base.id,
                parent_id: Some(parent.id),
                name: "v1".to_owned(),
                object_prefix: "knowledge/test/产品资料/手册/v1/".to_owned(),
            },
            &audit,
        )
        .await
        .expect("创建子分类失败");
    assert_eq!(child.ancestors, parent.id.to_string());
    assert!(matches!(
        repository
            .create_category(
                KbCategoryInput {
                    knowledge_base_id: base.id,
                    parent_id: Some(parent.id),
                    name: "v1".to_owned(),
                    object_prefix: "knowledge/test/产品资料/手册/v1-dup/".to_owned(),
                },
                &audit,
            )
            .await,
        Err(StoreError::Conflict(_))
    ));

    let document = repository
        .create_document(
            KbDocumentInput {
                knowledge_base_id: base.id,
                category_id: child.id,
                original_name: "指南.md".to_owned(),
                content_type: Some("text/markdown".to_owned()),
                size_bytes: 10,
                hash: "a".repeat(64),
                object_key: "knowledge/test/产品资料/手册/v1/指南.md".to_owned(),
            },
            &audit,
            async || Ok(()),
        )
        .await
        .expect("创建文档失败");

    // 同分类重名（大小写不敏感）冲突时不得调用对象归档回调，避免触碰既有文档对象。
    let duplicate_called = std::sync::atomic::AtomicBool::new(false);
    let duplicate = repository
        .create_document(
            KbDocumentInput {
                knowledge_base_id: base.id,
                category_id: child.id,
                original_name: "指南.MD".to_owned(),
                content_type: Some("text/markdown".to_owned()),
                size_bytes: 10,
                hash: "b".repeat(64),
                object_key: "knowledge/test/产品资料/手册/v1/指南.md".to_owned(),
            },
            &audit,
            async || {
                duplicate_called.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            },
        )
        .await;
    assert!(matches!(duplicate, Err(StoreError::Conflict(_))));
    assert!(!duplicate_called.load(std::sync::atomic::Ordering::SeqCst));

    // 对象归档回调失败时整笔事务回滚，不残留 pending 文档行。
    let rolled_back = repository
        .create_document(
            KbDocumentInput {
                knowledge_base_id: base.id,
                category_id: child.id,
                original_name: "回滚.md".to_owned(),
                content_type: Some("text/markdown".to_owned()),
                size_bytes: 10,
                hash: "c".repeat(64),
                object_key: "knowledge/test/产品资料/手册/v1/回滚.md".to_owned(),
            },
            &audit,
            async || Err(StoreError::Blob("copy failed".to_owned())),
        )
        .await;
    assert!(matches!(rolled_back, Err(StoreError::Blob(_))));
    let (documents, document_total) = repository
        .list_documents(
            base.id,
            None,
            None,
            None,
            PageParams::new(Some(1), Some(100)),
        )
        .await
        .expect("文档列表失败");
    assert_eq!(document_total, 1);
    assert_eq!(documents.len(), 1);
    assert_eq!(documents[0].id, document.id);

    let renamed_input = |prefix: &str| KbCategoryInput {
        knowledge_base_id: base.id,
        parent_id: None,
        name: "文档".to_owned(),
        object_prefix: prefix.to_owned(),
    };
    let renamed = repository
        .update_category(
            parent.id,
            parent.version,
            renamed_input("knowledge/test/产品资料/文档/"),
            &audit,
        )
        .await
        .expect("重命名分类失败");
    let WriteResult::Ok(renamed) = renamed else {
        panic!("重命名分类应成功");
    };
    assert_eq!(renamed.name, "文档");
    let categories = repository
        .list_categories(base.id)
        .await
        .expect("分类列表失败");
    let child_after = categories
        .iter()
        .find(|item| item.id == child.id)
        .expect("子分类应存在");
    assert_eq!(
        child_after.object_prefix,
        "knowledge/test/产品资料/文档/v1/"
    );
    assert_eq!(child_after.ancestors, parent.id.to_string());
    let document_after = repository
        .find_document(document.id)
        .await
        .expect("查询文档失败")
        .expect("文档应存在");
    assert_eq!(
        document_after.object_key,
        "knowledge/test/产品资料/文档/v1/指南.md"
    );

    let stale = repository
        .update_category(
            parent.id,
            parent.version,
            renamed_input("knowledge/test/产品资料/文档/"),
            &audit,
        )
        .await
        .expect("旧版本更新应返回结果");
    assert!(matches!(stale, WriteResult::Conflict));
    let delete_parent = repository
        .delete_category(parent.id, &audit)
        .await
        .expect("删除非空分类应返回结果");
    assert!(matches!(delete_parent, WriteResult::Conflict));

    let claimed = repository
        .claim_next_document()
        .await
        .expect("认领文档失败")
        .expect("应有待处理文档");
    assert_eq!(claimed.id, document.id);
    assert_eq!(claimed.index_status, "running");
    let chunks = [KbChunkInput {
        id: next_id(),
        ordinal: 0,
        content: "第一段".to_owned(),
    }];
    assert!(
        repository
            .complete_document(document.id, 3, &chunks)
            .await
            .expect("完成索引失败")
    );
    let indexed = repository
        .find_document(document.id)
        .await
        .expect("查询文档失败")
        .expect("文档应存在");
    assert_eq!(indexed.index_status, "indexed");
    assert_eq!(indexed.chunk_count, 1);
    assert_eq!(
        repository
            .list_chunks(document.id)
            .await
            .expect("切片列表失败")
            .len(),
        1
    );
    let index_chunks = repository
        .list_index_chunks()
        .await
        .expect("索引切片列表失败");
    assert_eq!(index_chunks.len(), 1);
    assert_eq!(index_chunks[0].document_id, document.id);
    assert_eq!(index_chunks[0].content, "第一段");
    assert!(
        repository
            .claim_next_document()
            .await
            .expect("再次认领失败")
            .is_none()
    );

    let saved = repository
        .save_settings(None, None, None, None, Some(0), &audit)
        .await
        .expect("保存设置失败");
    assert!(matches!(saved, WriteResult::Ok(_)));
    let conflict = repository
        .save_settings(None, None, None, None, Some(99), &audit)
        .await
        .expect("保存设置应返回结果");
    assert!(matches!(conflict, WriteResult::Conflict));

    let empty = repository
        .create_category(
            KbCategoryInput {
                knowledge_base_id: base.id,
                parent_id: None,
                name: "临时".to_owned(),
                object_prefix: "knowledge/test/产品资料/临时/".to_owned(),
            },
            &audit,
        )
        .await
        .expect("创建空分类失败");
    let deleted_empty = repository
        .delete_category(empty.id, &audit)
        .await
        .expect("删除空分类失败");
    assert!(matches!(deleted_empty, WriteResult::Ok(())));

    let vocabulary = repository
        .create_vocabulary_entry(
            KbVocabularyInput {
                term: " 知识图谱 ".to_owned(),
                aliases: vec!["KG".to_owned(), "kg".to_owned(), "知识网络".to_owned()],
                description: "图结构知识".to_owned(),
            },
            &audit,
        )
        .await
        .expect("创建受控词条失败");
    assert_eq!(vocabulary.term, "知识图谱");
    assert_eq!(vocabulary.aliases, vec!["KG", "知识网络"]);
    assert!(matches!(
        repository
            .create_vocabulary_entry(
                KbVocabularyInput {
                    term: "知识图谱".to_owned(),
                    aliases: vec![],
                    description: String::new(),
                },
                &audit,
            )
            .await,
        Err(StoreError::Conflict(_))
    ));
    // 别名与标准词跨表互斥。
    assert!(matches!(
        repository
            .create_vocabulary_entry(
                KbVocabularyInput {
                    term: "图谱".to_owned(),
                    aliases: vec!["kg".to_owned()],
                    description: String::new(),
                },
                &audit,
            )
            .await,
        Err(StoreError::Conflict(_))
    ));
    let updated = repository
        .update_vocabulary_entry(
            vocabulary.id,
            vocabulary.version,
            KbVocabularyInput {
                term: "知识图谱".to_owned(),
                aliases: vec!["知识网络".to_owned()],
                description: "更新说明".to_owned(),
            },
            &audit,
        )
        .await
        .expect("更新受控词条失败");
    let WriteResult::Ok(updated) = updated else {
        panic!("更新受控词条应成功");
    };
    assert_eq!(updated.aliases, vec!["知识网络"]);
    assert_eq!(updated.version, vocabulary.version + 1);
    assert!(matches!(
        repository
            .update_vocabulary_entry(
                vocabulary.id,
                0,
                KbVocabularyInput {
                    term: "知识图谱".to_owned(),
                    aliases: vec![],
                    description: String::new(),
                },
                &audit,
            )
            .await,
        Ok(WriteResult::Conflict)
    ));
    let (listed, keyword_total) = repository
        .list_vocabulary(Some("网络"), PageParams::new(None, None))
        .await
        .expect("查询受控词表失败");
    assert_eq!(keyword_total, 1);
    assert_eq!(listed[0].id, vocabulary.id);
    let all_entries = repository
        .list_all_vocabulary_entries()
        .await
        .expect("读取全部受控词条失败");
    assert_eq!(all_entries.len(), 1);
    assert!(matches!(
        repository
            .delete_vocabulary_entry(vocabulary.id, &audit)
            .await
            .expect("删除受控词条失败"),
        WriteResult::Ok(())
    ));

    let deleted_base = repository
        .delete_base(base.id, &audit)
        .await
        .expect("删除知识库失败");
    assert!(matches!(deleted_base, WriteResult::Ok(())));
    assert!(
        repository
            .find_base(base.id)
            .await
            .expect("查询知识库失败")
            .is_none()
    );
    assert!(
        repository
            .find_document(document.id)
            .await
            .expect("查询文档失败")
            .is_none()
    );

    cleanup_knowledge_workspace(&mut connection, workspace_id).await;
}
