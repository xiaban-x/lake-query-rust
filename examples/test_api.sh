#!/bin/bash
# =============================================================
# Lake Query Engine - 快速测试脚本
# =============================================================
# 使用方法:
#   1. 先启动服务器: cargo run --bin lake-server
#   2. 运行此脚本: bash examples/test_api.sh
# =============================================================

BASE_URL="http://localhost:3000"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"

echo "========================================="
echo "  Lake Query Engine - API 测试"
echo "========================================="

# 1. 健康检查
echo ""
echo ">>> 1. 健康检查"
curl -s "$BASE_URL/health" | python3 -m json.tool
echo ""

# 2. 导入 CSV
echo ">>> 2. 导入 CSV 文件 (employees)"
curl -s -X POST "$BASE_URL/api/sources/csv" \
  -H "Content-Type: application/json" \
  -d "{\"file_path\": \"$SCRIPT_DIR/sample_data/employees.csv\", \"table_name\": \"employees\"}" \
  | python3 -m json.tool
echo ""

# 3. 导入 JSON
echo ">>> 3. 导入 JSON 文件 (orders)"
curl -s -X POST "$BASE_URL/api/sources/json" \
  -H "Content-Type: application/json" \
  -d "{\"file_path\": \"$SCRIPT_DIR/sample_data/orders.ndjson\", \"table_name\": \"orders\"}" \
  | python3 -m json.tool
echo ""

# 4. 列出数据源
echo ">>> 4. 列出所有数据源"
curl -s "$BASE_URL/api/sources" | python3 -m json.tool
echo ""

# 5. 列出表
echo ">>> 5. 列出所有表"
curl -s "$BASE_URL/api/tables" | python3 -m json.tool
echo ""

# 6. 查询 - 全表扫描
echo ">>> 6. SQL 查询: SELECT * FROM employees"
curl -s -X POST "$BASE_URL/api/query" \
  -H "Content-Type: application/json" \
  -d '{"sql": "SELECT * FROM employees"}' \
  | python3 -m json.tool
echo ""

# 7. 查询 - 聚合
echo ">>> 7. SQL 查询: 按部门统计平均工资"
curl -s -X POST "$BASE_URL/api/query" \
  -H "Content-Type: application/json" \
  -d '{"sql": "SELECT department, COUNT(*) as cnt, AVG(salary) as avg_salary FROM employees GROUP BY department ORDER BY avg_salary DESC"}' \
  | python3 -m json.tool
echo ""

# 8. 查询 - 筛选
echo ">>> 8. SQL 查询: 工资大于 100000 的员工"
curl -s -X POST "$BASE_URL/api/query" \
  -H "Content-Type: application/json" \
  -d '{"sql": "SELECT name, department, salary FROM employees WHERE salary > 100000 ORDER BY salary DESC"}' \
  | python3 -m json.tool
echo ""

# 9. 查询 JSON 数据
echo ">>> 9. SQL 查询: 订单总金额"
curl -s -X POST "$BASE_URL/api/query" \
  -H "Content-Type: application/json" \
  -d '{"sql": "SELECT customer, SUM(amount * quantity) as total_spend FROM orders GROUP BY customer ORDER BY total_spend DESC"}' \
  | python3 -m json.tool
echo ""

echo "========================================="
echo "  测试完成!"
echo "========================================="
