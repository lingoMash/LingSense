//! 临时连通性验证：确认 neo4rs 0.8 能以 Bolt 4.1 连接 Memgraph。

use futures::StreamExt;
use neo4rs::{ConfigBuilder, Graph, query};

#[tokio::test]
#[ignore = "需要本地 Memgraph"]
async fn connects_and_runs_return_one() {
    let config = ConfigBuilder::default()
        .uri("bolt://wslpc:7687")
        .user("")
        .password("")
        .build()
        .expect("config");
    let graph = Graph::connect(config).await.expect("connect");
    let mut result = graph.execute(query("RETURN 1 AS n")).await.expect("run");
    let row = result.next().await.expect("stream").expect("row");
    let value: i64 = row.get("n").expect("n");
    assert_eq!(value, 1);
}
