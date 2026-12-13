//! 认证与授权契约。
//!
//! - [`AuthService`] 负责登录态与不透明令牌的生命周期，允许 IO。
//! - [`Authorizer`] 负责单次授权判定，必须是纯函数、不查库。
//! - [`Principal`] 是登录时生成的授权快照；业务权限单元就是脚本 ID，
//!   与 LLM tool code 共用同一标识，系统能力使用 `sys_` 前缀。

pub mod authorizer;
pub mod error;
pub mod principal;
pub mod service;

pub use authorizer::{
    AccessRequest, Authorizer, Decision, DenyReason, RbacAuthorizer, ResourceRef,
};
pub use error::AuthError;
pub use principal::{Principal, Role, Subject, SubjectKind, ToolCode, ToolCodeError, ToolCodeSet};
pub use service::{
    AuthService, ChangePasswordRequest, ClientInfo, Credential, KickOutRequest, LoginRequest,
    LoginSession, TokenType,
};
