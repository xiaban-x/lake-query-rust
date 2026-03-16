use anyhow::{Context, Result};
use async_trait::async_trait;
use tracing::info;

/// Embedding 向量生成的 Provider 抽象
///
/// 通过此 trait 实现 "本地 ONNX ↔ 远程 API" 自由切换
#[async_trait]
pub trait EmbeddingProvider: Send + Sync {
    /// 生成单条文本的 Embedding 向量
    async fn embed(&self, text: &str) -> Result<Vec<f32>>;

    /// 批量生成 Embedding 向量
    async fn embed_batch(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        let mut results = Vec::with_capacity(texts.len());
        for text in texts {
            results.push(self.embed(text).await?);
        }
        Ok(results)
    }

    /// 获取 Embedding 维度
    fn dimension(&self) -> usize;

    /// 获取 provider 名称
    fn name(&self) -> &str;
}

// ==========================================================
// ONNX 本地 Embedding (主选方案)
// ==========================================================

#[cfg(feature = "onnx")]
mod onnx_provider {
    use super::*;
    use std::path::Path;
    use std::sync::Arc;
    use tokio::sync::Mutex;

    /// 基于 ONNX Runtime 的本地 Embedding Provider
    ///
    /// 使用 BGE-M3 或其他 ONNX 格式的 Sentence-Transformer 模型
pub struct OnnxEmbeddingProvider {
    /// ort 2.0 Session::run() 需要 &mut self，因此需要 Mutex 保护
    session: Arc<Mutex<ort::session::Session>>,
    tokenizer: Arc<tokenizers::Tokenizer>,
    dimension: usize,
    max_length: usize,
}

impl OnnxEmbeddingProvider {
    /// 加载 ONNX 模型和 Tokenizer
    ///
    /// - `model_path`: ONNX 模型文件路径 (如 bge-m3/model.onnx)
    /// - `tokenizer_path`: tokenizer.json 文件路径
    /// - `dimension`: Embedding 输出维度 (BGE-M3 = 1024)
    pub fn new(
        model_path: &Path,
        tokenizer_path: &Path,
        dimension: usize,
    ) -> Result<Self> {
        info!("Loading ONNX Embedding model from {:?}", model_path);

        let session = ort::session::Session::builder()
            .map_err(|e| anyhow::anyhow!("Failed to create session builder: {}", e))?
            .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level3)
            .map_err(|e| anyhow::anyhow!("Failed to set optimization level: {}", e))?
            .with_intra_threads(4)
            .map_err(|e| anyhow::anyhow!("Failed to set intra threads: {}", e))?
            .commit_from_file(model_path)
            .map_err(|e| anyhow::anyhow!("Failed to load ONNX model from {:?}: {}", model_path, e))?;

        let tokenizer = tokenizers::Tokenizer::from_file(tokenizer_path)
            .map_err(|e| anyhow::anyhow!("Failed to load tokenizer: {}", e))?;

        info!(
            "ONNX Embedding model loaded: dimension={}, model={:?}",
            dimension, model_path
        );

        Ok(Self {
            session: Arc::new(Mutex::new(session)),
            tokenizer: Arc::new(tokenizer),
            dimension,
            max_length: 512,
        })
    }

    /// 将文本 tokenize 为模型输入
    fn tokenize(&self, text: &str) -> Result<(Vec<i64>, Vec<i64>, Vec<i64>)> {
        let encoding = self
            .tokenizer
            .encode(text, true)
            .map_err(|e| anyhow::anyhow!("Tokenization failed: {}", e))?;

        let mut input_ids: Vec<i64> = encoding.get_ids().iter().map(|&id| id as i64).collect();
        let mut attention_mask: Vec<i64> =
            encoding.get_attention_mask().iter().map(|&m| m as i64).collect();
        let mut token_type_ids: Vec<i64> =
            encoding.get_type_ids().iter().map(|&t| t as i64).collect();

        // 截断到 max_length
        if input_ids.len() > self.max_length {
            input_ids.truncate(self.max_length);
            attention_mask.truncate(self.max_length);
            token_type_ids.truncate(self.max_length);
        }

        Ok((input_ids, attention_mask, token_type_ids))
    }

    /// 对输出向量做 L2 归一化
    fn normalize(v: &mut [f32]) {
        let norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 0.0 {
            for x in v.iter_mut() {
                *x /= norm;
            }
        }
    }
}

