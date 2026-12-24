//! 图数据库读写：按文档写入 / 清理实体与关系，并查询文档图谱供详情展示。

use lingsense_core::id::SnowflakeId;
use lingsense_store::{MemgraphClient, StoreError};
use serde_json::{Map, Value, json};

use crate::models::ExtractedGraph;

/// 图谱实体（查询结果）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GraphEntity {
    /// 实体名。
    pub name: String,
    /// 实体类型。
    pub kind: String,
    /// 说明。
    pub description: String,
}

/// 图谱关系（查询结果）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GraphRelation {
    /// 头实体名。
    pub source: String,
    /// 关系类型。
    pub kind: String,
    /// 尾实体名。
    pub target: String,
    /// 关系说明。
    pub description: String,
}

/// 单篇文档的图谱结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentGraph {
    /// 实体列表。
    pub entities: Vec<GraphEntity>,
    /// 关系列表。
    pub relations: Vec<GraphRelation>,
}

/// 清理文档在图数据库中的全部实体与关系。
pub async fn clear_document_graph(
    graph: &MemgraphClient,
    workspace_id: SnowflakeId,
    document_id: SnowflakeId,
) -> Result<(), StoreError> {
    let mut params = Map::new();
    params.insert("workspace_id".to_owned(), json!(workspace_id.as_i64()));
    params.insert("document_id".to_owned(), json!(document_id.as_i64()));
    graph
        .run(
            "MATCH (e:KbEntity {workspace_id: $workspace_id, document_id: $document_id}) DETACH DELETE e",
            &params,
        )
        .await?;
    graph
        .run(
            "MATCH (r:KbRelation {workspace_id: $workspace_id, document_id: $document_id}) DETACH DELETE r",
            &params,
        )
        .await?;
    Ok(())
}

/// 清理知识库在图数据库中的全部实体与关系（删除知识库时使用）。
pub async fn clear_knowledge_base_graph(
    graph: &MemgraphClient,
    workspace_id: SnowflakeId,
    knowledge_base_id: SnowflakeId,
) -> Result<(), StoreError> {
    let mut params = Map::new();
    params.insert("workspace_id".to_owned(), json!(workspace_id.as_i64()));
    params.insert(
        "knowledge_base_id".to_owned(),
        json!(knowledge_base_id.as_i64()),
    );
    graph
        .run(
            "MATCH (e:KbEntity {workspace_id: $workspace_id, knowledge_base_id: $knowledge_base_id}) DETACH DELETE e",
            &params,
        )
        .await?;
    graph
        .run(
            "MATCH (r:KbRelation {workspace_id: $workspace_id, knowledge_base_id: $knowledge_base_id}) DETACH DELETE r",
            &params,
        )
        .await?;
    Ok(())
}

/// 写入文档抽取出的实体与关系：实体按名称 MERGE，关系两端匹配文档内实体。
pub async fn write_document_graph(
    graph: &MemgraphClient,
    workspace_id: SnowflakeId,
    knowledge_base_id: SnowflakeId,
    category_id: SnowflakeId,
    document_id: SnowflakeId,
    extracted: &ExtractedGraph,
) -> Result<(), StoreError> {
    for entity in &extracted.entities {
        let mut params = Map::new();
        params.insert("workspace_id".to_owned(), json!(workspace_id.as_i64()));
        params.insert("document_id".to_owned(), json!(document_id.as_i64()));
        params.insert(
            "knowledge_base_id".to_owned(),
            json!(knowledge_base_id.as_i64()),
        );
        params.insert("category_id".to_owned(), json!(category_id.as_i64()));
        params.insert("name".to_owned(), Value::String(entity.name.clone()));
        params.insert("type".to_owned(), Value::String(entity.kind.clone()));
        params.insert(
            "description".to_owned(),
            Value::String(entity.description.clone()),
        );
        graph
            .run(
                "MERGE (e:KbEntity {workspace_id: $workspace_id, document_id: $document_id, name: $name})
                 SET e.knowledge_base_id = $knowledge_base_id, e.category_id = $category_id,
                     e.type = $type, e.description = $description",
                &params,
            )
            .await?;
    }
    // Memgraph 默认关闭边属性；关系以独立节点保存类型与说明，再用无边属性的关系连线连接两端实体。
    for relation in &extracted.relations {
        let mut params = Map::new();
        params.insert("workspace_id".to_owned(), json!(workspace_id.as_i64()));
        params.insert("document_id".to_owned(), json!(document_id.as_i64()));
        params.insert(
            "knowledge_base_id".to_owned(),
            json!(knowledge_base_id.as_i64()),
        );
        params.insert("category_id".to_owned(), json!(category_id.as_i64()));
        params.insert("source".to_owned(), Value::String(relation.source.clone()));
        params.insert("target".to_owned(), Value::String(relation.target.clone()));
        params.insert("type".to_owned(), Value::String(relation.kind.clone()));
        params.insert(
            "description".to_owned(),
            Value::String(relation.description.clone()),
        );
        graph
            .run(
                "MATCH (a:KbEntity {workspace_id: $workspace_id, document_id: $document_id, name: $source}),
                       (b:KbEntity {workspace_id: $workspace_id, document_id: $document_id, name: $target})
                 MERGE (r:KbRelation {workspace_id: $workspace_id, document_id: $document_id, source: $source, type: $type, target: $target})
                 SET r.knowledge_base_id = $knowledge_base_id, r.category_id = $category_id, r.description = $description
                 MERGE (a)-[:KB_RELATION_FROM]->(r)
                 MERGE (r)-[:KB_RELATION_TO]->(b)",
                &params,
            )
            .await?;
    }
    Ok(())
}

/// 按文档读取图谱实体与关系。
pub async fn document_graph(
    graph: &MemgraphClient,
    workspace_id: SnowflakeId,
    document_id: SnowflakeId,
) -> Result<DocumentGraph, StoreError> {
    let mut params = Map::new();
    params.insert("workspace_id".to_owned(), json!(workspace_id.as_i64()));
    params.insert("document_id".to_owned(), json!(document_id.as_i64()));
    let entity_rows = graph
        .run(
            "MATCH (e:KbEntity {workspace_id: $workspace_id, document_id: $document_id})
             RETURN e.name AS name, e.type AS kind, e.description AS description
             ORDER BY e.name",
            &params,
        )
        .await?;
    let entities = entity_rows
        .into_iter()
        .filter_map(|row| {
            let name = row.get("name")?.as_str()?.to_owned();
            Some(GraphEntity {
                name,
                kind: row
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                description: row
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            })
        })
        .collect();
    let relation_rows = graph
        .run(
            "MATCH (r:KbRelation {workspace_id: $workspace_id, document_id: $document_id})
             RETURN r.source AS source, r.type AS kind, r.target AS target,
                    r.description AS description
             ORDER BY r.source, r.type, r.target",
            &params,
        )
        .await?;
    let relations = relation_rows
        .into_iter()
        .filter_map(|row| {
            let source = row.get("source")?.as_str()?.to_owned();
            let target = row.get("target")?.as_str()?.to_owned();
            Some(GraphRelation {
                source,
                kind: row
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                target,
                description: row
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            })
        })
        .collect();
    Ok(DocumentGraph {
        entities,
        relations,
    })
}
