#!/bin/bash
# ============================================================
#  Lake Query — 邮件采集 (IMAP) 功能 E2E 测试
#
#  运行要求:
#    1. 服务已用 --features imap 编译并启动
#    2. (可选) 设置环境变量来测试真实 IMAP:
#       IMAP_HOST     - IMAP 服务器 (如 imap.gmail.com)
#       IMAP_USERNAME - 邮箱账户
#       IMAP_PASSWORD - 密码或应用专用密码
#       IMAP_PORT     - 端口 (默认 993)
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
echo "  Lake Query — 邮件采集 E2E 测试"
echo "======================================"

# ── Step 0: 检查服务 ──────────────────────
echo ""
echo "[Step 0] 检查服务状态..."
HEALTH=$(curl -sf "$BASE_URL/health" 2>/dev/null || echo "FAIL")
if [[ "$HEALTH" == "FAIL" ]]; then
    fail "服务未运行！请先启动: cargo run --bin lake-server --features imap"
    exit 1
fi
ok "服务已运行: $HEALTH"

# ── Step 1: 检查 /api/sources/email 端点是否存在 ──────────
echo ""
echo "[Step 1] 检查邮件端点是否可用..."
HTTP_CODE=$(curl -sf -o /dev/null -w "%{http_code}" -X POST "$BASE_URL/api/sources/email" \
    -H "Content-Type: application/json" -d '{}' 2>/dev/null || echo "000")

if [[ "$HTTP_CODE" == "404" ]]; then
    fail "邮件端点不可用！服务未启用 imap feature"
    echo "  请用 --features imap 重新编译并启动服务"
    exit 1
elif [[ "$HTTP_CODE" == "000" ]]; then
    fail "无法连接服务"
    exit 1
else
    ok "邮件端点 /api/sources/email 已启用 (HTTP $HTTP_CODE)"
fi

# ── Step 2: 测试参数验证 — 缺少必填字段 ──────────
echo ""
echo "======================================"
echo "  [Step 2] 参数验证测试"
echo "======================================"

info "测试缺少必填字段..."
RESULT=$(curl -sf -X POST "$BASE_URL/api/sources/email" \
    -H "Content-Type: application/json" \
    -d '{"host": "", "username": "", "password": ""}' 2>/dev/null || echo '{"success":false}')

echo "$RESULT" | python3 -c "
import sys, json
data = json.loads(sys.stdin.read())
print(json.dumps(data, indent=4, ensure_ascii=False))
" 2>/dev/null || echo "$RESULT"

SUCCESS=$(echo "$RESULT" | python3 -c "import sys,json; print(json.load(sys.stdin).get('success',False))" 2>/dev/null || echo "True")
if [[ "$SUCCESS" == "False" ]]; then
    ok "参数验证正确 — 拒绝了空参数请求"
else
    fail "参数验证失败 — 应该拒绝空参数"
fi

echo ""
info "测试 JSON 格式错误..."
HTTP_CODE_BAD=$(curl -sf -o /dev/null -w "%{http_code}" -X POST "$BASE_URL/api/sources/email" \
    -H "Content-Type: application/json" -d 'not-json' 2>/dev/null || echo "000")
if [[ "$HTTP_CODE_BAD" == "422" || "$HTTP_CODE_BAD" == "400" ]]; then
    ok "格式验证正确 — 拒绝了非 JSON 请求 (HTTP $HTTP_CODE_BAD)"
else
    warn "格式验证返回 HTTP $HTTP_CODE_BAD"
fi

# ── Step 3: 测试连接不存在的 IMAP 服务器 ──────────
echo ""
echo "======================================"
echo "  [Step 3] 连接失败处理测试"
echo "======================================"

info "测试连接不存在的 IMAP 服务器..."
RESULT_FAIL=$(curl -sf --max-time 10 -X POST "$BASE_URL/api/sources/email" \
    -H "Content-Type: application/json" \
    -d '{
        "host": "imap.nonexistent-server-12345.com",
        "username": "test@test.com",
        "password": "fake_password",
        "max_emails": 1
    }' 2>/dev/null || echo '{"success":false,"error":"timeout or connection failed"}')

echo "$RESULT_FAIL" | python3 -c "
import sys, json
data = json.loads(sys.stdin.read())
print(json.dumps(data, indent=4, ensure_ascii=False))
" 2>/dev/null || echo "$RESULT_FAIL"

SUCCESS_FAIL=$(echo "$RESULT_FAIL" | python3 -c "import sys,json; print(json.load(sys.stdin).get('success',False))" 2>/dev/null || echo "True")
if [[ "$SUCCESS_FAIL" == "False" ]]; then
    ok "错误处理正确 — 连接失败有明确错误信息"
else
    fail "错误处理有问题 — 应该返回失败"
fi

# ── Step 4: (可选) 测试真实 IMAP 连接 ──────────
echo ""
echo "======================================"
echo "  [Step 4] 真实 IMAP 连接测试 (可选)"
echo "======================================"

IMAP_HOST="${IMAP_HOST:-}"
IMAP_USERNAME="${IMAP_USERNAME:-}"
IMAP_PASSWORD="${IMAP_PASSWORD:-}"
IMAP_PORT="${IMAP_PORT:-993}"

