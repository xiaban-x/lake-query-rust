use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, Sse};
use axum::Json;
use futures::{Stream, StreamExt};
use std::error::Error;
use async_stream::stream;

// Type alias to avoid nested >> parsing issue with Result<Box<dyn Error>>
type ChatStreamItem = Result<Event, Box<dyn Error + Send + Sync + 'static>>;
use lake_core::types::QueryRequest;
use lake_ingest::{CsvIngester, JsonIngester};
#[cfg(feature = "doc-parse")]
use lake_ingest::DocIngester;
#[cfg(feature = "ocr")]
use lake_ingest::OcrIngester;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tracing::{error, info, warn};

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

fn api_not_found<T: Serialize>(msg: String) -> (StatusCode, Json<ApiResponse<T>>) {
    (
        StatusCode::NOT_FOUND,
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
        return Err(api_error(format!("Failed to register in engine: {:#}", e)));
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
        return Err(api_error(format!("Failed to register in engine: {:#}", e)));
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
        Ok(Some(source_id)) => {
            // 清理 Qdrant 中的向量（如果可用）
            if let Some(pipeline) = &state.embedding_pipeline {
                match pipeline.remove_source(&source_id).await {
                    Ok(_) => info!("Removed vectors for source: {}", source_id),
                    Err(e) => warn!("Failed to remove vectors for source {}: {}", source_id, e),
                }
            }
            info!("Removed data source: {}", table_name);
            Ok(ApiResponse::ok(RemoveResponse {
                message: format!(
                    "Source '{}' removed. Restart server to fully unregister from query engine.",
                    table_name
                ),
            }))
        }
        Ok(None) => Err(api_bad_request(format!(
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

// ========== 文档导入 (阶段二, 需要 doc-parse feature) ==========

#[cfg(feature = "doc-parse")]
mod doc_handlers {
    use super::*;

    #[derive(Deserialize)]
    pub struct DocIngestRequest {
        /// 文件路径
        pub file_path: String,
        /// 数据源名称（可选）
        pub source_name: Option<String>,
    }

    #[derive(Serialize)]
    pub struct DocIngestResponse {
        pub source_name: String,
        pub file_type: String,
        pub text_length: usize,
        pub chunks: usize,
        pub vectors_written: usize,
        pub message: String,
    }

    pub async fn ingest_document(
        State(state): State<Arc<AppState>>,
        Json(request): Json<DocIngestRequest>,
    ) -> Result<Json<ApiResponse<DocIngestResponse>>, (StatusCode, Json<ApiResponse<DocIngestResponse>>)>
    {
        let source_path = std::path::Path::new(&request.file_path);

        if !source_path.exists() {
            return Err(api_bad_request(format!("File not found: {}", request.file_path)));
        }

        let source_name = request.source_name.unwrap_or_else(|| {
            source_path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "unnamed".to_string())
        });

        // 1. 导入文件到数据湖
        let stored_path = match state.file_store.import_file(source_path) {
            Ok(p) => p,
            Err(e) => return Err(api_error(format!("Failed to import file: {}", e))),
        };

        // 2. 提取文本
        let analysis = match DocIngester::analyze(&stored_path) {
            Ok(a) => a,
            Err(e) => return Err(api_error(format!("Document analysis failed: {}", e))),
        };

        // 3. 注册元数据
        let meta = DocIngester::create_metadata(&source_name, &stored_path, &analysis);
        if let Err(e) = state.catalog.register_source(&meta) {
            return Err(api_error(format!("Failed to register source: {}", e)));
        }

        // 4. 如果 Embedding 管道可用，处理文本 → 向量
        let (chunks, vectors_written) = if let Some(pipeline) = &state.embedding_pipeline {
            match pipeline
                .process_text(
                    &analysis.text,
                    &meta.id,
                    "document",
                    &stored_path.to_string_lossy(),
                    &source_name,
                    &serde_json::json!({
                        "file_type": analysis.file_type,
                        "page_count": analysis.page_count,
                    })
                    .to_string(),
                )
                .await
            {
                Ok(result) => (result.total_chunks, result.vectors_written),
                Err(e) => {
                    error!("Embedding pipeline failed (document still registered): {}", e);
                    (0, 0)
                }
            }
        } else {
            info!("Embedding pipeline not available, document registered without vectors");
            (0, 0)
        };

        info!(
            "Document ingested: {} (type={}, text_length={}, chunks={}, vectors={})",
            source_name, analysis.file_type, analysis.text_length, chunks, vectors_written
        );

        Ok(ApiResponse::ok(DocIngestResponse {
            source_name: source_name.clone(),
            file_type: analysis.file_type,
            text_length: analysis.text_length,
            chunks,
            vectors_written,
            message: format!("Successfully ingested document '{}'", source_name),
        }))
    }
}

#[cfg(feature = "doc-parse")]
pub use doc_handlers::ingest_document;

// ========== OCR 图片导入 (阶段二, 需要 ocr feature) ==========

#[cfg(feature = "ocr")]
mod ocr_handlers {
    use super::*;

    #[derive(Deserialize)]
    pub struct OcrIngestRequest {
        /// 文件路径
        pub file_path: String,
        /// 数据源名称（可选）
        pub source_name: Option<String>,
        /// OCR 语言 (默认 "eng")
        #[serde(default = "default_ocr_lang")]
        pub language: String,
    }

    fn default_ocr_lang() -> String {
        "eng".to_string()
    }

    #[derive(Serialize)]
    pub struct OcrIngestResponse {
        pub source_name: String,
        pub image_size: String,
        pub text_length: usize,
        pub chunks: usize,
        pub vectors_written: usize,
        pub message: String,
    }

    pub async fn ingest_image(
        State(state): State<Arc<AppState>>,
        Json(request): Json<OcrIngestRequest>,
    ) -> Result<Json<ApiResponse<OcrIngestResponse>>, (StatusCode, Json<ApiResponse<OcrIngestResponse>>)>
    {
        let source_path = std::path::Path::new(&request.file_path);

        if !source_path.exists() {
            return Err(api_bad_request(format!("File not found: {}", request.file_path)));
        }

        let source_name = request.source_name.unwrap_or_else(|| {
            source_path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "unnamed".to_string())
        });

        // 1. 导入文件
        let stored_path = match state.file_store.import_file(source_path) {
            Ok(p) => p,
            Err(e) => return Err(api_error(format!("Failed to import file: {}", e))),
        };

        // 2. OCR 识别
        let analysis = match OcrIngester::analyze(&stored_path, &request.language) {
            Ok(a) => a,
            Err(e) => return Err(api_error(format!("OCR failed: {}", e))),
        };

        // 3. 注册元数据
        let meta = OcrIngester::create_metadata(&source_name, &stored_path, &analysis);
        if let Err(e) = state.catalog.register_source(&meta) {
            return Err(api_error(format!("Failed to register source: {}", e)));
        }

        // 4. Embedding 管道
        let (chunks, vectors_written) = if let Some(pipeline) = &state.embedding_pipeline {
            match pipeline
                .process_text(
                    &analysis.text,
                    &meta.id,
                    "image",
                    &stored_path.to_string_lossy(),
                    &source_name,
                    &serde_json::json!({
                        "width": analysis.width,
                        "height": analysis.height,
                        "language": analysis.language,
                    })
                    .to_string(),
                )
                .await
            {
                Ok(result) => (result.total_chunks, result.vectors_written),
                Err(e) => {
                    error!("Embedding pipeline failed (OCR still registered): {}", e);
                    (0, 0)
                }
            }
        } else {
            (0, 0)
        };

        let image_size = format!("{}x{}", analysis.width, analysis.height);

        info!(
            "Image ingested: {} ({}), OCR text_length={}, vectors={}",
            source_name, image_size, analysis.text.len(), vectors_written
        );

        Ok(ApiResponse::ok(OcrIngestResponse {
            source_name: source_name.clone(),
            image_size,
            text_length: analysis.text.len(),
            chunks,
            vectors_written,
            message: format!("Successfully processed image '{}' via OCR", source_name),
        }))
    }
}

#[cfg(feature = "ocr")]
pub use ocr_handlers::ingest_image;

// ========== 通用文本导入 + 向量化 (阶段二) ==========
// 支持直接导入文本内容并生成向量，无需文件解析依赖

#[derive(Deserialize)]
pub struct TextIngestRequest {
    /// 文本内容
    pub text: String,
    /// 数据源名称
    pub source_name: String,
    /// 数据源类型（可选，默认 "text"）
    #[serde(default = "default_source_type")]
    pub source_type: String,
    /// 额外元数据（可选，JSON 格式字符串）
    #[serde(default)]
    pub metadata: Option<String>,
}

fn default_source_type() -> String {
    "text".to_string()
}

#[derive(Serialize)]
pub struct TextIngestResponse {
    pub source_name: String,
    pub source_type: String,
    pub text_length: usize,
    pub chunks: usize,
    pub vectors_written: usize,
    pub message: String,
}

pub async fn ingest_text(
    State(state): State<Arc<AppState>>,
    Json(request): Json<TextIngestRequest>,
) -> Result<Json<ApiResponse<TextIngestResponse>>, (StatusCode, Json<ApiResponse<TextIngestResponse>>)>
{
    if request.text.trim().is_empty() {
        return Err(api_bad_request("Text content cannot be empty".to_string()));
    }

    let text_length = request.text.len();
    let metadata = request.metadata.unwrap_or_else(|| "{}".to_string());

    // 生成一个唯一的 source_id
    let source_id = uuid::Uuid::new_v4().to_string();

    // 如果 Embedding 管道可用，处理文本 → 向量
    let (chunks, vectors_written) = if let Some(pipeline) = &state.embedding_pipeline {
        match pipeline
            .process_text(
                &request.text,
                &source_id,
                &request.source_type,
                "",  // 无文件路径
                &request.source_name,
                &metadata,
            )
            .await
        {
            Ok(result) => (result.total_chunks, result.vectors_written),
            Err(e) => {
                error!("Embedding pipeline failed: {}", e);
                return Err(api_error(format!("Embedding pipeline failed: {}", e)));
            }
        }
    } else {
        return Err(api_error(
            "Vector search is not available. Qdrant may not be running.".to_string(),
        ));
    };

    info!(
        "Text ingested: {} (type={}, text_length={}, chunks={}, vectors={})",
        request.source_name, request.source_type, text_length, chunks, vectors_written
    );

    Ok(ApiResponse::ok(TextIngestResponse {
        source_name: request.source_name.clone(),
        source_type: request.source_type,
        text_length,
        chunks,
        vectors_written,
        message: format!(
            "Successfully ingested text '{}' ({} chunks, {} vectors)",
            request.source_name, chunks, vectors_written
        ),
    }))
}

// ========== 语义搜索 (阶段二) ==========

pub async fn semantic_search(
    State(state): State<Arc<AppState>>,
    Json(request): Json<lake_vector::SearchRequest>,
) -> Result<Json<ApiResponse<lake_vector::SearchResult>>, (StatusCode, Json<ApiResponse<lake_vector::SearchResult>>)>
{
    let search_engine = match &state.vector_search {
        Some(engine) => engine,
        None => {
            return Err(api_error(
                "Vector search is not available. Qdrant may not be configured.".to_string(),
            ));
        }
    };

    info!("Semantic search request: '{}'", request.query);

    match search_engine.search(&request).await {
        Ok(result) => Ok(ApiResponse::ok(result)),
        Err(e) => {
            error!("Semantic search failed: {}", e);
            Err(api_error(e.to_string()))
        }
    }
}

// ========== 向量状态 (阶段二) ==========

#[derive(Serialize)]
pub struct VectorStatusResponse {
    pub available: bool,
    pub embedding_provider: Option<String>,
    pub vector_count: Option<u64>,
}

pub async fn vector_status(
    State(state): State<Arc<AppState>>,
) -> Json<ApiResponse<VectorStatusResponse>> {
    if let Some(search) = &state.vector_search {
        let count = search.vector_store().count().await.ok();
        ApiResponse::ok(VectorStatusResponse {
            available: true,
            embedding_provider: Some(search.embedding_provider().name().to_string()),
            vector_count: count,
        })
    } else {
        ApiResponse::ok(VectorStatusResponse {
            available: false,
            embedding_provider: None,
            vector_count: None,
        })
    }
}

// ========== AI 自然语言查询 (阶段三) ==========

#[derive(Deserialize)]
pub struct AiQueryRequest {
    /// 用户的自然语言查询
    pub query: String,
}

#[derive(Serialize)]
pub struct AiQueryResponse {
    /// 原始查询
    pub query: String,
    /// AI 选择的执行动作
    pub action: serde_json::Value,
    /// AI 对结果的自然语言总结
    pub summary: String,
    /// 总耗时
    pub elapsed_ms: u64,
    /// 使用的 token 数
    pub tokens_used: Option<u32>,
}

pub async fn ai_query(
    State(state): State<Arc<AppState>>,
    Json(request): Json<AiQueryRequest>,
) -> Result<Json<ApiResponse<AiQueryResponse>>, (StatusCode, Json<ApiResponse<AiQueryResponse>>)>
{
    let planner = match &state.ai_planner {
        Some(p) => p,
        None => {
            return Err(api_error(
                "AI query is not available. Set LLM_API_KEY and LLM_API_URL to enable.".to_string(),
            ));
        }
    };

    if request.query.trim().is_empty() {
        return Err(api_bad_request("Query cannot be empty".to_string()));
    }

    info!("AI query request: '{}'", request.query);

    match planner.query(&request.query).await {
        Ok(result) => {
            // 将 PlannerAction 序列化为 JSON Value
            let action_value = serde_json::to_value(&result.action).unwrap_or_default();

            Ok(ApiResponse::ok(AiQueryResponse {
                query: result.query,
                action: action_value,
                summary: result.summary,
                elapsed_ms: result.elapsed_ms,
                tokens_used: result.tokens_used,
            }))
        }
        Err(e) => {
            // 使用 {:#} 打印完整错误链（包含所有 context）
            error!("AI query failed: {:#}", e);
            Err(api_error(format!("AI query failed: {:#}", e)))
        }
    }
}

/// SSE 流式 AI 查询 — 立即建立 SSE 连接，stream 内部执行决策 + 流式输出
pub async fn ai_query_stream(
    State(state): State<Arc<AppState>>,
    Json(request): Json<AiQueryRequest>,
) -> Result<Sse<impl Stream<Item = ChatStreamItem> + Send + 'static>, (StatusCode, Json<ApiResponse<()>>)>
{
    let planner = match &state.ai_planner {
        Some(p) => p.clone(),
        None => {
            return Err(api_error(
                "AI query is not available. Set LLM_API_KEY and LLM_API_URL to enable.".to_string(),
            ));
        }
    };

    let streaming_llm = match &state.streaming_llm {
        Some(s) => s.clone(),
        None => {
            return Err(api_error(
                "Streaming LLM is not available. Check LLM configuration.".to_string(),
            ));
        }
    };

    if request.query.trim().is_empty() {
        return Err(api_bad_request("Query cannot be empty".to_string()));
    }

    info!("AI query stream request: '{}'", request.query);

    let user_query = request.query.clone();

    // 立即返回 SSE 连接，所有阻塞操作在 stream 内部执行
    let event_stream = stream! {
        let start = std::time::Instant::now();

        // conversation_id 策略：
        // - decide 用固定 id "lake-decide"，不同次提问可复用 system prompt 的 KV cache
        // - stream 每次用唯一 id，**不能复用 cache**——因为服务端的 cache HIT 会直接
        //   返回上次的完整 completion（非流式格式），导致 SSE 解析器收不到内容
        let decide_options = lake_planner::ChatOptions {
            conversation_id: Some("lake-decide".to_string()),
            user: Some("lake-query".to_string()),
        };
        let stream_conv_id = format!("lake-stream-{}", uuid::Uuid::new_v4());
        let stream_options = lake_planner::ChatOptions {
            conversation_id: Some(stream_conv_id),
            user: Some("lake-query".to_string()),
        };
        info!("AI query session started");

        // ① 发送 "thinking" 状态事件，前端立即显示"正在思考..."
        yield Ok::<Event, Box<dyn Error + Send + Sync>>(
            Event::default().event("status").data("thinking")
        );

        // ①-b RAG 预检索：先做向量搜索获取上下文
        let (rag_context, sources) = planner.pre_search(&user_query).await;

        // 如果有检索到源引用，发送 sources 事件
        if !sources.is_empty() {
            let sources_json = serde_json::to_string(&sources).unwrap_or_else(|_| "[]".to_string());
            yield Ok(Event::default().event("sources").data(sources_json));
        }

        // ② 在 stream 内部执行 LLM 决策（非流式，因为需要解析 tool_calls）
        let decision = match planner.decide_with_context(&user_query, rag_context.as_deref(), Some(&decide_options)).await {
            Ok(d) => d,
            Err(e) => {
                error!("AI decide failed: {:#}", e);
                yield Ok(Event::default().event("error").data(format!("AI query failed: {:#}", e)));
                return;
            }
        };

        let decide_elapsed = start.elapsed().as_millis();
        info!("AI decide completed in {}ms, kind={}", decide_elapsed, match &decision.kind {
            lake_planner::DecisionKind::ToolCalls(_) => "tool_calls",
            lake_planner::DecisionKind::DirectAnswer(_) => "direct_answer",
            lake_planner::DecisionKind::Empty => "empty",
        });

        match &decision.kind {
            lake_planner::DecisionKind::DirectAnswer(_) => {
                // ③-A DirectAnswer：用流式 LLM 重新回答用户问题
                // 这样用户能看到文字逐 token 出现，而不是等完再一次性显示
                let system_prompt = match planner.build_system_prompt_pub() {
                    Ok(p) => p,
                    Err(e) => {
                        error!("Failed to build system prompt: {:#}", e);
                        yield Ok(Event::default().event("error").data(format!("{:#}", e)));
                        return;
                    }
                };

                // 发送 meta 事件
                let meta_json = serde_json::json!({
                    "query": &user_query,
                    "action": { "type": "direct_answer", "answer": "" },
                    "summary": "",
                    "elapsed_ms": decide_elapsed,
                    "tokens_used": decision.tokens_used,
                });
                yield Ok(Event::default()
                    .event("meta")
                    .data(serde_json::to_string(&meta_json).unwrap_or_else(|_| "{}".to_string()))
                );

                let messages = vec![
                    lake_planner::llm::types::ChatMessage::system(&system_prompt),
                    // 如果有 RAG 上下文，注入到用户消息中，让流式 LLM 也能看到检索结果
                    if let Some(ref ctx) = rag_context {
                        lake_planner::llm::types::ChatMessage::user(
                            &format!("以下是从知识库中检索到的相关内容，请参考这些内容来回答问题：\n\n{}\n\n---\n\n用户问题: {}", ctx, &user_query)
                        )
                    } else {
                        lake_planner::llm::types::ChatMessage::user(&user_query)
                    },
                ];

                // 用流式 LLM 直接回答（不带 tools，让 LLM 直接输出文本）
                // 用 stream_options（与 decide 不同的 conversation_id），避免服务端返回 decide 的缓存结果
                let inner_stream = streaming_llm.stream_chat(&messages, None, Some(&stream_options));
                let mut inner_stream = Box::into_pin(inner_stream);

                while let Some(chunk_result) = inner_stream.next().await {
                    match chunk_result {
                        Ok(chunk) => {
                            if let Some(ref text) = chunk.content {
                                yield Ok(Event::default().data(text.clone()));
                            }
                            if chunk.done {
                                break;
                            }
                        }
                        Err(e) => {
                            error!("[SSE] Stream error: {}", e);
                            yield Ok(Event::default().event("error").data(format!("{}", e)));
                            break;
                        }
                    }
                }
            }

            lake_planner::DecisionKind::ToolCalls(_) => {
                // ③-B ToolCall：先执行工具，再用流式 LLM 生成总结
                let action = match planner.execute_decision(&decision, &user_query).await {
                    Ok(a) => a,
                    Err(e) => {
                        error!("Tool execution failed: {:#}", e);
                        yield Ok(Event::default().event("error").data(format!("Tool execution failed: {:#}", e)));
                        return;
                    }
                };

                let tool_elapsed = start.elapsed().as_millis();

                // 发送 meta 事件（包含工具执行结果）
                let meta_json = serde_json::json!({
                    "query": &user_query,
                    "action": serde_json::to_value(&action).unwrap_or_default(),
                    "summary": "",
                    "elapsed_ms": tool_elapsed,
                    "tokens_used": decision.tokens_used,
                });
                yield Ok(Event::default()
                    .event("meta")
                    .data(serde_json::to_string(&meta_json).unwrap_or_else(|_| "{}".to_string()))
                );

                // 用流式 LLM 生成总结
                let summary_text = planner.build_summary_prompt(&action, &user_query);
                let messages = vec![
                    lake_planner::llm::types::ChatMessage::system(
                        "你是一个数据查询助手，请用简洁的语言总结查询结果。直接输出总结内容，不要包含多余的前缀。"
                    ),
                    lake_planner::llm::types::ChatMessage::user(&summary_text),
                ];

                let inner_stream = streaming_llm.stream_chat(&messages, None, Some(&stream_options));
                let mut inner_stream = Box::into_pin(inner_stream);

                while let Some(chunk_result) = inner_stream.next().await {
                    match chunk_result {
                        Ok(chunk) => {
                            if let Some(ref text) = chunk.content {
                                yield Ok(Event::default().data(text.clone()));
                            }
                            if chunk.done {
                                break;
                            }
                        }
                        Err(e) => {
                            error!("[SSE] Stream error: {}", e);
                            yield Ok(Event::default().event("error").data(format!("{}", e)));
                            break;
                        }
                    }
                }
            }

            lake_planner::DecisionKind::Empty => {
                yield Ok(Event::default().data("LLM 返回了空响应，请重试。".to_string()));
            }
        }

        let elapsed = start.elapsed().as_millis();
        info!("AI query stream completed in {}ms", elapsed);

        // ④ 发送 done 事件（带上完整耗时，前端可用来更新 elapsed_ms）
        let done_json = serde_json::json!({ "elapsed_ms": elapsed });
        yield Ok(Event::default().event("done").data(
            serde_json::to_string(&done_json).unwrap_or_else(|_| "{}".to_string())
        ));
    };

    Ok(Sse::new(event_stream)
        .keep_alive(axum::response::sse::KeepAlive::new().interval(std::time::Duration::from_secs(15))))
}

// ========== AI 状态 (阶段三) ==========

#[derive(Serialize)]
pub struct AiStatusResponse {
    pub available: bool,
    pub llm_provider: Option<String>,
    pub llm_model: Option<String>,
    pub vector_search_available: bool,
}

pub async fn ai_status(
    State(state): State<Arc<AppState>>,
) -> Json<ApiResponse<AiStatusResponse>> {
    if let Some(planner) = &state.ai_planner {
        ApiResponse::ok(AiStatusResponse {
            available: true,
            llm_provider: Some(planner.llm_name().to_string()),
            llm_model: Some(planner.llm_model().to_string()),
            vector_search_available: planner.has_vector_search(),
        })
    } else {
        ApiResponse::ok(AiStatusResponse {
            available: false,
            llm_provider: None,
            llm_model: None,
            vector_search_available: state.vector_search.is_some(),
        })
    }
}

// ========== 邮件导入 (阶段二, 需要 imap feature) ==========

#[cfg(feature = "imap")]
mod mail_handlers {
    use super::*;
    use crate::state::{IngestTask, IngestTaskStatus};
    use lake_ingest::ImapConfig;
    use uuid::Uuid;

    #[derive(Deserialize)]
    pub struct MailIngestRequest {
        /// IMAP 服务器地址
        pub host: String,
        /// IMAP 端口 (默认 993)
        #[serde(default = "default_imap_port")]
        pub port: u16,
        /// 用户名/邮箱
        pub username: String,
        /// 密码或应用专用密码
        pub password: String,
        /// 是否使用 TLS (默认 true)
        #[serde(default = "default_tls")]
        pub use_tls: bool,
        /// 数据源名称（可选，默认使用 username）
        pub source_name: Option<String>,
        /// 邮箱文件夹 (默认 "INBOX")
        #[serde(default = "default_mailbox")]
        pub mailbox: String,
        /// 最大拉取邮件数 (默认 50)
        #[serde(default = "default_max_emails")]
        pub max_emails: u32,
        /// IMAP 搜索条件 (默认 "ALL")
        #[serde(default = "default_search_query")]
        pub search_query: String,
    }

    fn default_imap_port() -> u16 { 993 }
    fn default_tls() -> bool { true }
    fn default_mailbox() -> String { "INBOX".to_string() }
    fn default_max_emails() -> u32 { 50 }
    fn default_search_query() -> String { "ALL".to_string() }

    #[derive(Serialize)]
    pub struct MailIngestResponse {
        pub task_id: String,
        pub source_name: String,
        pub message: String,
    }

    /// 查询导入任务状态
    #[derive(Serialize)]
    pub struct IngestTaskStatusResponse {
        pub task: IngestTask,
    }

    pub async fn ingest_email(
        State(state): State<Arc<AppState>>,
        Json(request): Json<MailIngestRequest>,
    ) -> Result<Json<ApiResponse<MailIngestResponse>>, (StatusCode, Json<ApiResponse<MailIngestResponse>>)>
    {
        // 验证必填字段
        if request.host.is_empty() || request.username.is_empty() || request.password.is_empty() {
            return Err(api_bad_request(
                "host, username, and password are required".to_string(),
            ));
        }

        let source_name = request
            .source_name
            .clone()
            .unwrap_or_else(|| request.username.clone());

        let task_id = Uuid::new_v4().to_string();
        let task_id_clone = task_id.clone();
        let source_name_clone = source_name.clone();

        // 创建任务并立即返回
        let now = chrono::Utc::now();
        let task = IngestTask {
            id: task_id.clone(),
            source_name: source_name.clone(),
            status: IngestTaskStatus::Pending,
            total_found: 0,
            parsed_count: 0,
            vectorized_count: 0,
            error: None,
            created_at: now,
            updated_at: now,
        };

        // 存储任务
        state.ingest_tasks.write().await.insert(task_id.clone(), task);

        // 立即返回任务 ID，后台异步处理
        let state_clone = state.clone();
        tokio::spawn(async move {
            let _ = process_email_ingest(state_clone, task_id_clone, request, source_name_clone).await;
        });

        Ok(ApiResponse::ok(MailIngestResponse {
            task_id: task_id,
            source_name: source_name,
            message: "Email import started, use task_id to poll status".to_string(),
        }))
    }

    /// 后台处理邮件导入
    async fn process_email_ingest(
        state: Arc<AppState>,
        task_id: String,
        request: MailIngestRequest,
        source_name: String,
    ) {
        use lake_ingest::MailIngester;

        // 更新任务状态为 Running
        if let Some(task) = state.ingest_tasks.write().await.get_mut(&task_id) {
            task.status = IngestTaskStatus::Running;
            task.updated_at = chrono::Utc::now();
        }

        // 构建 IMAP 配置
        let config = ImapConfig {
            host: request.host.clone(),
            port: request.port,
            username: request.username.clone(),
            password: request.password,
            use_tls: request.use_tls,
            mailbox: request.mailbox.clone(),
            max_emails: request.max_emails,
            search_query: request.search_query.clone(),
        };

        info!(
            "Email ingest request: host={}, user={}, mailbox={}, max={}",
            config.host, config.username, config.mailbox, config.max_emails
        );

        // 1. 拉取邮件
        let fetch_result = match MailIngester::fetch_emails(&config).await {
            Ok(r) => r,
            Err(e) => {
                error!("Email fetch failed: {:#}", e);
                // 更新任务状态为 Failed
                if let Some(task) = state.ingest_tasks.write().await.get_mut(&task_id) {
                    task.status = IngestTaskStatus::Failed;
                    task.error = Some(format!("Email fetch failed: {}", e));
                    task.updated_at = chrono::Utc::now();
                }
                return;
            }
        };

        let parsed_count = fetch_result.parsed_count;

        // 更新任务状态
        if let Some(task) = state.ingest_tasks.write().await.get_mut(&task_id) {
            task.total_found = fetch_result.total_found;
            task.parsed_count = parsed_count;
            task.updated_at = chrono::Utc::now();
        }

        if fetch_result.emails.is_empty() {
            // 更新任务状态为 Completed
            if let Some(task) = state.ingest_tasks.write().await.get_mut(&task_id) {
                task.status = IngestTaskStatus::Completed;
                task.updated_at = chrono::Utc::now();
            }
            return;
        }

        // 2. 注册元数据
        let meta = MailIngester::create_metadata(
            &source_name,
            parsed_count as u64,
        );
        if let Err(e) = state.catalog.register_source(&meta) {
            if let Some(task) = state.ingest_tasks.write().await.get_mut(&task_id) {
                task.status = IngestTaskStatus::Failed;
                task.error = Some(format!("Failed to register source: {}", e));
                task.updated_at = chrono::Utc::now();
            }
            return;
        }

        // 3. 将每封邮件向量化（带超时保护）
        let mut vectorized_count = 0usize;
        if let Some(pipeline) = &state.embedding_pipeline {
            info!("Starting email vectorization for {} emails...", fetch_result.emails.len());
            let vectorize_timeout = std::time::Duration::from_secs(60);

            // 不使用 timeout，让它后台慢慢跑
            for (idx, email) in fetch_result.emails.iter().enumerate() {
                info!("[vectorize {}/{}] Processing: {}", idx + 1, fetch_result.emails.len(), email.subject);
                let searchable_text = MailIngester::email_to_searchable_text(email);

                if searchable_text.trim().is_empty() {
                    info!("[vectorize {}/{}] Skipped (empty text)", idx + 1, fetch_result.emails.len());
                    continue;
                }

                let email_metadata = serde_json::json!({
                    "message_id": email.message_id,
                    "from": email.from,
                    "to": email.to,
                    "subject": email.subject,
                    "date": email.date,
                    "attachments": email.attachments,
                });

                match pipeline
                    .process_text(
                        &searchable_text,
                        &meta.id,
                        "email",
                        "",
                        &format!("{} - {}", source_name, email.subject),
                        &email_metadata.to_string(),
                    )
                    .await
                {
                    Ok(result) => {
                        info!("[vectorize {}/{}] OK: {} vectors written", idx + 1, fetch_result.emails.len(), result.vectors_written);
                        vectorized_count += result.vectors_written;
                    }
                    Err(e) => {
                        error!(
                            "[vectorize {}/{}] Failed to vectorize email '{}': {}",
                            idx + 1, fetch_result.emails.len(), email.subject, e
                        );
                    }
                }

                // 打印 searchable_text 的前 200 个字符，方便调试
                if idx < 3 {
                    let preview = searchable_text.chars().take(200).collect::<String>();
                    info!("[vectorize {}/{}] searchable_text preview: {}", idx + 1, fetch_result.emails.len(), preview);
                }

                // 每处理一封更新一次任务状态
                if let Some(task) = state.ingest_tasks.write().await.get_mut(&task_id) {
                    task.vectorized_count = vectorized_count;
                    task.updated_at = chrono::Utc::now();
                }
            }
            info!("Email vectorization complete: {} vectors written", vectorized_count);
        } else {
            info!("Embedding pipeline not available, emails registered without vectors");
        }

        info!(
            "Email ingest complete: {} ({} parsed, {} vectorized)",
            source_name, parsed_count, vectorized_count
        );

        // 更新任务状态为 Completed
        if let Some(task) = state.ingest_tasks.write().await.get_mut(&task_id) {
            task.status = IngestTaskStatus::Completed;
            task.vectorized_count = vectorized_count;
            task.updated_at = chrono::Utc::now();
        }
    }

    /// 获取导入任务状态
    pub async fn get_ingest_status(
        State(state): State<Arc<AppState>>,
        Path(task_id): Path<String>,
    ) -> Result<Json<ApiResponse<IngestTaskStatusResponse>>, (StatusCode, Json<ApiResponse<IngestTaskStatusResponse>>)>
    {
        let tasks = state.ingest_tasks.read().await;
        match tasks.get(&task_id) {
            Some(task) => Ok(ApiResponse::ok(IngestTaskStatusResponse { task: task.clone() })),
            None => Err(api_not_found("Task not found".to_string())),
        }
    }

    /// 获取数据源的最新导入任务状态
    pub async fn get_source_ingest_status(
        State(state): State<Arc<AppState>>,
        Path(source_name): Path<String>,
    ) -> Result<Json<ApiResponse<IngestTaskStatusResponse>>, (StatusCode, Json<ApiResponse<IngestTaskStatusResponse>>)>
    {
        let tasks = state.ingest_tasks.read().await;
        // 找到该数据源最新的任务
        let latest_task = tasks.values()
            .filter(|t| t.source_name == source_name)
            .max_by_key(|t| t.updated_at);
        
        match latest_task {
            Some(task) => Ok(ApiResponse::ok(IngestTaskStatusResponse { task: task.clone() })),
            None => Err(api_not_found("No ingest task found for this source".to_string())),
        }
    }
}

#[cfg(feature = "imap")]
pub use mail_handlers::{get_ingest_status, get_source_ingest_status, ingest_email};
