use anyhow::Result;
use sqlx::{AnyPool, Column, MySqlPool, Row};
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

/// SQLx `AnyPool` cannot decode MySQL `TIMESTAMP`/`DATETIME`; use native `MySqlPool` for `mysql://` URLs.
pub enum DbPool {
    Any(AnyPool),
    Mysql(MySqlPool),
}

#[derive(Debug)]
pub enum DbCommand {
    LoadSchema,
    /// Switch MySQL `information_schema` / explorer context to this schema (no `USE`; queries stay qualified in the UI).
    SelectMysqlDatabase(String),
    ExecuteQuery(String),
}

#[derive(Debug)]
pub enum DbMessage {
    /// User-visible schemas on the server (MySQL only; excludes system DBs).
    DatabasesLoaded(Vec<String>),
    SchemaLoaded {
        tables: Vec<TableInfo>,
        /// When set, explorer-generated `SELECT` uses `schema`.`table` (pooled connections may not honor URL default DB).
        mysql_schema: Option<String>,
    },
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

pub async fn connect(url: &str) -> Result<DbPool> {
    use sqlx::any::AnyPoolOptions;
    if url.starts_with("mysql") {
        let pool = sqlx::mysql::MySqlPoolOptions::new()
            .max_connections(5)
            .connect(url)
            .await?;
        return Ok(DbPool::Mysql(pool));
    }
    let max_conns = if url.starts_with("sqlite") && url.contains(":memory:") {
        1
    } else {
        5
    };
    let pool = AnyPoolOptions::new()
        .max_connections(max_conns)
        .connect(url)
        .await?;
    Ok(DbPool::Any(pool))
}

pub async fn load_schema(pool: &DbPool, db_type: DbType) -> Result<Vec<TableInfo>> {
    match pool {
        DbPool::Mysql(p) => load_schema_mysql(p).await,
        DbPool::Any(p) => load_schema_any(p, db_type).await,
    }
}

/// Backtick-quote a MySQL identifier (` → ``).
pub fn mysql_quote_ident(ident: &str) -> String {
    format!("`{}`", ident.replace('`', "``"))
}

const MYSQL_SYSTEM_SCHEMAS: &[&str] =
    &["information_schema", "mysql", "performance_schema", "sys"];

fn is_mysql_system_schema(name: &str) -> bool {
    MYSQL_SYSTEM_SCHEMAS
        .iter()
        .any(|s| s.eq_ignore_ascii_case(name))
}

/// Decode a MySQL text column (sqlx may surface `String`, `&str`, or bytes depending on type).
fn mysql_col_as_string(row: &sqlx::mysql::MySqlRow, i: usize) -> Option<String> {
    use sqlx::Row;
    if i >= row.columns().len() {
        return None;
    }
    row.try_get::<String, _>(i)
        .ok()
        .or_else(|| row.try_get::<&str, _>(i).ok().map(str::to_string))
        .or_else(|| {
            row.try_get::<Vec<u8>, _>(i)
                .ok()
                .and_then(|v| String::from_utf8(v).ok())
        })
}

fn mysql_first_text_col(row: &sqlx::mysql::MySqlRow) -> Option<String> {
    mysql_col_as_string(row, 0).or_else(|| {
        use sqlx::Row;
        row.try_get::<String, _>("Database")
            .ok()
            .or_else(|| row.try_get::<&str, _>("Database").ok().map(str::to_string))
    })
}

/// Prefer `SHOW DATABASES` (works with broader grants than `information_schema.schemata`).
async fn list_mysql_databases(pool: &MySqlPool) -> Result<Vec<String>> {
    let rows = sqlx::query("SHOW DATABASES").fetch_all(pool).await?;
    let mut names: Vec<String> = rows
        .iter()
        .filter_map(|r| mysql_first_text_col(r))
        .filter(|s| !s.is_empty() && !is_mysql_system_schema(s))
        .collect();
    if names.is_empty() {
        names = rows
            .iter()
            .filter_map(|r| mysql_first_text_col(r))
            .filter(|s| !s.is_empty())
            .collect();
    }
    names.sort_unstable_by(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()));
    Ok(names)
}

