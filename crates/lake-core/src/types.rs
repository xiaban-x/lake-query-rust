use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// 支持的文件格式
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileFormat {
    Csv,
    Json,
}

/// 查询请求
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryRequest {
    /// SQL 查询语句
    pub sql: String,
    /// 最大返回行数 (可选，默认 1000)
    #[serde(default = "default_limit")]
    pub limit: usize,
}

fn default_limit() -> usize {
    1000
}

/// 查询结果的单行数据
pub type QueryResultRow = HashMap<String, serde_json::Value>;

/// 查询响应
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryResponse {
    /// 列名列表
    pub columns: Vec<String>,
    /// 数据行
    pub rows: Vec<QueryResultRow>,
    /// 返回行数
    pub row_count: usize,
    /// 查询耗时（毫秒）
    pub elapsed_ms: u64,
}
