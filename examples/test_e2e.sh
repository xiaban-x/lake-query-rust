#!/bin/bash
# =============================================================
# Lake Query Engine — 端到端测试脚本
# 测试流程：导入文本/图片描述 → 生成 Embedding → 写入 Qdrant → 语义搜索
# =============================================================

set -e

API_BASE="http://localhost:3000"
GREEN='\033[0;32m'
RED='\033[0;31m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
NC='\033[0m' # No Color

echo ""
echo "======================================"
echo "  Lake Query Engine E2E 测试"
echo "======================================"
echo ""

# ========== Step 0: 检查服务是否在运行 ==========
echo -e "${BLUE}[Step 0] 检查服务状态...${NC}"

if ! curl -s "${API_BASE}/health" > /dev/null 2>&1; then
    echo -e "${RED}❌ 服务未运行！请先启动：${NC}"
    echo ""
    echo "  cd $(dirname "$0")/.."
    echo "  cargo run --bin lake-server"
    echo ""
    exit 1
fi

HEALTH=$(curl -s "${API_BASE}/health")
echo -e "${GREEN}✅ 服务已运行: ${HEALTH}${NC}"
echo ""

# ========== Step 1: 检查向量引擎状态 ==========
echo -e "${BLUE}[Step 1] 检查向量引擎状态...${NC}"

VECTOR_STATUS=$(curl -s "${API_BASE}/api/vector/status")
echo "向量引擎状态: ${VECTOR_STATUS}" | python3 -m json.tool 2>/dev/null || echo "${VECTOR_STATUS}"

AVAILABLE=$(echo "${VECTOR_STATUS}" | python3 -c "import sys,json; print(json.load(sys.stdin)['data']['available'])" 2>/dev/null)
if [ "$AVAILABLE" != "True" ]; then
    echo -e "${RED}❌ 向量引擎不可用！请确保 Qdrant 正在运行：${NC}"
    echo ""
    echo "  docker run -d --name qdrant -p 6333:6333 -p 6334:6334 qdrant/qdrant"
    echo ""
    exit 1
fi

echo -e "${GREEN}✅ 向量引擎可用${NC}"
echo ""

# ========== Step 2: 导入一些文本内容（模拟图片 OCR 识别出的文字） ==========
echo -e "${BLUE}[Step 2] 导入文本内容（模拟图片中的文字）...${NC}"
echo ""

# 场景1：一张合同照片，OCR 后得到的文字
echo -e "${YELLOW}  → 导入: 合同照片的 OCR 文字${NC}"
RESULT1=$(curl -s -X POST "${API_BASE}/api/sources/text" \
  -H "Content-Type: application/json" \
  -d '{
    "source_name": "租房合同照片",
    "source_type": "image",
    "text": "房屋租赁合同 甲方（出租方）：张三 乙方（承租方）：李四 租赁房屋位于北京市朝阳区望京SOHO T1栋2203室。月租金为人民币8500元整。租赁期限自2026年1月1日至2027年12月31日。押金为两个月租金共计17000元。双方需遵守合同条款。",
    "metadata": "{\"image_file\": \"contract_photo.jpg\", \"ocr_language\": \"chi_sim\"}"
  }')
echo "  结果: $(echo "${RESULT1}" | python3 -m json.tool 2>/dev/null || echo "${RESULT1}")"
echo ""

# 场景2：一张发票照片
echo -e "${YELLOW}  → 导入: 发票照片的 OCR 文字${NC}"
RESULT2=$(curl -s -X POST "${API_BASE}/api/sources/text" \
  -H "Content-Type: application/json" \
  -d '{
    "source_name": "餐饮发票",
    "source_type": "image",
    "text": "北京海底捞餐饮有限公司 增值税普通发票 开票日期：2026年3月10日 金额：328.00元 税额：19.68元 价税合计：347.68元 项目：餐饮服务 付款方：李四",
    "metadata": "{\"image_file\": \"receipt_haidilao.jpg\"}"
  }')
echo "  结果: $(echo "${RESULT2}" | python3 -m json.tool 2>/dev/null || echo "${RESULT2}")"
echo ""

# 场景3：一张手写笔记照片
echo -e "${YELLOW}  → 导入: 手写笔记照片的 OCR 文字${NC}"
RESULT3=$(curl -s -X POST "${API_BASE}/api/sources/text" \
  -H "Content-Type: application/json" \
  -d '{
    "source_name": "会议笔记照片",
    "source_type": "image",
    "text": "2026年3月14日产品评审会议 参会人：王总、技术组全员 讨论内容：1. 新版本发布时间表确定为4月15日 2. 需要完成用户数据迁移方案 3. UI改版需在下周提交设计稿 行动项：张工负责数据库迁移脚本，刘工负责前端重构",
    "metadata": "{\"image_file\": \"meeting_notes.jpg\"}"
  }')
