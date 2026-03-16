#!/bin/bash
# ============================================================
#  Lake Query — OCR 功能 E2E 测试
# ============================================================
set -euo pipefail

BASE_URL="${BASE_URL:-http://127.0.0.1:3000}"

GREEN='\033[0;32m'
RED='\033[0;31m'
YELLOW='\033[0;33m'
CYAN='\033[0;36m'
NC='\033[0m'

ok()   { echo -e "${GREEN}✅ $1${NC}"; }
fail() { echo -e "${RED}❌ $1${NC}"; }
info() { echo -e "${CYAN}ℹ️  $1${NC}"; }
warn() { echo -e "${YELLOW}⚠️  $1${NC}"; }

echo ""
echo "======================================"
echo "  Lake Query — OCR 功能 E2E 测试"
echo "======================================"

# ── Step 0: 检查服务 ──────────────────────
echo ""
echo "[Step 0] 检查服务状态..."
HEALTH=$(curl -sf "$BASE_URL/health" 2>/dev/null || echo "FAIL")
if [[ "$HEALTH" == "FAIL" ]]; then
    fail "服务未运行！请先启动: cargo run --bin lake-server --features ocr"
    exit 1
fi
ok "服务已运行: $HEALTH"

# ── Step 1: 检查 /api/sources/image 端点是否存在 ──────────
echo ""
echo "[Step 1] 检查 OCR 端点是否可用..."
# 发送一个空请求，如果端点存在会返回 400（参数错误），不存在返回 404
HTTP_CODE=$(curl -sf -o /dev/null -w "%{http_code}" -X POST "$BASE_URL/api/sources/image" \
    -H "Content-Type: application/json" -d '{}' 2>/dev/null || echo "000")

if [[ "$HTTP_CODE" == "404" ]]; then
    fail "OCR 端点不可用！服务未启用 ocr feature"
    echo "  请用 --features ocr 重新编译并启动服务"
    exit 1
elif [[ "$HTTP_CODE" == "000" ]]; then
    fail "无法连接服务"
    exit 1
else
    ok "OCR 端点 /api/sources/image 已启用 (HTTP $HTTP_CODE)"
fi

# ── Step 2: 准备测试图片 ──────────────────
echo ""
echo "[Step 2] 准备测试图片..."

# 检查 Python Pillow
if ! python3 -c "from PIL import Image" 2>/dev/null; then
    warn "Python Pillow 未安装，尝试安装..."
    pip3 install Pillow -q
fi

# 生成英文测试图片
python3 - <<'PYEOF'
from PIL import Image, ImageDraw, ImageFont

# 英文图片
img = Image.new('RGB', (600, 200), color='white')
draw = ImageDraw.Draw(img)
try:
    font = ImageFont.truetype('/System/Library/Fonts/Helvetica.ttc', 28)
except:
    font = ImageFont.load_default()
draw.text((30, 30), 'Lake Query System', fill='black', font=font)
draw.text((30, 70), 'OCR Test: Employee Report 2024', fill='black', font=font)
draw.text((30, 110), 'Total Revenue: $1,250,000', fill='black', font=font)
draw.text((30, 150), 'Department: Engineering Team', fill='black', font=font)
img.save('/tmp/test_ocr_english.png')

# 中文图片
img2 = Image.new('RGB', (600, 250), color='white')
draw2 = ImageDraw.Draw(img2)
try:
    font_cn = ImageFont.truetype('/System/Library/Fonts/STHeiti Light.ttc', 26)
except:
    try:
        font_cn = ImageFont.truetype('/System/Library/Fonts/PingFang.ttc', 26)
    except:
        font_cn = ImageFont.load_default()
draw2.text((30, 20), '项目周报 - 2024年第三季度', fill='black', font=font_cn)
draw2.text((30, 60), '本周完成了数据湖查询引擎的开发', fill='black', font=font_cn)
draw2.text((30, 100), '新增了OCR图片识别功能', fill='black', font=font_cn)
draw2.text((30, 140), '团队成员：张三、李四、王五', fill='black', font=font_cn)
draw2.text((30, 180), '下周计划：完成E2E测试验收', fill='black', font=font_cn)
img2.save('/tmp/test_ocr_chinese.png')
PYEOF

