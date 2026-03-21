use anyhow::{Context, Result};
use async_trait::async_trait;
use futures::Stream;
use futures::StreamExt;
use reqwest::Client;
use serde::Deserialize;
use tracing::{debug, info, warn};

use super::types::{ChatMessage, ToolCall, ToolDefinition};
use super::{ChatChunk, ChatOptions, LlmProvider, LlmResponse, StreamingLlmProvider, TokenUsage};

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
    /// HTTP 请求超时（秒），默认 90 秒
    pub timeout_secs: u64,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            base_url: "https://api.moonshot.cn/v1".to_string(),
            api_key: String::new(),
            model: "kimi-k2-turbo-preview".to_string(),
            temperature: 0.0,
            max_tokens: Some(4096),
            timeout_secs: 90,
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
        let timeout_secs: u64 = std::env::var("LLM_TIMEOUT")
            .ok()
            .and_then(|t| t.parse().ok())
            .unwrap_or(90);

        Self {
            base_url,
            api_key,
            model,
            temperature,
            max_tokens: max_tokens.or(Some(4096)),
            timeout_secs,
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
            .timeout(std::time::Duration::from_secs(config.timeout_secs))
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| Client::new());
        info!(
            "LLM client initialized: model={}, base_url={}, timeout={}s",
            config.model, config.base_url, config.timeout_secs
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
        options: Option<&ChatOptions>,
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

        // 注入 conversation_id 和 user（用于服务端 prompt cache）
        if let Some(opts) = options {
            if let Some(ref cid) = opts.conversation_id {
                body["conversation_id"] = serde_json::json!(cid);
            }
            if let Some(ref user) = opts.user {
                body["user"] = serde_json::json!(user);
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

impl StreamingLlmProvider for OpenAiCompatibleClient {
    fn stream_chat(
        &self,
        messages: &[ChatMessage],
        tools: Option<&[ToolDefinition]>,
        options: Option<&ChatOptions>,
    ) -> Box<dyn Stream<Item = Result<ChatChunk>> + Send> {
        let url = self.chat_url();
        let config = self.config.clone();
        let client = self.client.clone();
        let messages = messages.to_vec();
        let tools = tools.map(|t| t.to_vec());
        let options = options.cloned();

        Box::new(async_stream::try_stream! {
            type Ok = ChatChunk;
            type Err = anyhow::Error;
            // 构建请求体
            let mut body = serde_json::json!({
                "model": config.model,
                "messages": messages,
                "temperature": config.temperature,
                "stream": true,
            });

            if let Some(max_tokens) = config.max_tokens {
                body["max_tokens"] = serde_json::json!(max_tokens);
            }

            if let Some(tools) = tools {
                if !tools.is_empty() {
                    body["tools"] = serde_json::json!(tools);
                    body["tool_choice"] = serde_json::json!("auto");
                }
            }

            // 注入 conversation_id 和 user（用于服务端 prompt cache）
            if let Some(ref opts) = options {
                if let Some(ref cid) = opts.conversation_id {
                    body["conversation_id"] = serde_json::json!(cid);
                }
                if let Some(ref user) = opts.user {
                    body["user"] = serde_json::json!(user);
                }
            }

            debug!("LLM stream request to {}", url);

            let mut request = client.post(&url)
                .header("Content-Type", "application/json");

            if !config.api_key.is_empty() {
                request = request.header("Authorization", format!("Bearer {}", config.api_key));
            }

            let response = request.json(&body).send().await
                .context("Failed to send streaming request")?
                .error_for_status()
                .context("LLM stream API returned error")?;

            // 获取字节流
            let mut stream = response.bytes_stream();

            // SSE 行缓冲区
            let mut current_line = Vec::new();
            let mut done = false;

            while let Some(chunk) = stream.next().await {
                if done { break; }
                let bytes = chunk.context("Failed to read stream chunk")?;

                for byte in bytes {
                    if byte == b'\n' {
                        // 处理完整的行
                        let line = String::from_utf8_lossy(&current_line).trim().to_string();
                        current_line.clear();

                        if line.is_empty() || !line.starts_with("data: ") {
                            continue;
                        }

                        let data = &line[6..]; // 去掉 "data: " 前缀

                        if data == "[DONE]" {
                            yield ChatChunk {
                                content: None,
                                done: true,
                                tool_calls: vec![],
                            };
                            done = true;
                            break;
                        }

                        // 解析 SSE JSON
                        match serde_json::from_str::<SseResponse>(data) {
                            Ok(sse) => {
                                // 检查 finish_reason
                                let finish_reason = sse.choices.first()
                                    .and_then(|c| c.finish_reason.as_deref());

                                if let Some(delta) = sse.choices.first().and_then(|c| c.delta.content.as_ref()) {
                                    if !delta.is_empty() {
                                        yield ChatChunk {
                                            content: Some(delta.clone()),
                                            done: false,
                                            tool_calls: vec![],
                                        };
                                    }
                                }

                                // finish_reason 不为 None 表示生成结束
                                if finish_reason.is_some() {
                                    yield ChatChunk {
                                        content: None,
                                        done: true,
                                        tool_calls: vec![],
                                    };
                                    done = true;
                                    break;
                                }
                            }
                            Err(e) => {
                                debug!("Failed to parse SSE line: {} -> {:?}", data, e);
                            }
                        }
                    } else {
                        current_line.push(byte);
                    }
                }
            }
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

// ========== SSE Streaming Response Types ==========

#[derive(Debug, Deserialize)]
struct SseResponse {
    choices: Vec<SseChoice>,
    #[allow(dead_code)]
    id: Option<String>,
    #[allow(dead_code)]
    model: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SseChoice {
    delta: SseDelta,
    #[allow(dead_code)]
    index: Option<u32>,
    #[allow(dead_code)]
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SseDelta {
    content: Option<String>,
    #[allow(dead_code)]
    tool_calls: Option<Vec<ToolCall>>,
    #[allow(dead_code)]
    role: Option<String>,
}