#[async_trait]
impl EmbeddingProvider for OnnxEmbeddingProvider {
    async fn embed(&self, text: &str) -> Result<Vec<f32>> {
        let (input_ids, attention_mask, token_type_ids) = self.tokenize(text)?;
        let seq_len = input_ids.len();

        // 构建 ONNX 输入张量 (shape, data) 格式
        let shape = vec![1i64, seq_len as i64];

        let input_ids_tensor = ort::value::Tensor::from_array((shape.clone(), input_ids))
            .map_err(|e| anyhow::anyhow!("Failed to create input_ids tensor: {}", e))?;
        let attention_mask_tensor = ort::value::Tensor::from_array((shape.clone(), attention_mask))
            .map_err(|e| anyhow::anyhow!("Failed to create attention_mask tensor: {}", e))?;
        let token_type_ids_tensor = ort::value::Tensor::from_array((shape, token_type_ids))
            .map_err(|e| anyhow::anyhow!("Failed to create token_type_ids tensor: {}", e))?;

        let session = self.session.clone();
        let dimension = self.dimension;

        // 在 blocking 线程中执行推理，避免阻塞 async runtime
        let result = tokio::task::spawn_blocking(move || -> Result<Vec<f32>> {
            let mut session = session.blocking_lock();

            let outputs = session.run(ort::inputs! {
                "input_ids" => input_ids_tensor,
                "attention_mask" => attention_mask_tensor,
                "token_type_ids" => token_type_ids_tensor,
            }).map_err(|e| anyhow::anyhow!("ONNX inference failed: {}", e))?;

            // 提取第一个输出
            // 尝试获取常见的输出名，若都不存在则取第一个输出
            let output_name = if outputs.get("last_hidden_state").is_some() {
                "last_hidden_state"
            } else if outputs.get("sentence_embedding").is_some() {
                "sentence_embedding"
            } else {
                // 使用索引 0 获取第一个输出
                ""
            };

            let output_value = if output_name.is_empty() {
                &outputs[0usize]
            } else {
                outputs.get(output_name)
                    .ok_or_else(|| anyhow::anyhow!("No output tensor found"))?
            };

            let (shape, data) = output_value
                .try_extract_tensor::<f32>()
                .map_err(|e| anyhow::anyhow!("Failed to extract output tensor: {}", e))?;

            // Mean pooling: 对 seq_len 维度取平均得到 [hidden_size] 向量
            let shape_slice: Vec<i64> = shape.iter().copied().collect();
            let embedding = if shape_slice.len() == 3 {
                // [batch, seq_len, hidden_size] -> mean over seq_len
                let seq_len = shape_slice[1] as usize;
                let hidden_size = shape_slice[2] as usize;
                let mut result = vec![0.0f32; hidden_size];
                for i in 0..seq_len {
                    for j in 0..hidden_size {
                        result[j] += data[i * hidden_size + j];
                    }
                }
                for v in result.iter_mut() {
                    *v /= seq_len as f32;
                }
                result
            } else if shape_slice.len() == 2 {
                // [batch, hidden_size]
                let hidden_size = shape_slice[1] as usize;
                data[..hidden_size].to_vec()
            } else {
                anyhow::bail!("Unexpected output shape: {:?}", shape_slice);
            };

            // 截断到目标维度
            let mut embedding = if embedding.len() > dimension {
                embedding[..dimension].to_vec()
            } else {
                embedding
            };

            // L2 归一化
            Self::normalize(&mut embedding);

            Ok(embedding)
        })
        .await??;

        Ok(result)
    }

    fn dimension(&self) -> usize {
        self.dimension
    }

    fn name(&self) -> &str {
        "onnx-local"
    }
}

} // end mod onnx_provider

#[cfg(feature = "onnx")]
pub use onnx_provider::OnnxEmbeddingProvider;

// ==========================================================
// API 远程 Embedding (备选方案：硅基流动等 OpenAI 兼容接口)
// ==========================================================

/// 基于远程 API 的 Embedding Provider (OpenAI 兼容接口)
///
/// 支持硅基流动、OpenAI、以及其他 OpenAI 兼容的 Embedding API
pub struct ApiEmbeddingProvider {
    client: reqwest::Client,
    base_url: String,
    api_key: String,
    model: String,
    dimension: usize,
}

impl ApiEmbeddingProvider {
    pub fn new(
        base_url: &str,
        api_key: &str,
        model: &str,
        dimension: usize,
    ) -> Self {
        info!(
            "API Embedding provider initialized: model={}, base_url={}",
            model, base_url
        );
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(120))
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            client,
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key: api_key.to_string(),
            model: model.to_string(),
            dimension,
        }
    }
}

