use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tracing::{info, warn, error};

use crate::llm::types::{ChatMessage, ToolCall};
use crate::llm::LlmProvider;
use crate::schema::SchemaContext;
use crate::tools::ToolRegistry;

use lake_core::types::{QueryRequest, QueryResponse};
use lake_engine::LakeQueryEngine;
use lake_vector::{SearchRequest, SearchResult, VectorSearchEngine};
use tokio::sync::RwLock;

/// AI 查询规划器 — 核心组件
///
/// 接收自然语言查询，通过 LLM 进行意图识别和 Function Calling，
/// 调度 SQL 查询 / 向量检索 / 混合查询，返回最终结果。
pub struct AiPlanner {
    llm: Arc<dyn LlmProvider>,
    schema_ctx: SchemaContext,
    engine: Arc<RwLock<LakeQueryEngine>>,
    vector_search: Option<Arc<VectorSearchEngine>>,
}

/// 规划器执行结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlannerResult {
    /// 原始用户查询
    pub query: String,
    /// AI 选择的执行动作
    pub action: PlannerAction,
    /// AI 对结果的自然语言总结
    pub summary: String,
    /// 总耗时（毫秒）
    pub elapsed_ms: u64,
    /// LLM 使用的 token 数
    pub tokens_used: Option<u32>,
}

/// AI 决策的执行动作
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PlannerAction {
    /// SQL 查询
    SqlQuery {
        sql: String,
        explanation: String,
        result: QueryResponse,
    },
    /// 语义搜索
    SemanticSearch {
        query: String,
        result: SearchResult,
    },
    /// 混合搜索
    HybridSearch {
        semantic_query: String,
        sql_filter: Option<String>,
        semantic_result: SearchResult,
        sql_result: Option<QueryResponse>,
    },
    /// AI 直接文本回答（不需要查询数据）
    DirectAnswer {
        answer: String,
    },
    /// 发生错误
    Error {
        message: String,
    },
}

impl AiPlanner {
    /// 创建 AI 查询规划器
    pub fn new(
        llm: Arc<dyn LlmProvider>,
        schema_ctx: SchemaContext,
        engine: Arc<RwLock<LakeQueryEngine>>,
        vector_search: Option<Arc<VectorSearchEngine>>,
    ) -> Self {
        info!(
            "AI Planner initialized: llm={} model={}, vector_search={}",
            llm.name(),
            llm.model(),
            vector_search.is_some()
        );
        Self {
            llm,
            schema_ctx,
            engine,
            vector_search,
        }
    }

    /// 获取 LLM provider 名称
    pub fn llm_name(&self) -> &str {
        self.llm.name()
    }

    /// 获取 LLM 模型名称
    pub fn llm_model(&self) -> &str {
        self.llm.model()
    }

    /// 检查是否支持向量搜索
    pub fn has_vector_search(&self) -> bool {
        self.vector_search.is_some()
    }

    /// 处理用户的自然语言查询
    pub async fn query(&self, user_query: &str) -> Result<PlannerResult> {
        let start = std::time::Instant::now();
        info!("AI Planner processing query: '{}'", user_query);

        // 1. 构建 System Prompt（包含 Schema 信息）
        let system_prompt = self.build_system_prompt()?;

        // 2. 构建消息列表
        let messages = vec![
            ChatMessage::system(&system_prompt),
            ChatMessage::user(user_query),
        ];

        // 3. 获取可用工具
        let has_vector = self.vector_search.is_some();
        let tools = ToolRegistry::all_tools(has_vector);

        // 4. 调用 LLM
        let llm_response = match self.llm.chat(&messages, Some(&tools)).await {
            Ok(resp) => resp,
            Err(e) => {
                error!("LLM chat request failed: {:#}", e);
                anyhow::bail!("LLM chat request failed: {:#}", e);
            }
        };

        let tokens_used = llm_response.usage.as_ref().map(|u| u.total_tokens);

        // 5. 根据 LLM 响应决策执行
        let action = if !llm_response.tool_calls.is_empty() {
            // LLM 请求调用工具
            self.execute_tool_calls(&llm_response.tool_calls, &messages, user_query).await?
        } else if let Some(content) = &llm_response.content {
            // LLM 直接给出文本回答
            PlannerAction::DirectAnswer {
                answer: content.clone(),
            }
        } else {
            PlannerAction::Error {
                message: "LLM returned empty response (no content and no tool calls)".to_string(),
            }
        };

        // 6. 生成结果总结
        let summary = self.generate_summary(&action, user_query).await;

        let elapsed_ms = start.elapsed().as_millis() as u64;
        info!(
            "AI Planner completed: action={}, elapsed={}ms",
            action_type_name(&action),
            elapsed_ms
        );

        Ok(PlannerResult {
            query: user_query.to_string(),
            action,
            summary,
            elapsed_ms,
            tokens_used,
        })
    }

