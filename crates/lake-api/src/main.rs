use anyhow::Result;
use lake_api::{create_router, AppState};
use lake_engine::LakeQueryEngine;
use lake_planner::{AiPlanner, LlmConfig, OpenAiCompatibleClient, SchemaContext};
use lake_storage::{LocalFileStore, MetadataCatalog};
use lake_vector::{
    EmbeddingPipeline, MockEmbeddingProvider, QdrantVectorStore, VectorSearchEngine,
};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    // 加载 .env 文件（项目根目录或当前目录），文件不存在时静默忽略
    dotenvy::dotenv().ok();

    // 初始化日志
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(true)
        .init();

    info!("🚀 Lake Query Engine starting...");

    // 数据目录（可通过环境变量 LAKE_DATA_DIR 配置）
    let data_dir = std::env::var("LAKE_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("./data"));

    info!("Data directory: {:?}", data_dir);

    // 初始化本地文件存储
    let file_store = LocalFileStore::new(&data_dir)?;

    // 初始化元数据目录
    let catalog = Arc::new(MetadataCatalog::open(&file_store.metadata_db_path())?);

    // 初始化查询引擎
    let engine = LakeQueryEngine::new(catalog.clone());

    // 从元数据恢复已注册的数据源
    engine.restore_from_catalog().await?;

    // 创建应用状态
    let mut state = AppState::new(engine, catalog.clone(), file_store);

    // ===== 阶段二：可选的向量搜索引擎初始化 =====
    // qdrant-client 使用 gRPC 通信，默认端口 6334（不是 HTTP 的 6333）
    let qdrant_url = std::env::var("QDRANT_URL").unwrap_or_else(|_| "http://localhost:6334".to_string());
    let collection_name = std::env::var("QDRANT_COLLECTION").unwrap_or_else(|_| "lake_embeddings".to_string());
    let embedding_dim: usize = std::env::var("EMBEDDING_DIM")
        .ok()
        .and_then(|d| d.parse().ok())
        .unwrap_or(256); // Mock 模式默认 256 维

    let mut vector_search_for_planner: Option<Arc<VectorSearchEngine>> = None;

    match QdrantVectorStore::new(&qdrant_url, &collection_name, embedding_dim).await {
        Ok(store) => {
            let store = Arc::new(store);

            // 根据环境变量选择 Embedding Provider
            // 优先检查 EMBEDDING_API_URL（支持本地无 Key 部署），其次检查 EMBEDDING_API_KEY
            let embedding_provider: Arc<dyn lake_vector::EmbeddingProvider> =
                if std::env::var("EMBEDDING_API_URL").is_ok() || std::env::var("EMBEDDING_API_KEY").is_ok() {
                    let base_url = std::env::var("EMBEDDING_API_URL")
                        .unwrap_or_else(|_| "https://api.siliconflow.cn/v1".to_string());
                    let api_key = std::env::var("EMBEDDING_API_KEY").unwrap_or_default();
                    let model = std::env::var("EMBEDDING_MODEL")
                        .unwrap_or_else(|_| "BAAI/bge-m3".to_string());
                    let dim: usize = std::env::var("EMBEDDING_DIM")
                        .ok()
                        .and_then(|d| d.parse().ok())
                        .unwrap_or(1024);
                    info!("Using API Embedding provider: model={}, base_url={}", model, base_url);
                    Arc::new(lake_vector::ApiEmbeddingProvider::new(&base_url, &api_key, &model, dim))
                } else {
                    info!("Using Mock Embedding provider (set EMBEDDING_API_URL for real embeddings)");
                    Arc::new(MockEmbeddingProvider::new(embedding_dim))
                };

            let search = VectorSearchEngine::new(embedding_provider.clone(), store.clone());
            let pipeline = EmbeddingPipeline::new(embedding_provider, store);

            state = state.with_vector(search, pipeline);
            info!("✅ Vector search engine initialized (Qdrant at {})", qdrant_url);

            // 保存引用供 AI Planner 使用
            vector_search_for_planner = state.vector_search.clone();
        }
        Err(e) => {
            warn!(
                "⚠️  Vector search unavailable (Qdrant not reachable at {}): {}",
                qdrant_url, e
            );
            warn!("   Structured data queries (CSV/JSON) will still work.");
            warn!("   To enable vector search, start Qdrant: docker run -p 6333:6333 qdrant/qdrant");
        }
    }

    // ===== 阶段三：可选的 AI 查询规划器初始化 =====
    let llm_api_url = std::env::var("LLM_API_URL").ok();
    let llm_api_key = std::env::var("LLM_API_KEY").ok();

    if llm_api_url.is_some() || llm_api_key.is_some() {
        let config = LlmConfig::from_env();
        info!(
            "Initializing AI Planner: model={}, base_url={}",
            config.model, config.base_url
        );

        let llm_client = Arc::new(OpenAiCompatibleClient::new(config.clone()));
        let streaming_llm = llm_client.clone();
        let schema_ctx = SchemaContext::new(catalog.clone());

        let planner = AiPlanner::new(
            llm_client,
            schema_ctx,
            state.engine.clone(),
            vector_search_for_planner,
        );

        state = state
            .with_ai_planner(planner)
            .with_streaming_llm(streaming_llm);
        info!("✅ AI Planner initialized");
    } else {
        warn!("⚠️  AI query unavailable (set LLM_API_URL and/or LLM_API_KEY to enable)");
        warn!("   Example: LLM_API_URL='https://api.moonshot.cn/v1' LLM_API_KEY='sk-xxx'");
    }

    let state = Arc::new(state);

    // 创建路由
    let app = create_router(state);

    // 启动 HTTP 服务
    let port: u16 = std::env::var("LAKE_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3000);
    let addr = SocketAddr::from(([0, 0, 0, 0], port));

    info!("🌐 Server listening on http://{}", addr);
    info!("📖 API endpoints:");
    info!("   GET  /health                - Health check");
    info!("   POST /api/query             - Execute SQL query");
    info!("   GET  /api/sources           - List data sources");
    info!("   POST /api/sources/csv       - Import CSV file");
    info!("   POST /api/sources/json      - Import JSON file");
    info!("   POST /api/sources/text      - Import text + vectorize [Phase 2]");
    info!("   POST /api/sources/document  - Import document (PDF/Word/TXT) [Phase 2]");
    info!("   POST /api/sources/image     - Import image with OCR [Phase 2]");
    info!("   POST /api/sources/email     - Import emails via IMAP [Phase 2]");
    info!("   DELETE /api/sources/{{name}}  - Remove data source");
    info!("   POST /api/search            - Semantic search [Phase 2]");
    info!("   GET  /api/vector/status     - Vector engine status [Phase 2]");
    info!("   POST /api/ai/query          - AI natural language query [Phase 3]");
    info!("   GET  /api/ai/status         - AI planner status [Phase 3]");
    info!("   GET  /api/tables            - List registered tables");

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}
