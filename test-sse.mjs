// test-sse.mjs — 直接用 fetch-event-source 测试后端 SSE 逐 chunk 输出时序
const BASE = "http://localhost:3000";

async function testSSE() {
  console.log("🔗 POST /api/ai/query-stream ...");
  const start = Date.now();
  const resp = await fetch(`${BASE}/api/ai/query-stream`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ query: "你好" }),
  });

  if (!resp.ok) {
    console.error("❌ HTTP", resp.status, await resp.text());
    return;
  }

  const reader = resp.body.getReader();
  const dec = new TextDecoder();
  let buf = "";
  let chunkIndex = 0;

  while (true) {
    const { done, value } = await reader.read();
    if (done) break;

    const raw = dec.decode(value, { stream: true });
    const elapsed = ((Date.now() - start) / 1000).toFixed(2);
    // 显示每次 reader.read() 拿到的原始数据
    const preview = raw.replace(/\n/g, "\\n").slice(0, 200);
    console.log(`[${elapsed}s] reader.read() #${chunkIndex++} (${raw.length} bytes): ${preview}`);
  }
  console.log(`\n✅ Done in ${((Date.now() - start) / 1000).toFixed(2)}s, total reader.read() calls: ${chunkIndex}`);
}

testSSE().catch(console.error);
