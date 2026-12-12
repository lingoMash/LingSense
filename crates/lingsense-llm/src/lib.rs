//! 模型接入层：`ChatModel` 接口、协议适配、模型注册表、流式归一化与用量计价。
//!
//! 本 crate 是唯一允许引用 LLM 协议库的地方；只允许使用 completion、streaming、
//! providers、tool、telemetry 五个模块，其余模块由 `tests/rig_core_boundary.rs` 拦截。
