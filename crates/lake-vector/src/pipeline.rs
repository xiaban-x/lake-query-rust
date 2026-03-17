use anyhow::Result;
use std::sync::Arc;
use tracing::info;

use crate::chunker::TextChunker;
use crate::embedding::EmbeddingProvider;
use crate::qdrant_store::{DocumentPayload, QdrantVectorStore};

/// Embedding 管道 — 文本 → 分段 → Embedding → 写入 Qdrant
pub struct EmbeddingPipeline {
    chunker: TextChunker,
    embedding: Arc<dyn EmbeddingProvider>,
    store: Arc<QdrantVectorStore>,
    batch_size: usize,
}

/// 管道处理结果
#[derive(Debug)]
pub struct PipelineResult {
    /// 总 chunk 数
    pub total_chunks: usize,
    /// 成功写入的向量数
    pub vectors_written: usize,
    /// 处理耗时（毫秒）
    pub elapsed_ms: u64,
}

impl EmbeddingPipeline {
    pub fn new(
        embedding: Arc<dyn EmbeddingProvider>,
        store: Arc<QdrantVectorStore>,
    ) -> Self {
        Self {
            chunker: TextChunker::default(),
            embedding,
            store,
            batch_size: 4,
        }
    }

    /// 设置自定义 chunker
    pub fn with_chunker(mut self, chunker: TextChunker) -> Self {
        self.chunker = chunker;
        self
    }

    /// 设置批处理大小
    pub fn with_batch_size(mut self, batch_size: usize) -> Self {
        self.batch_size = batch_size;
        self
    }

    /// 处理文本内容：分段 → Embedding → 写入 Qdrant
    pub async fn process_text(
        &self,
        text: &str,
        source_id: &str,
        source_type: &str,
        file_path: &str,
        title: &str,
        metadata: &str,
    ) -> Result<PipelineResult> {
        let start = std::time::Instant::now();

        // 1. 文本分段
        info!("Chunking text: {} bytes, {} chars", text.len(), text.chars().count());
        let chunks = self.chunker.chunk(text);
        let total_chunks = chunks.len();
        info!(
            "Split text into {} chunks (source_id={})",
            total_chunks, source_id
        );

        if chunks.is_empty() {
            return Ok(PipelineResult {
                total_chunks: 0,
                vectors_written: 0,
                elapsed_ms: start.elapsed().as_millis() as u64,
            });
        }

        // 2. 按批次处理
        let total_batches = (total_chunks + self.batch_size - 1) / self.batch_size;
        let mut vectors_written = 0;
        for (batch_idx, batch_chunks) in chunks.chunks(self.batch_size).enumerate() {
            info!("Processing batch {}/{} ({} chunks)", batch_idx + 1, total_batches, batch_chunks.len());
            let texts: Vec<String> = batch_chunks.iter().map(|c| c.text.clone()).collect();

            // 3. 批量生成 Embedding
            let embeddings = self.embedding.embed_batch(&texts).await?;

            // 4. 构建 Qdrant points (ID 必须是合法 UUID 格式)
            let ids: Vec<String> = batch_chunks
                .iter()
                .map(|c| {
                    // 基于 source_id + title + chunk_index 生成确定性 UUID v5
                    // title 用于区分同一 source 下的不同文档（如邮件），
                    // 避免不同文档的相同 chunk_index 产生 UUID 冲突
                    let name = format!("{}_{}_{}", source_id, title, c.chunk_index);
                    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, name.as_bytes()).to_string()
                })
                .collect();

            let payloads: Vec<DocumentPayload> = batch_chunks
                .iter()
                .map(|c| DocumentPayload {
                    source_id: source_id.to_string(),
                    source_type: source_type.to_string(),
                    file_path: file_path.to_string(),
                    text: c.text.clone(),
                    chunk_index: c.chunk_index,
                    title: title.to_string(),
                    metadata: metadata.to_string(),
                })
                .collect();

            // 5. 写入 Qdrant
            self.store.upsert_points(&ids, &embeddings, &payloads).await?;
            vectors_written += batch_chunks.len();
        }

        let elapsed_ms = start.elapsed().as_millis() as u64;
        info!(
            "Embedding pipeline complete: {} chunks, {} vectors in {}ms",
            total_chunks, vectors_written, elapsed_ms
        );

        Ok(PipelineResult {
            total_chunks,
            vectors_written,
            elapsed_ms,
        })
    }

    /// 删除指定 source 的所有向量
    pub async fn remove_source(&self, source_id: &str) -> Result<()> {
        self.store.delete_by_source_id(source_id).await
    }
}
