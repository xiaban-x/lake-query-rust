use crate::handlers;
use crate::state::AppState;
use axum::routing::{delete, get, post};
use axum::Router;
use std::sync::Arc;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

/// 创建 HTTP 路由
pub fn create_router(state: Arc<AppState>) -> Router {
    Router::new()
        // 健康检查
        .route("/health", get(handlers::health_check))
        // 查询接口
        .route("/api/query", post(handlers::execute_query))
        // 数据源管理
        .route("/api/sources", get(handlers::list_sources))
        .route("/api/sources/csv", post(handlers::ingest_csv))
        .route("/api/sources/json", post(handlers::ingest_json))
        .route("/api/sources/{table_name}", delete(handlers::remove_source))
        // 表信息
        .route("/api/tables", get(handlers::list_tables))
        .with_state(state)
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
}
