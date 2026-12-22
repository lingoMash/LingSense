//! 站内待办仓储集成测试：收件人解析复用、审计、原子落库、个人筛选/计数/完成幂等与跨用户/跨工作区隔离。
//!
//! 默认忽略，需要本地 PostgreSQL：
//! `DATABASE_URL=postgres://lemon:lemon@localhost:5432/lingsense \
//!  cargo test -p lingsense-store --test todo -- --ignored`

use std::sync::OnceLock;

use chrono::{TimeZone, Utc};
use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::message::{MessageLevel, MessageRecipients, SendKind, SendMessageInput};
use lingsense_core::page::PageParams;
use lingsense_store::{Database, SendAuditMeta, StoreError, SysTodoRepository, WorkspaceScope};
use serde_json::json;
use sqlx::Connection;
use sqlx::PgConnection;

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

async fn connect_and_migrate() -> Database {
    let database = Database::connect(&database_url(), 5, ids())
        .await
        .expect("创建连接池失败");
    database.migrate().await.expect("迁移失败");
    database
}

async fn connect_pg() -> PgConnection {
    PgConnection::connect(&database_url())
        .await
        .expect("直连 PostgreSQL 失败")
}

async fn create_workspace(connection: &mut PgConnection, label: &str) -> SnowflakeId {
    let workspace_id = next_id();
    sqlx::query("INSERT INTO sys_workspaces (id, name) VALUES ($1, $2)")
        .bind(workspace_id.as_i64())
        .bind(label)
        .execute(&mut *connection)
        .await
        .expect("创建测试工作区失败");
    workspace_id
}

async fn create_user(
    connection: &mut PgConnection,
    workspace_id: Option<SnowflakeId>,
    status: &str,
) -> SnowflakeId {
    let user_id = next_id();
    sqlx::query(
        "INSERT INTO sys_users (id, username, nickname, password_hash, status)
         VALUES ($1, $2, '待办测试用户', 'test', $3)",
    )
    .bind(user_id.as_i64())
    .bind(format!("todo-test-{user_id}"))
    .bind(status)
    .execute(&mut *connection)
    .await
    .expect("创建测试用户失败");
    if let Some(workspace_id) = workspace_id {
        sqlx::query("INSERT INTO sys_memberships (workspace_id, user_id) VALUES ($1, $2)")
            .bind(workspace_id.as_i64())
            .bind(user_id.as_i64())
            .execute(&mut *connection)
            .await
            .expect("创建测试成员关系失败");
    }
    user_id
}

