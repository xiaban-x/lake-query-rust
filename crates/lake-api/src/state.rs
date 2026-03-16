use lake_engine::LakeQueryEngine;
use lake_planner::AiPlanner;
use lake_storage::{LocalFileStore, MetadataCatalog};
use lake_vector::{EmbeddingPipeline, VectorSearchEngine};
use std::sync::Arc;
use tokio::sync::RwLock;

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
}
