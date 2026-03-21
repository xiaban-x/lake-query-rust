use lake_engine::LakeQueryEngine;
use lake_planner::{AiPlanner, StreamingLlmProvider};
use lake_storage::{LocalFileStore, MetadataCatalog};
use lake_vector::{EmbeddingPipeline, VectorSearchEngine};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::RwLock;

/// 邮件导入任务状态
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestTask {
    pub id: String,
    pub source_name: String,
    pub status: IngestTaskStatus,
    pub total_found: usize,
    pub parsed_count: usize,
    pub vectorized_count: usize,
    pub error: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum IngestTaskStatus {
    Pending,
    Running,
    Completed,
    Failed,
}

/// 应用全局状态
pub struct AppState {
    pub engine: Arc<RwLock<LakeQueryEngine>>,
    pub catalog: Arc<MetadataCatalog>,
    pub file_store: Arc<LocalFileStore>,
    /// 向量搜索引擎 (阶段二，可选 — 需要 Qdrant 可用)
    pub vector_search: Option<Arc<VectorSearchEngine>>,
    /// Embedding 管道 (阶段二，可选)
    pub embedding_pipeline: Option<Arc<EmbeddingPipeline>>,
    /// AI 查询规划器 (阶段三，可选 — 需要 LLM API 可用)
    pub ai_planner: Option<Arc<AiPlanner>>,
    /// 流式 LLM Provider (用于 SSE 流式输出)
    pub streaming_llm: Option<Arc<dyn StreamingLlmProvider>>,
    /// 后台导入任务状态
    pub ingest_tasks: Arc<RwLock<std::collections::HashMap<String, IngestTask>>>,
}

impl AppState {
    pub fn new(
        engine: LakeQueryEngine,
        catalog: Arc<MetadataCatalog>,
        file_store: LocalFileStore,
    ) -> Self {
        Self {
            engine: Arc::new(RwLock::new(engine)),
            catalog,
            file_store: Arc::new(file_store),
            vector_search: None,
            embedding_pipeline: None,
            ai_planner: None,
            streaming_llm: None,
            ingest_tasks: Arc::new(RwLock::new(std::collections::HashMap::new())),
        }
    }

    /// 设置向量搜索引擎和 Embedding 管道
    pub fn with_vector(
        mut self,
        search: VectorSearchEngine,
        pipeline: EmbeddingPipeline,
    ) -> Self {
        self.vector_search = Some(Arc::new(search));
        self.embedding_pipeline = Some(Arc::new(pipeline));
        self
    }

    /// 设置 AI 查询规划器
    pub fn with_ai_planner(mut self, planner: AiPlanner) -> Self {
        self.ai_planner = Some(Arc::new(planner));
        self
    }

    /// 设置流式 LLM Provider
    pub fn with_streaming_llm(mut self, llm: Arc<dyn StreamingLlmProvider>) -> Self {
        self.streaming_llm = Some(llm);
        self
    }
}
