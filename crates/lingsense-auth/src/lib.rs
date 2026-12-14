//! 认证与授权契约与默认实现。
//!
//! - [`AuthService`] 负责登录态与不透明令牌的生命周期，允许 IO。
//! - [`Authorizer`] 负责单次授权判定，必须是纯函数、不查库。
//! - [`Principal`] 是登录时生成的授权快照；权限单元是权限码，
//!   与菜单按钮、脚本工具共用同一标识。

pub mod authorizer;
pub mod error;
pub mod password;
pub mod principal;
pub mod service;
pub mod service_impl;
pub mod session;

pub use authorizer::{
    AccessRequest, Authorizer, Decision, DenyReason, RbacAuthorizer, ResourceRef,
};
pub use error::AuthError;
pub use password::{hash_password, validate_password, verify_password};
pub use principal::{
    PositionRef, Principal, RoleRef, Subject, SubjectKind, ToolCode, ToolCodeError, ToolCodeSet,
    UserVisibility,
};
pub use service::{
    AuthService, AuthSettings, ChangePasswordRequest, ClientInfo, Credential, KickOutRequest,
    LoginRequest, LoginSession, OnlineSession, TokenType,
};
pub use service_impl::DefaultAuthService;
pub use session::{RedisSessionStore, SessionStore};
