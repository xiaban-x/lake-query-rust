"use client";

import { useState, useRef, useEffect, useCallback } from "react";
import { Sparkles, Send, Loader2, Clock, User, Bot, Zap, Square, Mail, FileText, Image, Table2, FileSpreadsheet, Database, ChevronDown, ChevronRight } from "lucide-react";
import { getAiStatus, type AiQueryResponse, type AiStatusResponse, type SourceReference } from "@/lib/api";
import { formatMs, cn } from "@/lib/utils";

const SSE_BASE = process.env.NEXT_PUBLIC_SSE_URL || "http://localhost:3000";

interface ChatMessage {
  role: "user" | "assistant";
  content: string;
  response?: AiQueryResponse;
  sources?: SourceReference[];
  timestamp: Date;
  streaming?: boolean;
  cancelled?: boolean;
}

export default function AiPage() {
  const [query, setQuery] = useState("");
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [loading, setLoading] = useState(false);
  const [status, setStatus] = useState<AiStatusResponse | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);

  // 🔑 流式显示的核心：用 ref 直接操作 DOM，完全跳过 React 渲染循环
  const streamingTextRef = useRef<HTMLSpanElement>(null);
  const streamingPlaceholderRef = useRef<HTMLSpanElement>(null);
  // 累积的文本内容（不触发 re-render）
  const accContentRef = useRef("");
  // rAF 调度 ID
  const rafIdRef = useRef<number>(0);
  // 用于取消正在进行的流式请求
  const abortControllerRef = useRef<AbortController | null>(null);
  // 中文输入法组合状态（composing 时回车不提交）
  const isComposingRef = useRef(false);

  useEffect(() => {
    getAiStatus().then(setStatus).catch(() => {});
  }, []);

  // 自动滚动到底部
  const scrollToBottom = useCallback(() => {
    if (scrollRef.current) {
      scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
    }
  }, []);

  useEffect(() => {
    scrollToBottom();
  }, [messages, scrollToBottom]);

  /**
   * 🔑 核心优化：流式文本直接写 DOM（跳过 React），rAF 节流滚动
   *
   * 之前的问题：
   * - 每个 token 都 setState → React diff → commit → 浏览器 paint，链路太长
   * - await waitForPaint() 每个 token 等一帧（~16ms），人为增加延迟
   *
   * 新策略：
   * 1. 流式文本 token 到达后，直接 `textContent +=`（零延迟写 DOM）
   * 2. rAF 节流自动滚动（每帧最多一次）
   * 3. 流结束后，一次性 setState 将最终内容同步到 React 状态
   */
  const scheduleScroll = useCallback(() => {
    if (rafIdRef.current) return; // 本帧已安排
    rafIdRef.current = requestAnimationFrame(() => {
      rafIdRef.current = 0;
      scrollToBottom();
    });
  }, [scrollToBottom]);

  /** 取消正在进行的对话 */
  const handleCancel = useCallback(() => {
    abortControllerRef.current?.abort();
  }, []);

  const handleSubmit = async () => {
    const q = query.trim();
    if (!q || loading) return;

    const userMsg: ChatMessage = { role: "user", content: q, timestamp: new Date() };
    const assistantMsg: ChatMessage = {
      role: "assistant",
      content: "",
      response: undefined,
      timestamp: new Date(),
      streaming: true,
    };

    // 重置累积内容
    accContentRef.current = "";
    // 创建新的 AbortController 用于取消
    const abortController = new AbortController();
    abortControllerRef.current = abortController;
    setMessages((prev) => [...prev, userMsg, assistantMsg]);
    setQuery("");
    setLoading(true);

    let meta: AiQueryResponse | null = null;
    let streamError: string | null = null;
    let cancelled = false;

    try {
      const res = await fetch(`${SSE_BASE}/api/ai/query-stream`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ query: q }),
        signal: abortController.signal,
      });

      if (!res.ok) {
        const text = await res.text();
        throw new Error(text || `Request failed with status ${res.status}`);
      }

      const reader = res.body!.getReader();
      const decoder = new TextDecoder();
      let buffer = "";

      // eslint-disable-next-line no-constant-condition
      while (true) {
        const { done, value } = await reader.read();

        // 即使 done=true，也要把残留的 buffer 数据处理完
        // （最后一个 SSE 事件可能没有尾部 \n\n，留在 buffer 里）
        if (done) {
          buffer += decoder.decode(); // flush decoder
        } else {
          buffer += decoder.decode(value, { stream: true });
        }

        const parts = buffer.split("\n\n");
        buffer = done ? "" : (parts.pop() ?? "");

        let shouldBreak = false;

        for (const block of parts) {
          if (!block.trim()) continue;

          let eventType = "";
          let data = "";
          for (const line of block.split("\n")) {
            if (line.startsWith("event:")) eventType = line.slice(6).trim();
            else if (line.startsWith("data:")) data = line.slice(5).trim();
          }

          if (eventType === "status") continue;

          if (eventType === "sources") {
            try {
              const parsed = JSON.parse(data) as SourceReference[];
              setMessages((prev) =>
                prev.map((msg, i) =>
                  i === prev.length - 1
                    ? { ...msg, sources: parsed }
                    : msg
                )
              );
            } catch { /* ignore */ }
            continue;
          }

          if (eventType === "meta") {
            try {
              meta = JSON.parse(data) as AiQueryResponse;
              setMessages((prev) =>
                prev.map((msg, i) =>
                  i === prev.length - 1
                    ? { ...msg, response: meta ? { ...meta, summary: "" } : undefined }
                    : msg
                )
              );
            } catch { /* ignore */ }
            continue;
          }

          if (eventType === "done") {
            // done 事件带完整耗时 {"elapsed_ms": ...}
            // ⚠️ 必须同时更新局部变量 meta，否则 stream 循环结束后的
            // 最终 setMessages 会用 meta（只含 decide 耗时）覆盖掉这里的更新
            try {
              const doneData = JSON.parse(data) as { elapsed_ms?: number };
              if (doneData.elapsed_ms != null && meta) {
                meta.elapsed_ms = doneData.elapsed_ms;
              }
            } catch { /* data 可能为空，忽略 */ }
            shouldBreak = true; break;
          }

          if (eventType === "error") {
            streamError = data;
            shouldBreak = true;
            break;
          }

          // 🔑 默认 message 事件：直接写 DOM，不走 React
          if (data) {
            accContentRef.current += data;
            // 第一个 token：隐藏 placeholder
            const ph = streamingPlaceholderRef.current;
            if (ph && ph.style.display !== "none") {
              ph.style.display = "none";
            }
            const el = streamingTextRef.current;
            if (el) {
              // 直接操作 DOM textContent — 零开销，无 React diff
              el.textContent = accContentRef.current;
            }
            // rAF 节流滚动
            scheduleScroll();
          }
        }

        if (shouldBreak || done) break;
      }
    } catch (e) {
      if (abortController.signal.aborted) {
        cancelled = true;
      } else if (!streamError) {
        const raw = String(e);
        let friendly = "抱歉，AI 服务暂时不可用，请稍后再试。";
        if (raw.includes("500")) {
          friendly = "抱歉，AI 模型服务出了点问题，可能正在重启中，请稍后再试 🔧";
        } else if (raw.includes("timeout") || raw.includes("Timeout") || raw.includes("ETIMEDOUT")) {
          friendly = "请求超时了，AI 模型可能正在加载中，请稍等片刻后重试 ⏳";
        } else if (raw.includes("Failed to fetch") || raw.includes("ECONNREFUSED")) {
          friendly = "无法连接到后端服务，请确认服务是否已启动 🔌";
        }
        streamError = friendly;
      }
    } finally {
      setLoading(false);
      abortControllerRef.current = null;
      // 取消未执行的 rAF
      if (rafIdRef.current) {
        cancelAnimationFrame(rafIdRef.current);
        rafIdRef.current = 0;
      }
    }

    // 🔑 流结束：一次性将最终内容同步到 React 状态
    const finalContent = accContentRef.current;
    setMessages((prev) =>
      prev.map((msg, i) => {
        if (i !== prev.length - 1) return msg;
        if (streamError) {
          return { ...msg, content: streamError, streaming: false };
        }
        // 用户取消或正常结束：保留已累积的内容
        return {
          ...msg,
          content: finalContent || meta?.summary || "",
          response: meta
            ? { ...meta, summary: finalContent || meta.summary }
            : undefined,
          streaming: false,
          cancelled,
        };
      })
    );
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
            <span
              className={cn(
                "flex items-center gap-1",
                status.available ? "text-success" : "text-destructive"
              )}
            >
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
            className={cn(
              "flex gap-3",
              msg.role === "user" ? "justify-end" : "justify-start"
            )}
          >
            {msg.role === "assistant" && (
              <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-full bg-primary/10">
                {msg.streaming ? (
                  <Loader2 size={16} className="animate-spin text-primary" />
                ) : (
                  <Bot size={16} className="text-primary" />
                )}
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
              {/* 消息正文 */}
              {msg.role === "assistant" && msg.streaming ? (
                /* 🔑 流式阶段：用 ref 直接操作 DOM 文本，跳过 React 渲染 */
                <p className="whitespace-pre-wrap text-sm leading-relaxed">
                  {/* placeholder：第一个 token 到达前显示 */}
                  <span ref={streamingPlaceholderRef} className="text-muted-foreground">
                    {msg.response ? "正在生成回答..." : "思考中..."}
                  </span>
                  <span ref={streamingTextRef} />
                  <span className="ml-0.5 animate-pulse">▊</span>
                </p>
              ) : msg.content ? (
                <p className="whitespace-pre-wrap text-sm leading-relaxed">
                  {msg.content}
                </p>
              ) : null}

              {/* 源文件引用卡片 — RAG 检索到的引用 */}
              {msg.sources && msg.sources.length > 0 && !msg.streaming && (
                <SourceReferences sources={msg.sources} />
              )}

              {/* Action detail — 查询完成后显示 */}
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

              {/* Meta — 流式结束后显示 */}
              {msg.role === "assistant" && !msg.streaming && (msg.response || msg.cancelled) && (
                <div className="mt-2 flex items-center gap-3 text-xs text-muted-foreground">
                  {msg.response && (
                    <>
                      <span className="flex items-center gap-1">
                        <Clock size={10} />
                        {formatMs(msg.response.elapsed_ms)}
                      </span>
                      {msg.response.tokens_used != null && (
                        <span>{msg.response.tokens_used} tokens</span>
                      )}
                    </>
                  )}
                  {msg.cancelled && (
                    <span className="flex items-center gap-1 text-muted-foreground/70">
                      <Square size={10} />
                      已停止生成
                    </span>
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
      </div>

      {/* Input */}
      <div className="mt-4 flex gap-2">
        <input
          type="text"
          placeholder="输入你的问题..."
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onCompositionStart={() => { isComposingRef.current = true; }}
          onCompositionEnd={() => { isComposingRef.current = false; }}
          onKeyDown={(e) => e.key === "Enter" && !e.shiftKey && !isComposingRef.current && handleSubmit()}
          disabled={loading}
          className="flex-1 rounded-xl border border-border bg-card px-4 py-3 text-sm placeholder:text-muted-foreground focus:border-primary focus:outline-none focus:ring-1 focus:ring-primary disabled:opacity-50"
        />
        {loading ? (
          <button
            onClick={handleCancel}
            className="inline-flex items-center justify-center rounded-xl bg-destructive px-4 py-3 text-destructive-foreground transition-colors hover:bg-destructive/90"
            title="停止生成"
          >
            <Square size={18} />
          </button>
        ) : (
          <button
            onClick={handleSubmit}
            disabled={!query.trim()}
            className="inline-flex items-center justify-center rounded-xl bg-primary px-4 py-3 text-primary-foreground transition-colors hover:bg-primary/90 disabled:opacity-50"
          >
            <Send size={18} />
          </button>
        )}
      </div>
    </div>
  );
}

// ── 源引用图标映射 ──────────────────────────────────────────────────────────
function sourceTypeIcon(sourceType: string) {
  switch (sourceType.toLowerCase()) {
    case "email":
      return <Mail size={14} className="text-blue-500" />;
    case "document":
      return <FileText size={14} className="text-orange-500" />;
    case "image":
      return <Image size={14} className="text-purple-500" />;
    case "csv":
      return <FileSpreadsheet size={14} className="text-green-500" />;
    case "json":
      return <Database size={14} className="text-yellow-500" />;
    default:
      return <Table2 size={14} className="text-muted-foreground" />;
  }
}

function sourceTypeLabel(sourceType: string): string {
  switch (sourceType.toLowerCase()) {
    case "email": return "邮件";
    case "document": return "文档";
    case "image": return "图片";
    case "csv": return "CSV";
    case "json": return "JSON";
    case "text": return "文本";
    default: return sourceType;
  }
}

// ── SourceReferences 组件 ───────────────────────────────────────────────────
function SourceReferences({ sources }: { sources: SourceReference[] }) {
  const [expandedIdx, setExpandedIdx] = useState<number | null>(null);

  return (
    <div className="mt-3 border-t border-border pt-3">
      <p className="mb-2 flex items-center gap-1.5 text-xs font-medium text-muted-foreground">
        <Database size={12} />
        引用来源 ({sources.length})
      </p>
      <div className="space-y-1.5">
        {sources.map((src, idx) => {
          const isExpanded = expandedIdx === idx;
          let parsedMeta: Record<string, unknown> = {};
          try { parsedMeta = JSON.parse(src.metadata); } catch { /* ignore */ }

          return (
            <div
              key={`src-${idx}-${src.source_id}-${src.chunk_index}`}
              className="rounded-lg border border-border bg-background/60 text-xs transition-colors hover:bg-muted/40"
            >
              {/* Header row: 点击展开/折叠 */}
              <button
                type="button"
                className="flex w-full items-center gap-2 px-3 py-2 text-left"
                onClick={() => setExpandedIdx(isExpanded ? null : idx)}
              >
                {sourceTypeIcon(src.source_type)}
                <span className="flex-1 truncate font-medium">
                  {src.title || "未命名"}
                </span>
                <span className="shrink-0 rounded bg-primary/10 px-1.5 py-0.5 text-[10px] text-primary">
                  {sourceTypeLabel(src.source_type)}
                </span>
                <span className="shrink-0 text-[10px] text-muted-foreground">
                  {(src.score * 100).toFixed(0)}%
                </span>
                {isExpanded ? (
                  <ChevronDown size={12} className="shrink-0 text-muted-foreground" />
                ) : (
                  <ChevronRight size={12} className="shrink-0 text-muted-foreground" />
                )}
              </button>

              {/* 展开的引用内容 */}
              {isExpanded && (
                <div className="border-t border-border px-3 py-2">
                  <p className="whitespace-pre-wrap text-xs leading-relaxed text-foreground/80">
                    {src.text}
                  </p>
                  {/* 邮件特有元数据 */}
                  {src.source_type === "email" && parsedMeta.from && (
                    <div className="mt-2 space-y-0.5 text-[10px] text-muted-foreground">
                      {parsedMeta.from && <p>发件人: {String(parsedMeta.from)}</p>}
                      {parsedMeta.to && <p>收件人: {String(parsedMeta.to)}</p>}
                      {parsedMeta.date && <p>日期: {String(parsedMeta.date)}</p>}
                      {parsedMeta.subject && <p>主题: {String(parsedMeta.subject)}</p>}
                    </div>
                  )}
                </div>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}
