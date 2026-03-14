use anyhow::Result;
use lake_api::{create_router, AppState};
use lake_engine::LakeQueryEngine;
use lake_storage::{LocalFileStore, MetadataCatalog};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tracing::info;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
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
    let state = Arc::new(AppState::new(engine, catalog, file_store));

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
    info!("   GET  /health          - Health check");
    info!("   POST /api/query       - Execute SQL query");
    info!("   GET  /api/sources     - List data sources");
    info!("   POST /api/sources/csv - Import CSV file");
    info!("   POST /api/sources/json- Import JSON file");
    info!("   DELETE /api/sources/{{name}} - Remove data source");
    info!("   GET  /api/tables      - List registered tables");

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}
