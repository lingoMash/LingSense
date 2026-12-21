//! 领域类型、ID、错误码、事件、配置 schema 与稳定 DTO。
//!
//! 本 crate 不做任何 IO；跨模块共享的类型统一放在这里。

pub mod config;
pub mod error;
pub mod i18n;
pub mod id;
pub mod kv;
pub mod message;
pub mod page;
pub mod script_context;
pub mod script_db;
pub mod script_source;
pub mod time;
