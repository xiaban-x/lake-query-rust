"use client";

import { useState } from "react";
import {
  Search,
  Loader2,
  Clock,
  FileText,
  Hash,
  SlidersHorizontal,
} from "lucide-react";
import { toast } from "sonner";
import { semanticSearch, type SearchHit, type SearchResult } from "@/lib/api";
import { formatMs, cn } from "@/lib/utils";

export default function SearchPage() {
  const [query, setQuery] = useState("");
  const [topK, setTopK] = useState(10);
  const [sourceType, setSourceType] = useState("");
  const [threshold, setThreshold] = useState(0.5);
  const [showFilters, setShowFilters] = useState(false);
  const [result, setResult] = useState<SearchResult | null>(null);
  const [loading, setLoading] = useState(false);

  const handleSearch = async () => {
    const q = query.trim();
    if (!q) return;
    setLoading(true);
    setResult(null);
    try {
      const res = await semanticSearch({
        query: q,
        top_k: topK,
        ...(sourceType && { source_type: sourceType }),
        threshold,
      });
      setResult(res);
    } catch (e) {
      toast.error("搜索失败", { description: String(e) });
    } finally {
      setLoading(false);
    }
  };

  const scoreColor = (score: number) => {
    if (score >= 0.8) return "text-success";
    if (score >= 0.6) return "text-warning";
    return "text-muted-foreground";
  };

  return (
    <div className="space-y-6">
      {/* Header */}
      <div>
        <h1 className="text-2xl font-bold">语义搜索</h1>
        <p className="mt-1 text-sm text-muted-foreground">
          基于向量相似度的语义搜索，找到语义最相关的内容片段
        </p>
      </div>

      {/* Search bar */}
      <div className="space-y-3">
        <div className="flex gap-2">
          <div className="relative flex-1">
            <Search
              size={16}
              className="absolute left-3 top-1/2 -translate-y-1/2 text-muted-foreground"
            />
            <input
              type="text"
              placeholder="输入搜索内容..."
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && handleSearch()}
              className="w-full rounded-xl border border-border bg-card py-3 pl-10 pr-4 text-sm placeholder:text-muted-foreground focus:border-primary focus:outline-none focus:ring-1 focus:ring-primary"
            />
          </div>
          <button
            onClick={() => setShowFilters(!showFilters)}
            className={cn(
              "inline-flex items-center gap-2 rounded-xl border border-border px-4 py-3 text-sm transition-colors",
              showFilters ? "bg-primary/10 text-primary" : "hover:bg-muted"
            )}
          >
            <SlidersHorizontal size={16} />
          </button>
          <button
            onClick={handleSearch}
            disabled={loading || !query.trim()}
            className="inline-flex items-center gap-2 rounded-xl bg-primary px-6 py-3 text-sm font-medium text-primary-foreground transition-colors hover:bg-primary/90 disabled:opacity-50"
          >
            {loading ? <Loader2 size={16} className="animate-spin" /> : <Search size={16} />}
            搜索
          </button>
        </div>

        {/* Filters */}
        {showFilters && (
          <div className="grid gap-4 rounded-xl border border-border bg-card p-4 sm:grid-cols-3">
            <div>
              <label className="mb-1.5 block text-xs font-medium text-muted-foreground">
                返回条数 (top_k)
              </label>
              <input
                type="number"
                min={1}
                max={100}
                value={topK}
                onChange={(e) => setTopK(Number(e.target.value))}
                className="w-full rounded-lg border border-border bg-background px-3 py-2 text-sm focus:border-primary focus:outline-none focus:ring-1 focus:ring-primary"
              />
            </div>
            <div>
              <label className="mb-1.5 block text-xs font-medium text-muted-foreground">
                数据源类型
              </label>
              <input
                type="text"
                placeholder="如 text, email, image..."
                value={sourceType}
                onChange={(e) => setSourceType(e.target.value)}
                className="w-full rounded-lg border border-border bg-background px-3 py-2 text-sm placeholder:text-muted-foreground focus:border-primary focus:outline-none focus:ring-1 focus:ring-primary"
              />
            </div>
            <div>
              <label className="mb-1.5 block text-xs font-medium text-muted-foreground">
                相似度阈值 ({threshold.toFixed(2)})
              </label>
              <input
                type="range"
                min={0}
                max={1}
                step={0.05}
                value={threshold}
                onChange={(e) => setThreshold(Number(e.target.value))}
                className="mt-2 w-full accent-primary"
              />
            </div>
          </div>
        )}
      </div>

      {/* Results */}
      {result && (
        <div className="space-y-3">
          <div className="flex items-center gap-4 text-xs text-muted-foreground">
            <span>
              找到 <strong className="text-foreground">{result.total}</strong> 条结果
            </span>
            <span className="flex items-center gap-1">
              <Clock size={12} />
              {formatMs(result.elapsed_ms)}
            </span>
          </div>

          {result.hits.length === 0 ? (
            <div className="rounded-xl border border-dashed border-border py-16 text-center text-sm text-muted-foreground">
              未找到匹配结果，试试调整搜索词或降低相似度阈值
            </div>
          ) : (
            <div className="space-y-3">
              {result.hits.map((hit, i) => (
                <HitCard key={hit.id} hit={hit} rank={i + 1} scoreColor={scoreColor} />
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function HitCard({
  hit,
  rank,
  scoreColor,
}: {
  hit: SearchHit;
  rank: number;
  scoreColor: (s: number) => string;
}) {
  const [expanded, setExpanded] = useState(false);

  return (
    <div className="rounded-xl border border-border bg-card p-4 shadow-sm transition-shadow hover:shadow-md">
      <div className="flex items-start gap-3">
        {/* Rank badge */}
        <div className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full bg-muted text-xs font-bold">
          {rank}
        </div>

        <div className="min-w-0 flex-1">
          {/* Title + meta row */}
          <div className="mb-2 flex flex-wrap items-center gap-2">
            {hit.title && (
              <span className="text-sm font-semibold">{hit.title}</span>
            )}
            <span
              className={cn(
                "rounded-full bg-muted px-2 py-0.5 font-mono text-xs font-medium",
                scoreColor(hit.score)
              )}
            >
              {(hit.score * 100).toFixed(1)}%
            </span>
            <span className="rounded-full bg-muted px-2 py-0.5 text-xs text-muted-foreground uppercase">
              {hit.source_type}
            </span>
            <span className="flex items-center gap-1 text-xs text-muted-foreground">
              <Hash size={10} />
              chunk {hit.chunk_index}
            </span>
          </div>

          {/* Text preview */}
          <p
            className={cn(
              "text-sm leading-relaxed",
              !expanded && "line-clamp-3"
            )}
          >
            {hit.text}
          </p>
          {hit.text.length > 200 && (
            <button
              onClick={() => setExpanded(!expanded)}
              className="mt-1 text-xs text-primary hover:underline"
            >
              {expanded ? "收起" : "展开全文"}
            </button>
          )}

          {/* Vector ID */}
          <div className="mt-2 flex items-center gap-2 text-xs text-muted-foreground">
            <span className="font-mono text-primary/70" title="向量 UUID (Qdrant Point ID)">
              ID: {hit.id}
            </span>
          </div>

          {/* Source info */}
          <div className="flex items-center gap-2 text-xs text-muted-foreground">
            <FileText size={12} />
            <span className="truncate font-mono">{hit.file_path || hit.source_id}</span>
          </div>
        </div>
      </div>
    </div>
  );
}
