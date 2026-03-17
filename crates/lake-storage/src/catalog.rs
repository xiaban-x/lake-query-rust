use anyhow::{Context, Result};
use lake_core::metadata::{ColumnSchema, DataSourceMeta, DataSourceType, TableSchema};
use rusqlite::{params, Connection};
use std::path::Path;
use std::sync::Mutex;
use tracing::info;

/// SQLite 元数据目录 — 管理所有数据源的注册信息
pub struct MetadataCatalog {
    conn: Mutex<Connection>,
}

impl MetadataCatalog {
    /// 创建/打开元数据目录
    pub fn open(db_path: &Path) -> Result<Self> {
        // 确保父目录存在
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let conn = Connection::open(db_path)
            .with_context(|| format!("Failed to open metadata db at {:?}", db_path))?;

        let catalog = Self {
            conn: Mutex::new(conn),
        };
        catalog.init_tables()?;
        info!("Metadata catalog opened at {:?}", db_path);
        Ok(catalog)
    }

    /// 使用内存数据库（用于测试）
    pub fn in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let catalog = Self {
            conn: Mutex::new(conn),
        };
        catalog.init_tables()?;
        Ok(catalog)
    }

    /// 初始化表结构
    fn init_tables(&self) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS data_sources (
                id TEXT PRIMARY KEY,
                table_name TEXT NOT NULL UNIQUE,
                source_type TEXT NOT NULL,
                file_path TEXT NOT NULL,
                row_count INTEGER NOT NULL DEFAULT 0,
                file_size_bytes INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS column_schemas (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_id TEXT NOT NULL,
                column_name TEXT NOT NULL,
                data_type TEXT NOT NULL,
                nullable INTEGER NOT NULL DEFAULT 1,
                column_order INTEGER NOT NULL,
                FOREIGN KEY (source_id) REFERENCES data_sources(id) ON DELETE CASCADE
            );

            CREATE INDEX IF NOT EXISTS idx_column_schemas_source_id
                ON column_schemas(source_id);
            CREATE INDEX IF NOT EXISTS idx_data_sources_table_name
                ON data_sources(table_name);
            ",
        )?;
        Ok(())
    }

    /// 注册数据源
    pub fn register_source(&self, meta: &DataSourceMeta) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let tx = conn.unchecked_transaction()?;

        tx.execute(
            "INSERT OR REPLACE INTO data_sources
             (id, table_name, source_type, file_path, row_count, file_size_bytes, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                meta.id,
                meta.table_name,
                meta.source_type.as_str(),
                meta.file_path,
                meta.row_count,
                meta.file_size_bytes,
                meta.created_at.to_rfc3339(),
                meta.updated_at.to_rfc3339(),
            ],
        )?;

        // 先删除旧的列定义
        tx.execute(
            "DELETE FROM column_schemas WHERE source_id = ?1",
            params![meta.id],
        )?;

        // 插入新的列定义
        for (i, col) in meta.schema.columns.iter().enumerate() {
            tx.execute(
                "INSERT INTO column_schemas (source_id, column_name, data_type, nullable, column_order)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![meta.id, col.name, col.data_type, col.nullable as i32, i as i32],
            )?;
        }

        tx.commit()?;
        info!(
            "Registered data source: {} (table: {})",
            meta.id, meta.table_name
        );
        Ok(())
    }

    /// 获取所有数据源
    pub fn list_sources(&self) -> Result<Vec<DataSourceMeta>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, table_name, source_type, file_path, row_count, file_size_bytes, created_at, updated_at
             FROM data_sources ORDER BY created_at DESC",
        )?;

        let sources: Vec<_> = stmt
            .query_map([], |row| {
                let id: String = row.get(0)?;
                let table_name: String = row.get(1)?;
                let source_type_str: String = row.get(2)?;
                let file_path: String = row.get(3)?;
                let row_count: u64 = row.get(4)?;
                let file_size_bytes: u64 = row.get(5)?;
                let created_at: String = row.get(6)?;
                let updated_at: String = row.get(7)?;
                Ok((
                    id,
                    table_name,
                    source_type_str,
                    file_path,
                    row_count,
                    file_size_bytes,
                    created_at,
                    updated_at,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut result = Vec::new();
        for (id, table_name, source_type_str, file_path, row_count, file_size_bytes, created_at, updated_at) in sources {
            let source_type = parse_source_type(&source_type_str);
            let columns = Self::get_columns_for_source_with_conn(&conn, &id)?;

            result.push(DataSourceMeta {
                id,
                table_name: table_name.clone(),
                source_type,
                file_path,
                schema: TableSchema {
                    table_name,
                    columns,
                },
                row_count,
                file_size_bytes,
                created_at: chrono::DateTime::parse_from_rfc3339(&created_at)
                    .unwrap_or_default()
                    .with_timezone(&chrono::Utc),
                updated_at: chrono::DateTime::parse_from_rfc3339(&updated_at)
                    .unwrap_or_default()
                    .with_timezone(&chrono::Utc),
            });
        }

        Ok(result)
    }

    /// 根据表名获取数据源
    pub fn get_source_by_table(&self, table_name: &str) -> Result<Option<DataSourceMeta>> {
        let all = self.list_sources()?;
        Ok(all.into_iter().find(|s| s.table_name == table_name))
    }

    /// 删除数据源
    /// 返回被删除的 source_id（如果存在），方便调用者清理关联的向量
    pub fn remove_source(&self, table_name: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();

        // 先获取 source_id
        let source_id: Option<String> = conn
            .query_row(
                "SELECT id FROM data_sources WHERE table_name = ?1",
                params![table_name],
                |row| row.get(0),
            )
            .ok();

        if let Some(id) = source_id {
            conn.execute("DELETE FROM column_schemas WHERE source_id = ?1", params![id])?;
            conn.execute("DELETE FROM data_sources WHERE id = ?1", params![id])?;
            info!("Removed data source: {} (id={})", table_name, id);
            Ok(Some(id))
        } else {
            Ok(None)
        }
    }

    /// 获取数据源的列信息（内部方法，使用已有连接，避免 Mutex 死锁）
    fn get_columns_for_source_with_conn(conn: &Connection, source_id: &str) -> Result<Vec<ColumnSchema>> {
        let mut stmt = conn.prepare(
            "SELECT column_name, data_type, nullable FROM column_schemas
             WHERE source_id = ?1 ORDER BY column_order",
        )?;

        let columns = stmt
            .query_map(params![source_id], |row| {
                let name: String = row.get(0)?;
                let data_type: String = row.get(1)?;
                let nullable: i32 = row.get(2)?;
                Ok(ColumnSchema {
                    name,
                    data_type,
                    nullable: nullable != 0,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(columns)
    }
}

fn parse_source_type(s: &str) -> DataSourceType {
    match s {
        "csv" => DataSourceType::Csv,
        "json" => DataSourceType::Json,
        "parquet" => DataSourceType::Parquet,
        "email" => DataSourceType::Email,
        "document" => DataSourceType::Document,
        "image" => DataSourceType::Image,
        _ => DataSourceType::Csv,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_register_and_list() -> Result<()> {
        let catalog = MetadataCatalog::in_memory()?;

        let meta = DataSourceMeta::new(
            "test_table".to_string(),
            DataSourceType::Csv,
            "/data/test.csv".to_string(),
            TableSchema {
                table_name: "test_table".to_string(),
                columns: vec![
                    ColumnSchema {
                        name: "id".to_string(),
                        data_type: "Int64".to_string(),
                        nullable: false,
                    },
                    ColumnSchema {
                        name: "name".to_string(),
                        data_type: "Utf8".to_string(),
                        nullable: true,
                    },
                ],
            },
            100,
            2048,
        );

        catalog.register_source(&meta)?;

        let sources = catalog.list_sources()?;
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].table_name, "test_table");
        assert_eq!(sources[0].schema.columns.len(), 2);

        Ok(())
    }

    #[test]
    fn test_remove_source() -> Result<()> {
        let catalog = MetadataCatalog::in_memory()?;

        let meta = DataSourceMeta::new(
            "to_remove".to_string(),
            DataSourceType::Json,
            "/data/test.json".to_string(),
            TableSchema {
                table_name: "to_remove".to_string(),
                columns: vec![],
            },
            0,
            0,
        );

        catalog.register_source(&meta)?;
        assert!(catalog.remove_source("to_remove")?);
        assert_eq!(catalog.list_sources()?.len(), 0);
        Ok(())
    }
}
