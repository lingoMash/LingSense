//! 内置定时任务处理器：注册表与契约。
//!
//! 处理器承载内置 Rust 服务入口（如模型批量巡检）。注册只描述能力、不产生授权，
//! 与内置工具注册表保持同一风格。

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};
use std::time::Instant;

use async_trait::async_trait;
use lingsense_core::id::SnowflakeId;
use serde_json::Value;

/// 内置任务执行上下文。
#[derive(Debug, Clone)]
pub struct ScheduleTaskContext {
    /// 运行台账 ID。
    pub run_id: SnowflakeId,
    /// 所属任务 ID。
    pub schedule_id: SnowflakeId,
    /// 所属工作区。
    pub workspace_id: SnowflakeId,
    /// 截止时间；任务未设置超时且处理器未提供默认值时为空。
    pub deadline: Option<Instant>,
}

/// 内置任务执行失败。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ScheduleTaskError {
    /// 稳定错误码（小写字母开头，可含数字、`_`、`-`、`.`），写入运行台账。
    pub code: String,
    /// 失败说明。
    pub message: String,
}

impl ScheduleTaskError {
    /// 以错误码与说明构造失败。
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

/// 内置定时任务处理器契约。
#[async_trait]
pub trait BuiltinScheduleTask: Send + Sync {
    /// 稳定任务 ID（小写字母开头，可含数字、`_`、`-`、`.`，最长 64 字符）。
    fn id(&self) -> &'static str;

    /// 中文名称。
    fn name(&self) -> &'static str;

    /// 英文名称。
    fn name_en(&self) -> &'static str;

    /// 中文说明。
    fn description(&self) -> &'static str;

    /// 英文说明。
    fn description_en(&self) -> &'static str;

    /// 默认超时秒数；任务未设置 `timeout_seconds` 时使用。
    fn default_timeout_seconds(&self) -> u64 {
        300
    }

    /// 校验任务参数；默认只接受 JSON 对象。
    fn validate_args(&self, args: &Value) -> Result<(), String> {
        if args.is_object() {
            Ok(())
        } else {
            Err("task args must be a JSON object".to_owned())
        }
    }

    /// 执行任务并返回结果 JSON。
    async fn execute(
        &self,
        ctx: ScheduleTaskContext,
        args: Value,
    ) -> Result<Value, ScheduleTaskError>;
}

/// 内置任务注册表；启动时登记，运行期只读。
#[derive(Default)]
pub struct BuiltinScheduleTaskRegistry {
    tasks: RwLock<BTreeMap<String, Arc<dyn BuiltinScheduleTask>>>,
}

impl BuiltinScheduleTaskRegistry {
    /// 创建空注册表。
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记处理器；ID 非法或重复时返回错误。
    pub fn register(&self, task: Arc<dyn BuiltinScheduleTask>) -> Result<(), String> {
        let id = task.id();
        if !valid_task_id(id) {
            return Err(format!("invalid builtin schedule task id `{id}`"));
        }
        let mut tasks = self
            .tasks
            .write()
            .map_err(|_| "builtin schedule task registry lock poisoned".to_owned())?;
        if tasks.contains_key(id) {
            return Err(format!(
                "builtin schedule task `{id}` is already registered"
            ));
        }
        tasks.insert(id.to_owned(), task);
        Ok(())
    }

    /// 按 ID 获取处理器。
    pub fn get(&self, id: &str) -> Option<Arc<dyn BuiltinScheduleTask>> {
        self.tasks
            .read()
            .ok()
            .and_then(|tasks| tasks.get(id).cloned())
    }

    /// 列出全部处理器（按 ID 升序）。
    pub fn list(&self) -> Vec<Arc<dyn BuiltinScheduleTask>> {
        self.tasks
            .read()
            .map(|tasks| tasks.values().cloned().collect())
            .unwrap_or_default()
    }
}

/// 内置任务 ID 是否合法：小写 ASCII 字母开头，允许数字与 `_`、`-`、`.`，最长 64 字符。
fn valid_task_id(id: &str) -> bool {
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_lowercase()
        && id.len() <= 64
        && id.chars().all(|ch| {
            ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '_' | '-' | '.')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct EchoTask;

    #[async_trait]
    impl BuiltinScheduleTask for EchoTask {
        fn id(&self) -> &'static str {
            "demo.echo_task"
        }

        fn name(&self) -> &'static str {
            "回显任务"
        }

        fn name_en(&self) -> &'static str {
            "Echo task"
        }

        fn description(&self) -> &'static str {
            "原样返回参数"
        }

        fn description_en(&self) -> &'static str {
            "Returns args as result"
        }

        async fn execute(
            &self,
            _ctx: ScheduleTaskContext,
            args: Value,
        ) -> Result<Value, ScheduleTaskError> {
            Ok(args)
        }
    }

    #[test]
    fn registers_lists_and_finds_tasks() {
        let registry = BuiltinScheduleTaskRegistry::new();
        registry.register(Arc::new(EchoTask)).expect("注册应成功");
        let fetched = registry
            .get("demo.echo_task")
            .expect("应能按 ID 找到处理器");
        assert_eq!(fetched.id(), "demo.echo_task");
        assert_eq!(fetched.default_timeout_seconds(), 300);
        assert!(fetched.validate_args(&serde_json::json!({})).is_ok());
        assert!(fetched.validate_args(&serde_json::json!([])).is_err());

        let duplicate = registry.register(Arc::new(EchoTask));
        assert!(duplicate.is_err(), "重复 ID 不应重复登记");
        assert_eq!(registry.list().len(), 1);
        assert!(registry.get("missing").is_none());
    }

    struct BadIdTask(&'static str);

    #[async_trait]
    impl BuiltinScheduleTask for BadIdTask {
        fn id(&self) -> &'static str {
            self.0
        }

        fn name(&self) -> &'static str {
            "非法任务"
        }

        fn name_en(&self) -> &'static str {
            "Invalid task"
        }

        fn description(&self) -> &'static str {
            "ID 非法"
        }

        fn description_en(&self) -> &'static str {
            "Invalid id"
        }

        async fn execute(
            &self,
            _ctx: ScheduleTaskContext,
            _args: Value,
        ) -> Result<Value, ScheduleTaskError> {
            Ok(Value::Null)
        }
    }

    #[test]
    fn rejects_invalid_task_ids() {
        let long_id = "a".repeat(65);
        for id in ["", "Echo", ".dot", "with space", long_id.as_str()] {
            assert!(!valid_task_id(id), "ID 应被拒绝：`{id}`");
        }
        for id in ["echo", "model.batch_probe", "demo-task_1"] {
            assert!(valid_task_id(id), "ID 应被接受：`{id}`");
        }
        let registry = BuiltinScheduleTaskRegistry::new();
        assert!(registry.register(Arc::new(BadIdTask("Bad"))).is_err());
        assert!(registry.list().is_empty());
    }

    #[test]
    fn task_error_displays_message() {
        let error = ScheduleTaskError::new("probe_failed", "upstream unavailable");
        assert_eq!(error.to_string(), "upstream unavailable");
        assert_eq!(error.code, "probe_failed");
    }
}
