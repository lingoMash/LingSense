//! 脚本包来源端口：运行时通过该接口取得待装载的脚本包快照。
//!
//! 接口刻意保持同步：脚本装载在阻塞线程池中执行，异步来源（如对象存储）负责在自身
//! 边界内完成桥接。快照只携带文本内容与来源标识，运行时据此完成清单解析、校验、编译与装配。

/// 单个脚本包的来源快照。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptPackageSnapshot {
    /// 来源侧包标识（目录来源为包目录路径，文件库来源为脚本目录路径），用于错误定位。
    pub label: String,
    /// 来源要求的脚本 ID（文件库来源为发布目录名）；设置时清单 `id` 必须与之相等。
    pub expected_id: Option<String>,
    /// 清单（`manifest.toml`）文本。
    pub manifest: String,
    /// 脚本源码文本。
    pub source: String,
    /// 脚本 SQL 文本；清单未声明 `sql` 时为 `None`。
    pub sql: Option<String>,
}

/// 脚本包来源失败。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ScriptPackageSourceError {
    /// 来源不可用：根目录不存在、扫描失败或来源为空等。
    #[error("{message}")]
    Unavailable {
        /// 失败说明。
        message: String,
    },
    /// 清单读取失败。
    #[error("script manifest is invalid at {path}: {message}")]
    Manifest {
        /// 清单位置标识。
        path: String,
        /// 失败原因。
        message: String,
    },
    /// 脚本源码读取失败。
    #[error("script `{script}` failed to read {path}: {message}")]
    Io {
        /// 脚本 ID。
        script: String,
        /// 源码位置标识。
        path: String,
        /// 失败原因。
        message: String,
    },
}

/// 脚本包来源端口；实现必须允许在脚本装载的阻塞线程中调用。
pub trait ScriptPackageSource: Send + Sync {
    /// 读取全部脚本包快照；返回顺序不表示加载顺序。
    fn load_packages(&self) -> Result<Vec<ScriptPackageSnapshot>, ScriptPackageSourceError>;
}
