use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use lake_core::types::QueryRequest;
use lake_ingest::{CsvIngester, JsonIngester};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tracing::{error, info};

// ========== 通用响应类型 ==========

#[derive(Serialize)]
pub struct ApiResponse<T: Serialize> {
    pub success: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl<T: Serialize> ApiResponse<T> {
    fn ok(data: T) -> Json<ApiResponse<T>> {
        Json(ApiResponse {
            success: true,
            data: Some(data),
            error: None,
        })
    }
}

fn api_error<T: Serialize>(msg: String) -> (StatusCode, Json<ApiResponse<T>>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ApiResponse {
            success: false,
            data: None,
            error: Some(msg),
        }),
    )
}

fn api_bad_request<T: Serialize>(msg: String) -> (StatusCode, Json<ApiResponse<T>>) {
    (
        StatusCode::BAD_REQUEST,
        Json(ApiResponse {
            success: false,
            data: None,
            error: Some(msg),
        }),
    )
}

// ========== 健康检查 ==========

#[derive(Serialize)]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
}

pub async fn health_check() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

// ========== SQL 查询 ==========

pub async fn execute_query(
    State(state): State<Arc<AppState>>,
    Json(request): Json<QueryRequest>,
) -> Result<Json<ApiResponse<lake_core::types::QueryResponse>>, (StatusCode, Json<ApiResponse<lake_core::types::QueryResponse>>)>
{
    info!("Query request: {}", request.sql);

    let engine = state.engine.read().await;
    match engine.execute_sql(&request).await {
        Ok(response) => Ok(ApiResponse::ok(response)),
        Err(e) => {
            error!("Query failed: {}", e);
            Err(api_error(e.to_string()))
        }
    }
}

// ========== 数据源管理 ==========

#[derive(Serialize)]
pub struct SourceListResponse {
    pub sources: Vec<SourceInfo>,
    pub total: usize,
}

#[derive(Serialize)]
pub struct SourceInfo {
    pub id: String,
    pub table_name: String,
    pub source_type: String,
    pub file_path: String,
    pub row_count: u64,
    pub file_size_bytes: u64,
    pub columns: Vec<ColumnInfo>,
    pub created_at: String,
}

#[derive(Serialize)]
pub struct ColumnInfo {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
}

pub async fn list_sources(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResponse<SourceListResponse>>, (StatusCode, Json<ApiResponse<SourceListResponse>>)>
{
    match state.catalog.list_sources() {
        Ok(sources) => {
            let total = sources.len();
            let infos: Vec<SourceInfo> = sources
                .into_iter()
                .map(|s| SourceInfo {
                    id: s.id,
                    table_name: s.table_name,
                    source_type: s.source_type.as_str().to_string(),
                    file_path: s.file_path,
                    row_count: s.row_count,
                    file_size_bytes: s.file_size_bytes,
                    columns: s
                        .schema
                        .columns
                        .into_iter()
                        .map(|c| ColumnInfo {
                            name: c.name,
                            data_type: c.data_type,
                            nullable: c.nullable,
                        })
                        .collect(),
                    created_at: s.created_at.to_rfc3339(),
                })
                .collect();
            Ok(ApiResponse::ok(SourceListResponse {
                sources: infos,
                total,
            }))
        }
        Err(e) => Err(api_error(e.to_string())),
    }
}

// ========== CSV 导入 ==========

#[derive(Deserialize)]
pub struct IngestRequest {
    /// 文件路径（本地文件系统路径）
    pub file_path: String,
    /// 表名（可选，默认从文件名推导）
    pub table_name: Option<String>,
}

#[derive(Serialize)]
pub struct IngestResponse {
    pub table_name: String,
    pub row_count: u64,
    pub columns: Vec<ColumnInfo>,
    pub message: String,
}

pub async fn ingest_csv(
    State(state): State<Arc<AppState>>,
    Json(request): Json<IngestRequest>,
) -> Result<Json<ApiResponse<IngestResponse>>, (StatusCode, Json<ApiResponse<IngestResponse>>)> {
    let source_path = std::path::Path::new(&request.file_path);

    // 验证文件存在
    if !source_path.exists() {
        return Err(api_bad_request(format!(
            "File not found: {}",
            request.file_path
        )));
    }

    // 推导表名
    let table_name = request.table_name.unwrap_or_else(|| {
        source_path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "unnamed".to_string())
    });

    // 导入文件到数据湖
    let stored_path = match state.file_store.import_file(source_path) {
        Ok(p) => p,
        Err(e) => return Err(api_error(format!("Failed to import file: {}", e))),
    };

    // 分析 CSV
    let analysis = match CsvIngester::analyze(&stored_path) {
        Ok(a) => a,
        Err(e) => return Err(api_error(format!("CSV analysis failed: {}", e))),
    };

    // 创建并注册元数据
    let meta = CsvIngester::create_metadata(&table_name, &stored_path, &analysis);
    if let Err(e) = state.catalog.register_source(&meta) {
        return Err(api_error(format!("Failed to register source: {}", e)));
    }

    // 在查询引擎中注册
    let engine = state.engine.write().await;
    if let Err(e) = engine.register_csv(&table_name, &stored_path).await {
        return Err(api_error(format!("Failed to register in engine: {}", e)));
    }

    let columns: Vec<ColumnInfo> = analysis
        .columns
        .iter()
        .map(|c| ColumnInfo {
            name: c.name.clone(),
            data_type: c.data_type.clone(),
            nullable: c.nullable,
        })
        .collect();

    info!(
        "CSV ingested: {} ({} rows, {} columns)",
        table_name,
        analysis.row_count,
        columns.len()
    );

    Ok(ApiResponse::ok(IngestResponse {
        table_name: table_name.clone(),
        row_count: analysis.row_count,
        columns,
        message: format!(
            "Successfully ingested CSV as table '{}'",
            table_name
        ),
    }))
}

