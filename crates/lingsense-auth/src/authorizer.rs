//! 单次授权判定与 P1 的 RBAC 实现。

use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::AuthError;
use crate::principal::{Principal, ToolCode};

/// 授权判定涉及的资源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceRef<'a> {
    /// 仅做工具码判定，不绑定具体资源。
    None,
    /// 工作区。
    Workspace(Uuid),
    /// 脚本包。
    Package {
        /// 包 ID。
        id: &'a str,
        /// 版本；不指定表示当前发布版本。
        version: Option<&'a str>,
    },
    /// 用户。
    User(Uuid),
    /// 会话。
    Session(Uuid),
}

impl fmt::Display for ResourceRef<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => formatter.write_str("tool"),
            Self::Workspace(id) => write!(formatter, "workspace:{id}"),
            Self::Package {
                id,
                version: Some(version),
            } => write!(formatter, "package:{id}@{version}"),
            Self::Package { id, version: None } => write!(formatter, "package:{id}"),
            Self::User(id) => write!(formatter, "user:{id}"),
            Self::Session(id) => write!(formatter, "session:{id}"),
        }
    }
}

/// 一次授权请求。
#[derive(Debug, Clone)]
pub struct AccessRequest<'a> {
    /// 需要的工具码；它同时是权限单元与大模型工具名。
    pub tool: ToolCode,
    /// 判定资源。
    pub resource: ResourceRef<'a>,
}

impl<'a> AccessRequest<'a> {
    /// 构造授权请求。
    pub fn new(tool: ToolCode, resource: ResourceRef<'a>) -> Self {
        Self { tool, resource }
    }

    /// 只校验工具码，不绑定资源。
    pub fn tool_only(tool: ToolCode) -> Self {
        Self::new(tool, ResourceRef::None)
    }
}

/// 拒绝原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DenyReason {
    /// 主体没有该工具码。
    MissingTool,
    /// 资源不属于主体工作区。
    WorkspaceMismatch,
    /// 资源超出主体数据范围。
    ResourceOutOfScope,
    /// 主体已停用。
    AccountDisabled,
    /// 授权快照已过期。
    SnapshotStale,
}

/// 授权结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// 允许。
    Allow,
    /// 拒绝，并给出原因。
    Deny(DenyReason),
}

impl Decision {
    /// 是否允许。
    pub fn is_allowed(self) -> bool {
        matches!(self, Self::Allow)
    }
}

/// 单次授权判定；实现必须是纯函数，不做 IO。
pub trait Authorizer: Send + Sync {
    /// 纯判定；供 UI 过滤与批量检查复用。
    fn decide(&self, principal: &Principal, request: &AccessRequest<'_>) -> Decision;

    /// 判定并在拒绝时返回统一错误；handler 默认调用这个方法。
    fn authorize(
        &self,
        principal: &Principal,
        request: &AccessRequest<'_>,
    ) -> Result<(), AuthError> {
        match self.decide(principal, request) {
            Decision::Allow => Ok(()),
            Decision::Deny(reason) => Err(AuthError::Forbidden {
                tool: request.tool.clone(),
                resource: request.resource.to_string(),
                reason,
            }),
        }
    }

    /// 只校验工具码；用于菜单、按钮显隐。
    fn can(&self, principal: &Principal, tool: &ToolCode) -> bool {
        self.decide(principal, &AccessRequest::tool_only(tool.clone()))
            .is_allowed()
    }
}

/// P1 的 RBAC 实现：工具码授权 + 工作区一致性。
#[derive(Debug, Default, Clone, Copy)]
pub struct RbacAuthorizer;

impl Authorizer for RbacAuthorizer {
    fn decide(&self, principal: &Principal, request: &AccessRequest<'_>) -> Decision {
        if !principal.has_tool(&request.tool) {
            return Decision::Deny(DenyReason::MissingTool);
        }
        match request.resource {
            ResourceRef::Workspace(id) if id != principal.workspace_id() => {
                Decision::Deny(DenyReason::WorkspaceMismatch)
            }
            _ => Decision::Allow,
        }
    }
}

#[cfg(test)]
mod tests {
    use lingsense_core::error::ErrorCode;
    use uuid::Uuid;

    use super::*;
    use crate::principal::{Role, Subject, ToolCodeSet};

    fn principal(tools: ToolCodeSet, workspace_id: Uuid) -> Principal {
        Principal::new(
            Subject::User {
                id: Uuid::now_v7(),
                username: "张三".to_owned(),
                display_name: "张三".to_owned(),
                email: None,
            },
            workspace_id,
            vec![Role::Member],
            tools,
            1,
            Uuid::now_v7(),
            i64::MAX,
        )
    }

    #[test]
    fn rbac_allows_granted_tool() {
        let workspace_id = Uuid::now_v7();
        let tool = ToolCode::parse("demo_form_submit").expect("valid tool code");
        let principal = principal(ToolCodeSet::from_tools([tool.clone()]), workspace_id);
        let request = AccessRequest::new(tool, ResourceRef::None);
        assert_eq!(RbacAuthorizer.decide(&principal, &request), Decision::Allow);
    }

    #[test]
    fn rbac_denies_missing_tool() {
        let workspace_id = Uuid::now_v7();
        let principal = principal(ToolCodeSet::empty(), workspace_id);
        let request = AccessRequest::new(ToolCode::SYS_USER_MANAGE, ResourceRef::None);
        assert_eq!(
            RbacAuthorizer.decide(&principal, &request),
            Decision::Deny(DenyReason::MissingTool)
        );
    }

    #[test]
    fn rbac_wildcard_allows_any_tool() {
        let workspace_id = Uuid::now_v7();
        let principal = principal(ToolCodeSet::from_tools([ToolCode::ALL]), workspace_id);
        let tool = ToolCode::parse("demo_form_submit").expect("valid tool code");
        assert!(RbacAuthorizer.can(&principal, &tool));
    }

    #[test]
    fn rbac_denies_foreign_workspace() {
        let workspace_id = Uuid::now_v7();
        let principal = principal(
            ToolCodeSet::from_tools([ToolCode::SYS_WORKSPACE_READ]),
            workspace_id,
        );
        let request = AccessRequest::new(
            ToolCode::SYS_WORKSPACE_READ,
            ResourceRef::Workspace(Uuid::now_v7()),
        );
        assert_eq!(
            RbacAuthorizer.decide(&principal, &request),
            Decision::Deny(DenyReason::WorkspaceMismatch)
        );
    }

    #[test]
    fn authorize_returns_forbidden_with_tool_code() {
        let workspace_id = Uuid::now_v7();
        let principal = principal(ToolCodeSet::empty(), workspace_id);
        let request = AccessRequest::new(ToolCode::SYS_USER_MANAGE, ResourceRef::None);
        let error = RbacAuthorizer
            .authorize(&principal, &request)
            .expect_err("tool is not granted");
        assert_eq!(error.code(), ErrorCode::Forbidden);
    }
}
