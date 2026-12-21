//! 集成测试共用支持：内存 KV 与内存数据库，避免测试依赖 PostgreSQL。
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::Mutex;

use lingsense_core::id::SnowflakeId;
use lingsense_core::kv::{KvError, KvStore};
use lingsense_core::message::{MessageSendError, MessageSender, RecipientInput, SendMessageResult};
use lingsense_core::script_context::ScriptDataScope;
use lingsense_core::script_db::{ScriptDb, ScriptDbError, ScriptScopeTarget, ScriptSqlBatch};
use serde_json::Value;

/// 内存 KV。
#[derive(Default)]
pub struct MemoryKv {
    values: Mutex<HashMap<(SnowflakeId, String, String), Value>>,
}

impl KvStore for MemoryKv {
    fn get(
        &self,
        workspace_id: SnowflakeId,
        package_id: &str,
        key: &str,
    ) -> Result<Option<Value>, KvError> {
        Ok(self
            .values
            .lock()
            .expect("kv lock")
            .get(&(workspace_id, package_id.to_owned(), key.to_owned()))
            .cloned())
    }

    fn set(
        &self,
        workspace_id: SnowflakeId,
        package_id: &str,
        key: &str,
        value: Value,
    ) -> Result<(), KvError> {
        self.values
            .lock()
            .expect("kv lock")
            .insert((workspace_id, package_id.to_owned(), key.to_owned()), value);
        Ok(())
    }

    fn delete(
        &self,
        workspace_id: SnowflakeId,
        package_id: &str,
        key: &str,
    ) -> Result<bool, KvError> {
        Ok(self
            .values
            .lock()
            .expect("kv lock")
            .remove(&(workspace_id, package_id.to_owned(), key.to_owned()))
            .is_some())
    }

    fn list(
        &self,
        workspace_id: SnowflakeId,
        package_id: &str,
        prefix: Option<&str>,
    ) -> Result<Vec<String>, KvError> {
        let prefix = prefix.unwrap_or_default();
        let mut keys: Vec<String> = self
            .values
            .lock()
            .expect("kv lock")
            .keys()
            .filter(|(workspace, package, key)| {
                *workspace == workspace_id && package == package_id && key.starts_with(prefix)
            })
            .map(|(_, _, key)| key.clone())
            .collect();
        keys.sort();
        Ok(keys)
    }
}

/// 一次消息发送调用记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedMessageSend {
    /// 工作区 ID。
    pub workspace_id: SnowflakeId,
    /// 发送者用户 ID。
    pub sender_id: Option<SnowflakeId>,
    /// 收件人范围。
    pub recipients: RecipientInput,
    /// 标题。
    pub title: String,
    /// 正文。
    pub content: String,
    /// 级别；未传入时为 `None`。
    pub level: Option<String>,
}

/// 内存消息发送替身：记录调用并按收件人数返回确定性消息 ID。
pub struct MemoryMessageSender {
    calls: Mutex<Vec<RecordedMessageSend>>,
    failure: Mutex<Option<String>>,
    next_id: Mutex<i64>,
}

impl Default for MemoryMessageSender {
    fn default() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            failure: Mutex::new(None),
            next_id: Mutex::new(1_000),
        }
    }
}

impl MemoryMessageSender {
    /// 记录到的全部发送调用。
    pub fn calls(&self) -> Vec<RecordedMessageSend> {
        self.calls.lock().expect("message sender lock").clone()
    }

    /// 设置或清除下一次发送返回的失败说明。
    pub fn set_failure(&self, message: Option<&str>) {
        *self.failure.lock().expect("message sender lock") = message.map(str::to_owned);
    }
}

impl MessageSender for MemoryMessageSender {
    fn send(
        &self,
        workspace_id: SnowflakeId,
        sender_id: Option<SnowflakeId>,
        recipients: RecipientInput,
        title: &str,
        content: &str,
        level: Option<&str>,
    ) -> Result<SendMessageResult, MessageSendError> {
        self.calls
            .lock()
            .expect("message sender lock")
            .push(RecordedMessageSend {
                workspace_id,
                sender_id,
                recipients: recipients.clone(),
                title: title.to_owned(),
                content: content.to_owned(),
                level: level.map(str::to_owned),
            });
        if let Some(message) = self.failure.lock().expect("message sender lock").clone() {
            return Err(MessageSendError::new(message));
        }
        let recipient_count = match &recipients {
            RecipientInput::All => 2,
            RecipientInput::Users(ids) => ids.len(),
        };
        let mut next_id = self.next_id.lock().expect("message sender lock");
        let mut message_ids = Vec::with_capacity(recipient_count);
        for _ in 0..recipient_count {
            message_ids.push(SnowflakeId::from_raw(*next_id));
            *next_id += 1;
        }
        Ok(SendMessageResult {
            recipient_count,
            message_ids,
        })
    }
}

