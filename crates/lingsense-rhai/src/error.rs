//! 脚本运行时的可判别错误。
//!
//! 加载期错误在启动时直接中止；调用期错误由 API 映射为统一错误信封。错误文本只面向
//! 运维与脚本作者，不包含密钥或宿主路径以外的敏感信息。

use std::path::PathBuf;

use lingsense_core::script_source::ScriptPackageSourceError;
use serde_json::{Value, json};

/// 脚本错误类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptErrorKind {
    /// 清单或目录结构非法。
    Manifest,
    /// 脚本 ID 重复。
    DuplicateId,
    /// 依赖缺失。
    DependencyMissing,
    /// 依赖成环。
    DependencyCycle,
    /// 系统脚本依赖了非系统脚本。
    SystemDependency,
    /// 编译失败。
    Compile,
    /// 入口函数缺失或签名不符。
    EntryMissing,
    /// 运行期脚本错误。
    Runtime,
    /// 超时。
    Timeout,
    /// 脚本不存在。
    NotFound,
    /// 未暴露给当前通道。
    NotExposed,
    /// 未声明跨脚本依赖。
    NotDeclared,
    /// 跨脚本调用深度超限。
    CallDepth,
    /// 跨脚本调用次数超限。
    CallLimit,
    /// 输出超过内联上限。
    OutputTooLarge,
    /// 未声明 KV 权限。
    KvDenied,
    /// 菜单/页面注册冲突。
    Ui,
    /// 文件读取失败。
    Io,
    /// KV 基础设施不可用或失败。
    Kv,
    /// 脚本 SQL 执行或数据库访问失败。
    Sql,
    /// 运行时尚未装载。
    Unavailable,
}

impl ScriptErrorKind {
    /// 稳定的机器可读标识。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manifest => "manifest",
            Self::DuplicateId => "duplicate_id",
            Self::DependencyMissing => "dependency_missing",
            Self::DependencyCycle => "dependency_cycle",
            Self::SystemDependency => "system_dependency",
            Self::Compile => "compile",
            Self::EntryMissing => "entry_missing",
            Self::Runtime => "runtime",
            Self::Timeout => "timeout",
            Self::NotFound => "not_found",
            Self::NotExposed => "not_exposed",
            Self::NotDeclared => "not_declared",
            Self::CallDepth => "call_depth",
            Self::CallLimit => "call_limit",
            Self::OutputTooLarge => "output_too_large",
            Self::KvDenied => "kv_denied",
            Self::Ui => "ui",
            Self::Io => "io",
            Self::Kv => "kv",
            Self::Sql => "sql",
            Self::Unavailable => "unavailable",
        }
    }
}

