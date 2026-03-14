use anyhow::{Context, Result};
use lake_core::metadata::{ColumnSchema, DataSourceMeta, DataSourceType, TableSchema};
use std::path::Path;
use tracing::info;

/// CSV 数据导入器
pub struct CsvIngester;

impl CsvIngester {
    /// 分析 CSV 文件，提取 schema 和行数
    pub fn analyze(file_path: &Path) -> Result<CsvAnalysis> {
        let file_size = std::fs::metadata(file_path)
            .with_context(|| format!("Cannot read file metadata: {:?}", file_path))?
            .len();

        let mut reader = csv::ReaderBuilder::new()
            .has_headers(true)
            .from_path(file_path)
            .with_context(|| format!("Cannot open CSV file: {:?}", file_path))?;

        // 提取列名
        let headers: Vec<String> = reader
            .headers()
            .with_context(|| "Cannot read CSV headers")?
            .iter()
            .map(|h| h.to_string())
            .collect();

        if headers.is_empty() {
            anyhow::bail!("CSV file has no columns");
        }

        // 采样前 100 行来推断类型
        let mut row_count: u64 = 0;
        let mut type_samples: Vec<Vec<String>> = vec![Vec::new(); headers.len()];

        for result in reader.records().take(100) {
            let record = result?;
            row_count += 1;
            for (i, field) in record.iter().enumerate() {
                if i < type_samples.len() {
                    type_samples[i].push(field.to_string());
                }
            }
        }

        // 继续计数剩余行
        for result in reader.records() {
            let _ = result?;
            row_count += 1;
        }

        // 推断列类型
        let columns: Vec<ColumnSchema> = headers
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let data_type = infer_column_type(&type_samples[i]);
                let nullable = type_samples[i].iter().any(|v| v.is_empty());
                ColumnSchema {
                    name: name.clone(),
                    data_type,
                    nullable,
                }
            })
            .collect();

        info!(
            "CSV analysis complete: {:?} - {} columns, {} rows",
            file_path,
            columns.len(),
            row_count
        );

        Ok(CsvAnalysis {
            columns,
            row_count,
            file_size,
        })
    }

    /// 创建数据源元数据
    pub fn create_metadata(
        table_name: &str,
        file_path: &Path,
        analysis: &CsvAnalysis,
    ) -> DataSourceMeta {
        DataSourceMeta::new(
            table_name.to_string(),
            DataSourceType::Csv,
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

/// CSV 分析结果
pub struct CsvAnalysis {
    pub columns: Vec<ColumnSchema>,
    pub row_count: u64,
    pub file_size: u64,
}

/// 从样本值推断列类型
fn infer_column_type(samples: &[String]) -> String {
    let non_empty: Vec<&str> = samples.iter().filter(|s| !s.is_empty()).map(|s| s.as_str()).collect();

    if non_empty.is_empty() {
        return "Utf8".to_string();
    }

    // 尝试解析为整数
    if non_empty.iter().all(|s| s.parse::<i64>().is_ok()) {
        return "Int64".to_string();
    }

    // 尝试解析为浮点数
    if non_empty.iter().all(|s| s.parse::<f64>().is_ok()) {
        return "Float64".to_string();
    }

    // 尝试解析为布尔值
    if non_empty
        .iter()
        .all(|s| matches!(s.to_lowercase().as_str(), "true" | "false" | "0" | "1"))
    {
        return "Boolean".to_string();
    }

    // 默认为字符串
    "Utf8".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn test_csv_analysis() -> Result<()> {
        let temp = tempfile::NamedTempFile::new()?;
        writeln!(
            &temp,
            "id,name,score,active\n1,Alice,95.5,true\n2,Bob,87.3,false\n3,Charlie,,true"
        )?;

        let analysis = CsvIngester::analyze(temp.path())?;
        assert_eq!(analysis.row_count, 3);
        assert_eq!(analysis.columns.len(), 4);
        assert_eq!(analysis.columns[0].data_type, "Int64");
        assert_eq!(analysis.columns[1].data_type, "Utf8");
        assert_eq!(analysis.columns[2].data_type, "Float64");

        Ok(())
    }

    #[test]
    fn test_type_inference() {
        assert_eq!(
            infer_column_type(&["1".into(), "2".into(), "3".into()]),
            "Int64"
        );
        assert_eq!(
            infer_column_type(&["1.5".into(), "2.7".into()]),
            "Float64"
        );
        assert_eq!(
            infer_column_type(&["hello".into(), "world".into()]),
            "Utf8"
        );
        assert_eq!(infer_column_type(&[]), "Utf8");
    }
}
