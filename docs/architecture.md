# Lake Query Rust — 技术架构与分阶段实施方案

> **项目定位**：基于 Rust 构建的数据湖仓查询引擎，集成 AI 智能查询层，支持结构化数据（CSV/JSON/Parquet）与非结构化数据（邮件、文档、图片）的统一检索与分析。
>
> **核心原则**：AI 能力采用"Provider 抽象 + 双轨策略"——LLM 默认使用外部 API（Kimi/OpenAI 兼容），Embedding 默认本地推理（ONNX），OCR 完全离线（Tesseract）。通过统一的 Provider trait，所有 AI 组件均可在本地/云端之间自由切换。

---

## 一、整体架构

```
┌─────────────────────────────────────────────────────┐
│                   用户查询层                          │
│  ┌────────────┐  ┌────────────┐  ┌───────────────┐  │
│  │ SQL 查询    │  │ 自然语言查询 │  │ REST API      │  │
│  └────────────┘  └────────────┘  └───────────────┘  │
└──────────────────────▲──────────────────────────────┘
                       │
┌──────────────────────┴──────────────────────────────┐
│              智能查询规划层 (AI Planner)               │
│  ┌─────────────────────────────────────────────┐    │
│  │ 查询意图识别 → AI Function 决策 → 执行计划生成  │    │
│  │ (SQL / 向量检索 / 混合查询 路由)               │    │
│  └─────────────────────────────────────────────┘    │
└──────────────────────▲──────────────────────────────┘
                       │
┌──────────────────────┴──────────────────────────────┐
│               Rust 湖仓查询引擎                       │
│  ┌──────────────┐ ┌──────────────┐ ┌─────────────┐  │
│  │ SQL 解析执行   │ │ 索引扫描      │ │ 向量检索接口  │  │
│  │ (DataFusion)  │ │ 中间表管理    │ │ (Qdrant)    │  │
│  └──────────────┘ └──────────────┘ └─────────────┘  │
└──────────────────────▲──────────────────────────────┘
                       │
┌──────────────────────┴──────────────────────────────┐
│                存储与元数据层                          │
│  ┌─────────────────┐  ┌────────────────────────┐    │
│  │ 数据湖           │  │ 元数据管理              │    │
│  │ • 本地文件系统    │  │ • SQLite (表/列 Schema)  │    │
│  │ • 对象存储 (S3)  │  │ • 索引信息              │    │
│  │ • 原始邮件/文档  │  │ • Embedding 映射        │    │
│  └─────────────────┘  └────────────────────────┘    │
└──────────────────────▲──────────────────────────────┘
                       │
┌──────────────────────┴──────────────────────────────┐
│                数据接入层 / ETL                        │
│  ┌──────────┐ ┌──────────┐ ┌──────────┐ ┌────────┐ │
│  │ CSV/JSON  │ │ 邮件采集  │ │ 文档解析  │ │ 图片    │ │
│  │ Parquet   │ │ (IMAP)   │ │ PDF/Word │ │ OCR    │ │
│  └──────────┘ └──────────┘ └──────────┘ └────────┘ │
│  ┌──────────────────────────────────────────────┐   │
│  │    Embedding 生成管道 (本地ONNX / 外部API)     │   │
│  └──────────────────────────────────────────────┘   │
└─────────────────────────────────────────────────────┘
```

---

## 二、Cargo Workspace 结构

```
lake-query-rust/
├── Cargo.toml                      # Workspace 根配置
├── crates/
│   ├── lake-core/                  # 核心类型 & 错误定义
│   ├── lake-storage/               # 存储层 (文件系统 + SQLite 元数据)
│   ├── lake-engine/                # 查询引擎 (DataFusion)
│   ├── lake-ingest/                # 数据接入 (CSV/JSON → 阶段二扩展邮件/文档/图片)
│   ├── lake-api/                   # REST API (Axum HTTP)
│   ├── lake-vector/   [阶段二]      # 向量检索层 (Qdrant + Embedding)
│   └── lake-planner/  [阶段三]      # AI 智能查询规划层 (Provider 抽象)
├── examples/
│   └── sample_data/                # 示例数据
├── models/            [阶段二]      # 本地模型文件 (Embedding ONNX)
└── docs/
    └── architecture.md             # 本文档
```

---

## 三、分阶段技术栈详解

