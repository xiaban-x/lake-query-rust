use anyhow::{Context, Result};
use futures::Stream;
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use std::pin::Pin;
use std::sync::Arc;
use tracing::{info, warn, error};

use crate::llm::types::{ChatMessage, ToolCall};
use crate::llm::{ChatChunk, ChatOptions, LlmProvider, StreamingLlmProvider};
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
    /// RAG 检索到的引用来源
    pub sources: Vec<SourceReference>,
}

/// RAG 检索到的引用来源
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceReference {
    /// 数据源类型: email, document, image, csv, json 等
    pub source_type: String,
    /// 标题 / 文件名 / 邮件主题
    pub title: String,
    /// 引用的文本片段
    pub text: String,
    /// 相似度分数 (0.0 ~ 1.0)
    pub score: f32,
    /// 数据源 ID
    pub source_id: String,
    /// chunk 索引
    pub chunk_index: usize,
    /// 额外元数据 (JSON)
    pub metadata: String,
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

/// LLM 决策结果 — decide() 的返回值
#[derive(Debug, Clone)]
pub struct LlmDecision {
    pub kind: DecisionKind,
    pub tokens_used: Option<u32>,
}

/// 决策类型
#[derive(Debug, Clone)]
pub enum DecisionKind {
    /// LLM 返回了工具调用
    ToolCalls(Vec<ToolCall>),
    /// LLM 直接文本回答
    DirectAnswer(String),
    /// LLM 返回了空响应
    Empty,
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

        // 0. RAG 预检索：如果向量搜索可用，先做语义搜索获取上下文
        let (rag_context, sources) = self.pre_search(user_query).await;

        // 1. LLM 决策（带 RAG 上下文）
        let decision = self.decide_with_context(user_query, rag_context.as_deref(), None).await?;

        // 2. 根据决策执行
        let action = self.execute_decision(&decision, user_query).await?;

        // 3. 生成结果总结
        let summary = self.generate_summary(&action, user_query).await;

        let elapsed_ms = start.elapsed().as_millis() as u64;
        info!(
            "AI Planner completed: action={}, elapsed={}ms, sources={}",
            action_type_name(&action),
            elapsed_ms,
            sources.len()
        );

        Ok(PlannerResult {
            query: user_query.to_string(),
            action,
            summary,
            elapsed_ms,
            tokens_used: decision.tokens_used,
            sources,
        })
    }

    /// LLM 决策结果
    pub fn build_system_prompt_pub(&self) -> Result<String> {
        self.build_system_prompt()
    }

    /// 第一步：LLM 决策 — 返回 tool_calls 或 content（DirectAnswer）
    /// 这一步是非流式的（function calling 需要完整 JSON）
    pub async fn decide(&self, user_query: &str) -> Result<LlmDecision> {
        self.decide_with_context(user_query, None, None).await
    }

    /// RAG 预检索：在 LLM 决策前先做向量搜索，返回上下文文本和 SourceReference 列表
    ///
    /// 注意：为避免注入过多上下文导致 LLM 生成超时，会对每个 chunk 截断并限制总字符数。
    pub async fn pre_search(&self, user_query: &str) -> (Option<String>, Vec<SourceReference>) {
        let search_engine = match &self.vector_search {
            Some(e) => e,
            None => return (None, vec![]),
        };

        let request = SearchRequest {
            query: user_query.to_string(),
            top_k: 3, // 减少检索数量，降低 prompt token 消耗
            source_type: None,
            threshold: 0.35, // 稍微提高阈值，只保留更相关的结果
        };

        /// 单个 chunk 注入到 LLM prompt 的最大字符数（超过则截断）
        const MAX_CHUNK_CHARS: usize = 500;
        /// 注入到 LLM prompt 的总上下文最大字符数
        const MAX_CONTEXT_CHARS: usize = 1500;

        match search_engine.search(&request).await {
            Ok(result) if !result.hits.is_empty() => {
                info!("RAG pre-search found {} relevant chunks", result.hits.len());

                let mut context_parts = Vec::new();
                let mut sources = Vec::new();
                let mut total_chars: usize = 0;

                for (i, hit) in result.hits.iter().enumerate() {
                    // 截断过长的文本片段
                    let truncated_text = if hit.text.len() > MAX_CHUNK_CHARS {
                        let boundary = hit.text.char_indices()
                            .nth(MAX_CHUNK_CHARS)
                            .map(|(idx, _)| idx)
                            .unwrap_or(hit.text.len());
                        format!("{}...", &hit.text[..boundary])
                    } else {
                        hit.text.clone()
                    };

                    let part = format!(
                        "[引用{}] 来源: {} | 标题: {} | 相似度: {:.2}\n{}",
                        i + 1,
                        hit.source_type,
                        hit.title,
                        hit.score,
                        truncated_text
                    );

                    // 检查总字符数是否超限
                    if total_chars + part.len() > MAX_CONTEXT_CHARS && !context_parts.is_empty() {
                        info!("RAG context truncated at {} chunks (total_chars={})", i, total_chars);
                        // 后续 source 仍然加入 sources 列表（前端可展示完整引用），但不注入 LLM prompt
                        sources.push(SourceReference {
                            source_type: hit.source_type.clone(),
                            title: hit.title.clone(),
                            text: hit.text.clone(),
                            score: hit.score,
                            source_id: hit.source_id.clone(),
                            chunk_index: hit.chunk_index,
                            metadata: hit.metadata.clone(),
                        });
                        continue;
                    }

                    total_chars += part.len();
                    context_parts.push(part);

                    sources.push(SourceReference {
                        source_type: hit.source_type.clone(),
                        title: hit.title.clone(),
                        text: hit.text.clone(), // sources 列表保留完整文本（前端展示用）
                        score: hit.score,
                        source_id: hit.source_id.clone(),
                        chunk_index: hit.chunk_index,
                        metadata: hit.metadata.clone(),
                    });
                }

                let context = context_parts.join("\n\n---\n\n");
                info!("RAG context injected: {} chunks, {} chars", context_parts.len(), context.len());
                (Some(context), sources)
            }
            Ok(_) => {
                info!("RAG pre-search returned no relevant results");
                (None, vec![])
            }
            Err(e) => {
                warn!("RAG pre-search failed (non-fatal): {}", e);
                (None, vec![])
            }
        }
    }

    /// 带 RAG 上下文的 LLM 决策
    pub async fn decide_with_context(
        &self,
        user_query: &str,
        rag_context: Option<&str>,
        options: Option<&ChatOptions>,
    ) -> Result<LlmDecision> {
        info!("AI Planner deciding for query: '{}' (has_rag_context={})", user_query, rag_context.is_some());

        let system_prompt = self.build_system_prompt()?;
        
        // 如果有 RAG 上下文，将其注入到用户消息中
        let user_message = if let Some(context) = rag_context {
            format!(
                "以下是从知识库中检索到的相关内容，请参考这些内容来回答问题：\n\n{}\n\n---\n\n用户问题: {}",
                context, user_query
            )
        } else {
            user_query.to_string()
        };

        let messages = vec![
            ChatMessage::system(&system_prompt),
            ChatMessage::user(&user_message),
        ];

        let has_vector = self.vector_search.is_some();
        let tools = ToolRegistry::all_tools(has_vector);

        let llm_response = self.llm.chat(&messages, Some(&tools), options).await
            .context("LLM chat request failed in decide()")?;

        let tokens_used = llm_response.usage.as_ref().map(|u| u.total_tokens);

        if !llm_response.tool_calls.is_empty() {
            Ok(LlmDecision {
                kind: DecisionKind::ToolCalls(llm_response.tool_calls),
                tokens_used,
            })
        } else if let Some(content) = llm_response.content {
            Ok(LlmDecision {
                kind: DecisionKind::DirectAnswer(content),
                tokens_used,
            })
        } else {
            Ok(LlmDecision {
                kind: DecisionKind::Empty,
                tokens_used,
            })
        }
    }

    /// 第二步：根据决策执行工具调用（仅在 ToolCalls 场景使用）
    pub async fn execute_decision(&self, decision: &LlmDecision, user_query: &str) -> Result<PlannerAction> {
        match &decision.kind {
            DecisionKind::ToolCalls(tool_calls) => {
                let messages = vec![
                    ChatMessage::system(&self.build_system_prompt()?),
                    ChatMessage::user(user_query),
                ];
                self.execute_tool_calls(tool_calls, &messages, user_query).await
            }
            DecisionKind::DirectAnswer(answer) => {
                Ok(PlannerAction::DirectAnswer {
                    answer: answer.clone(),
                })
            }
            DecisionKind::Empty => {
                Ok(PlannerAction::Error {
                    message: "LLM returned empty response (no content and no tool calls)".to_string(),
                })
            }
        }
    }

    /// 构建 System Prompt
    fn build_system_prompt(&self) -> Result<String> {
        let schema_info = self.schema_ctx.generate_schema_prompt()?;
        let has_vector = self.vector_search.is_some();

        let mut prompt = String::from(r#"你是数据查询助手。根据用户问题选择合适工具查找信息。

## 工具选择规则
- 结构化查询（字段/统计/排序）→ `sql_query`（DataFusion SQL 语法，仅 SELECT）"#);

        if has_vector {
            prompt.push_str(r#"
- 语义模糊查询（文档/邮件内容）→ `semantic_search`
- 同时涉及结构化+语义 → `hybrid_search`"#);
        }

        prompt.push_str(r#"
- 一般性问题 → 直接回答
- 若消息含「知识库检索内容」且足够回答问题，可直接文本回答，无需调工具

## SQL 注意事项
- 表名/列名必须与 Schema 一致，中文列名用双引号包裹
- 不要编造不存在的表或列，仅使用 SELECT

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

    /// 流式处理查询：先执行查询（阻塞），再流式返回 summary
    pub async fn query_stream(
        &self,
        streaming_llm: Arc<dyn StreamingLlmProvider>,
        user_query: &str,
    ) -> Result<Pin<Box<dyn Stream<Item = Result<String>> + Send>>> {
        // 先执行完整的查询流程（阻塞）
        let result = self.query(user_query).await?;

        // 构建 summary prompt
        let summary_text = self.build_summary_prompt(&result.action, user_query);
        let messages = vec![
            ChatMessage::system("你是一个数据查询助手，请用简洁的语言总结查询结果。"),
            ChatMessage::user(&summary_text),
        ];

        // 使用流式 LLM 生成 summary
        let mut inner = streaming_llm.stream_chat(&messages, None, None);

        // 直接用 poll_fn 轮询，poll_fn 会确保 inner 的生命周期正确
        let stream = futures::stream::poll_fn(move |cx| {
            let pinned = unsafe { Pin::new_unchecked(&mut (*inner)) };
            pinned.poll_next(cx).map_ok(|chunk| {
                chunk.content.unwrap_or_default()
            })
        });

        // 转换为 Pin<Box<dyn Stream + Send>> 并返回
        let boxed: Pin<Box<dyn Stream<Item = Result<String>> + Send>> = stream.boxed();
        // 安全保证：boxed stream 会保持 inner 有效直到 drop
        Ok(unsafe { std::mem::transmute(boxed) })
    }

    /// 构建 summary 所需的 prompt
    pub fn build_summary_prompt(&self, action: &PlannerAction, user_query: &str) -> String {
        match action {
            PlannerAction::SqlQuery { sql, explanation, result } => {
                let base = if !explanation.is_empty() {
                    format!("{}\n\nSQL查询返回了 {} 条结果。\nSQL: {}", explanation, result.row_count, sql)
                } else {
                    format!("SQL查询返回了 {} 条结果。\nSQL: {}", result.row_count, sql)
                };
                format!("用户问题: {}\n\n{}", user_query, base)
            }
            PlannerAction::SemanticSearch { query, result } => {
                format!(
                    "用户问题: {}\n\n语义搜索「{}」找到 {} 条相关结果（耗时 {}ms）。",
                    user_query, query, result.total, result.elapsed_ms
                )
            }
            PlannerAction::HybridSearch { semantic_query, sql_filter: _, semantic_result, sql_result } => {
                let mut base = format!(
                    "用户问题: {}\n\n混合搜索完成：语义搜索「{}」找到 {} 条相关内容",
                    user_query, semantic_query, semantic_result.total
                );
                if let Some(sql_res) = sql_result {
                    base.push_str(&format!("，SQL 查询返回 {} 条结果", sql_res.row_count));
                }
                base.push('。');
                base
            }
            PlannerAction::DirectAnswer { answer } => {
                format!("用户问题: {}\n\n直接回答: {}", user_query, answer)
            }
            PlannerAction::Error { message } => {
                format!("用户问题: {}\n\n查询出错: {}", user_query, message)
            }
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
