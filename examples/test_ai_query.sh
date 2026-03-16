#!/bin/bash
# ============================================================
# Lake Query 阶段三 E2E 测试 — AI 自然语言查询
# ============================================================
#
# 前置条件:
#   1. Qdrant 运行中: docker run -d -p 6333:6333 -p 6334:6334 qdrant/qdrant
#   2. Embedding 服务可用（本地或远程）
#   3. LLM API 可用（Kimi / Ollama / OpenAI 兼容）
#
# 启动方式示例 (Kimi API + 本地 Embedding):
#   EMBEDDING_API_URL='http://localhost:8001/v1' \
#   EMBEDDING_MODEL='Qwen/Qwen3-Embedding-4B' \
#   EMBEDDING_DIM=2560 \
#   LLM_API_URL='https://api.moonshot.cn/v1' \
#   LLM_API_KEY='sk-your-kimi-key' \
#   LLM_MODEL='kimi-k2-turbo-preview' \
#   cargo run --bin lake-server
#
# 启动方式示例 (Ollama 本地):
#   EMBEDDING_API_URL='http://localhost:8001/v1' \
#   EMBEDDING_MODEL='Qwen/Qwen3-Embedding-4B' \
#   EMBEDDING_DIM=2560 \
#   LLM_API_URL='http://localhost:11434/v1' \
#   LLM_MODEL='qwen2.5:7b' \
#   cargo run --bin lake-server
#
# ============================================================

set -e

BASE_URL="${LAKE_URL:-http://localhost:3000}"
BOLD='\033[1m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
RED='\033[0;31m'
BLUE='\033[0;34m'
NC='\033[0m'

# 格式化 JSON 输出（支持中文）
format_json() {
    python3 -c "import sys, json; print(json.dumps(json.load(sys.stdin), indent=4, ensure_ascii=False))" 2>/dev/null || cat
}

echo ""
echo "======================================"
echo "  Lake Query 阶段三 E2E 测试"
echo "  AI 自然语言查询"
echo "======================================"
echo ""

# ========== Step 0: 健康检查 ==========
echo -e "${BOLD}[Step 0] 检查服务状态...${NC}"
HEALTH=$(curl -s "${BASE_URL}/health")
echo -e "${GREEN}✅ 服务已运行: ${HEALTH}${NC}"

# ========== Step 1: 检查 AI 状态 ==========
echo ""
echo -e "${BOLD}[Step 1] 检查 AI 查询引擎状态...${NC}"
AI_STATUS=$(curl -s "${BASE_URL}/api/ai/status" | format_json)
echo "${AI_STATUS}"

# 检查 AI 是否可用
AI_AVAILABLE=$(echo "${AI_STATUS}" | python3 -c "import sys, json; d=json.load(sys.stdin); print(d.get('data',{}).get('available', False))" 2>/dev/null)
if [ "${AI_AVAILABLE}" != "True" ]; then
    echo -e "${RED}❌ AI 查询不可用！请设置 LLM_API_URL 和 LLM_API_KEY 环境变量后重启服务。${NC}"
    echo ""
    echo "示例 (Kimi API):"
    echo "  LLM_API_URL='https://api.moonshot.cn/v1' LLM_API_KEY='sk-xxx' LLM_MODEL='kimi-k2-turbo-preview'"
    echo ""
    echo "示例 (Ollama 本地):"
    echo "  LLM_API_URL='http://localhost:11434/v1' LLM_MODEL='qwen2.5:7b'"
    exit 1
fi
echo -e "${GREEN}✅ AI 查询引擎可用${NC}"

# ========== Step 2: 准备测试数据 — 导入 CSV ==========
echo ""
echo -e "${BOLD}[Step 2] 准备测试数据...${NC}"

# 创建示例 CSV 文件
SAMPLE_CSV="/tmp/lake_test_employees.csv"
cat > "${SAMPLE_CSV}" << 'EOF'
id,name,department,salary,hire_date
1,张三,工程部,25000,2024-01-15
2,李四,市场部,18000,2023-06-20
3,王五,工程部,30000,2022-03-10
4,赵六,产品部,22000,2024-02-28
5,孙七,工程部,28000,2023-09-01
6,周八,市场部,20000,2024-04-15
7,吴九,产品部,26000,2022-11-20
8,郑十,工程部,32000,2021-08-05
9,钱十一,市场部,21000,2023-12-01
10,陈十二,产品部,24000,2023-07-10
EOF

echo "  → 导入员工数据 CSV..."
CSV_RESULT=$(curl -s -X POST "${BASE_URL}/api/sources/csv" \
    -H "Content-Type: application/json" \
    -d "{\"file_path\": \"${SAMPLE_CSV}\", \"table_name\": \"employees\"}" | format_json)
echo "${CSV_RESULT}"

# ========== Step 3: 导入非结构化数据（如果向量搜索可用） ==========
echo ""
echo -e "${BOLD}[Step 3] 导入非结构化数据用于语义搜索...${NC}"