---

### 阶段一：核心骨架 — 结构化数据查询 ✅ (已完成)

**目标**：搭建可运行的最小系统，通过 REST API 用 SQL 查询导入的结构化数据。

#### 技术栈

| 层级 | 技术 | Crate/版本 | 用途 |
|------|------|-----------|------|
| **异步运行时** | Tokio | `tokio 1.41` | 全局异步运行时 |
| **查询引擎** | Apache DataFusion | `datafusion 44` | SQL 解析、逻辑/物理计划生成、执行 |
| **HTTP 框架** | Axum | `axum 0.8` | REST API 服务 |
| **HTTP 中间件** | Tower-HTTP | `tower-http 0.6` | CORS、请求追踪 |
| **元数据存储** | SQLite | `rusqlite 0.32 (bundled)` | 数据源元数据管理 |
| **序列化** | Serde | `serde 1.0` + `serde_json 1.0` | JSON 序列化/反序列化 |
| **数据解析** | csv | `csv 1.3` | CSV 文件解析与 Schema 推断 |
| **错误处理** | thiserror + anyhow | `thiserror 2.0` / `anyhow 1.0` | 类型化错误 + 通用错误处理 |
| **日志** | tracing | `tracing 0.1` + `tracing-subscriber 0.3` | 结构化日志 |
| **唯一标识** | UUID | `uuid 1.11` | 数据源 ID 生成 |
| **时间处理** | Chrono | `chrono 0.4` | 时间戳管理 |

#### 已实现功能
- CSV/JSON 文件导入，自动 Schema 推断（类型推断：Int64/Float64/Utf8/Boolean）
- SQLite 元数据管理（数据源注册、查询、删除）
- DataFusion SQL 查询（SELECT / WHERE / GROUP BY / ORDER BY / JOIN）
- REST API（查询、数据源 CRUD、表列表）
- 服务重启后自动从元数据恢复已注册数据源

---

### 阶段二：非结构化数据支持

**目标**：接入邮件、文档、图片等非结构化数据源，完成 OCR、文本提取、Embedding 生成，支持向量检索。

#### 技术栈

| 层级 | 技术 | Crate / 工具 | 用途 | 是否本地 |
|------|------|-------------|------|---------|
| **邮件采集** | IMAP 协议 | `async-imap` + `mailparse` | 异步 IMAP 客户端，解析邮件 MIME | ✅ |
| **PDF 解析** | pdf-extract | `pdf-extract` (基于 `lopdf`) | PDF 文本提取 | ✅ |
| **Word 解析** | docx-rs | `docx-rs` | .docx 文件内容提取 | ✅ |
| **纯文本** | 标准库 | Rust `std::fs` | .txt / .md / .html 文本读取 | ✅ |
| **图片 OCR** | Tesseract | `leptess 0.14` (Tesseract C 绑定) | 图片文字识别 | ✅ 完全本地 |
| **图片预处理** | image | `image 0.25` | 灰度化、缩放、降噪等预处理 | ✅ |
| **Embedding 生成** | ONNX Runtime | `ort 2.0` (ONNX Runtime Rust 绑定) | 本地运行 Sentence-Transformer 模型 | ✅ 完全本地 |
| **Embedding 模型** | BGE-M3 | ONNX 格式模型文件 | 1024 维文本向量，中英双语效果极佳 | ✅ 离线推理 |
| **Embedding 备选** | 硅基流动 API | `reqwest` (OpenAI 兼容接口) | 云端 Embedding (BGE-M3 / BGE-Large-Zh) | ☁️ 可选 |
| **Tokenizer** | tokenizers | `tokenizers 0.21` (HuggingFace) | BPE/WordPiece 分词 | ✅ |
| **向量存储** | Qdrant | `qdrant-client 1.x` | 向量存储与 ANN 检索 | ✅ 可本地部署 |
| **异步任务** | Tokio | `tokio` 任务调度 | ETL 管道异步执行 | ✅ |

#### OCR 方案选型说明

| 方案 | 优点 | 缺点 | 选择 |
|------|------|------|------|
| **Tesseract (leptess)** | 成熟稳定、120+ 语言、完全离线、社区大 | 需安装系统依赖、复杂版式精度一般 | ✅ **主选** |
| PaddleOCR | 中文识别精度极高 | Python 生态、Rust 绑定不成熟 | 备选 |
| EasyOCR | 多语言、易用 | Python 依赖 | ❌ |
| 云端 OCR (腾讯/阿里) | 精度最高 | 需要网络、有成本 | ❌ 不符合离线要求 |

