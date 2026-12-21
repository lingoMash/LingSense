//! Rhai 脚本运行时：清单、加载顺序、Host API、跨脚本调用、菜单/页面注册与限额。
//!
//! 脚本分两类：`system` 在启动时装配平台（注册菜单/页面），`script` 对外提供入口。
//! 脚本执行放在阻塞线程池中，Host API 以同步接口暴露基础设施能力。

pub mod error;
mod host;
mod limits;
pub mod manifest;
mod runtime;
mod source;
pub mod ui;
mod unit;

pub use error::{ScriptError, ScriptErrorKind};
pub use host::{InvocationChannel, LogLevel, ScriptInvocation, ScriptLog};
pub use limits::{ManifestLimits, ScriptLimits};
pub use lingsense_core::script_context::{ScriptCaller, ScriptDataScope};
pub use manifest::{
    EntryPermission, Exposure, ScriptKind, ScriptManifest, ScriptPermissions, ScriptToolManifest,
};
pub use runtime::{ScriptHost, ScriptPackageContent, ScriptRuntime, ScriptRuntimeConfig};
pub use ui::{InputKind, NavInput, NavMenu, NavPage, Navigation, PageView};
pub use unit::ScriptSummary;
