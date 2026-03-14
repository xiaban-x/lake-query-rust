use anyhow::{Context, Result};
use lake_core::metadata::{ColumnSchema, DataSourceMeta, DataSourceType, TableSchema};
use std::path::Path;
use tracing::info;

/// JSON (NDJSON) 数据导入器
pub struct JsonIngester;

impl JsonIngester {
    /// 分析 NDJSON 文件，提取 schema 和行数
    pub fn analyze(file_path: &Path) -> Result<JsonAnalysis> {
        let file_size = std::fs::metadata(file_path)
            .with_context(|| format!("Cannot read file metadata: {:?}", file_path))?
            .len();

        let content = std::fs::read_to_string(file_path)
            .with_context(|| format!("Cannot read JSON file: {:?}", file_path))?;

        let mut columns_map: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        let mut row_count: u64 = 0;

        // 逐行解析 NDJSON
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }

            let value: serde_json::Value =
                serde_json::from_str(line).with_context(|| "Invalid JSON line")?;

            if let serde_json::Value::Object(map) = value {
                row_count += 1;
                for (key, val) in &map {
                    let inferred_type = json_value_to_type(val);
                    columns_map
                        .entry(key.clone())
                        .or_insert_with(|| inferred_type);
                }
            }
        }

        let columns: Vec<ColumnSchema> = columns_map
            .into_iter()
            .map(|(name, data_type)| ColumnSchema {
                name,
                data_type,
                nullable: true,
            })
            .collect();

        info!(
            "JSON analysis complete: {:?} - {} columns, {} rows",
            file_path,
            columns.len(),
            row_count
        );

        Ok(JsonAnalysis {
            columns,
            row_count,
            file_size,
        })
    }

    /// 创建数据源元数据
    pub fn create_metadata(
        table_name: &str,
        file_path: &Path,
        analysis: &JsonAnalysis,
    ) -> DataSourceMeta {
        DataSourceMeta::new(
            table_name.to_string(),
            DataSourceType::Json,
            file_path.to_string_lossy().to_string(),
            TableSchema {
                table_name: table_name.to_string(),
                columns: analysis.columns.clone(),
            },
            analysis.row_count,
            analysis.file_size,
        )
    }
}

/// JSON 分析结果
pub struct JsonAnalysis {
    pub columns: Vec<ColumnSchema>,
    pub row_count: u64,
    pub file_size: u64,
}

/// 从 JSON 值推断数据类型
fn json_value_to_type(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Bool(_) => "Boolean".to_string(),
        serde_json::Value::Number(n) => {
            if n.is_i64() {
                "Int64".to_string()
            } else {
                "Float64".to_string()
            }
        }
        serde_json::Value::String(_) => "Utf8".to_string(),
        serde_json::Value::Null => "Utf8".to_string(),
        serde_json::Value::Array(_) => "Utf8".to_string(), // 序列化为 JSON 字符串
        serde_json::Value::Object(_) => "Utf8".to_string(), // 序列化为 JSON 字符串
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn test_json_analysis() -> Result<()> {
        let temp = tempfile::NamedTempFile::new()?;
        writeln!(&temp, r#"{{"id":1,"name":"Alice","score":95.5}}"#)?;
        writeln!(&temp, r#"{{"id":2,"name":"Bob","score":87.3}}"#)?;

        let analysis = JsonIngester::analyze(temp.path())?;
        assert_eq!(analysis.row_count, 2);
        assert!(analysis.columns.len() >= 3);

        Ok(())
    }
}