> **推荐方案**：以 **Tesseract** (`leptess`) 作为主力 OCR 引擎。对于中文场景，安装 `chi_sim` 语言包即可。如果后续对中文 OCR 精度有更高要求，可以通过 FFI 集成 PaddleOCR 的 C++ 推理库。

#### Embedding 方案选型说明

| 方案 | 优点 | 缺点 | 选择 |
|------|------|------|------|
| **ort (ONNX Runtime) + BGE-M3** | 高性能、离线、中英文效果极佳、1024维 | 模型文件约 2.2GB、首次加载稍慢 | ✅ **主选** |
| 硅基流动 API (BGE-M3) | 无需本地模型、免费额度充裕 | 依赖网络、有 QPS 限制 | 🔄 备选 |
| candle (HuggingFace) | 纯 Rust、轻量 | 生态较新、模型支持不如 ONNX 广 | 备选 |
| all-MiniLM-L6-v2 | 极轻量（~80MB）、推理极快 | 中文效果一般 | 轻量备选 |

> **推荐方案**：默认使用 **BGE-M3** (ONNX 格式) 本地推理，1024 维输出，中英双语效果在 MTEB 榜单上名列前茅，完全离线无需 API Key。如果机器资源受限或不想下载 2GB 模型，可切换为硅基流动 API（OpenAI 兼容接口，免费额度充裕）。
>
> **架构关键**：通过 `EmbeddingProvider` trait 抽象，本地 ONNX 和远程 API 实现同一接口，运行时通过配置切换，无需改代码。

#### 向量检索方案选型说明

| 方案 | 优点 | 缺点 | 选择 |
|------|------|------|------|
| **Qdrant** | Rust 原生、高性能、可本地/Docker 部署、支持过滤 | 需要独立服务进程 | ✅ **主选** |
| usearch | 嵌入式、无需独立进程 | 功能较简、无过滤能力 | 轻量场景备选 |
| Milvus | 功能全面 | Java/Go 混合、重量级 | ❌ |

> **推荐方案**：**Qdrant** 本地 Docker 部署（`docker run -p 6333:6333 qdrant/qdrant`），Rust 通过 `qdrant-client` crate 进行 gRPC 通信。对于数据量 < 100 万的轻量场景，也可考虑 `usearch` 做纯嵌入式方案。

#### 数据接入管道流程

```
原始数据 → 文件类型识别 → 分发到对应处理器
                │
    ┌───────────┼───────────┬──────────────┐
    ▼           ▼           ▼              ▼
  邮件        PDF/Word     图片           CSV/JSON
  (IMAP)     (文本提取)   (OCR)         (直接解析)
    │           │           │              │
    ▼           ▼           ▼              ▼
  解析正文    提取文本     Tesseract      Schema 推断
  提取附件                  识别文字
    │           │           │              │
    └───────────┴───────────┴──────────────┘
                │
                ▼
       ┌─────────────────┐
       │ 文本统一预处理    │
       │ (清洗/分段/标准化) │
       └────────┬────────┘
                │
         ┌──────┴──────┐
         ▼             ▼
    结构化元数据    Embedding 向量
    (写入 SQLite)  (写入 Qdrant)
         │             │
         └──────┬──────┘
                ▼
        可被查询引擎检索
```

---

### 阶段三：AI 智能查询层 ✅ (已完成)

**目标**：支持自然语言查询，AI 自动判断查询意图并调度 SQL 查询 / 向量检索 / 混合查询。

#### 技术栈