/// 脚本运行时错误。
#[derive(Debug, thiserror::Error)]
pub enum ScriptError {
    /// 清单解析或校验失败。
    #[error("script manifest is invalid at {path}: {message}")]
    Manifest {
        /// 清单路径。
        path: PathBuf,
        /// 校验说明。
        message: String,
    },
    /// 脚本 ID 重复。
    #[error("script id `{id}` is declared more than once")]
    DuplicateId {
        /// 重复的脚本 ID。
        id: String,
    },
    /// 依赖缺失。
    #[error("script `{script}` requires missing script `{missing}`")]
    DependencyMissing {
        /// 声明依赖的脚本。
        script: String,
        /// 缺失的被依赖脚本。
        missing: String,
    },
    /// 依赖成环。
    #[error("script dependency cycle: {chain}")]
    DependencyCycle {
        /// 环上的脚本 ID 链。
        chain: String,
    },
    /// 系统脚本依赖非系统脚本。
    #[error("system script `{script}` cannot require non-system script `{dependency}`")]
    SystemDependency {
        /// 系统脚本。
        script: String,
        /// 被依赖的非系统脚本。
        dependency: String,
    },
    /// 编译失败。
    #[error("script `{script}` failed to compile: {message}")]
    Compile {
        /// 脚本 ID。
        script: String,
        /// 编译器说明（含行列）。
        message: String,
    },
    /// 入口函数缺失或签名不符。
    #[error("script `{script}` entry `{entry}` must be declared as `fn {entry}(ctx, args)`")]
    EntryMissing {
        /// 脚本 ID。
        script: String,
        /// 入口函数名。
        entry: String,
    },
    /// 运行期错误。
    #[error("script `{script}` failed: {message}")]
    Runtime {
        /// 脚本 ID。
        script: String,
        /// 错误说明。
        message: String,
        /// 出错位置（行:列）；未知时为空。
        position: Option<String>,
    },
    /// 执行超时。
    #[error("script `{script}` timed out after {timeout_ms}ms")]
    Timeout {
        /// 脚本 ID。
        script: String,
        /// 超时阈值。
        timeout_ms: u64,
    },
    /// 脚本不存在。
    #[error("script `{id}` not found")]
    NotFound {
        /// 脚本 ID。
        id: String,
    },
    /// 通道未开放。
    #[error("script `{script}` is not exposed to channel `{channel}`")]
    NotExposed {
        /// 脚本 ID。
        script: String,
        /// 通道名。
        channel: String,
    },
    /// 未声明跨脚本依赖。
    #[error("script `{script}` did not declare dependency on `{target}`")]
    NotDeclared {
        /// 调用方脚本。
        script: String,
        /// 目标脚本。
        target: String,
    },
    /// 跨脚本调用深度超限。
    #[error("script `{script}` exceeded max call depth {max}")]
    CallDepth {
        /// 当前脚本。
        script: String,
        /// 深度上限。
        max: usize,
    },
    /// 跨脚本调用次数超限。
    #[error("script `{script}` exceeded max call count {max}")]
    CallLimit {
        /// 当前脚本。
        script: String,
        /// 次数上限。
        max: usize,
    },
    /// 输出超过内联上限。
    #[error("script `{script}` output is {bytes} bytes, exceeding {max} bytes")]
    OutputTooLarge {
        /// 脚本 ID。
        script: String,
        /// 实际字节数。
        bytes: usize,
        /// 内联上限。
        max: usize,
    },
    /// 未声明 KV 权限。
    #[error("script `{script}` did not declare the `kv` permission")]
    KvDenied {
        /// 脚本 ID。
        script: String,
    },
    /// 菜单或页面注册冲突。
    #[error("script ui registration failed: {message}")]
    Ui {
        /// 冲突说明。
        message: String,
    },
    /// 文件读取失败。
    #[error("script `{script}` failed to read {path}: {message}")]
    Io {
        /// 脚本 ID。
        script: String,
        /// 文件路径。
        path: PathBuf,
        /// 失败原因。
        message: String,
    },
    /// KV 调用失败。
    #[error("script `{script}` kv call failed: {message}")]
    Kv {
        /// 脚本 ID。
        script: String,
        /// 失败原因。
        message: String,
    },
    /// 脚本 SQL 执行或数据库访问失败。
    #[error("script SQL failed: {message}")]
    Sql {
        /// 失败原因（含出错脚本标识）。
        message: String,
    },
    /// 运行时未装载。
    #[error("script runtime is unavailable: {message}")]
    Unavailable {
        /// 说明。
        message: String,
    },
}