// ========== JSON 导入 ==========

pub async fn ingest_json(
    State(state): State<Arc<AppState>>,
    Json(request): Json<IngestRequest>,
) -> Result<Json<ApiResponse<IngestResponse>>, (StatusCode, Json<ApiResponse<IngestResponse>>)> {
    let source_path = std::path::Path::new(&request.file_path);

    if !source_path.exists() {
        return Err(api_bad_request(format!(
            "File not found: {}",
            request.file_path
        )));
    }

    let table_name = request.table_name.unwrap_or_else(|| {
        source_path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "unnamed".to_string())
    });

    let stored_path = match state.file_store.import_file(source_path) {
        Ok(p) => p,
        Err(e) => return Err(api_error(format!("Failed to import file: {}", e))),
    };

    let analysis = match JsonIngester::analyze(&stored_path) {
        Ok(a) => a,
        Err(e) => return Err(api_error(format!("JSON analysis failed: {}", e))),
    };

    let meta = JsonIngester::create_metadata(&table_name, &stored_path, &analysis);
    if let Err(e) = state.catalog.register_source(&meta) {
        return Err(api_error(format!("Failed to register source: {}", e)));
    }

    let engine = state.engine.write().await;
    if let Err(e) = engine.register_json(&table_name, &stored_path).await {
        return Err(api_error(format!("Failed to register in engine: {}", e)));
    }

    let columns: Vec<ColumnInfo> = analysis
        .columns
        .iter()
        .map(|c| ColumnInfo {
            name: c.name.clone(),
            data_type: c.data_type.clone(),
            nullable: c.nullable,
        })
        .collect();

    info!(
        "JSON ingested: {} ({} rows)",
        table_name, analysis.row_count
    );

    Ok(ApiResponse::ok(IngestResponse {
        table_name: table_name.clone(),
        row_count: analysis.row_count,
        columns,
        message: format!(
            "Successfully ingested JSON as table '{}'",
            table_name
        ),
    }))
}

// ========== 删除数据源 ==========

#[derive(Serialize)]
pub struct RemoveResponse {
    pub message: String,
}

pub async fn remove_source(
    State(state): State<Arc<AppState>>,
    Path(table_name): Path<String>,
) -> Result<Json<ApiResponse<RemoveResponse>>, (StatusCode, Json<ApiResponse<RemoveResponse>>)> {
    match state.catalog.remove_source(&table_name) {
        Ok(true) => {
            // Note: DataFusion 的 SessionContext 没有直接的 deregister 方法，
            // 需要重建 engine。但阶段一我们简化处理：仅删除元数据，重启后不再加载。
            info!("Removed data source: {}", table_name);
            Ok(ApiResponse::ok(RemoveResponse {
                message: format!(
                    "Source '{}' removed. Restart server to fully unregister from query engine.",
                    table_name
                ),
            }))
        }
        Ok(false) => Err(api_bad_request(format!(
            "Source '{}' not found",
            table_name
        ))),
        Err(e) => Err(api_error(e.to_string())),
    }
}

// ========== 列出表 ==========

#[derive(Serialize)]
pub struct TablesResponse {
    pub tables: Vec<String>,
}

pub async fn list_tables(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResponse<TablesResponse>>, (StatusCode, Json<ApiResponse<TablesResponse>>)> {
    let engine = state.engine.read().await;
    match engine.list_tables().await {
        Ok(tables) => Ok(ApiResponse::ok(TablesResponse { tables })),
        Err(e) => Err(api_error(e.to_string())),
    }
}