| 层级 | 技术 | Crate / 工具 | 用途 | 部署方式 |
|------|------|-------------|------|---------|
| **LLM 推理（主选）** | Kimi API (Moonshot) | `reqwest` (OpenAI 兼容接口) | NL2SQL、意图识别、Function Calling | ☁️ 云端 API |
| **LLM 推理（备选）** | Ollama (本地) | `reqwest` (OpenAI 兼容接口) | 同上，完全离线 | ✅ 本地部署 |
| **LLM 模型（云端）** | kimi-k2-turbo | Moonshot API | 1T 参数 MoE，中英文极强，Function Calling 原生支持 | ☁️ |
| **LLM 模型（本地）** | Qwen2.5-7B-GGUF | Ollama 管理 | 7B 量化模型，NL2SQL 效果可用 | ✅ |
| **Prompt 管理** | 模板引擎 | `minijinja 2.x` | 管理 System/User Prompt 模板 | ✅ |
| **Schema 感知** | 自研 | 从 MetadataCatalog 动态生成 | 将表/列信息注入 Prompt | ✅ |
| **意图识别** | LLM + 规则 | 混合方案 | 判断 SQL / 向量 / 混合路由 | ✅ |
| **中间表管理** | TTL/LRU 策略 | 自研 | AI 生成的临时表生命周期管理 | ✅ |

#### LLM 方案选型说明 — 为什么采用"双轨制"？

在你这个项目中，LLM 主要承担三个任务：

1. **NL2SQL** — 将自然语言转为 SQL（对模型推理能力要求高）
2. **意图识别** — 判断查询走 SQL/向量/混合路由（相对简单）
3. **Function Calling** — 调度 AI Function 执行复杂编排（需要严格的格式遵循）

| 维度 | 本地 7B 模型 | 云端 API (Kimi K2) |
|------|-------------|-------------------|
| **NL2SQL 精度** | ⭐⭐⭐ 简单 SQL 可用，复杂 JOIN/子查询容易出错 | ⭐⭐⭐⭐⭐ 与 GPT-4 级别相当 |
| **Function Calling** | ⭐⭐⭐ 需要精心调试 Prompt，格式容易跑偏 | ⭐⭐⭐⭐⭐ 原生支持，稳定可靠 |
| **响应速度** | ⭐⭐⭐ CPU ~2-5s/轮，GPU ~0.5s | ⭐⭐⭐⭐ ~1-2s（网络 RTT） |
| **成本** | ⭐⭐⭐⭐⭐ 免费，但占用内存 ~5GB | ⭐⭐⭐⭐ 便宜（¥8/百万 token） |
| **离线运行** | ✅ 完全离线 | ❌ 需要网络 |
| **部署复杂度** | ⭐⭐⭐ 需要安装 Ollama + 下载模型 | ⭐⭐⭐⭐⭐ 只需 API Key |

> **结论**：**NL2SQL 和 Function Calling 对准确性要求很高**，本地 7B 模型在复杂场景下容易出错（生成无效 SQL、Function Call 格式不规范），调试成本大。云端 API 效果显著更好，且 Kimi K2-turbo 价格很低。
>
> **推荐策略**：
> - **默认使用 Kimi API**（kimi-k2-turbo），效果最好，开发效率最高
> - **通过 `LlmProvider` trait 抽象**，Kimi API 和 Ollama 实现同一接口
> - **Ollama 作为备选**，用于离线场景或开发调试（本地跑 Qwen2.5-7B）
> - **运行时通过配置文件切换**，无需改代码
> - 如果未来模型进步到本地 7B 也能稳定搞定 NL2SQL，随时可以切回本地

#### Kimi API 核心能力

```
API 基础地址: https://api.moonshot.cn/v1
兼容协议: OpenAI Chat Completions API

可用模型:
├── kimi-k2-turbo-preview    # 主力模型，1T MoE，速度快，性价比高
├── kimi-k2.5                # 最新旗舰，多模态，Agent 能力最强
├── moonshot-v1-8k           # 8K 上下文
├── moonshot-v1-32k          # 32K 上下文
├── moonshot-v1-128k         # 128K 上下文（长文档查询场景）
└── moonshot-v1-vision-*     # 图片理解（可替代部分 OCR 场景）

支持能力:
├── Chat Completions         ✅ (OpenAI 兼容)
├── Function Calling / Tools ✅ (原生支持)
├── Streaming                ✅
├── Vision (图片理解)         ✅
├── Embedding                ❌ (需要其他方案，本项目用本地 ONNX)
└── File 内容提取             ✅
```

#### Ollama 本地备选配置

```bash
# 安装 Ollama
curl -fsSL https://ollama.com/install.sh | sh

# 下载推荐模型
ollama pull qwen2.5:7b          # NL2SQL / Function Calling
ollama pull nomic-embed-text    # 本地 Embedding (备选)

# API 兼容 OpenAI 格式
# 基础地址: http://localhost:11434/v1
```

