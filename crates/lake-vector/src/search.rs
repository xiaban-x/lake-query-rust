use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tracing::info;

use crate::embedding::EmbeddingProvider;
use crate::qdrant_store::{QdrantVectorStore, SearchHit};

/// 语义搜索请求
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchRequest {
    /// 查询文本
    pub query: String,
    /// 返回的最大结果数
    #[serde(default = "default_top_k")]
    pub top_k: u64,
    /// 按数据源类型过滤 (可选: "document", "email", "image")
    pub source_type: Option<String>,
    /// 最低相似度阈值 (0.0 ~ 1.0)
    #[serde(default = "default_threshold")]
    pub threshold: f32,
}

fn default_top_k() -> u64 {
    10
}

fn default_threshold() -> f32 {
    0.0
}

/// 搜索结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub hits: Vec<SearchHit>,
    pub total: usize,
    pub elapsed_ms: u64,
}

/// 向量搜索引擎 — 整合 Embedding + Qdrant 进行语义搜索
pub struct VectorSearchEngine {
    embedding: Arc<dyn EmbeddingProvider>,
    store: Arc<QdrantVectorStore>,
}

impl VectorSearchEngine {
    pub fn new(
        embedding: Arc<dyn EmbeddingProvider>,
        store: Arc<QdrantVectorStore>,
    ) -> Self {
        Self { embedding, store }
    }

    /// 执行语义搜索
    pub async fn search(&self, request: &SearchRequest) -> Result<SearchResult> {
        let start = std::time::Instant::now();

        // 1. 将查询文本转为向量
        let query_vector = self.embedding.embed(&request.query).await?;

        // 2. 在 Qdrant 中搜索
        let hits = self
            .store
            .search(
                query_vector,
                request.top_k,
                request.source_type.as_deref(),
            )
            .await?;

        // 3. 按阈值过滤
        let filtered_hits: Vec<SearchHit> = hits
            .into_iter()
            .filter(|h| h.score >= request.threshold)
            .collect();

        let total = filtered_hits.len();
        let elapsed_ms = start.elapsed().as_millis() as u64;

        info!(
            "Semantic search for '{}': {} results in {}ms",
            request.query, total, elapsed_ms
        );

        Ok(SearchResult {
            hits: filtered_hits,
            total,
            elapsed_ms,
        })
    }

    /// 获取 Embedding provider 引用
    pub fn embedding_provider(&self) -> &dyn EmbeddingProvider {
        self.embedding.as_ref()
    }

    /// 获取 Qdrant store 引用
    pub fn vector_store(&self) -> &QdrantVectorStore {
        self.store.as_ref()
    }
}