#[derive(serde::Serialize)]
struct EmbeddingRequest {
    model: String,
    input: Vec<String>,
}

#[derive(serde::Deserialize)]
struct EmbeddingResponse {
    data: Vec<EmbeddingData>,
}

#[derive(serde::Deserialize)]
struct EmbeddingData {
    embedding: Vec<f32>,
}

#[async_trait]
impl EmbeddingProvider for ApiEmbeddingProvider {
    async fn embed(&self, text: &str) -> Result<Vec<f32>> {
        let request = EmbeddingRequest {
            model: self.model.clone(),
            input: vec![text.to_string()],
        };

        let mut req = self
            .client
            .post(format!("{}/embeddings", self.base_url))
            .header("Content-Type", "application/json");

        // 仅在 api_key 非空时添加 Authorization header（支持本地无 Key 部署）
        if !self.api_key.is_empty() {
            req = req.header("Authorization", format!("Bearer {}", self.api_key));
        }

        let response = req
            .json(&request)
            .send()
            .await
            .context("Failed to send embedding request")?;

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            anyhow::bail!("Embedding API error {}: {}", status, body);
        }

        let result: EmbeddingResponse = response.json().await.context("Failed to parse embedding response")?;

        result
            .data
            .into_iter()
            .next()
            .map(|d| d.embedding)
            .ok_or_else(|| anyhow::anyhow!("Empty embedding response"))
    }

    async fn embed_batch(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        let url = format!("{}/embeddings", self.base_url);
        info!("embed_batch: sending {} texts to {}", texts.len(), url);

        let request = EmbeddingRequest {
            model: self.model.clone(),
            input: texts.to_vec(),
        };

        let mut req = self
            .client
            .post(&url)
            .header("Content-Type", "application/json");

        if !self.api_key.is_empty() {
            req = req.header("Authorization", format!("Bearer {}", self.api_key));
        }

        let response = req
            .json(&request)
            .send()
            .await
            .context("Failed to send batch embedding request")?;

        info!("embed_batch: got response status={}", response.status());

        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            anyhow::bail!("Embedding API error {}: {}", status, body);
        }

        let result: EmbeddingResponse = response.json().await?;
        info!("embed_batch: received {} embeddings", result.data.len());
        Ok(result.data.into_iter().map(|d| d.embedding).collect())
    }

    fn dimension(&self) -> usize {
        self.dimension
    }

    fn name(&self) -> &str {
        "api-remote"
    }
}

// ==========================================================
// Mock Embedding Provider (用于测试和无模型环境)
// ==========================================================

/// Mock Embedding Provider - 生成确定性的伪向量，用于测试
pub struct MockEmbeddingProvider {
    dimension: usize,
}

impl MockEmbeddingProvider {
    pub fn new(dimension: usize) -> Self {
        Self { dimension }
    }
}

#[async_trait]
impl EmbeddingProvider for MockEmbeddingProvider {
    async fn embed(&self, text: &str) -> Result<Vec<f32>> {
        // 基于文本哈希生成确定性伪向量
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        let hash = hasher.finish();

        let mut embedding = Vec::with_capacity(self.dimension);
        let mut seed = hash;
        for _ in 0..self.dimension {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let val = ((seed >> 33) as f32) / (u32::MAX as f32) * 2.0 - 1.0;
            embedding.push(val);
        }

        // L2 归一化
        let norm: f32 = embedding.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 0.0 {
            for x in embedding.iter_mut() {
                *x /= norm;
            }
        }

        Ok(embedding)
    }

    fn dimension(&self) -> usize {
        self.dimension
    }

    fn name(&self) -> &str {
        "mock"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_mock_embedding_deterministic() {
        let provider = MockEmbeddingProvider::new(128);
        let v1 = provider.embed("hello world").await.unwrap();
        let v2 = provider.embed("hello world").await.unwrap();
        assert_eq!(v1, v2);
        assert_eq!(v1.len(), 128);

        // 不同文本应该产生不同向量
        let v3 = provider.embed("different text").await.unwrap();
        assert_ne!(v1, v3);
    }

    #[tokio::test]
    async fn test_mock_embedding_normalized() {
        let provider = MockEmbeddingProvider::new(256);
        let v = provider.embed("test").await.unwrap();
        let norm: f32 = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 0.001);
    }
}