#### AI 查询流程

```
用户输入 (自然语言 / SQL)
        │
        ▼
┌───────────────────┐
│   意图识别路由器    │
│  • 纯 SQL? → 直接执行
│  • 自然语言? → LLM 处理
│  • 语义搜索? → 向量检索
│  • 混合查询? → 编排执行
└───────┬───────────┘
        │
        ▼ (自然语言路径)
┌───────────────────┐
│  LLM 查询规划器    │
│  Input:            │
│  • 用户问题        │
│  • 可用表 Schema   │
│  • 可用 Function   │
│  Output:           │
│  • SQL 语句        │
│  • 或 Function Call│
│  • 或 混合执行计划  │
└───────┬───────────┘
        │
   ┌────┴────┐
   ▼         ▼
SQL 执行   向量检索
   │         │
   └────┬────┘
        ▼
   结果合并 & 排序
        │
        ▼
   返回用户
```

#### AI Function 示例

```json
{
  "functions": [
    {
      "name": "sql_query",
      "description": "执行 SQL 查询结构化数据",
      "parameters": { "sql": "string" }
    },
    {
      "name": "semantic_search",
      "description": "语义搜索非结构化内容（邮件、文档）",
      "parameters": { "query": "string", "top_k": "int", "source_type": "string" }
    },
    {
      "name": "hybrid_search",
      "description": "混合搜索：先语义检索缩小范围，再 SQL 过滤",
      "parameters": { "semantic_query": "string", "sql_filter": "string" }
    }
  ]
}
```
          # 向量数据库 (端口 6333/6334)
├── web-ui              # Next.js 16 前端界面 (端口 8080)
├── (可选) ollama       # 本地 LLM (端口 11434)
└── (可选) minio        # 本地 S3 兼容对象存储 (端口 9000)
```
---

### 阶段四：生产化

**目标**：对接云存储、支持增量同步、提供 Web 界面、加入权限控制和可观测性。

#### 技术栈

| 层级 | 技术 | Crate / 工具 | 用途 |
|------|------|-------------|------|
| **对象存储** | S3 兼容协议 | `aws-sdk-s3` 或 `opendal` | 对接 COS/OSS/MinIO/S3 |
| **增量同步** | IMAP IDLE + 文件系统 Watch | `async-imap` (IDLE) + `notify 7.x` | 邮件实时同步 + 文件变更监听 |
| **Web 前端** | Next.js 16 | 独立前端项目 (`web-ui/`) | SQL 编辑器、数据源管理、查询结果可视化、SSR |
| **前端 SQL 编辑器** | Monaco Editor | `@monaco-editor/react` | 代码高亮、自动补全 |
| **权限控制** | JWT 认证 | `jsonwebtoken 9.x` + `argon2 0.5` | 用户认证与授权 |
| **多租户隔离** | 自研 | 基于 DataFusion Catalog 的 namespace 隔离 | 数据源按租户隔离 |
| **可观测性** | OpenTelemetry | `opentelemetry 0.27` + Prometheus 导出 | 指标采集、链路追踪 |
| **任务调度** | 后台工作器 | `tokio-cron-scheduler` | 定时 ETL、过期数据清理 |
| **配置管理** | TOML 配置文件 | `config 0.14` + `toml` | 多环境配置 |
| **容器化** | Docker | `Dockerfile` + `docker-compose.yml` | 一键部署 (引擎 + Qdrant + 前端) |

#### 部署架构

```
docker-compose.yml
├── lake-server         # Rust 查询引擎 + API (端口 3000)
├── qdrant    

---

## 四、全局依赖总览

### Rust Crates 依赖关系图

```
lake-core (核心类型)
    ▲
    ├── lake-storage (存储层)
    │       ▲
    │       ├── lake-engine (查询引擎)
    │       ├── lake-ingest (数据接入)
    │       └── lake-vector [阶段二] (向量检索)
    │               ▲
    │               └── lake-planner [阶段三] (AI 规划)
    │                       ▲
    │                       └── lake-api (HTTP 接口 → 聚合所有 crate)
    └──────────────────────────┘
```

### 系统级依赖 (需预安装)

