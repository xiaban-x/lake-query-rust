use serde_json::json;

use crate::llm::types::ToolDefinition;

/// 工具注册中心 — 管理所有可用的 AI Function 工具
pub struct ToolRegistry;

impl ToolRegistry {
    /// 获取所有可用工具的定义（用于发送给 LLM）
    pub fn all_tools(has_vector_search: bool) -> Vec<ToolDefinition> {
        let mut tools = vec![Self::sql_query_tool()];

        if has_vector_search {
            tools.push(Self::semantic_search_tool());
            tools.push(Self::hybrid_search_tool());
        }

        tools
    }

    /// SQL 查询工具
    fn sql_query_tool() -> ToolDefinition {
        ToolDefinition::new(
            "sql_query",
            "执行 SQL 查询结构化数据表。支持 SELECT、WHERE、GROUP BY、ORDER BY、JOIN、聚合函数等标准 SQL 语法。请基于可用表的 Schema 生成正确的 SQL。",
            json!({
                "type": "object",
                "properties": {
                    "sql": {
                        "type": "string",
                        "description": "要执行的 SQL 查询语句。必须是有效的 SQL SELECT 语句。"
                    },
                    "explanation": {
                        "type": "string",
                        "description": "简要说明这条 SQL 的查询目的（用于展示给用户）"
                    }
                },
                "required": ["sql", "explanation"]
            }),
        )
    }

    /// 语义搜索工具
    fn semantic_search_tool() -> ToolDefinition {
        ToolDefinition::new(
            "semantic_search",
            "使用向量语义搜索查找非结构化内容（如邮件、文档、图片 OCR 文本）。当用户查询涉及模糊语义匹配而非精确字段过滤时使用此工具。",
            json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "语义搜索的查询文本"
                    },
                    "top_k": {
                        "type": "integer",
                        "description": "返回的最大结果数（默认 5）",
                        "default": 5
                    },
                    "source_type": {
                        "type": "string",
                        "description": "按数据源类型过滤（可选）: document, email, image",
                        "enum": ["document", "email", "image"]
                    }
                },
                "required": ["query"]
            }),
        )
    }

    /// 混合搜索工具
    fn hybrid_search_tool() -> ToolDefinition {
        ToolDefinition::new(
            "hybrid_search",
            "混合搜索：先通过语义搜索缩小范围，再对结构化数据执行 SQL 过滤。当用户问题同时涉及语义内容和结构化数据时使用。",
            json!({
                "type": "object",
                "properties": {
                    "semantic_query": {
                        "type": "string",
                        "description": "语义搜索的查询文本"
                    },
                    "sql_filter": {
                        "type": "string",
                        "description": "对结构化数据的 SQL 查询（可选），用于补充语义搜索的结果"
                    },
                    "top_k": {
                        "type": "integer",
                        "description": "语义搜索返回的最大结果数（默认 5）",
                        "default": 5
                    }
                },
                "required": ["semantic_query"]
            }),
        )
    }
}