if [[ -z "$IMAP_HOST" || -z "$IMAP_USERNAME" || -z "$IMAP_PASSWORD" ]]; then
    warn "跳过真实 IMAP 测试 — 未设置 IMAP_HOST / IMAP_USERNAME / IMAP_PASSWORD"
    echo "  要测试真实邮件拉取，请设置环境变量:"
    echo "  IMAP_HOST='imap.gmail.com' IMAP_USERNAME='xxx@gmail.com' IMAP_PASSWORD='app-password' ./examples/test_email.sh"
else
    info "连接: $IMAP_HOST:$IMAP_PORT (user=$IMAP_USERNAME, max=5)"
    # 注意: 不使用 -f 标志，这样即使 HTTP 500 也能拿到响应体
    RESULT_REAL=$(curl -s --max-time 120 -X POST "$BASE_URL/api/sources/email" \
        -H "Content-Type: application/json" \
        -d "{
            \"host\": \"$IMAP_HOST\",
            \"port\": $IMAP_PORT,
            \"username\": \"$IMAP_USERNAME\",
            \"password\": \"$IMAP_PASSWORD\",
            \"source_name\": \"email_test\",
            \"max_emails\": 5,
            \"search_query\": \"ALL\"
        }" 2>/dev/null || echo '{"success":false,"error":"Request timeout or network error"}')

    echo "$RESULT_REAL" | python3 -c "
import sys, json
data = json.loads(sys.stdin.read())
print(json.dumps(data, indent=4, ensure_ascii=False))
" 2>/dev/null || echo "$RESULT_REAL"

    SUCCESS_REAL=$(echo "$RESULT_REAL" | python3 -c "import sys,json; print(json.load(sys.stdin).get('success',False))" 2>/dev/null || echo "False")
    if [[ "$SUCCESS_REAL" == "True" ]]; then
        PARSED=$(echo "$RESULT_REAL" | python3 -c "import sys,json; print(json.load(sys.stdin)['data']['parsed_count'])" 2>/dev/null || echo "0")
        VECTORIZED=$(echo "$RESULT_REAL" | python3 -c "import sys,json; print(json.load(sys.stdin)['data']['vectorized_count'])" 2>/dev/null || echo "0")
        ok "真实 IMAP 连接成功！解析 $PARSED 封邮件, 向量化 $VECTORIZED 条"

        # 测试语义搜索邮件内容
        if [[ "$VECTORIZED" -gt 0 ]]; then
            echo ""
            info "搜索邮件内容 (按 email 类型过滤)..."
            SEARCH=$(curl -sf -X POST "$BASE_URL/api/search" \
                -H "Content-Type: application/json" \
                -d '{
                    "query": "email message",
                    "source_type": "email",
                    "top_k": 3
                }' 2>/dev/null || echo '{"success":false}')

            SEARCH_SUCCESS=$(echo "$SEARCH" | python3 -c "import sys,json; print(json.load(sys.stdin).get('success',False))" 2>/dev/null || echo "False")
            if [[ "$SEARCH_SUCCESS" == "True" ]]; then
                HITS=$(echo "$SEARCH" | python3 -c "import sys,json; d=json.load(sys.stdin)['data']; print(len(d.get('hits', d.get('results', []))))" 2>/dev/null || echo "0")
                ok "邮件语义搜索返回 $HITS 条结果"
            else
                warn "邮件语义搜索失败"
            fi
        fi

        # 验证数据源列表
        echo ""
        info "验证数据源列表中的邮件记录..."
        SOURCES=$(curl -sf "$BASE_URL/api/sources" 2>/dev/null || echo '{"success":false}')
        EMAIL_SOURCES=$(echo "$SOURCES" | python3 -c "
import sys, json
data = json.load(sys.stdin)
if data.get('success'):
    sources = data.get('data', {}).get('sources', [])
    emails = [s for s in sources if s.get('source_type') == 'email']
    print(f'Found {len(emails)} email source(s):')
    for s in emails:
        name = s.get('table_name', s.get('name', '?'))
        print(f'  - {name} (rows={s.get(\"row_count\", \"?\")})')
else:
    print('Failed to list sources')
" 2>/dev/null || echo "Parse error")
        echo "$EMAIL_SOURCES"
    else
        ERROR=$(echo "$RESULT_REAL" | python3 -c "import sys,json; print(json.load(sys.stdin).get('error','unknown'))" 2>/dev/null || echo "unknown")
        fail "IMAP 连接失败: $ERROR"
    fi
fi

# ── 总结 ──────────────────────────────────
echo ""
echo "======================================"
echo "  ✅ 邮件采集 E2E 测试完成！"
echo "======================================"
echo ""
echo "测试覆盖:"
echo "  1. 邮件端点可用性检查"
echo "  2. 参数验证 (缺少必填字段、格式错误)"
echo "  3. 连接失败错误处理"
echo "  4. 真实 IMAP 拉取 + 邮件解析 + 向量化 (需要环境变量)"
echo ""
echo "环境变量参考:"
echo "  IMAP_HOST     - IMAP 服务器地址 (如 imap.gmail.com, imap.qq.com)"
echo "  IMAP_USERNAME - 邮箱账户"
echo "  IMAP_PASSWORD - 密码或应用专用密码"
echo "  IMAP_PORT     - 端口 (默认 993)"
echo ""
