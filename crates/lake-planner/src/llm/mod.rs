pub mod types;
pub mod client;

pub use client::{OpenAiCompatibleClient, LlmConfig};

use anyhow::Result;
use async_trait::async_trait;
use futures::Stream;
use types::{ChatMessage, ToolCall, ToolDefinition};

/// LLM Provider trait — 统一 Kimi API / Ollama / OpenAI 兼容接口
#[async_trait]
pub trait LlmProvider: Send + Sync {
    /// 发送聊天请求（支持 Function Calling）
    async fn chat(
        &self,
        messages: &[ChatMessage],
        tools: Option<&[ToolDefinition]>,
    ) -> Result<LlmResponse>;

    /// 获取 provider 名称（用于日志和状态展示）
    fn name(&self) -> &str;

    /// 获取当前使用的模型名
    fn model(&self) -> &str;
}

/// 流式 LLM Provider trait（用于 SSE 流式输出）
pub trait StreamingLlmProvider: Send + Sync {
    /// 流式发送聊天请求，逐 token 返回
    fn stream_chat(
        &self,
        messages: &[ChatMessage],
        tools: Option<&[ToolDefinition]>,
    ) -> Box<dyn Stream<Item = Result<ChatChunk>> + Send + 'static>;

    /// 获取 provider 名称
    fn name(&self) -> &str;

    /// 获取当前使用的模型名
    fn model(&self) -> &str;
}

/// 流式聊天 chunk
#[derive(Debug, Clone)]
pub struct ChatChunk {
    /// 增量文本内容
    pub content: Option<String>,
    /// 是否已结束
    pub done: bool,
    /// Tool calls（如果有）
    pub tool_calls: Vec<ToolCall>,
}

/// LLM 响应
#[derive(Debug, Clone)]
pub struct LlmResponse {
    /// 文本响应内容
    pub content: Option<String>,
    /// Function Calling 调用列表
    pub tool_calls: Vec<ToolCall>,
    /// token 使用量
    pub usage: Option<TokenUsage>,
}

/// Token 使用量统计
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TokenUsage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
}