VECTOR_STATUS=$(curl -s "${BASE_URL}/api/vector/status" | python3 -c "import sys, json; d=json.load(sys.stdin); print(d.get('data',{}).get('available', False))" 2>/dev/null)

if [ "${VECTOR_STATUS}" = "True" ]; then
    echo "  → 导入会议纪要..."
    curl -s -X POST "${BASE_URL}/api/sources/text" \
        -H "Content-Type: application/json" \
        -d '{
            "text": "2026年3月14日产品评审会议纪要：1. 新版本发布时间确定为4月15日。2. 张三负责数据库迁移方案，需在3月底前完成。3. 王五负责前端UI重构。4. 预算增加了20%用于新功能开发。5. 下次评审会议定在3月28日。",
            "source_name": "产品评审会议纪要",
            "source_type": "document"
        }' | format_json

    echo ""
    echo "  → 导入项目文档..."
    curl -s -X POST "${BASE_URL}/api/sources/text" \
        -H "Content-Type: application/json" \
        -d '{
            "text": "Lake Query 项目技术方案：基于 Rust 构建的数据湖仓查询引擎，集成 AI 智能查询层。技术栈包括 DataFusion 查询引擎、Qdrant 向量数据库、Kimi API 用于自然语言处理。项目分四个阶段实施，目前已完成阶段一和阶段二。",
            "source_name": "项目技术方案",
            "source_type": "document"
        }' | format_json

    echo -e "${GREEN}✅ 非结构化数据导入完成${NC}"
else
    echo -e "${YELLOW}⚠️  向量搜索不可用，跳过非结构化数据导入${NC}"
fi

# ========== Step 4: AI 自然语言查询测试 ==========
echo ""
echo -e "${BOLD}[Step 4] 开始 AI 自然语言查询测试...${NC}"
echo ""

# 测试函数
test_ai_query() {
    local description="$1"
    local query="$2"

    echo -e "  ${BLUE}🤖 测试: ${description}${NC}"
    echo -e "  ${YELLOW}   查询: '${query}'${NC}"
    RESULT=$(curl -s -X POST "${BASE_URL}/api/ai/query" \
        -H "Content-Type: application/json" \
        -d "{\"query\": \"${query}\"}")

    # 解析并显示结果
    echo "${RESULT}" | format_json

    # 提取关键信息
    ACTION_TYPE=$(echo "${RESULT}" | python3 -c "
import sys, json
d = json.load(sys.stdin)
action = d.get('data', {}).get('action', {})
print(action.get('type', 'unknown'))
" 2>/dev/null)
    SUMMARY=$(echo "${RESULT}" | python3 -c "
import sys, json
d = json.load(sys.stdin)
print(d.get('data', {}).get('summary', 'N/A'))
" 2>/dev/null)
    ELAPSED=$(echo "${RESULT}" | python3 -c "
import sys, json
d = json.load(sys.stdin)
print(d.get('data', {}).get('elapsed_ms', 'N/A'))
" 2>/dev/null)

    echo ""
    echo -e "  📊 Action: ${ACTION_TYPE} | 耗时: ${ELAPSED}ms"
    echo -e "  📝 总结: ${SUMMARY}"
    echo ""
    echo "  ────────────────────────────────────"
    echo ""
}

# === 测试 1: SQL 查询 — 简单统计 ===
test_ai_query "SQL查询 — 员工总数" \
    "公司一共有多少员工？"

# === 测试 2: SQL 查询 — 条件过滤 ===
test_ai_query "SQL查询 — 部门过滤" \
    "工程部有哪些员工？列出他们的姓名和薪资"

# === 测试 3: SQL 查询 — 聚合统计 ===
test_ai_query "SQL查询 — 部门薪资统计" \
    "每个部门的平均薪资是多少？按平均薪资从高到低排列"

# === 测试 4: SQL 查询 — 复杂条件 ===
test_ai_query "SQL查询 — 高薪员工" \
    "薪资超过25000的员工有谁？他们分别在哪个部门？"

# === 测试 5: 语义搜索（如果可用） ===
if [ "${VECTOR_STATUS}" = "True" ]; then
    test_ai_query "语义搜索 — 会议内容" \
        "新版本什么时候发布？"

    test_ai_query "语义搜索 — 项目技术" \
        "这个项目用了什么技术栈？"
fi

# === 测试 6: 直接回答 ===
test_ai_query "直接回答 — 常识问题" \
    "你好，你是什么系统？"

echo "======================================"
echo -e "  ${GREEN}✅ AI 查询 E2E 测试完成！${NC}"
echo "======================================"
echo ""
echo "环境变量参考:"
echo "  LLM_API_URL   - LLM API 地址 (默认 https://api.moonshot.cn/v1)"
echo "  LLM_API_KEY   - LLM API Key"
echo "  LLM_MODEL     - 模型名称 (默认 kimi-k2-turbo-preview)"
echo "  LLM_TEMPERATURE - 温度 (默认 0.0)"
echo ""