async fn cleanup_workspace(
    connection: &mut PgConnection,
    workspace_id: SnowflakeId,
    users: &[SnowflakeId],
) {
    sqlx::query("DELETE FROM sys_todos WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut *connection)
        .await
        .expect("清理测试待办失败");
    sqlx::query("DELETE FROM sys_audit_logs WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut *connection)
        .await
        .expect("清理测试审计失败");
    sqlx::query("DELETE FROM sys_memberships WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut *connection)
        .await
        .expect("清理测试成员关系失败");
    sqlx::query("DELETE FROM sys_workspaces WHERE id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut *connection)
        .await
        .expect("清理测试工作区失败");
    for user_id in users {
        sqlx::query("DELETE FROM sys_users WHERE id = $1")
            .bind(user_id.as_i64())
            .execute(&mut *connection)
            .await
            .expect("清理测试用户失败");
    }
}

fn send_input(
    recipients: MessageRecipients,
    title: &str,
    content: &str,
    level: MessageLevel,
) -> SendMessageInput {
    SendMessageInput {
        recipients,
        title: title.to_owned(),
        content: content.to_owned(),
        level,
    }
}

fn audit_meta(sender: SnowflakeId, title: &str) -> SendAuditMeta {
    SendAuditMeta {
        actor: format!("user:{sender}"),
        actor_id: Some(sender),
        actor_dept_id: None,
        kind: SendKind::Todo,
        title: title.to_owned(),
    }
}

async fn todo_count(connection: &mut PgConnection, workspace_id: SnowflakeId) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM sys_todos WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .fetch_one(connection)
        .await
        .expect("查询待办数量失败")
}

async fn send_audit_count(connection: &mut PgConnection, workspace_id: SnowflakeId) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM sys_audit_logs
         WHERE workspace_id = $1 AND action = 'system.message.send'",
    )
    .bind(workspace_id.as_i64())
    .fetch_one(connection)
    .await
    .expect("查询发送审计数量失败")
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn todo_send_resolves_recipients_audits_and_persists_atomically() {
    let database = connect_and_migrate().await;
    let mut connection = connect_pg().await;
    let workspace_id = create_workspace(&mut connection, "todo-send").await;
    let sender = create_user(&mut connection, Some(workspace_id), "active").await;
    let active_b = create_user(&mut connection, Some(workspace_id), "active").await;
    let active_a = create_user(&mut connection, Some(workspace_id), "active").await;
    let disabled = create_user(&mut connection, Some(workspace_id), "disabled").await;
    let outsider = create_user(&mut connection, None, "active").await;
    let mut users = vec![sender, active_b, active_a, disabled, outsider];

    let scope = WorkspaceScope::new(workspace_id);
    let repository = SysTodoRepository::new(&database, &scope);

    // 全员发送：只包含启用成员，按用户 ID 升序；发送者本人也在启用成员内。
    let input = send_input(
        MessageRecipients::All,
        "全员待办",
        "请处理待办正文",
        MessageLevel::Warning,
    );
    let audit = audit_meta(sender, "全员待办");
    let outcome = repository
        .send(Some(sender), &input, Some(&audit))
        .await
        .expect("全员待办发送失败");
    let mut expected: Vec<SnowflakeId> = vec![sender, active_b, active_a];
    expected.sort();
    assert_eq!(
        outcome.recipients, expected,
        "全员应按用户 ID 升序快照启用成员"
    );
    assert_eq!(outcome.todo_ids.len(), 3);

    for (index, recipient_id) in outcome.recipients.iter().enumerate() {
        let (items, total) = repository
            .list_for_recipient(*recipient_id, None, PageParams::new(None, None))
            .await
            .expect("查询收件人待办失败");
        assert_eq!(total, 1, "每位启用成员应收到一条待办");
        let todo = &items[0];
        assert_eq!(todo.id, outcome.todo_ids[index]);
        assert_eq!(todo.title, "全员待办");
        assert_eq!(todo.content, "请处理待办正文");
        assert_eq!(todo.level, "warning");
        assert_eq!(todo.sender_id, Some(sender));
        assert_eq!(todo.created_by, Some(sender));
        assert!(todo.read_at.is_none());
        assert!(todo.completed_at.is_none(), "新待办应为未完成");
        assert_eq!(todo.recipient_id, *recipient_id);
    }
    for excluded in [disabled, outsider] {
        let (_, total) = repository
            .list_for_recipient(excluded, None, PageParams::new(None, None))
            .await
            .expect("查询未投递用户失败");
        assert_eq!(total, 0, "停用或非成员用户不应看到全员待办");
    }

    // 发送审计：与待办同事务落库，明细含范围、人数、标题与结果，不含正文。
    let (action, target, detail): (String, Option<String>, serde_json::Value) = sqlx::query_as(
        "SELECT action, target, detail_json FROM sys_audit_logs
         WHERE workspace_id = $1 AND action = 'system.message.send'",
    )
    .bind(workspace_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("应写入发送审计");
    assert_eq!(action, "system.message.send");
    assert_eq!(target.as_deref(), Some("todo:全员待办"));
    assert_eq!(
        detail,
        json!({
            "kind": "todo",
            "scope": "all",
            "recipientCount": 3,
            "title": "全员待办",
            "result": "success"
        })
    );
    assert!(detail.get("content").is_none(), "审计明细不得包含正文");

    // 快照语义：发送后新加入的启用成员看不到这次历史待办。
    let late = create_user(&mut connection, Some(workspace_id), "active").await;
    users.push(late);
    let (_, total) = repository
        .list_for_recipient(late, None, PageParams::new(None, None))
        .await
        .expect("查询新成员待办失败");
    assert_eq!(total, 0, "新加入成员不应看到发送前的历史待办");

    // 指定用户：重复 ID 去重并保留首次出现顺序；审计含指定人数。
    let input = send_input(
        MessageRecipients::Users(vec![active_b, active_a, active_b]),
        "指定待办",
        "点对点待办",
        MessageLevel::Success,
    );
    let audit = audit_meta(sender, "指定待办");
    let outcome = repository
        .send(Some(sender), &input, Some(&audit))
        .await
        .expect("指定用户发送失败");
    assert_eq!(outcome.recipients, vec![active_b, active_a]);
    assert_eq!(outcome.todo_ids.len(), 2);
    assert_eq!(todo_count(&mut connection, workspace_id).await, 5);
    let detail: serde_json::Value = sqlx::query_scalar(
        "SELECT detail_json FROM sys_audit_logs
         WHERE workspace_id = $1 AND target = 'todo:指定待办'",
    )
    .bind(workspace_id.as_i64())
    .fetch_one(&mut connection)
    .await
    .expect("应写入指定发送审计");
    assert_eq!(detail["kind"], "todo");
    assert_eq!(detail["scope"], "users");
    assert_eq!(detail["targetCount"], 2);
    assert_eq!(detail["recipientCount"], 2);
    assert_eq!(send_audit_count(&mut connection, workspace_id).await, 2);

    // 指定用户校验失败：任一非法用户都整批失败，不留下待办或成功审计。
    let missing = next_id();
    let invalid_batches = [
        MessageRecipients::Users(Vec::new()),
        MessageRecipients::Users(vec![active_a, outsider]),
        MessageRecipients::Users(vec![active_a, disabled]),
        MessageRecipients::Users(vec![active_a, missing]),
    ];
    for recipients in invalid_batches {
        let input = send_input(recipients.clone(), "非法批次", "正文", MessageLevel::Info);
        let audit = audit_meta(sender, "非法批次");
        let error = repository
            .send(Some(sender), &input, Some(&audit))
            .await
            .expect_err("非法收件人批次应失败");
        assert!(
            matches!(error, StoreError::Invalid(_)),
            "用例：{recipients:?}，错误：{error:?}"
        );
        assert_eq!(
            todo_count(&mut connection, workspace_id).await,
            5,
            "失败批次不应留下任何待办：{recipients:?}"
        );
        assert_eq!(
            send_audit_count(&mut connection, workspace_id).await,
            2,
            "失败批次不应写入成功审计：{recipients:?}"
        );
    }

    // 写入失败整体回滚：发送者外键不存在导致插入失败，不留下部分待办或审计。
    let input = send_input(
        MessageRecipients::Users(vec![active_a, active_b]),
        "写入失败批次",
        "正文",
        MessageLevel::Error,
    );
    let audit = audit_meta(next_id(), "写入失败批次");
    let error = repository
        .send(Some(next_id()), &input, Some(&audit))
        .await
        .expect_err("写入失败应向上返回");
    assert!(
        matches!(error, StoreError::Conflict(_) | StoreError::Database(_)),
        "写入失败应映射为存储错误：{error:?}"
    );
    assert_eq!(todo_count(&mut connection, workspace_id).await, 5);
    assert_eq!(send_audit_count(&mut connection, workspace_id).await, 2);

    // 无启用用户的工作区：全员发送报错且无待办、无审计。
    let empty_workspace = create_workspace(&mut connection, "todo-empty").await;
    let only_disabled = create_user(&mut connection, Some(empty_workspace), "disabled").await;
    let empty_repository = SysTodoRepository::new(&database, &WorkspaceScope::new(empty_workspace));
    let input = send_input(
        MessageRecipients::All,
        "空工作区",
        "正文",
        MessageLevel::Info,
    );
    let audit = audit_meta(only_disabled, "空工作区");
    let error = empty_repository
        .send(None, &input, Some(&audit))
        .await
        .expect_err("没有启用用户时全员发送应失败");
    assert!(matches!(error, StoreError::Invalid(_)));
    assert_eq!(todo_count(&mut connection, empty_workspace).await, 0);
    assert_eq!(send_audit_count(&mut connection, empty_workspace).await, 0);

    cleanup_workspace(&mut connection, empty_workspace, &[only_disabled]).await;
    cleanup_workspace(&mut connection, workspace_id, &users).await;
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn todo_personal_queries_filters_and_completion_are_isolated_and_idempotent() {
    let database = connect_and_migrate().await;
    let mut connection = connect_pg().await;
    let workspace_id = create_workspace(&mut connection, "todo-personal").await;
    let sender = create_user(&mut connection, Some(workspace_id), "active").await;
    let alice = create_user(&mut connection, Some(workspace_id), "active").await;
    let bob = create_user(&mut connection, Some(workspace_id), "active").await;
    let users = vec![sender, alice, bob];

    let scope = WorkspaceScope::new(workspace_id);
    let repository = SysTodoRepository::new(&database, &scope);

    // 三条发给 alice，一条发给 bob，用于验证排序、筛选、计数与隔离。
    let mut alice_ids = Vec::new();
    for title in ["第一条", "第二条", "第三条"] {
        let input = send_input(
            MessageRecipients::Users(vec![alice]),
            title,
            "正文",
            MessageLevel::Info,
        );
        let outcome = repository
            .send(Some(sender), &input, None)
            .await
            .expect("发送给 alice 失败");
        alice_ids.push(outcome.todo_ids[0]);
    }
    let input = send_input(
        MessageRecipients::Users(vec![bob]),
        "给 bob",
        "正文",
        MessageLevel::Info,
    );
    let bob_outcome = repository
        .send(Some(sender), &input, None)
        .await
        .expect("发送给 bob 失败");
    let bob_todo_id = bob_outcome.todo_ids[0];

    // 列表按创建时间倒序、同时间按 ID 倒序；缺省筛选返回全部。
    let (items, total) = repository
        .list_for_recipient(alice, None, PageParams::new(None, None))
        .await
        .expect("查询 alice 待办失败");
    assert_eq!(total, 3);
    let titles: Vec<&str> = items.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, vec!["第三条", "第二条", "第一条"]);
    assert!(items.iter().all(|item| item.read_at.is_none()));
    assert!(items.iter().all(|item| item.completed_at.is_none()));

    let (page_one, total) = repository
        .list_for_recipient(alice, None, PageParams::new(Some(1), Some(2)))
        .await
        .expect("查询第一页失败");
    assert_eq!(total, 3);
    let titles: Vec<&str> = page_one.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, vec!["第三条", "第二条"]);
    let (page_two, total) = repository
        .list_for_recipient(alice, None, PageParams::new(Some(2), Some(2)))
        .await
        .expect("查询第二页失败");
    assert_eq!(total, 3);
    let titles: Vec<&str> = page_two.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, vec!["第一条"]);

    // 筛选语义：未完成 / 已完成。
    let (open_items, open_total) = repository
        .list_for_recipient(alice, Some(false), PageParams::new(None, None))
        .await
        .expect("查询未完成待办失败");
    assert_eq!(open_total, 3);
    assert_eq!(open_items.len(), 3);
    let (done_items, done_total) = repository
        .list_for_recipient(alice, Some(true), PageParams::new(None, None))
        .await
        .expect("查询已完成待办失败");
    assert_eq!(done_total, 0);
    assert!(done_items.is_empty());

    // 未完成数：各自独立。
    assert_eq!(
        repository
            .open_count_for_recipient(alice)
            .await
            .expect("查询 alice 未完成数失败"),
        3
    );
    assert_eq!(
        repository
            .open_count_for_recipient(bob)
            .await
            .expect("查询 bob 未完成数失败"),
        1
    );

    // 跨用户隔离：alice 不能完成 bob 的待办，bob 的待办保持未完成。
    let cross_user = repository
        .complete(alice, bob_todo_id)
        .await
        .expect("跨用户完成不应是存储错误");
    assert!(cross_user.is_none(), "他人待办应按不存在处理");
    assert_eq!(
        repository
            .open_count_for_recipient(bob)
            .await
            .expect("查询 bob 未完成数失败"),
        1
    );
    assert!(
        repository
            .complete(alice, next_id())
            .await
            .expect("完成不存在待办不应是存储错误")
            .is_none()
    );

    // 首次完成：未完成 → 已完成，补写已读时间，changed = true。
    let first = repository
        .complete(alice, alice_ids[0])
        .await
        .expect("完成待办失败")
        .expect("本人待办应存在");
    assert_eq!(first.id, alice_ids[0]);
    assert!(first.changed, "首次完成应标记状态变化");
    assert_eq!(
        first.read_at, first.completed_at,
        "完成即已读：未读待办的已读时间应与完成时间一致"
    );

    // 重复完成幂等：返回原值且 changed = false。
    let repeated = repository
        .complete(alice, alice_ids[0])
        .await
        .expect("重复完成待办失败")
        .expect("本人待办应存在");
    assert_eq!(repeated.id, alice_ids[0]);
    assert!(!repeated.changed, "重复完成不应再次标记状态变化");
    assert_eq!(
        repeated.completed_at, first.completed_at,
        "重复完成应返回原完成时间"
    );
    assert_eq!(repeated.read_at, first.read_at, "重复完成应返回原已读时间");

    // 完成后的计数与筛选：未完成数降为 2，筛选结果与条目状态一致。
    assert_eq!(
        repository
            .open_count_for_recipient(alice)
            .await
            .expect("查询 alice 未完成数失败"),
        2
    );
    let (open_items, open_total) = repository
        .list_for_recipient(alice, Some(false), PageParams::new(None, None))
        .await
        .expect("查询未完成待办失败");
    assert_eq!(open_total, 2);
    let titles: Vec<&str> = open_items.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, vec!["第三条", "第二条"]);
    let (done_items, done_total) = repository
        .list_for_recipient(alice, Some(true), PageParams::new(None, None))
        .await
        .expect("查询已完成待办失败");
    assert_eq!(done_total, 1);
    let completed = &done_items[0];
    assert_eq!(completed.id, alice_ids[0]);
    assert_eq!(completed.title, "第一条");
    assert_eq!(completed.completed_at, Some(first.completed_at));
    assert_eq!(completed.read_at, Some(first.read_at));

    // 已有已读时间时完成待办保留原已读时间，仅补写完成时间。
    let preset_read = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
    sqlx::query("UPDATE sys_todos SET read_at = $1 WHERE id = $2")
        .bind(preset_read)
        .bind(alice_ids[1].as_i64())
        .execute(&mut connection)
        .await
        .expect("预置已读时间失败");
    let preset_completed = repository
        .complete(alice, alice_ids[1])
        .await
        .expect("完成已读待办失败")
        .expect("本人待办应存在");
    assert!(preset_completed.changed);
    assert_eq!(
        preset_completed.read_at, preset_read,
        "已有已读时间不应被完成动作覆盖"
    );
    assert!(
        preset_completed.completed_at > preset_read,
        "完成时间应为本次完成时刻"
    );

    // 跨工作区隔离：其他工作区中同一收件人的待办互不可见、互不可完成。
    let other_workspace = create_workspace(&mut connection, "todo-other").await;
    sqlx::query("INSERT INTO sys_memberships (workspace_id, user_id) VALUES ($1, $2)")
        .bind(other_workspace.as_i64())
        .bind(alice.as_i64())
        .execute(&mut connection)
        .await
        .expect("写入其他工作区成员关系失败");
    let other_repository = SysTodoRepository::new(&database, &WorkspaceScope::new(other_workspace));
    let input = send_input(
        MessageRecipients::Users(vec![alice]),
        "其他工作区待办",
        "正文",
        MessageLevel::Info,
    );
    let other_outcome = other_repository
        .send(Some(sender), &input, None)
        .await
        .expect("其他工作区发送失败");
    let other_todo_id = other_outcome.todo_ids[0];

    let (_, default_total) = repository
        .list_for_recipient(alice, None, PageParams::new(None, None))
        .await
        .expect("查询默认工作区待办失败");
    assert_eq!(default_total, 3, "默认工作区不应看到其他工作区待办");
    let (other_items, other_total) = other_repository
        .list_for_recipient(alice, None, PageParams::new(None, None))
        .await
        .expect("查询其他工作区待办失败");
    assert_eq!(other_total, 1);
    assert_eq!(other_items[0].title, "其他工作区待办");
    assert_eq!(
        other_repository
            .open_count_for_recipient(alice)
            .await
            .expect("查询其他工作区未完成数失败"),
        1
    );
    assert!(
        repository
            .complete(alice, other_todo_id)
            .await
            .expect("跨工作区完成不应是存储错误")
            .is_none(),
        "其他工作区待办在默认工作区应按不存在处理"
    );
    assert_eq!(
        other_repository
            .open_count_for_recipient(alice)
            .await
            .expect("查询其他工作区未完成数失败"),
        1,
        "跨工作区完成失败不应改变原待办"
    );
    let other_completed = other_repository
        .complete(alice, other_todo_id)
        .await
        .expect("其他工作区完成失败")
        .expect("其他工作区待办应存在");
    assert!(other_completed.changed);
    assert_eq!(
        other_repository
            .open_count_for_recipient(alice)
            .await
            .expect("查询其他工作区未完成数失败"),
        0
    );

    // 系统路径发送：发送者为空时 sender_id / created_by 均落为空，且不写审计。
    let input = send_input(
        MessageRecipients::Users(vec![bob]),
        "系统待办",
        "系统正文",
        MessageLevel::Error,
    );
    let system_outcome = repository
        .send(None, &input, None)
        .await
        .expect("系统路径发送失败");
    let (bob_items, _) = repository
        .list_for_recipient(bob, None, PageParams::new(None, None))
        .await
        .expect("查询 bob 待办失败");
    let system_item = bob_items
        .iter()
        .find(|item| item.id == system_outcome.todo_ids[0])
        .expect("应包含系统待办");
    assert_eq!(system_item.sender_id, None);
    assert_eq!(system_item.created_by, None);
    assert_eq!(send_audit_count(&mut connection, workspace_id).await, 0);

    cleanup_workspace(&mut connection, other_workspace, &[]).await;
    cleanup_workspace(&mut connection, workspace_id, &users).await;
}