| 依赖 | 安装方式 | 阶段 | 用途 |
|------|---------|------|------|
| Rust toolchain ≥ 1.75 | `rustup` | 阶段一 | 编译 |
| SQLite (bundled) | 自动编译 | 阶段一 | 元数据 (无需手动安装) |
| Tesseract ≥ 5.0 | `brew install tesseract` | 阶段二 | OCR 引擎 |
| Tesseract 语言包 | `brew install tesseract-lang` | 阶段二 | 中文等语言支持 |
| Leptonica | 随 Tesseract 安装 | 阶段二 | 图像预处理 (Tesseract 依赖) |
| ONNX Runtime ≥ 1.17 | `ort` crate 自动下载 | 阶段二 | Embedding 本地推理 |
| Qdrant | Docker 部署 | 阶段二 | 向量数据库 |
| Kimi API Key | 注册 platform.moonshot.cn | 阶段三 | LLM 云端推理 |
| Ollama (可选) | `curl -fsSL https://ollama.com/install.sh \| sh` | 阶段三 | LLM 本地推理备选 |
| Docker + Docker Compose | 系统安装 | 阶段四 | 容器化部署 |
| Node.js ≥ 18 (可选) | 系统安装 | 阶段四 | 前端构建 |

---

## 五、各阶段里程碑与交付物

| 阶段 | 核心交付物 | 预估周期 |
|------|-----------|---------|
| **阶段一** ✅ | SQL 查询 CSV/JSON，REST API，元数据管理 | 1-2 周 |
| **阶段二** | 邮件/文档/图片接入，OCR，Embedding，向量检索 | 3-4 周 |
| **阶段三** | 自然语言查询，AI Function 调度，混合检索 | 2-3 周 |
| **阶段四** | 对象存储，Web UI，权限，Docker 部署 | 3-4 周 |

---

## 六、关键设计决策

### 6.1 为什么选 DataFusion 而不是自研 SQL 引擎？

- DataFusion 是 Apache Arrow 生态的一部分，原生 Rust，列式处理性能极高
- 完整的 SQL 支持（包括窗口函数、CTE、子查询）
- 可扩展的 Catalog、TableProvider 接口，方便对接自定义数据源
- 活跃的社区和持续演进（已被 InfluxDB IOx、Comet 等项目采用）

### 6.2 为什么 Embedding 选本地 ONNX 而不是云端 API？

- Embedding 调用极其频繁（每条数据入库都需要），本地推理零成本、零延迟
- BGE-M3 模型在 MTEB 中英文榜单上效果名列前茅，本地推理已经足够好
- ONNX Runtime 在 CPU 上推理性能极高（单条 < 10ms），不需要 GPU
- Kimi API 目前不提供 Embedding 接口，用其他 API 又引入额外依赖
- 通过 `EmbeddingProvider` trait 抽象，未来可随时切换到云端 API（如硅基流动）

### 6.3 为什么向量检索选 Qdrant 而不是嵌入式方案？

- Qdrant 本身就是 Rust 实现的，性能极高
- 支持元数据过滤（filter）+ 向量搜索的组合查询，对湖仓场景至关重要
- 支持集合管理、Payload 存储、快照备份等生产级功能
- 本地 Docker 一键部署，无需云端依赖
- 对于超轻量场景（< 10 万条），可在代码中使用 `usearch` 做纯嵌入式替代

### 6.4 为什么 OCR 选 Tesseract？

- 完全开源免费，120+ 语言支持
- 通过 `leptess` crate 在 Rust 中有成熟的 C 绑定
- 完全离线运行，无需网络
- Tesseract 5.x 基于 LSTM 的识别引擎精度大幅提升
- macOS/Linux 均可通过包管理器一键安装
- 对于更高精度的中文 OCR 需求，未来可通过 FFI 集成 PaddleOCR C++ 推理库

### 6.5 为什么 LLM 采用"Kimi API 主选 + Ollama 备选"双轨制？

