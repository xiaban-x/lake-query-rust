// test-dom-stream.mjs — 用 playwright 监测前端 DOM 文本变化时序
import { chromium } from "playwright";

const URL = "http://localhost:8088/ai";

(async () => {
  console.log("🚀 启动浏览器...");
  const browser = await chromium.launch({ headless: true });
  const page = await browser.newPage();

  await page.goto(URL, { waitUntil: "networkidle" });
  console.log("📖 页面加载完成");

  // 输入查询
  const textarea = page.locator("textarea").first();
  await textarea.fill("你好");

  // 注入 DOM 监控: 监测最后一条消息区域的文本变化
  await page.evaluate(() => {
    window.__domSnapshots = [];
    window.__domStart = Date.now();
    // 每 100ms 记录一次所有消息内容
    window.__domTimer = setInterval(() => {
      // 查找所有 bot 消息的文本
      const msgs = document.querySelectorAll("[class*='prose'], [class*='markdown'], p");
      const texts = Array.from(msgs).map(el => el.textContent?.trim()).filter(Boolean);
      const lastText = texts[texts.length - 1] || "";
      const elapsed = Date.now() - window.__domStart;
      window.__domSnapshots.push({ t: elapsed, len: lastText.length, text: lastText.slice(0, 100) });
    }, 100);
  });

  // 点击发送按钮
  const sendBtn = page.locator("button").filter({ has: page.locator("svg") }).last();
  await sendBtn.click();
  console.log("🔘 已点击发送");

  // 等待足够长时间让流式完成
  await page.waitForTimeout(30000);

  // 停止监控并收集数据
  const snapshots = await page.evaluate(() => {
    clearInterval(window.__domTimer);
    return window.__domSnapshots;
  });

  // 分析：找出文本长度发生变化的时间点
  console.log("\n📊 DOM 文本变化时序:");
  let lastLen = 0;
  for (const snap of snapshots) {
    if (snap.len !== lastLen) {
      const sec = (snap.t / 1000).toFixed(2);
      console.log(`  [${sec}s] len=${snap.len} (+${snap.len - lastLen}) "${snap.text}"`);
      lastLen = snap.len;
    }
  }

  await page.screenshot({ path: "/tmp/sse-test-final.png" });
  console.log("\n📸 最终截图: /tmp/sse-test-final.png");
  await browser.close();
})();
