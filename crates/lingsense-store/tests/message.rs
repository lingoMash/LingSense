//! 站内消息仓储集成测试：收件人解析、原子落库、个人查询与跨用户/跨工作区隔离。
//!
//! 默认忽略，需要本地 PostgreSQL：
//! `DATABASE_URL=postgres://lemon:lemon@localhost:5432/lingsense \
//!  cargo test -p lingsense-store --test message -- --ignored`

use std::sync::OnceLock;

use lingsense_core::id::{IdGenerator, SnowflakeId};
use lingsense_core::message::{MessageLevel, MessageRecipients, SendMessageInput};
use lingsense_core::page::PageParams;
use lingsense_store::{Database, StoreError, SysMessageRepository, WorkspaceScope};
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
         VALUES ($1, $2, '消息测试用户', 'test', $3)",
    )
    .bind(user_id.as_i64())
    .bind(format!("msg-test-{user_id}"))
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
    sqlx::query("DELETE FROM sys_messages WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .execute(&mut *connection)
        .await
        .expect("清理测试消息失败");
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

async fn message_count(connection: &mut PgConnection, workspace_id: SnowflakeId) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM sys_messages WHERE workspace_id = $1")
        .bind(workspace_id.as_i64())
        .fetch_one(connection)
        .await
        .expect("查询消息数量失败")
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn message_send_resolves_recipients_and_persists_atomically() {
    let database = connect_and_migrate().await;
    let mut connection = connect_pg().await;
    let workspace_id = create_workspace(&mut connection, "message-send").await;
    let sender = create_user(&mut connection, Some(workspace_id), "active").await;
    let active_b = create_user(&mut connection, Some(workspace_id), "active").await;
    let active_a = create_user(&mut connection, Some(workspace_id), "active").await;
    let disabled = create_user(&mut connection, Some(workspace_id), "disabled").await;
    let outsider = create_user(&mut connection, None, "active").await;
    let mut users = vec![sender, active_b, active_a, disabled, outsider];

    let scope = WorkspaceScope::new(workspace_id);
    let repository = SysMessageRepository::new(&database, &scope);

    // 全员发送：只包含启用成员，按用户 ID 升序；发送者本人也在启用成员内。
    let outcome = repository
        .send(
            Some(sender),
            &send_input(
                MessageRecipients::All,
                "全员通知",
                "请查看正文",
                MessageLevel::Warning,
            ),
        )
        .await
        .expect("全员发送失败");
    let mut expected: Vec<SnowflakeId> = vec![sender, active_b, active_a];
    expected.sort();
    assert_eq!(
        outcome.recipients, expected,
        "全员应按用户 ID 升序快照启用成员"
    );
    assert_eq!(outcome.message_ids.len(), 3);

    for (index, recipient_id) in outcome.recipients.iter().enumerate() {
        let (items, total) = repository
            .list_for_recipient(*recipient_id, false, PageParams::new(None, None))
            .await
            .expect("查询收件人消息失败");
        assert_eq!(total, 1, "每位启用成员应收到一条消息");
        let message = &items[0];
        assert_eq!(message.id, outcome.message_ids[index]);
        assert_eq!(message.title, "全员通知");
        assert_eq!(message.content, "请查看正文");
        assert_eq!(message.level, "warning");
        assert_eq!(message.sender_id, Some(sender));
        assert_eq!(message.created_by, Some(sender));
        assert!(message.read_at.is_none());
        assert_eq!(message.recipient_id, *recipient_id);
    }
    for excluded in [disabled, outsider] {
        let (_, total) = repository
            .list_for_recipient(excluded, false, PageParams::new(None, None))
            .await
            .expect("查询未投递用户失败");
        assert_eq!(total, 0, "停用或非成员用户不应看到全员消息");
    }

    // 快照语义：发送后新加入的启用成员看不到这次历史消息。
    let late = create_user(&mut connection, Some(workspace_id), "active").await;
    users.push(late);
    let (_, total) = repository
        .list_for_recipient(late, false, PageParams::new(None, None))
        .await
        .expect("查询新成员消息失败");
    assert_eq!(total, 0, "新加入成员不应看到发送前的历史消息");

    // 指定用户：重复 ID 去重并保留首次出现顺序。
    let outcome = repository
        .send(
            Some(sender),
            &send_input(
                MessageRecipients::Users(vec![active_b, active_a, active_b]),
                "指定消息",
                "点对点正文",
                MessageLevel::Success,
            ),
        )
        .await
        .expect("指定用户发送失败");
    assert_eq!(outcome.recipients, vec![active_b, active_a]);
    assert_eq!(outcome.message_ids.len(), 2);

    assert_eq!(message_count(&mut connection, workspace_id).await, 5);

    // 指定用户校验失败：任一非法用户都整批失败，不留下任何部分记录。
    let missing = next_id();
    let invalid_batches = [
        MessageRecipients::Users(Vec::new()),
        MessageRecipients::Users(vec![active_a, outsider]),
        MessageRecipients::Users(vec![active_a, disabled]),
        MessageRecipients::Users(vec![active_a, missing]),
    ];
    for recipients in invalid_batches {
        let error = repository
            .send(
                Some(sender),
                &send_input(recipients.clone(), "非法批次", "正文", MessageLevel::Info),
            )
            .await
            .expect_err("非法收件人批次应失败");
        assert!(
            matches!(error, StoreError::Invalid(_)),
            "用例：{recipients:?}，错误：{error:?}"
        );
        assert_eq!(
            message_count(&mut connection, workspace_id).await,
            5,
            "失败批次不应留下任何消息：{recipients:?}"
        );
    }

    // 写入失败整体回滚：发送者外键不存在导致插入失败，不留下部分记录。
    let error = repository
        .send(
            Some(next_id()),
            &send_input(
                MessageRecipients::Users(vec![active_a, active_b]),
                "写入失败批次",
                "正文",
                MessageLevel::Error,
            ),
        )
        .await
        .expect_err("写入失败应向上返回");
    assert!(
        matches!(error, StoreError::Conflict(_) | StoreError::Database(_)),
        "写入失败应映射为存储错误：{error:?}"
    );
    assert_eq!(
        message_count(&mut connection, workspace_id).await,
        5,
        "写入失败后不应留下部分记录"
    );

    // 无启用用户的工作区：全员发送报错且无记录。
    let empty_workspace = create_workspace(&mut connection, "message-empty").await;
    let only_disabled = create_user(&mut connection, Some(empty_workspace), "disabled").await;
    let empty_repository =
        SysMessageRepository::new(&database, &WorkspaceScope::new(empty_workspace));
    let error = empty_repository
        .send(
            None,
            &send_input(
                MessageRecipients::All,
                "空工作区",
                "正文",
                MessageLevel::Info,
            ),
        )
        .await
        .expect_err("没有启用用户时全员发送应失败");
    assert!(matches!(error, StoreError::Invalid(_)));
    assert_eq!(
        message_count(&mut connection, empty_workspace).await,
        0,
        "失败发送不应写入消息"
    );

    cleanup_workspace(&mut connection, empty_workspace, &[only_disabled]).await;
    cleanup_workspace(&mut connection, workspace_id, &users).await;
}

#[tokio::test]
#[ignore = "需要本地 PostgreSQL"]
async fn message_personal_queries_and_read_state_are_isolated_and_idempotent() {
    let database = connect_and_migrate().await;
    let mut connection = connect_pg().await;
    let workspace_id = create_workspace(&mut connection, "message-personal").await;
    let sender = create_user(&mut connection, Some(workspace_id), "active").await;
    let alice = create_user(&mut connection, Some(workspace_id), "active").await;
    let bob = create_user(&mut connection, Some(workspace_id), "active").await;
    let users = vec![sender, alice, bob];

    let scope = WorkspaceScope::new(workspace_id);
    let repository = SysMessageRepository::new(&database, &scope);

    // 三条发给 alice，一条发给 bob，用于验证排序、筛选与隔离。
    let mut alice_ids = Vec::new();
    for title in ["第一条", "第二条", "第三条"] {
        let outcome = repository
            .send(
                Some(sender),
                &send_input(
                    MessageRecipients::Users(vec![alice]),
                    title,
                    "正文",
                    MessageLevel::Info,
                ),
            )
            .await
            .expect("发送给 alice 失败");
        alice_ids.push(outcome.message_ids[0]);
    }
    let bob_outcome = repository
        .send(
            Some(sender),
            &send_input(
                MessageRecipients::Users(vec![bob]),
                "给 bob",
                "正文",
                MessageLevel::Info,
            ),
        )
        .await
        .expect("发送给 bob 失败");
    let bob_message_id = bob_outcome.message_ids[0];

    // 列表按创建时间倒序、同时间按 ID 倒序。
    let (items, total) = repository
        .list_for_recipient(alice, false, PageParams::new(None, None))
        .await
        .expect("查询 alice 消息失败");
    assert_eq!(total, 3);
    let titles: Vec<&str> = items.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, vec!["第三条", "第二条", "第一条"]);
    assert!(items.iter().all(|item| item.read_at.is_none()));

    let (page_one, total) = repository
        .list_for_recipient(alice, false, PageParams::new(Some(1), Some(2)))
        .await
        .expect("查询第一页失败");
    assert_eq!(total, 3);
    let titles: Vec<&str> = page_one.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, vec!["第三条", "第二条"]);
    let (page_two, total) = repository
        .list_for_recipient(alice, false, PageParams::new(Some(2), Some(2)))
        .await
        .expect("查询第二页失败");
    assert_eq!(total, 3);
    let titles: Vec<&str> = page_two.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, vec!["第一条"]);

    // 未读数：各自独立。
    assert_eq!(
        repository
            .unread_count_for_recipient(alice)
            .await
            .expect("查询 alice 未读数失败"),
        3
    );
    assert_eq!(
        repository
            .unread_count_for_recipient(bob)
            .await
            .expect("查询 bob 未读数失败"),
        1
    );

    // 跨用户隔离：alice 不能标记 bob 的消息，bob 的消息保持未读。
    let cross_user = repository
        .mark_read(alice, bob_message_id)
        .await
        .expect("跨用户标记不应是存储错误");
    assert!(cross_user.is_none(), "他人消息应按不存在处理");
    assert_eq!(
        repository
            .unread_count_for_recipient(bob)
            .await
            .expect("查询 bob 未读数失败"),
        1
    );
    assert!(
        repository
            .mark_read(alice, next_id())
            .await
            .expect("标记不存在消息不应是存储错误")
            .is_none()
    );

    // 单条已读幂等：重复标记返回原已读时间。
    let first_read = repository
        .mark_read(alice, alice_ids[0])
        .await
        .expect("标记已读失败")
        .expect("本人消息应存在");
    assert_eq!(first_read.id, alice_ids[0]);
    let repeated = repository
        .mark_read(alice, alice_ids[0])
        .await
        .expect("重复标记已读失败")
        .expect("本人消息应存在");
    assert_eq!(
        repeated.read_at, first_read.read_at,
        "重复标记应返回原已读时间"
    );

    assert_eq!(
        repository
            .unread_count_for_recipient(alice)
            .await
            .expect("查询 alice 未读数失败"),
        2
    );
    let (unread_items, unread_total) = repository
        .list_for_recipient(alice, true, PageParams::new(None, None))
        .await
        .expect("查询未读列表失败");
    assert_eq!(unread_total, 2);
    let titles: Vec<&str> = unread_items
        .iter()
        .map(|item| item.title.as_str())
        .collect();
    assert_eq!(titles, vec!["第三条", "第二条"]);

    let (all_items, _) = repository
        .list_for_recipient(alice, false, PageParams::new(None, None))
        .await
        .expect("查询全部列表失败");
    let read_item = all_items
        .iter()
        .find(|item| item.id == alice_ids[0])
        .expect("应包含已读消息");
    assert_eq!(read_item.read_at, Some(first_read.read_at));

    // 全部已读：返回实际更新条数，重复调用为 0。
    let updated = repository
        .mark_all_read(alice)
        .await
        .expect("全部标记已读失败");
    assert_eq!(updated, 2);
    assert_eq!(
        repository
            .unread_count_for_recipient(alice)
            .await
            .expect("查询 alice 未读数失败"),
        0
    );
    let (_, unread_total) = repository
        .list_for_recipient(alice, true, PageParams::new(None, None))
        .await
        .expect("查询未读列表失败");
    assert_eq!(unread_total, 0);
    assert_eq!(
        repository
            .mark_all_read(alice)
            .await
            .expect("重复全部标记已读失败"),
        0
    );

    // 系统路径发送：发送者为空时 sender_id / created_by 均落为空。
    let system_outcome = repository
        .send(
            None,
            &send_input(
                MessageRecipients::Users(vec![bob]),
                "系统消息",
                "系统正文",
                MessageLevel::Error,
            ),
        )
        .await
        .expect("系统路径发送失败");
    let (bob_items, _) = repository
        .list_for_recipient(bob, false, PageParams::new(None, None))
        .await
        .expect("查询 bob 消息失败");
    let system_item = bob_items
        .iter()
        .find(|item| item.id == system_outcome.message_ids[0])
        .expect("应包含系统消息");
    assert_eq!(system_item.sender_id, None);
    assert_eq!(system_item.created_by, None);

    // 跨工作区隔离：其他工作区中同一收件人的消息互不可见、互不可标记。
    let other_workspace = create_workspace(&mut connection, "message-other").await;
    sqlx::query("INSERT INTO sys_memberships (workspace_id, user_id) VALUES ($1, $2)")
        .bind(other_workspace.as_i64())
        .bind(alice.as_i64())
        .execute(&mut connection)
        .await
        .expect("写入其他工作区成员关系失败");
    let other_repository =
        SysMessageRepository::new(&database, &WorkspaceScope::new(other_workspace));
    let other_outcome = other_repository
        .send(
            Some(sender),
            &send_input(
                MessageRecipients::Users(vec![alice]),
                "其他工作区消息",
                "正文",
                MessageLevel::Info,
            ),
        )
        .await
        .expect("其他工作区发送失败");
    let other_message_id = other_outcome.message_ids[0];

    let (_, default_total) = repository
        .list_for_recipient(alice, false, PageParams::new(None, None))
        .await
        .expect("查询默认工作区消息失败");
    assert_eq!(default_total, 3, "默认工作区不应看到其他工作区消息");
    let (other_items, other_total) = other_repository
        .list_for_recipient(alice, false, PageParams::new(None, None))
        .await
        .expect("查询其他工作区消息失败");
    assert_eq!(other_total, 1);
    assert_eq!(other_items[0].title, "其他工作区消息");
    assert_eq!(
        other_repository
            .unread_count_for_recipient(alice)
            .await
            .expect("查询其他工作区未读数失败"),
        1
    );
    assert!(
        repository
            .mark_read(alice, other_message_id)
            .await
            .expect("跨工作区标记不应是存储错误")
            .is_none(),
        "其他工作区消息在默认工作区应按不存在处理"
    );
    assert_eq!(
        other_repository
            .unread_count_for_recipient(alice)
            .await
            .expect("查询其他工作区未读数失败"),
        1,
        "跨工作区标记失败不应改变原消息"
    );

    cleanup_workspace(&mut connection, other_workspace, &[]).await;
    cleanup_workspace(&mut connection, workspace_id, &users).await;
}