if [[ -f /tmp/test_ocr_english.png && -f /tmp/test_ocr_chinese.png ]]; then
    ok "测试图片已生成"
    info "  英文图片: /tmp/test_ocr_english.png"
    info "  中文图片: /tmp/test_ocr_chinese.png"
else
    fail "测试图片生成失败"
    exit 1
fi

# ── Step 3: 测试英文 OCR ──────────────────
echo ""
echo "======================================"
echo "  [Step 3] 英文图片 OCR 测试"
echo "======================================"

info "导入英文图片并执行 OCR..."
RESULT_EN=$(curl -sf -X POST "$BASE_URL/api/sources/image" \
    -H "Content-Type: application/json" \
    -d "{
        \"file_path\": \"/tmp/test_ocr_english.png\",
        \"source_name\": \"english_report\",
        \"language\": \"eng\"
    }" 2>/dev/null || echo '{"success":false,"error":"Request failed"}')

echo "$RESULT_EN" | python3 -m json.tool 2>/dev/null || echo "$RESULT_EN"

SUCCESS_EN=$(echo "$RESULT_EN" | python3 -c "import sys,json; print(json.load(sys.stdin).get('success',False))" 2>/dev/null || echo "False")
if [[ "$SUCCESS_EN" == "True" ]]; then
    TEXT_LEN=$(echo "$RESULT_EN" | python3 -c "import sys,json; print(json.load(sys.stdin)['data']['text_length'])" 2>/dev/null || echo "0")
    IMG_SIZE=$(echo "$RESULT_EN" | python3 -c "import sys,json; print(json.load(sys.stdin)['data']['image_size'])" 2>/dev/null || echo "?")
    VECTORS=$(echo "$RESULT_EN" | python3 -c "import sys,json; print(json.load(sys.stdin)['data']['vectors_written'])" 2>/dev/null || echo "0")
    ok "英文 OCR 成功！图片尺寸=$IMG_SIZE, 文字长度=$TEXT_LEN, 向量=$VECTORS"
else
    ERROR=$(echo "$RESULT_EN" | python3 -c "import sys,json; print(json.load(sys.stdin).get('error','unknown'))" 2>/dev/null || echo "unknown")
    fail "英文 OCR 失败: $ERROR"
fi

# ── Step 4: 测试中文 OCR ──────────────────
echo ""
echo "======================================"
echo "  [Step 4] 中文图片 OCR 测试"
echo "======================================"

info "导入中文图片并执行 OCR (chi_sim+eng)..."
RESULT_CN=$(curl -sf -X POST "$BASE_URL/api/sources/image" \
    -H "Content-Type: application/json" \
    -d "{
        \"file_path\": \"/tmp/test_ocr_chinese.png\",
        \"source_name\": \"chinese_weekly_report\",
        \"language\": \"chi_sim+eng\"
    }" 2>/dev/null || echo '{"success":false,"error":"Request failed"}')

echo "$RESULT_CN" | python3 -m json.tool 2>/dev/null || echo "$RESULT_CN"

SUCCESS_CN=$(echo "$RESULT_CN" | python3 -c "import sys,json; print(json.load(sys.stdin).get('success',False))" 2>/dev/null || echo "False")
if [[ "$SUCCESS_CN" == "True" ]]; then
    TEXT_LEN=$(echo "$RESULT_CN" | python3 -c "import sys,json; print(json.load(sys.stdin)['data']['text_length'])" 2>/dev/null || echo "0")
    IMG_SIZE=$(echo "$RESULT_CN" | python3 -c "import sys,json; print(json.load(sys.stdin)['data']['image_size'])" 2>/dev/null || echo "?")
    VECTORS=$(echo "$RESULT_CN" | python3 -c "import sys,json; print(json.load(sys.stdin)['data']['vectors_written'])" 2>/dev/null || echo "0")
    ok "中文 OCR 成功！图片尺寸=$IMG_SIZE, 文字长度=$TEXT_LEN, 向量=$VECTORS"