async fn list_mysql_tables(pool: &MySqlPool, schema: &str) -> Result<Vec<TableInfo>> {
    let rows = sqlx::query(
        "SELECT table_name AS name FROM information_schema.tables \
         WHERE table_schema = ? AND table_type = 'BASE TABLE' \
         ORDER BY table_name",
    )
    .bind(schema)
    .fetch_all(pool)
    .await?;
    let mut out: Vec<TableInfo> = rows
        .iter()
        .map(|r| TableInfo {
            name: r
                .try_get::<String, _>("name")
                .or_else(|_| r.try_get::<String, _>(0))
                .unwrap_or_default(),
        })
        .filter(|t| !t.name.is_empty())
        .collect();
    if out.is_empty() {
        let q = format!("SHOW TABLES FROM `{}`", schema.replace('`', "``"));
        let show_rows = sqlx::query(&q).fetch_all(pool).await?;
        out = show_rows
            .iter()
            .filter_map(|r| {
                mysql_first_text_col(r)
                    .filter(|n| !n.is_empty())
                    .map(|name| TableInfo { name })
            })
            .collect();
    }
    Ok(out)
}

async fn load_schema_any(pool: &AnyPool, db_type: DbType) -> Result<Vec<TableInfo>> {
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

    Ok(rows
        .iter()
        .map(|r| TableInfo {
            name: r.try_get::<String, _>("name").unwrap_or_default(),
        })
        .collect())
}

async fn load_schema_mysql(pool: &MySqlPool) -> Result<Vec<TableInfo>> {
    let rows = sqlx::query(
        "SELECT table_name AS name FROM information_schema.tables \
         WHERE table_schema = DATABASE() AND table_type = 'BASE TABLE' \
         ORDER BY table_name",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| TableInfo {
            name: r.try_get::<String, _>("name").unwrap_or_default(),
        })
        .collect())
}

async fn mysql_load_explorer(
    pool: &MySqlPool,
    mysql_active_schema: &mut Option<String>,
    msg_tx: &mpsc::Sender<DbMessage>,
) -> Result<()> {
    let dbs = list_mysql_databases(pool).await?;
    if mysql_active_schema.is_none() {
        *mysql_active_schema = dbs.first().cloned();
    }
    let _ = msg_tx
        .send(DbMessage::DatabasesLoaded(dbs))
        .await;
    match mysql_active_schema.as_ref() {
        Some(sch) => {
            let tables = list_mysql_tables(pool, sch).await?;
            let _ = msg_tx
                .send(DbMessage::SchemaLoaded {
                    tables,
                    mysql_schema: Some(sch.clone()),
                })
                .await;
        }
        None => {
            let _ = msg_tx
                .send(DbMessage::SchemaLoaded {
                    tables: vec![],
                    mysql_schema: None,
                })
                .await;
        }
    }
    Ok(())
}

fn mysql_cell_as_string<'r>(row: &'r sqlx::mysql::MySqlRow, i: usize) -> String {
    use sqlx::types::chrono::{DateTime, Local, NaiveDateTime, Utc};
    row.try_get::<String, _>(i)
        .or_else(|_| row.try_get::<i64, _>(i).map(|v| v.to_string()))
        .or_else(|_| row.try_get::<f64, _>(i).map(|v| v.to_string()))
        .or_else(|_| row.try_get::<bool, _>(i).map(|v| v.to_string()))
        .or_else(|_| row.try_get::<NaiveDateTime, _>(i).map(|v| v.to_string()))
        .or_else(|_| row.try_get::<DateTime<Utc>, _>(i).map(|v| v.to_string()))
        .or_else(|_| row.try_get::<DateTime<Local>, _>(i).map(|v| v.to_string()))
        .unwrap_or_else(|_| "NULL".to_string())
}

pub async fn execute_query(pool: &DbPool, sql: &str) -> Result<QueryOutput> {
    match pool {
        DbPool::Mysql(p) => execute_query_mysql(p, sql).await,
        DbPool::Any(p) => execute_query_any(p, sql).await,
    }
}

async fn execute_query_any(pool: &AnyPool, sql: &str) -> Result<QueryOutput> {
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

async fn execute_query_mysql(pool: &MySqlPool, sql: &str) -> Result<QueryOutput> {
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
                .map(|i| mysql_cell_as_string(row, i))
                .collect()
        })
        .collect();

    Ok(QueryOutput {
        columns,
        rows: data_rows,
        elapsed_ms,
    })
}

