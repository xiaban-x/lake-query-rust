use anyhow::{Context, Result};
use datafusion::arrow::array::*;
use datafusion::arrow::datatypes::DataType;
use datafusion::prelude::*;
use lake_core::types::{QueryRequest, QueryResponse, QueryResultRow};
use lake_core::LakeError;
use lake_storage::MetadataCatalog;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;
use tracing::{error, info};

/// 湖仓查询引擎 — 基于 DataFusion
pub struct LakeQueryEngine {
    ctx: SessionContext,
    catalog: Arc<MetadataCatalog>,
}

impl LakeQueryEngine {
    /// 创建查询引擎实例
    pub fn new(catalog: Arc<MetadataCatalog>) -> Self {
        let config = SessionConfig::new()
            .with_information_schema(true)
            .with_default_catalog_and_schema("lake", "public");

        let ctx = SessionContext::new_with_config(config);

        Self { ctx, catalog }
    }

    /// 从元数据目录中恢复所有已注册的数据源
    pub async fn restore_from_catalog(&self) -> Result<()> {
        let sources = self.catalog.list_sources()?;
        info!("Restoring {} data sources from catalog", sources.len());

        for source in &sources {
            let path = Path::new(&source.file_path);
            if !path.exists() {
                error!(
                    "Data file not found for table '{}': {:?}",
                    source.table_name, path
                );
                continue;
            }

            match source.source_type {
                lake_core::DataSourceType::Csv => {
                    self.register_csv(&source.table_name, path).await?;
                }
                lake_core::DataSourceType::Json => {
                    self.register_json(&source.table_name, path).await?;
                }
                _ => {
                    info!(
                        "Skipping unsupported source type: {} for table '{}'",
                        source.source_type, source.table_name
                    );
                }
            }
        }
        Ok(())
    }

    /// 注册 CSV 文件为可查询表
    ///
    /// 如果同名表已存在，先注销再注册（支持重复导入/覆盖）。
    pub async fn register_csv(&self, table_name: &str, file_path: &Path) -> Result<()> {
        // 如果同名表已存在，先注销（DataFusion 不允许重复注册）
        if self.ctx.table_exist(table_name).unwrap_or(false) {
            info!("Table '{}' already exists, deregistering first", table_name);
            let _ = self.ctx.deregister_table(table_name);
        }

        let path_str = file_path.to_str().unwrap_or_default();

        let options = CsvReadOptions::new()
            .has_header(true)
            .file_extension(".csv");

        self.ctx
            .register_csv(table_name, path_str, options)
            .await
            .with_context(|| {
                format!(
                    "Failed to register CSV '{}' as table '{}' (path exists: {})",
                    file_path.display(),
                    table_name,
                    file_path.exists()
                )
            })?;

        info!(
            "Registered CSV table '{}' from {:?}",
            table_name, file_path
        );
        Ok(())
    }

    /// 注册 JSON 文件为可查询表
    ///
    /// 如果同名表已存在，先注销再注册（支持重复导入/覆盖）。
    pub async fn register_json(&self, table_name: &str, file_path: &Path) -> Result<()> {
        // 如果同名表已存在，先注销
        if self.ctx.table_exist(table_name).unwrap_or(false) {
            info!("Table '{}' already exists, deregistering first", table_name);
            let _ = self.ctx.deregister_table(table_name);
        }

        // 根据文件实际扩展名设置 file_extension，
        // DataFusion 默认只匹配 ".json"，但我们的文件可能是 ".ndjson"
        let ext = file_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e))
            .unwrap_or_else(|| ".json".to_string());

        let options = NdJsonReadOptions::default().file_extension(&ext);

        self.ctx
            .register_json(
                table_name,
                file_path.to_str().unwrap_or_default(),
                options,
            )
            .await
            .with_context(|| {
                format!(
                    "Failed to register JSON '{}' as table '{}' (path exists: {})",
                    file_path.display(),
                    table_name,
                    file_path.exists()
                )
            })?;

        info!(
            "Registered JSON table '{}' from {:?}",
            table_name, file_path
        );
        Ok(())
    }

    /// 执行 SQL 查询
    pub async fn execute_sql(&self, request: &QueryRequest) -> Result<QueryResponse> {
        let start = Instant::now();
        info!("Executing SQL: {}", request.sql);

        // 执行 SQL
        let df = self
            .ctx
            .sql(&request.sql)
            .await
            .map_err(|e| LakeError::SqlParse(e.to_string()))?;

        // 限制返回行数
        let df = df.limit(0, Some(request.limit))?;

        // 收集结果
        let batches = df
            .collect()
            .await
            .map_err(|e| LakeError::Engine(e.to_string()))?;

        // 转换为 JSON 格式
        let mut columns = Vec::new();
        let mut rows = Vec::new();

        if let Some(first_batch) = batches.first() {
            // 提取列名
            columns = first_batch
                .schema()
                .fields()
                .iter()
                .map(|f| f.name().clone())
                .collect();

            // 转换每行数据
            for batch in &batches {
                for row_idx in 0..batch.num_rows() {
                    let mut row: QueryResultRow = HashMap::new();
                    for (col_idx, field) in batch.schema().fields().iter().enumerate() {
                        let col = batch.column(col_idx);
                        let value = array_value_to_json(col, row_idx);
                        row.insert(field.name().clone(), value);
                    }
                    rows.push(row);
                }
            }
        }

        let elapsed = start.elapsed();
        let row_count = rows.len();

        info!(
            "Query completed: {} rows in {:.2}ms",
            row_count,
            elapsed.as_secs_f64() * 1000.0
        );

        Ok(QueryResponse {
            columns,
            rows,
            row_count,
            elapsed_ms: elapsed.as_millis() as u64,
        })
    }

    /// 列出所有已注册的表
    pub async fn list_tables(&self) -> Result<Vec<String>> {
        let catalog = self.ctx.catalog("lake");
        if let Some(catalog) = catalog {
            if let Some(schema) = catalog.schema("public") {
                return Ok(schema.table_names());
            }
        }
        Ok(vec![])
    }

    /// 获取 SessionContext 引用（供高级使用）
    pub fn session_context(&self) -> &SessionContext {
        &self.ctx
    }
}

