//! 图数据库（Memgraph）访问。
//!
//! Memgraph 只提供 Bolt 协议，这里通过 Neo4j 兼容驱动连接；查询参数与结果都转换为
//! `serde_json`，驱动类型不越过本模块。

use std::future::Future;
use std::time::Duration;

use neo4rs::{BoltType, ConfigBuilder, Graph, Query};
use serde_json::{Map, Value};

use crate::error::StoreError;

/// Memgraph 连接句柄；克隆共享同一连接池。
#[derive(Clone)]
pub struct MemgraphClient {
    graph: Graph,
    timeout: Duration,
}

impl MemgraphClient {
    /// 建立连接并执行一次 `RETURN 1` 校验。
    pub async fn connect(
        url: &str,
        database: &str,
        username: &str,
        password: &str,
        timeout: Duration,
    ) -> Result<Self, StoreError> {
        let config = ConfigBuilder::default()
            .uri(url)
            .db(database)
            .user(username)
            .password(password)
            .build()
            .map_err(|err| StoreError::Graph(format!("invalid connection settings: {err}")))?;
        let graph = match tokio::time::timeout(timeout, Graph::connect(config)).await {
            Ok(Ok(graph)) => graph,
            Ok(Err(err)) => {
                return Err(StoreError::Graph(format!(
                    "connecting to {url} failed: {err}"
                )));
            }
            Err(_) => {
                return Err(StoreError::Graph(format!(
                    "connecting to {url} timed out after {timeout:?}"
                )));
            }
        };
        let client = Self { graph, timeout };
        client.check().await?;
        Ok(client)
    }

    /// 探活：执行 `RETURN 1`。
    pub async fn check(&self) -> Result<(), StoreError> {
        self.run("RETURN 1 AS ok", &Map::new()).await.map(|_| ())
    }

    /// 执行 Cypher 语句，返回每行一个 JSON 对象。
    pub async fn run(
        &self,
        statement: &str,
        params: &Map<String, Value>,
    ) -> Result<Vec<Value>, StoreError> {
        let mut request = Query::new(statement.to_owned());
        for (key, value) in params {
            let value = BoltType::try_from(value.clone())
                .map_err(|err| StoreError::Graph(format!("invalid parameter {key}: {err}")))?;
            request = request.param(key, value);
        }
        let mut stream = self
            .with_timeout(self.graph.execute(request), "execute the statement")
            .await?;
        let mut rows = Vec::new();
        loop {
            let Some(row) = self.with_timeout(stream.next(), "fetch a row").await? else {
                break;
            };
            let value: Value = row
                .to()
                .map_err(|err| StoreError::Graph(format!("converting a row failed: {err}")))?;
            rows.push(value);
        }
        Ok(rows)
    }

    /// 为单次操作附加超时，避免驱动重试与新连接把请求无限拉长。
    async fn with_timeout<T, E>(
        &self,
        future: impl Future<Output = Result<T, E>>,
        action: &str,
    ) -> Result<T, StoreError>
    where
        E: std::fmt::Display,
    {
        match tokio::time::timeout(self.timeout, future).await {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(err)) => Err(StoreError::Graph(format!("{action} failed: {err}"))),
            Err(_) => Err(StoreError::Graph(format!(
                "{action} timed out after {:?}",
                self.timeout
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;

    #[tokio::test]
    #[ignore = "需要本地 Memgraph；用 MEMGRAPH_URL 指定端点"]
    async fn runs_parameterized_statement() {
        let url =
            std::env::var("MEMGRAPH_URL").unwrap_or_else(|_| "bolt://127.0.0.1:7687".to_owned());
        let client = MemgraphClient::connect(&url, "memgraph", "", "", Duration::from_secs(5))
            .await
            .expect("连接 Memgraph 失败");
        let mut params = Map::new();
        params.insert("value".to_owned(), json!(42));
        let rows = client
            .run("RETURN $value AS value", &params)
            .await
            .expect("执行语句失败");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["value"], 42);
    }
}