- **NL2SQL 对准确性要求极高**：一个错误的 SQL 可能返回完全错误的数据，用户无法自行排查。本地 7B 模型在复杂 SQL（多表 JOIN、子查询、窗口函数）上的准确率明显低于千亿参数级模型。
- **Function Calling 格式稳定性**：云端 API 的 Function Calling 是原生实现，格式严格可靠；本地 7B 模型需要精心调试 Prompt，偶尔会输出不合规格式。
- **Kimi K2-turbo 性价比极高**：¥8/百万输入 token，¥32/百万输出 token。以每次查询 ~1000 token 计算，百万次查询才花几十块钱。
- **Ollama 作为保底**：安装简单（一行命令），API 与 OpenAI 完全兼容，通过配置切换无需改代码。适合离线开发、测试、或未来本地模型效果追上来后切换。
- **架构关键**：通过 `LlmProvider` trait，Kimi API client 和 Ollama client 实现同一接口，运行时通过 TOML 配置文件一键切换。

```rust
// Provider trait 设计示意
#[async_trait]
pub trait LlmProvider: Send + Sync {
    async fn chat(&self, messages: Vec<Message>, tools: Option<Vec<Tool>>) -> Result<Response>;
    async fn chat_stream(&self, messages: Vec<Message>) -> Result<impl Stream<Item = Chunk>>;
}

// 配置切换
// config.toml
// [llm]
// provider = "kimi"           # 或 "ollama"
// kimi_api_key = "sk-xxx"
// kimi_model = "kimi-k2-turbo-preview"
// ollama_base_url = "http://localhost:11434/v1"
// ollama_model = "qwen2.5:7b"
```

---

## 七、AI Provider 抽象架构

本项目所有 AI 能力均通过 Provider trait 抽象，实现"本地 ↔ 云端"自由切换：

```
┌─────────────────────────────────────────────┐
│            AI Provider 抽象层                 │
│                                             │
│  ┌─────────────────┐  ┌──────────────────┐  │
│  │  LlmProvider     │  │ EmbeddingProvider │  │
│  │  (trait)         │  │ (trait)           │  │
│  └───────┬─────────┘  └────────┬─────────┘  │
│     ┌────┴────┐          ┌─────┴─────┐      │
│     ▼         ▼          ▼           ▼      │
│  ┌──────┐ ┌──────┐  ┌───────┐ ┌─────────┐  │
│  │ Kimi │ │Ollama│  │ ONNX  │ │API(备选)│  │
│  │ API  │ │本地  │  │ 本地  │ │硅基流动 │  │
│  └──────┘ └──────┘  └───────┘ └─────────┘  │
│   ☁️ 主选  ✅ 备选    ✅ 主选   ☁️ 备选     │
└─────────────────────────────────────────────┘
```

### 配置文件示例 (config.toml)

```toml
[server]
host = "0.0.0.0"
port = 3000

[storage]
data_dir = "./data"
metadata_db = "./data/metadata.db"

[llm]
provider = "kimi"                           # "kimi" | "ollama" | "openai"
# Kimi 配置
kimi_api_key = "sk-your-moonshot-api-key"
kimi_model = "kimi-k2-turbo-preview"
kimi_base_url = "https://api.moonshot.cn/v1"
# Ollama 配置 (provider = "ollama" 时生效)
ollama_base_url = "http://localhost:11434/v1"
ollama_model = "qwen2.5:7b"

[embedding]
provider = "onnx"                           # "onnx" | "api"
# ONNX 本地配置
onnx_model_path = "./models/bge-m3.onnx"
onnx_tokenizer_path = "./models/bge-m3-tokenizer"
# API 配置 (provider = "api" 时生效)
api_base_url = "https://api.siliconflow.cn/v1"
api_key = "sk-your-siliconflow-key"
api_model = "BAAI/bge-m3"

[vector]
qdrant_url = "http://localhost:6333"
collection_name = "lake_embeddings"

[ocr]
engine = "tesseract"                        # 始终本地
tesseract_lang = "eng+chi_sim"
```

### 各组件本地/云端对照总览

| 组件 | 主选方案 | 备选方案 | 切换方式 |
|------|---------|---------|---------|
| **LLM** | ☁️ Kimi API (kimi-k2-turbo) | ✅ Ollama (Qwen2.5-7B) | `config.toml` → `llm.provider` |
| **Embedding** | ✅ 本地 ONNX (BGE-M3) | ☁️ 硅基流动 API (BGE-M3) | `config.toml` → `embedding.provider` |
| **OCR** | ✅ Tesseract (完全本地) | — | 始终本地 |
| **向量检索** | ✅ Qdrant (本地 Docker) | — | 始终本地 |
| **SQL 引擎** | ✅ DataFusion (嵌入式) | — | 始终本地 |
