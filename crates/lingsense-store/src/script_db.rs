//! `ScriptDb` 的 PostgreSQL 实现：装载期单事务执行脚本 SQL 与运行期参数化查询。
//!
//! 调用方必须处于 `spawn_blocking` 的阻塞工作线程或脚本装载线程；实现内部经运行时
//! 句柄桥接异步查询。

use lingsense_core::id::SnowflakeId;
use lingsense_core::script_context::ScriptDataScope;
use lingsense_core::script_db::{ScriptDb, ScriptDbError, ScriptScopeTarget, ScriptSqlBatch};
use serde_json::{Value, json};
use sqlx::postgres::{PgArguments, PgRow, Postgres};
use sqlx::query::Query;
use sqlx::{Column, Row, TypeInfo, ValueRef};
use tokio::runtime::Handle;

use crate::db::Database;

/// 事务级 advisory lock 键：串行化多实例与多请求的脚本 SQL 装载。
const SCRIPT_SQL_LOCK_KEY: i64 = 0x4c53_5343_5250_5453;

/// 基于 PostgreSQL 的脚本数据库实现。
pub struct PgScriptDb {
    database: Database,
    handle: Handle,
}

impl PgScriptDb {
    /// 由数据访问层句柄与运行时句柄构造；句柄用于从同步接口进入异步查询。
    pub fn new(database: Database, handle: Handle) -> Self {
        Self { database, handle }
    }
}

impl ScriptDb for PgScriptDb {
    fn apply_scripts(&self, batches: &[ScriptSqlBatch]) -> Result<(), ScriptDbError> {
        let database = self.database.clone();
        let batches = batches.to_vec();
        self.handle
            .block_on(async move { apply_scripts_async(&database, &batches).await })
            .map_err(ScriptDbError::new)
    }

    fn query(&self, sql: &str, params: &[Value]) -> Result<Value, ScriptDbError> {
        let database = self.database.clone();
        let sql = sql.to_owned();
        let params = params.to_vec();
        self.handle
            .block_on(async move { query_async(&database, &sql, &params).await })
            .map_err(ScriptDbError::new)
    }

    fn query_scoped(
        &self,
        sql: &str,
        params: &[Value],
        target: &ScriptScopeTarget,
        scope: &ScriptDataScope,
    ) -> Result<Value, ScriptDbError> {
        let database = self.database.clone();
        let sql = scoped_query(sql, params.len(), target);
        let params = params.to_vec();
        let scope = scope.clone();
        self.handle
            .block_on(async move { query_scoped_async(&database, &sql, &params, &scope).await })
            .map_err(ScriptDbError::new)
    }

    fn exec(&self, sql: &str, params: &[Value]) -> Result<u64, ScriptDbError> {
        let database = self.database.clone();
        let sql = sql.to_owned();
        let params = params.to_vec();
        self.handle
            .block_on(async move { exec_async(&database, &sql, &params).await })
            .map_err(ScriptDbError::new)
    }

    fn exec_scoped(
        &self,
        sql: &str,
        params: &[Value],
        target: &ScriptScopeTarget,
        scope: &ScriptDataScope,
    ) -> Result<u64, ScriptDbError> {
        let database = self.database.clone();
        let sql = scoped_query(sql, params.len(), target);
        let params = params.to_vec();
        let scope = scope.clone();
        self.handle
            .block_on(async move { exec_scoped_async(&database, &sql, &params, &scope).await })
            .map_err(ScriptDbError::new)
    }
}

/// 在单个事务内加锁并依次执行全部脚本 SQL；任一失败整体回滚。
async fn apply_scripts_async(
    database: &Database,
    batches: &[ScriptSqlBatch],
) -> Result<(), String> {
    let mut transaction = database
        .pool()
        .begin()
        .await
        .map_err(|error| format!("failed to begin script sql transaction: {error}"))?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(SCRIPT_SQL_LOCK_KEY)
        .execute(&mut *transaction)
        .await
        .map_err(|error| format!("failed to acquire script sql lock: {error}"))?;
    for batch in batches {
        // 脚本 SQL 即作者意图的动态语句；信任边界由发布权限与 db 权限闸门承担（见 ADR 0002）。
        sqlx::raw_sql(sqlx::AssertSqlSafe(batch.sql.as_str()))
            .execute(&mut *transaction)
            .await
            .map_err(|error| format!("script `{}` sql failed: {error}", batch.script_id))?;
    }
    transaction
        .commit()
        .await
        .map_err(|error| format!("failed to commit script sql transaction: {error}"))
}