/// 将 Arrow Array 中的单个值转换为 JSON Value
fn array_value_to_json(
    array: &dyn datafusion::arrow::array::Array,
    index: usize,
) -> serde_json::Value {
    if array.is_null(index) {
        return serde_json::Value::Null;
    }

    match array.data_type() {
        DataType::Boolean => {
            let arr = array.as_any().downcast_ref::<BooleanArray>().unwrap();
            serde_json::Value::Bool(arr.value(index))
        }
        DataType::Int8 => {
            let arr = array.as_any().downcast_ref::<Int8Array>().unwrap();
            serde_json::json!(arr.value(index))
        }
        DataType::Int16 => {
            let arr = array.as_any().downcast_ref::<Int16Array>().unwrap();
            serde_json::json!(arr.value(index))
        }
        DataType::Int32 => {
            let arr = array.as_any().downcast_ref::<Int32Array>().unwrap();
            serde_json::json!(arr.value(index))
        }
        DataType::Int64 => {
            let arr = array.as_any().downcast_ref::<Int64Array>().unwrap();
            serde_json::json!(arr.value(index))
        }
        DataType::UInt8 => {
            let arr = array.as_any().downcast_ref::<UInt8Array>().unwrap();
            serde_json::json!(arr.value(index))
        }
        DataType::UInt16 => {
            let arr = array.as_any().downcast_ref::<UInt16Array>().unwrap();
            serde_json::json!(arr.value(index))
        }
        DataType::UInt32 => {
            let arr = array.as_any().downcast_ref::<UInt32Array>().unwrap();
            serde_json::json!(arr.value(index))
        }
        DataType::UInt64 => {
            let arr = array.as_any().downcast_ref::<UInt64Array>().unwrap();
            serde_json::json!(arr.value(index))
        }
        DataType::Float32 => {
            let arr = array.as_any().downcast_ref::<Float32Array>().unwrap();
            serde_json::json!(arr.value(index))
        }
        DataType::Float64 => {
            let arr = array.as_any().downcast_ref::<Float64Array>().unwrap();
            serde_json::json!(arr.value(index))
        }
        DataType::Utf8 => {
            let arr = array.as_any().downcast_ref::<StringArray>().unwrap();
            serde_json::Value::String(arr.value(index).to_string())
        }
        DataType::LargeUtf8 => {
            let arr = array.as_any().downcast_ref::<LargeStringArray>().unwrap();
            serde_json::Value::String(arr.value(index).to_string())
        }
        DataType::Date32 => {
            let arr = array.as_any().downcast_ref::<Date32Array>().unwrap();
            serde_json::json!(arr.value_as_date(index).map(|d| d.to_string()))
        }
        DataType::Date64 => {
            let arr = array.as_any().downcast_ref::<Date64Array>().unwrap();
            serde_json::json!(arr.value_as_datetime(index).map(|d| d.to_string()))
        }
        DataType::Timestamp(_, _) => {
            // 通用处理：转为字符串
            serde_json::Value::String(format!("{:?}", array))
        }
        _ => {
            // 对于其他类型，尝试转为字符串表示
            serde_json::Value::String(format!("unsupported_type:{}", array.data_type()))
        }
    }
}
