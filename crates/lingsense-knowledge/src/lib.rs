//! 知识库领域层：权限判定、对象目录镜像、文档解析与切片、入库流水线、混合检索与后台 worker。
//!
//! 本 crate 不依赖 HTTP 框架；HTTP 接口是薄封装，业务逻辑与依赖（对象存储、模型调用网关、
//! 向量 / 全文 / 图数据库客户端）都通过 [`KnowledgeDeps`] 注入。模型调用（对话、嵌入、
//! 文档解析、语音转写）统一经模型调用网关端口，不直接解析连接表或构造 HTTP 客户端。

pub mod access;
pub mod chunk;
pub mod error;
pub mod folders;
pub mod graph;
pub mod ingest;
pub mod maintenance;
pub mod models;
pub mod parse;
pub mod path;
pub mod search;
pub mod token_index;
pub mod tokenizer;
pub mod worker;

use lingsense_gateway::ModelGateway;
use lingsense_store::{BlobClient, Database, MeilisearchClient, MemgraphClient, QdrantClient};

pub use error::KnowledgeError;

/// 入库与检索共享的外部依赖集合。
#[derive(Clone)]
pub struct KnowledgeDeps {
    /// PostgreSQL 访问句柄。
    pub database: Database,
    /// 模型调用网关端口：解析运行时配置并访问模型上游。
    pub gateway: ModelGateway,
    /// 对象存储句柄。
    pub blob: BlobClient,
    /// 向量数据库；未启用时为 `None`。
    pub vector: Option<QdrantClient>,
    /// 全文搜索；未启用时为 `None`。
    pub search: Option<MeilisearchClient>,
    /// 图数据库；未启用时为 `None`。
    pub graph: Option<MemgraphClient>,
}
