use crate::handlers;
use crate::state::AppState;
use axum::routing::{delete, get, post};
use axum::Router;
use std::sync::Arc;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

/// 创建 HTTP 路由
pub fn create_router(state: Arc<AppState>) -> Router {
    let mut router = Router::new()
        // 健康检查
        .route("/health", get(handlers::health_check))
        // 查询接口
        .route("/api/query", post(handlers::execute_query))
        // 数据源管理 (阶段一)
        .route("/api/sources", get(handlers::list_sources))
        .route("/api/sources/csv", post(handlers::ingest_csv))
        .route("/api/sources/json", post(handlers::ingest_json))
        .route("/api/sources/{table_name}", delete(handlers::remove_source))
        // 通用文本导入 + 向量化 (阶段二)
        .route("/api/sources/text", post(handlers::ingest_text))
        // 语义搜索 (阶段二)
        .route("/api/search", post(handlers::semantic_search))
        // 向量状态 (阶段二)
        .route("/api/vector/status", get(handlers::vector_status))
        // AI 自然语言查询 (阶段三)
        .route("/api/ai/query", post(handlers::ai_query))
        .route("/api/ai/query-stream", post(handlers::ai_query_stream))
        // AI 状态 (阶段三)
        .route("/api/ai/status", get(handlers::ai_status))
        // 表信息
        .route("/api/tables", get(handlers::list_tables));

    // 非结构化数据导入 (阶段二, 需要对应 feature)
    #[cfg(feature = "doc-parse")]
    {
        router = router.route("/api/sources/document", post(handlers::ingest_document));
    }

    #[cfg(feature = "ocr")]
    {
        router = router.route("/api/sources/image", post(handlers::ingest_image));
    }

    #[cfg(feature = "imap")]
    {
        router = router
            .route("/api/sources/email", post(handlers::ingest_email))
            .route("/api/sources/ingest-status/{task_id}", get(handlers::get_ingest_status))
            .route("/api/sources/{table_name}/ingest-status", get(handlers::get_source_ingest_status));
    }

    router
        .with_state(state)
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
}
