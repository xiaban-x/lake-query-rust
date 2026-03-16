use anyhow::Result;
use lake_storage::MetadataCatalog;
use std::sync::Arc;

/// Schema 上下文 — 从 MetadataCatalog 动态生成当前可用表的结构信息
///
/// 用于注入到 LLM 的 System Prompt 中，让 AI 了解数据库 Schema 以生成正确的 SQL。
pub struct SchemaContext {
    catalog: Arc<MetadataCatalog>,
}

impl SchemaContext {
    pub fn new(catalog: Arc<MetadataCatalog>) -> Self {
        Self { catalog }
    }

    /// 生成可用表的 Schema 描述（用于注入 System Prompt）
    ///
    /// 输出格式类似：
    /// ```text
    /// 可用数据表:
    /// 1. 表名: employees
    ///    类型: csv
    ///    列:
    ///    - id (Int64, NOT NULL)
    ///    - name (Utf8, NULLABLE)
    ///    - salary (Float64, NULLABLE)
    ///    行数: 1000
    ///
    /// 2. 表名: orders
    ///    ...
    /// ```
    pub fn generate_schema_prompt(&self) -> Result<String> {
        let sources = self.catalog.list_sources()?;

        if sources.is_empty() {
            return Ok("当前没有已注册的数据表。用户需要先导入数据。".to_string());
        }

        let mut prompt = String::from("## 可用数据表\n\n");
        prompt.push_str(&format!("共 {} 张表可供查询：\n\n", sources.len()));

        for (i, source) in sources.iter().enumerate() {
            prompt.push_str(&format!("### {}. 表名: `{}`\n", i + 1, source.table_name));
            prompt.push_str(&format!("- 数据源类型: {}\n", source.source_type));
            prompt.push_str(&format!("- 行数: {}\n", source.row_count));
            prompt.push_str("- 列定义:\n");

            if source.schema.columns.is_empty() {
                prompt.push_str("  (无列信息)\n");
            } else {
                for col in &source.schema.columns {
                    let nullable_str = if col.nullable { "NULLABLE" } else { "NOT NULL" };
                    prompt.push_str(&format!("  - `{}` ({}, {})\n", col.name, col.data_type, nullable_str));
                }
            }

            prompt.push('\n');
        }

        Ok(prompt)
    }

    /// 生成简洁版的 Schema 信息（用于 token 紧张时）
    pub fn generate_compact_schema(&self) -> Result<String> {
        let sources = self.catalog.list_sources()?;

        if sources.is_empty() {
            return Ok("无可用表。".to_string());
        }

        let mut prompt = String::from("Tables:\n");

        for source in &sources {
            let cols: Vec<String> = source
                .schema
                .columns
                .iter()
                .map(|c| format!("{}: {}", c.name, c.data_type))
                .collect();

            prompt.push_str(&format!(
                "- {} [{}] ({}): {}\n",
                source.table_name,
                source.source_type,
                source.row_count,
                cols.join(", ")
            ));
        }

        Ok(prompt)
    }

    /// 获取当前表名列表
    pub fn table_names(&self) -> Result<Vec<String>> {
        let sources = self.catalog.list_sources()?;
        Ok(sources.into_iter().map(|s| s.table_name).collect())
    }

    /// 检查指定表名是否存在
    pub fn has_table(&self, table_name: &str) -> Result<bool> {
        let sources = self.catalog.list_sources()?;
        Ok(sources.iter().any(|s| s.table_name == table_name))
    }
}