    /// 构建 System Prompt
    fn build_system_prompt(&self) -> Result<String> {
        let schema_info = self.schema_ctx.generate_schema_prompt()?;
        let has_vector = self.vector_search.is_some();

        let mut prompt = String::from(r#"你是一个智能数据查询助手，负责帮助用户从数据湖中查找信息。

## 你的能力

1. **SQL 查询**: 你可以对结构化数据表执行 SQL 查询。请基于下方提供的表 Schema 生成准确的 SQL。
   - 使用 DataFusion SQL 语法（兼容标准 SQL）
   - 支持 SELECT, WHERE, GROUP BY, ORDER BY, JOIN, 聚合函数 (COUNT, SUM, AVG, MIN, MAX) 等
   - 字符串比较使用单引号: WHERE name = 'Alice'
"#);

        if has_vector {
            prompt.push_str(r#"
2. **语义搜索**: 你可以对非结构化内容（文档、邮件、图片 OCR 文字）进行语义搜索。当用户的查询是模糊的、描述性的、关于内容含义的时候，使用语义搜索。

3. **混合搜索**: 当用户的查询同时涉及结构化数据和非结构化内容时，你可以组合使用 SQL 和语义搜索。
"#);
        }

        prompt.push_str(r#"
## 判断规则

请根据以下规则选择最合适的工具:

- 如果用户询问的是关于表中特定字段、数量、统计、排序等结构化问题 → 使用 `sql_query`
- 如果用户询问的是关于文档、邮件、图片中的内容（语义模糊的问题） → 使用 `semantic_search`
- 如果用户的问题同时涉及结构化数据和语义内容 → 使用 `hybrid_search`
- 如果用户的问题是一般性问题（不需要查询数据） → 直接回答

## 重要注意事项

- SQL 查询时，表名和列名必须与下方 Schema 中完全一致
- 不要编造不存在的表或列
- 对于中文列名或包含特殊字符的列名，使用双引号包裹: SELECT "用户名" FROM users
- 如果用户的查询不明确，优先尝试使用最可能有用的工具
- 生成 SQL 时优先考虑安全性，只使用 SELECT 查询

"#);

        prompt.push_str(&schema_info);

        Ok(prompt)
    }

    /// 执行 LLM 返回的工具调用
    async fn execute_tool_calls(
        &self,
        tool_calls: &[ToolCall],
        _messages: &[ChatMessage],
        _user_query: &str,
    ) -> Result<PlannerAction> {
        // 只执行第一个工具调用（大多数情况下 LLM 只返回一个）
        let tool_call = &tool_calls[0];
        let function_name = &tool_call.function.name;
        let arguments = &tool_call.function.arguments;

        info!("Executing tool: {} with args: {}", function_name, arguments);

        match function_name.as_str() {
            "sql_query" => self.execute_sql_query(arguments).await,
            "semantic_search" => self.execute_semantic_search(arguments).await,
            "hybrid_search" => self.execute_hybrid_search(arguments).await,
            _ => {
                warn!("Unknown tool: {}", function_name);
                Ok(PlannerAction::Error {
                    message: format!("Unknown tool: {}", function_name),
                })
            }
        }
    }

    /// 执行 SQL 查询
    async fn execute_sql_query(&self, arguments: &str) -> Result<PlannerAction> {
        #[derive(Deserialize)]
        struct SqlArgs {
            sql: String,
            #[serde(default)]
            explanation: Option<String>,
        }

        let args: SqlArgs = serde_json::from_str(arguments)
            .context("Failed to parse sql_query arguments")?;

        info!("Executing SQL: {}", args.sql);

        let engine = self.engine.read().await;
        let request = QueryRequest {
            sql: args.sql.clone(),
            limit: 1000,
        };

        match engine.execute_sql(&request).await {
            Ok(result) => Ok(PlannerAction::SqlQuery {
                sql: args.sql,
                explanation: args.explanation.unwrap_or_default(),
                result,
            }),
            Err(e) => {
                error!("SQL execution failed: {}", e);
                Ok(PlannerAction::Error {
                    message: format!("SQL 执行失败: {}", e),
                })
            }
        }
    }

    /// 执行语义搜索
    async fn execute_semantic_search(&self, arguments: &str) -> Result<PlannerAction> {
        #[derive(Deserialize)]
        struct SearchArgs {
            query: String,
            #[serde(default = "default_top_k")]
            top_k: u64,
            source_type: Option<String>,
        }

        fn default_top_k() -> u64 { 5 }

        let args: SearchArgs = serde_json::from_str(arguments)
            .context("Failed to parse semantic_search arguments")?;

        let search_engine = self.vector_search.as_ref()
            .context("Vector search is not available")?;

        let request = SearchRequest {
            query: args.query.clone(),
            top_k: args.top_k,
            source_type: args.source_type,
            threshold: 0.0,
        };

        match search_engine.search(&request).await {
            Ok(result) => Ok(PlannerAction::SemanticSearch {
                query: args.query,
                result,
            }),
            Err(e) => {
                error!("Semantic search failed: {}", e);
                Ok(PlannerAction::Error {
                    message: format!("语义搜索失败: {}", e),
                })
            }
        }
    }

    /// 执行混合搜索
    async fn execute_hybrid_search(&self, arguments: &str) -> Result<PlannerAction> {
        #[derive(Deserialize)]
        struct HybridArgs {
            semantic_query: String,
            sql_filter: Option<String>,
            #[serde(default = "default_top_k")]
            top_k: u64,
        }

        fn default_top_k() -> u64 { 5 }

        let args: HybridArgs = serde_json::from_str(arguments)
            .context("Failed to parse hybrid_search arguments")?;

        // 1. 先执行语义搜索
        let search_engine = self.vector_search.as_ref()
            .context("Vector search is not available")?;

        let search_request = SearchRequest {
            query: args.semantic_query.clone(),
            top_k: args.top_k,
            source_type: None,
            threshold: 0.0,
        };

        let semantic_result = search_engine.search(&search_request).await
            .context("Semantic search in hybrid mode failed")?;

        // 2. 如果有 SQL 过滤，执行 SQL
        let sql_result = if let Some(sql) = &args.sql_filter {
            if !sql.trim().is_empty() {
                let engine = self.engine.read().await;
                let request = QueryRequest {
                    sql: sql.clone(),
                    limit: 1000,
                };
                match engine.execute_sql(&request).await {
                    Ok(result) => Some(result),
                    Err(e) => {
                        warn!("SQL part of hybrid search failed: {}", e);
                        None
                    }
                }
            } else {
                None
            }
        } else {
            None
        };

        Ok(PlannerAction::HybridSearch {
            semantic_query: args.semantic_query,
            sql_filter: args.sql_filter,
            semantic_result,
            sql_result,
        })
    }

    /// 生成结果的自然语言总结
    async fn generate_summary(&self, action: &PlannerAction, _user_query: &str) -> String {
        match action {
            PlannerAction::SqlQuery { sql, explanation, result } => {
                if !explanation.is_empty() {
                    format!(
                        "{}。查询返回了 {} 条结果。\n\nSQL: `{}`",
                        explanation, result.row_count, sql
                    )
                } else {
                    format!(
                        "已执行 SQL 查询，返回 {} 条结果。\n\nSQL: `{}`",
                        result.row_count, sql
                    )
                }
            }
            PlannerAction::SemanticSearch { query, result } => {
                format!(
                    "语义搜索「{}」找到 {} 条相关结果（耗时 {}ms）。",
                    query, result.total, result.elapsed_ms
                )
            }
            PlannerAction::HybridSearch { semantic_query, sql_filter: _, semantic_result, sql_result } => {
                let mut summary = format!(
                    "混合搜索完成：语义搜索「{}」找到 {} 条相关内容",
                    semantic_query, semantic_result.total
                );
                if let Some(sql_res) = sql_result {
                    summary.push_str(&format!("，SQL 查询返回 {} 条结果", sql_res.row_count));
                }
                summary.push('。');
                summary
            }
            PlannerAction::DirectAnswer { answer } => answer.clone(),
            PlannerAction::Error { message } => format!("查询出错: {}", message),
        }
    }
}

/// 获取 action 类型名（用于日志）
fn action_type_name(action: &PlannerAction) -> &str {
    match action {
        PlannerAction::SqlQuery { .. } => "sql_query",
        PlannerAction::SemanticSearch { .. } => "semantic_search",
        PlannerAction::HybridSearch { .. } => "hybrid_search",
        PlannerAction::DirectAnswer { .. } => "direct_answer",
        PlannerAction::Error { .. } => "error",
    }
}
