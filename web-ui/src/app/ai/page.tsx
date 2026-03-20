"use client";

import { useState, useRef, useEffect } from "react";
import { Sparkles, Send, Loader2, Clock, User, Bot, Zap } from "lucide-react";
import { toast } from "sonner";
import { aiQuery, getAiStatus, type AiQueryResponse, type AiStatusResponse } from "@/lib/api";
import { formatMs, cn } from "@/lib/utils";

interface ChatMessage {
  role: "user" | "assistant";
  content: string;
  response?: AiQueryResponse;
  timestamp: Date;
}

export default function AiPage() {
  const [query, setQuery] = useState("");
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [loading, setLoading] = useState(false);
  const [status, setStatus] = useState<AiStatusResponse | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    getAiStatus().then(setStatus).catch(() => {});
  }, []);

  useEffect(() => {
    scrollRef.current?.scrollTo({ top: scrollRef.current.scrollHeight, behavior: "smooth" });
  }, [messages]);

  const handleSubmit = async () => {
    const q = query.trim();
    if (!q || loading) return;

    const userMsg: ChatMessage = { role: "user", content: q, timestamp: new Date() };
    setMessages((prev) => [...prev, userMsg]);
    setQuery("");
    setLoading(true);

    try {
      const res = await aiQuery({ query: q });
      const assistantMsg: ChatMessage = {
        role: "assistant",
        content: res.summary,
        response: res,
        timestamp: new Date(),
      };
      setMessages((prev) => [...prev, assistantMsg]);
    } catch (e) {
      const raw = String(e);
      let friendly = "抱歉，AI 服务暂时不可用，请稍后再试。";
      if (raw.includes("500")) {
        friendly = "抱歉，AI 模型服务出了点问题，可能正在重启中，请稍后再试 🔧";
      } else if (raw.includes("timeout") || raw.includes("Timeout") || raw.includes("ETIMEDOUT")) {
        friendly = "请求超时了，AI 模型可能正在加载中，请稍等片刻后重试 ⏳";
      } else if (raw.includes("Failed to fetch") || raw.includes("ECONNREFUSED")) {
        friendly = "无法连接到后端服务，请确认服务是否已启动 🔌";
      } else if (raw.includes("non-JSON")) {
        friendly = "服务端返回了异常响应，可能正在启动中，请稍后重试 🔄";
      }
      toast.error("查询出了点问题", { description: friendly });
      const errorMsg: ChatMessage = {
        role: "assistant",
        content: friendly,
        timestamp: new Date(),
      };
      setMessages((prev) => [...prev, errorMsg]);
    } finally {
      setLoading(false);
    }
  };

  return (
    <div className="flex h-[calc(100vh-5rem)] flex-col">
      {/* Header */}
      <div className="mb-4">
        <h1 className="text-2xl font-bold">AI 智能查询</h1>
        <p className="mt-1 text-sm text-muted-foreground">
          用自然语言提问，AI 自动选择 SQL 查询、语义搜索或混合搜索
        </p>
        {status && (
          <div className="mt-2 flex items-center gap-3 text-xs text-muted-foreground">
            <span className={cn("flex items-center gap-1", status.available ? "text-success" : "text-destructive")}>
              <Zap size={12} />
              {status.available ? "在线" : "离线"}
            </span>
            <span>模型: {status.llm_model}</span>
          </div>
        )}
      </div>

      {/* Chat area */}
      <div
        ref={scrollRef}
        className="flex-1 space-y-4 overflow-y-auto rounded-xl border border-border bg-card p-4"
      >
        {messages.length === 0 && (
          <div className="flex h-full flex-col items-center justify-center text-muted-foreground">
            <Sparkles size={48} className="mb-4 opacity-30" />
            <p className="text-sm">输入你的问题，开始智能查询</p>
            <div className="mt-4 grid gap-2 sm:grid-cols-2">
              {[
                "有哪些数据表？",
                "显示所有数据源的信息",
                "搜索关于项目预算的内容",
                "上个月的销售数据汇总",
              ].map((example) => (
                <button
                  key={example}
                  onClick={() => setQuery(example)}
                  className="rounded-lg border border-border px-3 py-2 text-left text-xs transition-colors hover:bg-muted"
                >
                  {example}
                </button>
              ))}
            </div>
          </div>
        )}

        {messages.map((msg, i) => (
          <div
            key={i}
            className={cn("flex gap-3", msg.role === "user" ? "justify-end" : "justify-start")}
          >
            {msg.role === "assistant" && (
              <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-primary/10">
                <Bot size={16} className="text-primary" />
              </div>
            )}
            <div
              className={cn(
                "max-w-[75%] rounded-xl px-4 py-3",
                msg.role === "user"
                  ? "bg-primary text-primary-foreground"
                  : "border border-border bg-muted/50"
              )}
            >
              <p className="whitespace-pre-wrap text-sm">{msg.content}</p>

              {/* Action detail */}
              {msg.response && msg.response.action != null && (
                <details className="mt-2">
                  <summary className="cursor-pointer text-xs text-muted-foreground hover:text-foreground">
                    查看执行详情
                  </summary>
                  <pre className="mt-1 max-h-40 overflow-auto rounded bg-background p-2 font-mono text-xs">
                    {JSON.stringify(msg.response.action, null, 2)}
                  </pre>
                </details>
              )}

              {/* Meta */}
              {msg.response && (
                <div className="mt-2 flex items-center gap-3 text-xs text-muted-foreground">
                  <span className="flex items-center gap-1">
                    <Clock size={10} />
                    {formatMs(msg.response.elapsed_ms)}
                  </span>
                  {msg.response.tokens_used && (
                    <span>{msg.response.tokens_used} tokens</span>
                  )}
                </div>
              )}
            </div>
            {msg.role === "user" && (
              <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-muted">
                <User size={16} className="text-muted-foreground" />
              </div>
            )}
          </div>
        ))}

        {loading && (
          <div className="flex items-center gap-3">
            <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-primary/10">
              <Loader2 size={16} className="animate-spin text-primary" />
            </div>
            <div className="rounded-xl border border-border bg-muted/50 px-4 py-3">
              <p className="text-sm text-muted-foreground">思考中...</p>
            </div>
          </div>
        )}
      </div>

      {/* Input */}
      <div className="mt-4 flex gap-2">
        <input
          type="text"
          placeholder="输入你的问题..."
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && !e.shiftKey && handleSubmit()}
          disabled={loading}
          className="flex-1 rounded-xl border border-border bg-card px-4 py-3 text-sm placeholder:text-muted-foreground focus:border-primary focus:outline-none focus:ring-1 focus:ring-primary disabled:opacity-50"
        />
        <button
          onClick={handleSubmit}
          disabled={loading || !query.trim()}
          className="inline-flex items-center justify-center rounded-xl bg-primary px-4 py-3 text-primary-foreground transition-colors hover:bg-primary/90 disabled:opacity-50"
        >
          {loading ? <Loader2 size={18} className="animate-spin" /> : <Send size={18} />}
        </button>
      </div>
    </div>
  );
}