/// 一条带数据范围的调用记录：SQL、参数、范围目标与范围。
pub type ScopedDbCall = (String, Vec<Value>, ScriptScopeTarget, ScriptDataScope);

/// 内存脚本数据库：记录装载期 SQL 批次与运行期查询/写入调用。
#[derive(Default)]
pub struct MemoryDb {
    applied: Mutex<Vec<Vec<ScriptSqlBatch>>>,
    queries: Mutex<Vec<(String, Vec<Value>)>>,
    scoped_queries: Mutex<Vec<ScopedDbCall>>,
    execs: Mutex<Vec<(String, Vec<Value>)>>,
    scoped_execs: Mutex<Vec<ScopedDbCall>>,
    failure: Mutex<Option<String>>,
}

impl MemoryDb {
    /// 记录到的全部装载期 SQL 批次调用。
    pub fn applied(&self) -> Vec<Vec<ScriptSqlBatch>> {
        self.applied.lock().expect("memory db lock").clone()
    }

    /// 记录到的查询调用（SQL 与参数）。
    pub fn queries(&self) -> Vec<(String, Vec<Value>)> {
        self.queries.lock().expect("memory db lock").clone()
    }

    /// 记录到的带数据范围查询调用（SQL、参数、范围目标与范围）。
    pub fn scoped_queries(&self) -> Vec<ScopedDbCall> {
        self.scoped_queries.lock().expect("memory db lock").clone()
    }

    /// 记录到的写入调用（SQL 与参数）。
    pub fn execs(&self) -> Vec<(String, Vec<Value>)> {
        self.execs.lock().expect("memory db lock").clone()
    }

    /// 记录到的带数据范围写入调用（SQL、参数、范围目标与范围）。
    pub fn scoped_execs(&self) -> Vec<ScopedDbCall> {
        self.scoped_execs.lock().expect("memory db lock").clone()
    }

    /// 设置或清除下一次装载期执行返回的失败说明。
    pub fn set_failure(&self, message: Option<&str>) {
        *self.failure.lock().expect("memory db lock") = message.map(str::to_owned);
    }
}

impl ScriptDb for MemoryDb {
    fn apply_scripts(&self, batches: &[ScriptSqlBatch]) -> Result<(), ScriptDbError> {
        if let Some(message) = self.failure.lock().expect("memory db lock").clone() {
            return Err(ScriptDbError::new(message));
        }
        self.applied
            .lock()
            .expect("memory db lock")
            .push(batches.to_vec());
        Ok(())
    }

    fn query(&self, sql: &str, params: &[Value]) -> Result<Value, ScriptDbError> {
        self.queries
            .lock()
            .expect("memory db lock")
            .push((sql.to_owned(), params.to_vec()));
        Ok(serde_json::json!([
            { "sql": sql, "params": params }
        ]))
    }

    fn query_scoped(
        &self,
        sql: &str,
        params: &[Value],
        target: &ScriptScopeTarget,
        scope: &ScriptDataScope,
    ) -> Result<Value, ScriptDbError> {
        self.scoped_queries.lock().expect("memory db lock").push((
            sql.to_owned(),
            params.to_vec(),
            target.clone(),
            scope.clone(),
        ));
        Ok(serde_json::json!([
            { "sql": sql, "params": params }
        ]))
    }

    fn exec(&self, sql: &str, params: &[Value]) -> Result<u64, ScriptDbError> {
        self.execs
            .lock()
            .expect("memory db lock")
            .push((sql.to_owned(), params.to_vec()));
        Ok(3)
    }

    fn exec_scoped(
        &self,
        sql: &str,
        params: &[Value],
        target: &ScriptScopeTarget,
        scope: &ScriptDataScope,
    ) -> Result<u64, ScriptDbError> {
        self.scoped_execs.lock().expect("memory db lock").push((
            sql.to_owned(),
            params.to_vec(),
            target.clone(),
            scope.clone(),
        ));
        Ok(3)
    }
}
