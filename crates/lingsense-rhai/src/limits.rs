//! 脚本执行限额（PLAN §4.5）。

use serde::Deserialize;

/// 单次调用的资源限额。
#[derive(Debug, Clone, Copy)]
pub struct ScriptLimits {
    /// 单次顶层调用墙钟超时（毫秒）。
    pub timeout_ms: u64,
    /// 单个脚本 VM 的最大操作数。
    pub max_operations: u64,
    /// 含嵌套调用的总操作数上限。
    pub max_total_operations: u64,
    /// 最大函数调用层级。
    pub max_call_levels: usize,
    /// 最大表达式嵌套深度。
    pub max_expr_depths: usize,
    /// 最大变量数。
    pub max_variables: usize,
    /// 最大函数数。
    pub max_functions: usize,
    /// 最大字符串字节数。
    pub max_string_size: usize,
    /// 最大数组元素数。
    pub max_array_size: usize,
    /// 最大 Map 键数。
    pub max_map_size: usize,
    /// 工具结果内联上限（字节）。
    pub max_output_bytes: usize,
    /// 跨脚本调用最大深度。
    pub max_call_depth: usize,
    /// 单次调用最多跨脚本调用次数。
    pub max_calls: usize,
    /// 单次调用最多保留的日志行数。
    pub max_log_lines: usize,
}

impl Default for ScriptLimits {
    fn default() -> Self {
        Self {
            timeout_ms: 5_000,
            max_operations: 200_000,
            max_total_operations: 1_000_000,
            max_call_levels: 32,
            max_expr_depths: 32,
            max_variables: 128,
            max_functions: 64,
            max_string_size: 1024 * 1024,
            max_array_size: 10_000,
            max_map_size: 10_000,
            max_output_bytes: 256 * 1024,
            max_call_depth: 8,
            max_calls: 50,
            max_log_lines: 200,
        }
    }
}

/// 清单中的限额覆盖项。
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ManifestLimits {
    /// 单次调用超时（毫秒）。
    pub timeout_ms: Option<u64>,
    /// 单个脚本 VM 最大操作数。
    pub max_operations: Option<u64>,
}

impl ScriptLimits {
    /// 应用清单中的覆盖项；非法值已由清单校验拦截。
    pub fn with_manifest(mut self, limits: ManifestLimits) -> Self {
        if let Some(timeout_ms) = limits.timeout_ms {
            self.timeout_ms = timeout_ms;
        }
        if let Some(max_operations) = limits.max_operations {
            self.max_operations = max_operations;
        }
        self
    }
}