else
    ERROR=$(echo "$RESULT_CN" | python3 -c "import sys,json; print(json.load(sys.stdin).get('error','unknown'))" 2>/dev/null || echo "unknown")
    fail "中文 OCR 失败: $ERROR"
fi

# ── Step 5: 测试语义搜索 OCR 内容 ──────────
echo ""
echo "======================================"
echo "  [Step 5] 语义搜索 OCR 文本"
echo "======================================"

# 搜索英文内容
info "搜索: 'revenue report' (按 image 类型过滤)..."
SEARCH1=$(curl -sf -X POST "$BASE_URL/api/search" \
    -H "Content-Type: application/json" \
    -d '{
        "query": "revenue report",
        "source_type": "image",
        "top_k": 3
    }' 2>/dev/null || echo '{"success":false}')

echo "$SEARCH1" | python3 -m json.tool 2>/dev/null || echo "$SEARCH1"

S1_SUCCESS=$(echo "$SEARCH1" | python3 -c "import sys,json; print(json.load(sys.stdin).get('success',False))" 2>/dev/null || echo "False")
if [[ "$S1_SUCCESS" == "True" ]]; then
    S1_COUNT=$(echo "$SEARCH1" | python3 -c "import sys,json; d=json.load(sys.stdin)['data']; print(len(d.get('hits', d.get('results', []))))" 2>/dev/null || echo "0")
    ok "英文语义搜索返回 $S1_COUNT 条结果"
else
    fail "英文语义搜索失败"
fi

echo ""

# 搜索中文内容
info "搜索: '项目周报' (按 image 类型过滤)..."
SEARCH2=$(curl -sf -X POST "$BASE_URL/api/search" \
    -H "Content-Type: application/json" \
    -d '{
        "query": "项目周报",
        "source_type": "image",
        "top_k": 3
    }' 2>/dev/null || echo '{"success":false}')

echo "$SEARCH2" | python3 -m json.tool 2>/dev/null || echo "$SEARCH2"

S2_SUCCESS=$(echo "$SEARCH2" | python3 -c "import sys,json; print(json.load(sys.stdin).get('success',False))" 2>/dev/null || echo "False")
if [[ "$S2_SUCCESS" == "True" ]]; then
    S2_COUNT=$(echo "$SEARCH2" | python3 -c "import sys,json; d=json.load(sys.stdin)['data']; print(len(d.get('hits', d.get('results', []))))" 2>/dev/null || echo "0")
    ok "中文语义搜索返回 $S2_COUNT 条结果"
else
    fail "中文语义搜索失败"
fi

# ── Step 6: 测试数据源列表中的图片记录 ──────
echo ""
echo "======================================"
echo "  [Step 6] 验证数据源列表"
echo "======================================"

info "查询数据源列表，确认图片已注册..."
SOURCES=$(curl -sf "$BASE_URL/api/sources" 2>/dev/null || echo '{"success":false}')

# 过滤出 image 类型的数据源
IMAGE_SOURCES=$(echo "$SOURCES" | python3 -c "
import sys, json
data = json.load(sys.stdin)
if data.get('success'):
    sources = data.get('data', {}).get('sources', [])
    images = [s for s in sources if s.get('source_type') == 'image']
    print(f'Found {len(images)} image source(s):')
    for s in images:
        name = s.get('table_name', s.get('name', '?'))
        print(f'  - {name} ({s.get(\"source_type\")}, rows={s.get(\"row_count\", \"?\")})')
else:
    print('Failed to list sources')
" 2>/dev/null || echo "Parse error")

echo "$IMAGE_SOURCES"

# ── 总结 ──────────────────────────────────
echo ""
echo "======================================"
echo "  ✅ OCR E2E 测试完成！"
echo "======================================"
echo ""
echo "测试覆盖:"
echo "  1. OCR 端点可用性检查"
echo "  2. 英文图片 OCR (Tesseract eng)"
echo "  3. 中文图片 OCR (Tesseract chi_sim+eng)"
echo "  4. OCR 文本向量化 + 语义搜索"
echo "  5. 数据源列表验证"
echo ""