echo "  结果: $(echo "${RESULT3}" | python3 -m json.tool 2>/dev/null || echo "${RESULT3}")"
echo ""

# 场景4：一篇英文文档
echo -e "${YELLOW}  → 导入: 技术文档${NC}"
RESULT4=$(curl -s -X POST "${API_BASE}/api/sources/text" \
  -H "Content-Type: application/json" \
  -d '{
    "source_name": "Rust学习笔记",
    "source_type": "document",
    "text": "Rust Programming Language Notes: Ownership is the key concept in Rust. Every value has a single owner, and when the owner goes out of scope, the value is dropped. Borrowing allows you to reference data without taking ownership. The borrow checker ensures memory safety at compile time without garbage collection. Lifetimes are a way of expressing the scope of borrows.",
    "metadata": "{\"topic\": \"rust programming\"}"
  }')
echo "  结果: $(echo "${RESULT4}" | python3 -m json.tool 2>/dev/null || echo "${RESULT4}")"
echo ""

# ========== Step 3: 检查向量状态（确认数据已写入） ==========
echo -e "${BLUE}[Step 3] 检查向量数据写入状态...${NC}"
VECTOR_STATUS2=$(curl -s "${API_BASE}/api/vector/status")
echo "  $(echo "${VECTOR_STATUS2}" | python3 -m json.tool 2>/dev/null || echo "${VECTOR_STATUS2}")"
echo ""

# ========== Step 4: 语义搜索测试 ==========
echo -e "${BLUE}[Step 4] 开始语义搜索测试...${NC}"
echo ""

# 搜索1：找租房相关内容
echo -e "${YELLOW}  🔍 搜索: '租房合同 押金多少钱'${NC}"
SEARCH1=$(curl -s -X POST "${API_BASE}/api/search" \
  -H "Content-Type: application/json" \
  -d '{
    "query": "租房合同 押金多少钱",
    "top_k": 5
  }')
echo "  结果:"
echo "${SEARCH1}" | python3 -m json.tool 2>/dev/null || echo "${SEARCH1}"
echo ""

# 搜索2：找发票相关
echo -e "${YELLOW}  🔍 搜索: '吃饭花了多少钱'${NC}"
SEARCH2=$(curl -s -X POST "${API_BASE}/api/search" \
  -H "Content-Type: application/json" \
  -d '{
    "query": "吃饭花了多少钱",
    "top_k": 5
  }')
echo "  结果:"
echo "${SEARCH2}" | python3 -m json.tool 2>/dev/null || echo "${SEARCH2}"
echo ""

# 搜索3：找会议相关
echo -e "${YELLOW}  🔍 搜索: '下一个版本什么时候发布'${NC}"
SEARCH3=$(curl -s -X POST "${API_BASE}/api/search" \
  -H "Content-Type: application/json" \
  -d '{
    "query": "下一个版本什么时候发布",
    "top_k": 5
  }')
echo "  结果:"
echo "${SEARCH3}" | python3 -m json.tool 2>/dev/null || echo "${SEARCH3}"
echo ""

# 搜索4：英文搜索
echo -e "${YELLOW}  🔍 搜索: 'memory management in Rust'${NC}"
SEARCH4=$(curl -s -X POST "${API_BASE}/api/search" \
  -H "Content-Type: application/json" \
  -d '{
    "query": "memory management in Rust",
    "top_k": 5
  }')
echo "  结果:"
echo "${SEARCH4}" | python3 -m json.tool 2>/dev/null || echo "${SEARCH4}"
echo ""

# 搜索5：按类型过滤 - 只搜图片类型
echo -e "${YELLOW}  🔍 搜索: '付款' (仅搜索图片类型)${NC}"
SEARCH5=$(curl -s -X POST "${API_BASE}/api/search" \
  -H "Content-Type: application/json" \
  -d '{
    "query": "付款",
    "top_k": 5,
    "source_type": "image"
  }')
echo "  结果:"
echo "${SEARCH5}" | python3 -m json.tool 2>/dev/null || echo "${SEARCH5}"
echo ""

echo "======================================"
echo -e "${GREEN}  ✅ E2E 测试完成！${NC}"
echo "======================================"
echo ""
echo "💡 提示："
echo "  - 当前使用 Mock Embedding Provider（基于哈希的伪向量）"
echo "  - 搜索结果的相关性排序可能不准确"
echo "  - 要获得真正的语义搜索效果，请设置硅基流动 API："
echo ""
echo "    export EMBEDDING_API_KEY='your-siliconflow-api-key'"
echo "    export EMBEDDING_API_URL='https://api.siliconflow.cn/v1'"
echo "    export EMBEDDING_MODEL='BAAI/bge-m3'"
echo "    export EMBEDDING_DIM=1024"
echo "    cargo run --bin lake-server"
echo ""