impl ScriptError {
    /// 错误类别。
    pub fn kind(&self) -> ScriptErrorKind {
        match self {
            Self::Manifest { .. } => ScriptErrorKind::Manifest,
            Self::DuplicateId { .. } => ScriptErrorKind::DuplicateId,
            Self::DependencyMissing { .. } => ScriptErrorKind::DependencyMissing,
            Self::DependencyCycle { .. } => ScriptErrorKind::DependencyCycle,
            Self::SystemDependency { .. } => ScriptErrorKind::SystemDependency,
            Self::Compile { .. } => ScriptErrorKind::Compile,
            Self::EntryMissing { .. } => ScriptErrorKind::EntryMissing,
            Self::Runtime { .. } => ScriptErrorKind::Runtime,
            Self::Timeout { .. } => ScriptErrorKind::Timeout,
            Self::NotFound { .. } => ScriptErrorKind::NotFound,
            Self::NotExposed { .. } => ScriptErrorKind::NotExposed,
            Self::NotDeclared { .. } => ScriptErrorKind::NotDeclared,
            Self::CallDepth { .. } => ScriptErrorKind::CallDepth,
            Self::CallLimit { .. } => ScriptErrorKind::CallLimit,
            Self::OutputTooLarge { .. } => ScriptErrorKind::OutputTooLarge,
            Self::KvDenied { .. } => ScriptErrorKind::KvDenied,
            Self::Ui { .. } => ScriptErrorKind::Ui,
            Self::Io { .. } => ScriptErrorKind::Io,
            Self::Kv { .. } => ScriptErrorKind::Kv,
            Self::Sql { .. } => ScriptErrorKind::Sql,
            Self::Unavailable { .. } => ScriptErrorKind::Unavailable,
        }
    }

    /// 供错误信封 `details` 使用的结构化信息；不包含宿主路径。
    pub fn details(&self) -> Value {
        let mut detail = json!({ "kind": self.kind().as_str() });
        let object = detail.as_object_mut().expect("details is an object");
        match self {
            Self::Manifest { message, .. } => {
                object.insert("reason".into(), json!(message));
            }
            Self::Compile { script, message } => {
                object.insert("script".into(), json!(script));
                object.insert("reason".into(), json!(message));
            }
            Self::DependencyMissing { .. }
            | Self::DependencyCycle { .. }
            | Self::SystemDependency { .. }
            | Self::DuplicateId { .. }
            | Self::Io { .. }
            | Self::Ui { .. }
            | Self::Unavailable { .. } => {}
            Self::EntryMissing { script, entry } => {
                object.insert("script".into(), json!(script));
                object.insert("entry".into(), json!(entry));
            }
            Self::Runtime {
                script,
                position,
                message,
            } => {
                object.insert("script".into(), json!(script));
                object.insert("position".into(), json!(position));
                object.insert("reason".into(), json!(message));
            }
            Self::Timeout { script, timeout_ms } => {
                object.insert("script".into(), json!(script));
                object.insert("timeoutMs".into(), json!(timeout_ms));
            }
            Self::NotFound { id } => {
                object.insert("script".into(), json!(id));
            }
            Self::NotExposed { script, channel } => {
                object.insert("script".into(), json!(script));
                object.insert("channel".into(), json!(channel));
            }
            Self::NotDeclared { script, target } => {
                object.insert("script".into(), json!(script));
                object.insert("target".into(), json!(target));
            }
            Self::CallDepth { script, max } | Self::CallLimit { script, max } => {
                object.insert("script".into(), json!(script));
                object.insert("max".into(), json!(max));
            }
            Self::OutputTooLarge { script, bytes, max } => {
                object.insert("script".into(), json!(script));
                object.insert("bytes".into(), json!(bytes));
                object.insert("maxBytes".into(), json!(max));
            }
            Self::KvDenied { script } => {
                object.insert("script".into(), json!(script));
            }
            Self::Kv { script, .. } => {
                object.insert("script".into(), json!(script));
            }
            Self::Sql { message } => {
                object.insert("reason".into(), json!(message));
            }
        }
        detail
    }
}

impl From<ScriptPackageSourceError> for ScriptError {
    fn from(error: ScriptPackageSourceError) -> Self {
        match error {
            ScriptPackageSourceError::Unavailable { message } => Self::Unavailable { message },
            ScriptPackageSourceError::Manifest { path, message } => Self::Manifest {
                path: PathBuf::from(path),
                message,
            },
            ScriptPackageSourceError::Io {
                script,
                path,
                message,
            } => Self::Io {
                script,
                path: PathBuf::from(path),
                message,
            },
        }
    }
}
