use anyhow::Result;
use sqlx::AnyPool;
use std::time::Instant;
use tokio::sync::mpsc;

// ── types ─────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DbType {
    Postgres,
    Sqlite,
    Mysql,
}

pub fn db_type_from_url(url: &str) -> DbType {
    if url.starts_with("postgres") {
        DbType::Postgres
    } else if url.starts_with("mysql") {
        DbType::Mysql
    } else {
        DbType::Sqlite
    }
}

#[derive(Debug)]
pub enum DbCommand {
    LoadSchema,
    ExecuteQuery(String),
}

#[derive(Debug)]
pub enum DbMessage {
    SchemaLoaded(Vec<TableInfo>),
    QueryResult {
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
        elapsed_ms: u64,
    },
    QueryError(String),
    SchemaError(String),
}

#[derive(Debug, Clone)]
pub struct TableInfo {
    pub name: String,
}

#[derive(Debug)]
pub struct QueryOutput {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub elapsed_ms: u64,
}

pub async fn connect(url: &str) -> Result<AnyPool> {
    use sqlx::any::AnyPoolOptions;
    // SQLite in-memory databases are per-connection; force a single connection
    // so all operations share the same database instance.
    let max_conns = if url.starts_with("sqlite") && url.contains(":memory:") { 1 } else { 5 };
    let pool = AnyPoolOptions::new()
        .max_connections(max_conns)
        .connect(url)
        .await?;
    Ok(pool)
}

pub async fn load_schema(pool: &AnyPool, db_type: DbType) -> Result<Vec<TableInfo>> {
    use sqlx::Row;
    let rows = match db_type {
        DbType::Sqlite => {
            sqlx::query(
                "SELECT name FROM sqlite_master \
                 WHERE type='table' AND name NOT LIKE 'sqlite_%' \
                 ORDER BY name",
            )
            .fetch_all(pool)
            .await?
        }
        DbType::Postgres => {
            sqlx::query(
                "SELECT table_name AS name FROM information_schema.tables \
                 WHERE table_schema = 'public' AND table_type = 'BASE TABLE' \
                 ORDER BY table_name",
            )
            .fetch_all(pool)
            .await?
        }
        DbType::Mysql => {
            sqlx::query(
                "SELECT table_name AS name FROM information_schema.tables \
                 WHERE table_schema = DATABASE() AND table_type = 'BASE TABLE' \
                 ORDER BY table_name",
            )
            .fetch_all(pool)
            .await?
        }
    };

    let tables = rows
        .iter()
        .map(|r| TableInfo {
            name: r.try_get::<String, _>("name").unwrap_or_default(),
        })
        .collect();

    Ok(tables)
}

pub async fn execute_query(pool: &AnyPool, sql: &str) -> Result<QueryOutput> {
    use sqlx::{Column, Row};

    let start = Instant::now();
    let rows = sqlx::query(sql).fetch_all(pool).await?;
    let elapsed_ms = start.elapsed().as_millis() as u64;

    if rows.is_empty() {
        return Ok(QueryOutput {
            columns: vec![],
            rows: vec![],
            elapsed_ms,
        });
    }

    let columns: Vec<String> = rows[0]
        .columns()
        .iter()
        .map(|c| c.name().to_string())
        .collect();

    let data_rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| {
            (0..row.columns().len())
                .map(|i| {
                    row.try_get::<String, _>(i)
                        .or_else(|_| row.try_get::<i64, _>(i).map(|v| v.to_string()))
                        .or_else(|_| row.try_get::<f64, _>(i).map(|v| v.to_string()))
                        .or_else(|_| row.try_get::<bool, _>(i).map(|v| v.to_string()))
                        .unwrap_or_else(|_| "NULL".to_string())
                })
                .collect()
        })
        .collect();

    Ok(QueryOutput {
        columns,
        rows: data_rows,
        elapsed_ms,
    })
}

pub fn spawn_db_task(
    pool: AnyPool,
    db_type: DbType,
    mut cmd_rx: mpsc::Receiver<DbCommand>,
    msg_tx: mpsc::Sender<DbMessage>,
) {
    tokio::spawn(async move {
        while let Some(cmd) = cmd_rx.recv().await {
            match cmd {
                DbCommand::LoadSchema => {
                    let result = load_schema(&pool, db_type).await;
                    let msg = match result {
                        Ok(tables) => DbMessage::SchemaLoaded(tables),
                        // `{:#}` prints the full error chain (SQLx + DB + context).
                        Err(e) => DbMessage::SchemaError(format!("{:#}", e)),
                    };
                    let _ = msg_tx.send(msg).await;
                }
                DbCommand::ExecuteQuery(sql) => {
                    let result = execute_query(&pool, &sql).await;
                    let msg = match result {
                        Ok(out) => DbMessage::QueryResult {
                            columns: out.columns,
                            rows: out.rows,
                            elapsed_ms: out.elapsed_ms,
                        },
                        Err(e) => DbMessage::QueryError(format!("{:#}", e)),
                    };
                    let _ = msg_tx.send(msg).await;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_connect_sqlite_memory() {
        sqlx::any::install_default_drivers();
        let pool = connect("sqlite::memory:").await.unwrap();
        drop(pool);
    }

    #[tokio::test]
    async fn test_load_schema_sqlite() {
        sqlx::any::install_default_drivers();
        let pool = connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE users (id INTEGER, name TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE orders (id INTEGER, amount REAL)")
            .execute(&pool)
            .await
            .unwrap();

        let tables = load_schema(&pool, DbType::Sqlite).await.unwrap();
        let names: Vec<&str> = tables.iter().map(|t| t.name.as_str()).collect();
        assert!(names.contains(&"users"), "expected users, got {:?}", names);
        assert!(names.contains(&"orders"), "expected orders, got {:?}", names);
    }

    #[tokio::test]
    async fn test_execute_query_sqlite() {
        sqlx::any::install_default_drivers();
        let pool = connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE items (id INTEGER, label TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO items VALUES (1, 'alpha'), (2, 'beta')")
            .execute(&pool)
            .await
            .unwrap();

        let out = execute_query(&pool, "SELECT * FROM items ORDER BY id").await.unwrap();

        assert_eq!(out.columns, vec!["id", "label"]);
        assert_eq!(out.rows.len(), 2);
        assert_eq!(out.rows[0], vec!["1", "alpha"]);
        assert_eq!(out.rows[1], vec!["2", "beta"]);
    }

    #[tokio::test]
    async fn test_execute_query_empty_result() {
        sqlx::any::install_default_drivers();
        let pool = connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE empty_table (id INTEGER)")
            .execute(&pool)
            .await
            .unwrap();

        let out = execute_query(&pool, "SELECT * FROM empty_table").await.unwrap();
        assert_eq!(out.rows.len(), 0);
    }
}