/// 执行查询并把每行转换为列名到 JSON 值的对象。
async fn query_async(database: &Database, sql: &str, params: &[Value]) -> Result<Value, String> {
    // 语句文本由已开启 db 权限的脚本提供，数据经参数绑定传入。
    let query = bind_params(sqlx::query(sqlx::AssertSqlSafe(sql)), params)?;
    let rows = query
        .fetch_all(database.pool())
        .await
        .map_err(|error| error.to_string())?;
    rows_to_json(&rows)
}

/// 在宿主机生成的范围条件下执行查询：范围条件追加在脚本参数之后并依次绑定。
async fn query_scoped_async(
    database: &Database,
    sql: &str,
    params: &[Value],
    scope: &ScriptDataScope,
) -> Result<Value, String> {
    let query = bind_params(sqlx::query(sqlx::AssertSqlSafe(sql)), params)?;
    let dept_ids: Vec<i64> = scope.dept_ids.iter().map(|id| id.as_i64()).collect();
    let query = query
        .bind(scope.all)
        .bind(&dept_ids)
        .bind(scope.self_id.map(SnowflakeId::as_i64));
    let rows = query
        .fetch_all(database.pool())
        .await
        .map_err(|error| error.to_string())?;
    rows_to_json(&rows)
}

/// 在基础查询末尾追加宿主生成的数据范围条件；参数序号接在脚本参数之后连续编号。
fn scoped_query(sql: &str, base_params: usize, target: &ScriptScopeTarget) -> String {
    let all_param = base_params + 1;
    let dept_param = base_params + 2;
    let owner_param = base_params + 3;
    format!(
        "{} AND (${all_param}::boolean OR {} = ANY(${dept_param}::bigint[]) OR {} = ${owner_param}::bigint)",
        sql.trim_end(),
        target.dept,
        target.owner,
    )
}

/// 把查询结果行统一转换为 JSON 数组。
fn rows_to_json(rows: &[PgRow]) -> Result<Value, String> {
    let mut result = Vec::with_capacity(rows.len());
    for row in rows {
        result.push(row_to_json(row)?);
    }
    Ok(Value::Array(result))
}

/// 执行写入或 DDL 语句并返回受影响行数。
async fn exec_async(database: &Database, sql: &str, params: &[Value]) -> Result<u64, String> {
    let query = bind_params(sqlx::query(sqlx::AssertSqlSafe(sql)), params)?;
    let result = query
        .execute(database.pool())
        .await
        .map_err(|error| error.to_string())?;
    Ok(result.rows_affected())
}

/// 在宿主生成的范围条件下执行写入：范围条件追加在脚本参数之后并依次绑定。
async fn exec_scoped_async(
    database: &Database,
    sql: &str,
    params: &[Value],
    scope: &ScriptDataScope,
) -> Result<u64, String> {
    let query = bind_params(sqlx::query(sqlx::AssertSqlSafe(sql)), params)?;
    let dept_ids: Vec<i64> = scope.dept_ids.iter().map(|id| id.as_i64()).collect();
    let query = query
        .bind(scope.all)
        .bind(&dept_ids)
        .bind(scope.self_id.map(SnowflakeId::as_i64));
    let result = query
        .execute(database.pool())
        .await
        .map_err(|error| error.to_string())?;
    Ok(result.rows_affected())
}

/// 按位置顺序绑定 JSON 参数：标量按原生类型绑定，数组与对象按 JSONB 绑定。
fn bind_params<'q>(
    mut query: Query<'q, Postgres, PgArguments>,
    params: &[Value],
) -> Result<Query<'q, Postgres, PgArguments>, String> {
    for param in params {
        query = match param {
            Value::Null => query.bind(Option::<String>::None),
            Value::Bool(value) => query.bind(*value),
            Value::Number(number) => {
                if let Some(value) = number.as_i64() {
                    query.bind(value)
                } else if let Some(value) = number.as_u64() {
                    match i64::try_from(value) {
                        Ok(value) => query.bind(value),
                        Err(_) => query.bind(value as f64),
                    }
                } else if let Some(value) = number.as_f64() {
                    query.bind(value)
                } else {
                    return Err(format!("unsupported number parameter `{number}`"));
                }
            }
            Value::String(value) => query.bind(value.clone()),
            Value::Array(_) | Value::Object(_) => query.bind(sqlx::types::Json(param.clone())),
        };
    }
    Ok(query)
}

