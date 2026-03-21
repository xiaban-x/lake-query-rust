const API_BASE = process.env.NEXT_PUBLIC_API_URL || "";

// ── Generic response wrapper ────────────────────────────────────────────────
export interface ApiResponse<T> {
  success: boolean;
  data?: T;
  error?: string;
}

// ── Health ────────────────────────────────────────────────────────────────────
export interface HealthResponse {
  status: string;
  version: string;
}

// ── Sources ──────────────────────────────────────────────────────────────────
export interface ColumnInfo {
  name: string;
  data_type: string;
  nullable: boolean;
}

export interface Source {
  id: string;
  table_name: string;
  source_type: string;
  file_path: string;
  row_count: number;
  file_size_bytes: number;
  columns: ColumnInfo[];
  created_at: string;
}

export interface SourceListResponse {
  sources: Source[];
  total: number;
}

export interface IngestRequest {
  file_path: string;
  table_name?: string;
}

export interface IngestResponse {
  table_name: string;
  row_count: number;
  columns: ColumnInfo[];
  message: string;
}

export interface RemoveResponse {
  message: string;
}

// ── Query ────────────────────────────────────────────────────────────────────
export interface QueryRequest {
  sql: string;
  limit?: number;
}

export interface QueryResponse {
  columns: string[];
  rows: Record<string, unknown>[];
  row_count: number;
  elapsed_ms: number;
}

// ── Tables ───────────────────────────────────────────────────────────────────
export interface TablesResponse {
  tables: string[];
}

// ── Vector / Semantic search ─────────────────────────────────────────────────
export interface SearchRequest {
  query: string;
  top_k?: number;
  source_type?: string;
  threshold?: number;
}

export interface SearchHit {
  id: string;
  score: number;
  text: string;
  source_id: string;
  source_type: string;
  file_path: string;
  title: string;
  chunk_index: number;
  metadata: string;
}

export interface SearchResult {
  hits: SearchHit[];
  total: number;
  elapsed_ms: number;
}

export interface VectorStatusResponse {
  available: boolean;
  embedding_provider: string;
  vector_count: number | null;
}

// ── Email ingest (IMAP) ──────────────────────────────────────────────────────
export interface MailIngestRequest {
  host: string;
  username: string;
  password: string;
  mailbox?: string;
  source_name: string;
  max_emails?: number;
  search_since?: string;
}

export interface MailIngestResponse {
  task_id: string;
  source_name: string;
  message: string;
}

export type IngestTaskStatus = "pending" | "running" | "completed" | "failed";

export interface IngestTask {
  id: string;
  source_name: string;
  status: IngestTaskStatus;
  total_found: number;
  parsed_count: number;
  vectorized_count: number;
  error: string | null;
  created_at: string;
  updated_at: string;
}

export interface IngestTaskStatusResponse {
  task: IngestTask;
}

// ── Text ingest ──────────────────────────────────────────────────────────────
export interface TextIngestRequest {
  text: string;
  source_name: string;
  source_type?: string;
  metadata?: string;
}

export interface TextIngestResponse {
  source_name: string;
  source_type: string;
  text_length: number;
  chunks: number;
  vectors_written: number;
  message: string;
}

// ── Source Reference (RAG) ────────────────────────────────────────────────────
export interface SourceReference {
  /** 数据源类型: email, document, image, csv, json 等 */
  source_type: string;
  /** 标题 / 文件名 / 邮件主题 */
  title: string;
  /** 引用的文本片段 */
  text: string;
  /** 相似度分数 (0.0 ~ 1.0) */
  score: number;
  /** 数据源 ID */
  source_id: string;
  /** chunk 索引 */
  chunk_index: number;
  /** 额外元数据 (JSON string) */
  metadata: string;
}

// ── AI query ─────────────────────────────────────────────────────────────────
export interface AiQueryRequest {
  query: string;
}

export interface AiQueryResponse {
  query: string;
  action: unknown;
  summary: string;
  elapsed_ms: number;
  tokens_used: number | null;
  sources?: SourceReference[];
}

export interface AiStatusResponse {
  available: boolean;
  llm_provider: string;
  llm_model: string;
  vector_search_available: boolean;
}

// ── API functions ────────────────────────────────────────────────────────────

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`${API_BASE}${path}`, {
    ...init,
    headers: { "Content-Type": "application/json", ...init?.headers },
  });

  // 先读取原始文本，防止非 JSON 响应导致 SyntaxError
  const text = await res.text();
  if (!res.ok && !text.trim().startsWith("{")) {
    throw new Error(text || `Request failed with status ${res.status}`);
  }

  let json: Record<string, unknown>;
  try {
    json = JSON.parse(text);
  } catch {
    throw new Error(`Server returned non-JSON response: ${text.slice(0, 120)}`);
  }

  // /health returns raw object, others return ApiResponse wrapper
  if (json.success === undefined) return json as T;
  if (!json.success) throw new Error((json.error as string) || "Unknown API error");
  return json.data as T;
}

// Health
export const getHealth = () => request<HealthResponse>("/health");

// Sources
export const listSources = () => request<SourceListResponse>("/api/sources");
export const ingestCsv = (body: IngestRequest) =>
  request<IngestResponse>("/api/sources/csv", {
    method: "POST",
    body: JSON.stringify(body),
  });
export const ingestJson = (body: IngestRequest) =>
  request<IngestResponse>("/api/sources/json", {
    method: "POST",
    body: JSON.stringify(body),
  });
export const removeSource = (tableName: string) =>
  request<RemoveResponse>(`/api/sources/${encodeURIComponent(tableName)}`, {
    method: "DELETE",
  });

// Query
export const executeQuery = (body: QueryRequest) =>
  request<QueryResponse>("/api/query", {
    method: "POST",
    body: JSON.stringify(body),
  });

// Tables
export const listTables = () => request<TablesResponse>("/api/tables");

// Vector
export const semanticSearch = (body: SearchRequest) =>
  request<SearchResult>("/api/search", {
    method: "POST",
    body: JSON.stringify(body),
  });
export const getVectorStatus = () =>
  request<VectorStatusResponse>("/api/vector/status");

// Text ingest
export const ingestText = (body: TextIngestRequest) =>
  request<TextIngestResponse>("/api/sources/text", {
    method: "POST",
    body: JSON.stringify(body),
  });

// Email ingest (IMAP)
export const ingestEmail = (body: MailIngestRequest) =>
  request<MailIngestResponse>("/api/sources/email", {
    method: "POST",
    body: JSON.stringify(body),
  });

// Email ingest status polling
export const getIngestStatus = (taskId: string) =>
  request<IngestTaskStatusResponse>(`/api/sources/ingest-status/${taskId}`);

export const getSourceIngestStatus = (sourceName: string) =>
  request<IngestTaskStatusResponse>(`/api/sources/${encodeURIComponent(sourceName)}/ingest-status`);

// AI
export const aiQuery = (body: AiQueryRequest) =>
  request<AiQueryResponse>("/api/ai/query", {
    method: "POST",
    body: JSON.stringify(body),
  });
export const getAiStatus = () =>
  request<AiStatusResponse>("/api/ai/status");

// SSE 流式 AI 查询现在在 page.tsx 中通过 @microsoft/fetch-event-source 实现
// 绕过 Next.js rewrite 代理直连 Rust 后端