/// `mysql_url_schema`: from URL / `-d`; `None` picks the first non-system database on the server.
pub fn spawn_db_task(
    pool: DbPool,
    db_type: DbType,
    mysql_url_schema: Option<String>,
    mut cmd_rx: mpsc::Receiver<DbCommand>,
    msg_tx: mpsc::Sender<DbMessage>,
) {
    let mut mysql_active_schema: Option<String> = mysql_url_schema;
    tokio::spawn(async move {
        while let Some(cmd) = cmd_rx.recv().await {
            match cmd {
                DbCommand::LoadSchema => {
                    let result = match &pool {
                        DbPool::Mysql(p) => mysql_load_explorer(p, &mut mysql_active_schema, &msg_tx).await,
                        DbPool::Any(_) => {
                            let result = load_schema(&pool, db_type).await;
                            match result {
                                Ok(tables) => {
                                    let _ = msg_tx
                                        .send(DbMessage::SchemaLoaded {
                                            tables,
                                            mysql_schema: None,
                                        })
                                        .await;
                                    Ok(())
                                }
                                Err(e) => Err(e),
                            }
                        }
                    };
                    if let Err(e) = result {
                        let _ = msg_tx
                            .send(DbMessage::SchemaError(format!("{:#}", e)))
                            .await;
                    }
                }
                DbCommand::SelectMysqlDatabase(name) => {
                    let result = match &pool {
                        DbPool::Mysql(p) => {
                            mysql_active_schema = Some(name);
                            mysql_load_explorer(p, &mut mysql_active_schema, &msg_tx).await
                        }
                        DbPool::Any(_) => Ok(()),
                    };
                    if let Err(e) = result {
                        let _ = msg_tx
                            .send(DbMessage::SchemaError(format!("{:#}", e)))
                            .await;
                    }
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
        assert!(matches!(pool, DbPool::Any(_)));
        drop(pool);
    }

    #[tokio::test]
    async fn test_load_schema_sqlite() {
        sqlx::any::install_default_drivers();
        let pool = connect("sqlite::memory:").await.unwrap();
        let DbPool::Any(ref pool) = pool else {
            panic!("expected Any pool");
        };
        sqlx::query("CREATE TABLE users (id INTEGER, name TEXT)")
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("CREATE TABLE orders (id INTEGER, amount REAL)")
            .execute(pool)
            .await
            .unwrap();

        let tables = load_schema(&DbPool::Any(pool.clone()), DbType::Sqlite)
            .await
            .unwrap();
        let names: Vec<&str> = tables.iter().map(|t| t.name.as_str()).collect();
        assert!(names.contains(&"users"), "expected users, got {:?}", names);
        assert!(names.contains(&"orders"), "expected orders, got {:?}", names);
    }

    #[tokio::test]
    async fn test_execute_query_sqlite() {
        sqlx::any::install_default_drivers();
        let pool = connect("sqlite::memory:").await.unwrap();
        let DbPool::Any(ref pool) = pool else {
            panic!("expected Any pool");
        };
        sqlx::query("CREATE TABLE items (id INTEGER, label TEXT)")
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO items VALUES (1, 'alpha'), (2, 'beta')")
            .execute(pool)
            .await
            .unwrap();

        let out = execute_query(&DbPool::Any(pool.clone()), "SELECT * FROM items ORDER BY id")
            .await
            .unwrap();

        assert_eq!(out.columns, vec!["id", "label"]);
        assert_eq!(out.rows.len(), 2);
        assert_eq!(out.rows[0], vec!["1", "alpha"]);
        assert_eq!(out.rows[1], vec!["2", "beta"]);
    }

    #[tokio::test]
    async fn test_execute_query_empty_result() {
        sqlx::any::install_default_drivers();
        let pool = connect("sqlite::memory:").await.unwrap();
        let DbPool::Any(ref pool) = pool else {
            panic!("expected Any pool");
        };
        sqlx::query("CREATE TABLE empty_table (id INTEGER)")
            .execute(pool)
            .await
            .unwrap();

        let out = execute_query(&DbPool::Any(pool.clone()), "SELECT * FROM empty_table")
            .await
            .unwrap();
        assert_eq!(out.rows.len(), 0);
    }
}