/// 把一行转换为列名到 JSON 值的对象；无法转换的列类型返回带列名与类型的错误。
fn row_to_json(row: &PgRow) -> Result<Value, String> {
    let mut object = serde_json::Map::new();
    for (index, column) in row.columns().iter().enumerate() {
        let raw = row
            .try_get_raw(index)
            .map_err(|error| format!("failed to read column `{}`: {error}", column.name()))?;
        if raw.is_null() {
            object.insert(column.name().to_owned(), Value::Null);
            continue;
        }
        let type_name = raw.type_info().name().to_owned();
        let value = decode_column(row, index, &type_name).map_err(|message| {
            format!(
                "column `{}` has unsupported type `{type_name}`: {message}; cast it explicitly (for example with `::text`)",
                column.name()
            )
        })?;
        object.insert(column.name().to_owned(), value);
    }
    Ok(Value::Object(object))
}

/// 按 PostgreSQL 类型名把列值转换为 JSON。
fn decode_column(row: &PgRow, index: usize, type_name: &str) -> Result<Value, String> {
    let fail = |error: sqlx::Error| error.to_string();
    match type_name {
        "BOOL" => row.try_get::<bool, _>(index).map(Value::Bool).map_err(fail),
        "INT2" => row
            .try_get::<i16, _>(index)
            .map(|value| json!(value))
            .map_err(fail),
        "INT4" => row
            .try_get::<i32, _>(index)
            .map(|value| json!(value))
            .map_err(fail),
        "INT8" => row
            .try_get::<i64, _>(index)
            .map(|value| json!(value))
            .map_err(fail),
        "FLOAT4" => row
            .try_get::<f32, _>(index)
            .map(|value| json!(value))
            .map_err(fail),
        "FLOAT8" => row
            .try_get::<f64, _>(index)
            .map(|value| json!(value))
            .map_err(fail),
        "TEXT" | "VARCHAR" | "BPCHAR" | "NAME" | "UNKNOWN" | "CHAR" | "XML" => row
            .try_get::<String, _>(index)
            .map(Value::String)
            .map_err(fail),
        "JSON" | "JSONB" => row
            .try_get::<sqlx::types::Json<Value>, _>(index)
            .map(|json| json.0)
            .map_err(fail),
        "DATE" => row
            .try_get::<chrono::NaiveDate, _>(index)
            .map(|value| Value::String(value.to_string()))
            .map_err(fail),
        "TIME" => row
            .try_get::<chrono::NaiveTime, _>(index)
            .map(|value| Value::String(value.to_string()))
            .map_err(fail),
        "TIMESTAMP" => row
            .try_get::<chrono::NaiveDateTime, _>(index)
            .map(|value| Value::String(value.to_string()))
            .map_err(fail),
        "TIMESTAMPTZ" => row
            .try_get::<chrono::DateTime<chrono::Utc>, _>(index)
            .map(|value| Value::String(value.to_rfc3339()))
            .map_err(fail),
        other => Err(format!("unsupported column type `{other}`")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(dept: &str, owner: &str) -> ScriptScopeTarget {
        ScriptScopeTarget {
            dept: dept.to_owned(),
            owner: owner.to_owned(),
        }
    }

    #[test]
    fn scoped_query_appends_predicate_after_script_params() {
        let sql = scoped_query(
            "SELECT * FROM asset_item a WHERE a.status = $1  ",
            1,
            &target("a.created_dept_id", "a.created_by"),
        );
        assert_eq!(
            sql,
            "SELECT * FROM asset_item a WHERE a.status = $1 AND ($2::boolean OR a.created_dept_id = ANY($3::bigint[]) OR a.created_by = $4::bigint)"
        );
    }

    #[test]
    fn scoped_query_numbers_placeholders_from_one_without_script_params() {
        let sql = scoped_query(
            "SELECT * FROM asset_item WHERE true",
            0,
            &target("created_dept_id", "created_by"),
        );
        assert_eq!(
            sql,
            "SELECT * FROM asset_item WHERE true AND ($1::boolean OR created_dept_id = ANY($2::bigint[]) OR created_by = $3::bigint)"
        );
    }
}
