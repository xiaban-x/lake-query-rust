use anyhow::{Context, Result};
use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;
use tracing::{debug, info, warn};

use super::types::{ChatMessage, ToolCall, ToolDefinition};
use super::{LlmProvider, LlmResponse, TokenUsage};

/// LLM 配置
#[derive(Debug, Clone)]
pub struct LlmConfig {
    /// API 基础地址（例如 https://api.moonshot.cn/v1 或 http://localhost:11434/v1）
    pub base_url: String,
    /// API Key（可选，Ollama 本地不需要）
    pub api_key: String,
    /// 模型名称（例如 kimi-k2-turbo-preview 或 qwen2.5:7b）
    pub model: String,
    /// 温度参数（0.0 ~ 2.0, 默认 0.0 — 确定性输出对 NL2SQL 很重要）
    pub temperature: f32,
    /// 最大输出 token 数
    pub max_tokens: Option<u32>,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            base_url: "https://api.moonshot.cn/v1".to_string(),
            api_key: String::new(),
            model: "kimi-k2-turbo-preview".to_string(),
            temperature: 0.0,
            max_tokens: Some(4096),
        }
    }
}

impl LlmConfig {
    /// 从环境变量创建配置
    pub fn from_env() -> Self {
        let base_url = std::env::var("LLM_API_URL")
            .unwrap_or_else(|_| "https://api.moonshot.cn/v1".to_string());
        let api_key = std::env::var("LLM_API_KEY").unwrap_or_default();
        let model = std::env::var("LLM_MODEL")
            .unwrap_or_else(|_| "kimi-k2-turbo-preview".to_string());
        let temperature: f32 = std::env::var("LLM_TEMPERATURE")
            .ok()
            .and_then(|t| t.parse().ok())
            .unwrap_or(0.0);
        let max_tokens: Option<u32> = std::env::var("LLM_MAX_TOKENS")
            .ok()
            .and_then(|t| t.parse().ok());

        Self {
            base_url,
            api_key,
            model,
            temperature,
            max_tokens: max_tokens.or(Some(4096)),
        }
    }
}

/// OpenAI 兼容 API 客户端 — 同时支持 Kimi / Ollama / OpenAI / 其他兼容 API
pub struct OpenAiCompatibleClient {
    config: LlmConfig,
    client: Client,
}

impl OpenAiCompatibleClient {
    /// 创建客户端实例
    pub fn new(config: LlmConfig) -> Self {
        let client = Client::builder()
            .timeout(std::time::Duration::from_secs(120)) // LLM 请求可能较慢，给 120 秒
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| Client::new());
        info!(
            "LLM client initialized: model={}, base_url={}",
            config.model, config.base_url
        );
        Self { config, client }
    }

    /// 从环境变量创建客户端
    pub fn from_env() -> Self {
        Self::new(LlmConfig::from_env())
    }

    /// 构建 chat completions 请求 URL
    fn chat_url(&self) -> String {
        format!("{}/chat/completions", self.config.base_url.trim_end_matches('/'))
    }
}

#[async_trait]
impl LlmProvider for OpenAiCompatibleClient {
    async fn chat(
        &self,
        messages: &[ChatMessage],
        tools: Option<&[ToolDefinition]>,
    ) -> Result<LlmResponse> {
        let url = self.chat_url();

        // 构建请求体
        let mut body = serde_json::json!({
            "model": self.config.model,
            "messages": messages,
            "temperature": self.config.temperature,
        });

        if let Some(max_tokens) = self.config.max_tokens {
            body["max_tokens"] = serde_json::json!(max_tokens);
        }

        // 如果有工具定义，添加 tools 参数
        if let Some(tools) = tools {
            if !tools.is_empty() {
                body["tools"] = serde_json::json!(tools);
                body["tool_choice"] = serde_json::json!("auto");
            }
        }

        debug!("LLM request to {}: model={}", url, self.config.model);
        debug!("Request body: {}", serde_json::to_string_pretty(&body).unwrap_or_default());

        // 发送请求
        let mut request = self.client.post(&url)
            .header("Content-Type", "application/json");

        // 有 API Key 时才添加 Authorization header
        if !self.config.api_key.is_empty() {
            request = request.header("Authorization", format!("Bearer {}", self.config.api_key));
        }

        let response = match request.json(&body).send().await {
            Ok(resp) => resp,
            Err(e) => {
                // 区分各种网络错误原因
                if e.is_timeout() {
                    anyhow::bail!("LLM API request timed out (url={}): {}", url, e);
                } else if e.is_connect() {
                    anyhow::bail!("Cannot connect to LLM API at {}: {}", url, e);
                } else {
                    anyhow::bail!("Failed to send request to LLM API at {}: {}", url, e);
                }
            }
        };

        let status = response.status();
        if !status.is_success() {
            let error_text = response.text().await.unwrap_or_else(|_| "Unknown error".to_string());
            warn!("LLM API error (status={}, url={}): {}", status, url, error_text);
            anyhow::bail!("LLM API returned error {} (url={}): {}", status, url, error_text);
        }

        let body_text = response.text().await
            .context("Failed to read LLM API response body")?;

        debug!("LLM raw response: {}", &body_text[..body_text.len().min(2000)]);

        let api_response: OpenAiChatResponse = serde_json::from_str(&body_text)
            .with_context(|| format!(
                "Failed to parse LLM API response as JSON. Response body (first 500 chars): {}",
                &body_text[..body_text.len().min(500)]
            ))?;

        debug!("LLM response: {:?}", api_response);

        // 提取第一个 choice
        let choice = api_response
            .choices
            .into_iter()
            .next()
            .context("LLM API returned empty choices")?;

        // 解析 tool_calls
        let tool_calls = choice.message.tool_calls.unwrap_or_default();

        // 解析 token usage
        let usage = api_response.usage.map(|u| TokenUsage {
            prompt_tokens: u.prompt_tokens,
            completion_tokens: u.completion_tokens,
            total_tokens: u.total_tokens,
        });

        info!(
            "LLM response: content_len={}, tool_calls={}, tokens={:?}",
            choice.message.content.as_ref().map(|c| c.len()).unwrap_or(0),
            tool_calls.len(),
            usage.as_ref().map(|u| u.total_tokens),
        );

        Ok(LlmResponse {
            content: choice.message.content,
            tool_calls,
            usage,
        })
    }

    fn name(&self) -> &str {
        if self.config.base_url.contains("moonshot") {
            "kimi"
        } else if self.config.base_url.contains("localhost:11434") {
            "ollama"
        } else {
            "openai-compatible"
        }
    }

    fn model(&self) -> &str {
        &self.config.model
    }
}

// ========== OpenAI API Response Types ==========

#[derive(Debug, Deserialize)]
struct OpenAiChatResponse {
    choices: Vec<OpenAiChoice>,
    usage: Option<OpenAiUsage>,
}

#[derive(Debug, Deserialize)]
struct OpenAiChoice {
    message: OpenAiMessage,
    #[allow(dead_code)]
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OpenAiMessage {
    content: Option<String>,
    tool_calls: Option<Vec<ToolCall>>,
}

#[derive(Debug, Deserialize)]
struct OpenAiUsage {
    prompt_tokens: u32,
    completion_tokens: u32,
    total_tokens: u32,
}
