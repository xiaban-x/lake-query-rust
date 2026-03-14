use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// 数据源类型
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum DataSourceType {
    /// CSV 文件
    Csv,
    /// JSON 文件
    Json,
    /// Parquet 文件 (未来支持)
    Parquet,
    /// 邮件数据 (阶段二)
    Email,
    /// 文档数据 (阶段二)
    Document,
    /// 图片数据 (阶段二)
    Image,
}

impl DataSourceType {
    pub fn as_str(&self) -> &str {
        match self {
            DataSourceType::Csv => "csv",
            DataSourceType::Json => "json",
            DataSourceType::Parquet => "parquet",
            DataSourceType::Email => "email",
            DataSourceType::Document => "document",
            DataSourceType::Image => "image",
        }
    }
}

impl std::fmt::Display for DataSourceType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// 列 schema 定义
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColumnSchema {
    /// 列名
    pub name: String,
    /// 数据类型 (以字符串表示，如 "Utf8", "Int64", "Float64", "Boolean")
    pub data_type: String,
    /// 是否可空
    pub nullable: bool,
}

/// 表 schema 定义
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableSchema {
    /// 表名（也是注册到 DataFusion 的名称）
    pub table_name: String,
    /// 列定义
    pub columns: Vec<ColumnSchema>,
}

/// 数据源元数据
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataSourceMeta {
    /// 唯一 ID
    pub id: String,
    /// 在查询引擎中注册的表名
    pub table_name: String,
    /// 数据源类型
    pub source_type: DataSourceType,
    /// 原始文件路径
    pub file_path: String,
    /// 表 schema
    pub schema: TableSchema,
    /// 记录数
    pub row_count: u64,
    /// 文件大小（字节）
    pub file_size_bytes: u64,
    /// 创建时间
    pub created_at: DateTime<Utc>,
    /// 最后更新时间
    pub updated_at: DateTime<Utc>,
}

impl DataSourceMeta {
    pub fn new(
        table_name: String,
        source_type: DataSourceType,
        file_path: String,
        schema: TableSchema,
        row_count: u64,
        file_size_bytes: u64,
    ) -> Self {
        let now = Utc::now();
        Self {
            id: Uuid::new_v4().to_string(),
            table_name,
            source_type,
            file_path,
            schema,
            row_count,
            file_size_bytes,
            created_at: now,
            updated_at: now,
        }
    }
}
