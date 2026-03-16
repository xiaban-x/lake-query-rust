"use client";

import { useEffect, useState } from "react";
import {
  Database,
  Search,
  Sparkles,
  Activity,
  Server,
  HardDrive,
  CheckCircle2,
  XCircle,
  Loader2,
} from "lucide-react";
import {
  getHealth,
  getVectorStatus,
  getAiStatus,
  listSources,
  type HealthResponse,
  type VectorStatusResponse,
  type AiStatusResponse,
  type SourceListResponse,
} from "@/lib/api";
import { formatBytes } from "@/lib/utils";

interface StatusCardProps {
  title: string;
  icon: React.ReactNode;
  status: "loading" | "ok" | "error";
  children: React.ReactNode;
}

function StatusCard({ title, icon, status, children }: StatusCardProps) {
  return (
    <div className="rounded-xl border border-border bg-card p-5 shadow-sm">
      <div className="mb-3 flex items-center justify-between">
        <div className="flex items-center gap-2.5">
          <div className="flex h-9 w-9 items-center justify-center rounded-lg bg-primary/10 text-primary">
            {icon}
          </div>
          <h3 className="text-sm font-semibold">{title}</h3>
        </div>
        {status === "loading" && (
          <Loader2 size={16} className="animate-spin text-muted-foreground" />
        )}
        {status === "ok" && (
          <CheckCircle2 size={16} className="text-success" />
        )}
        {status === "error" && <XCircle size={16} className="text-destructive" />}
      </div>
      <div className="space-y-1.5 text-sm">{children}</div>
    </div>
  );
}

function StatNumber({ label, value }: { label: string; value: string | number }) {
  return (
    <div className="flex items-center justify-between">
      <span className="text-muted-foreground">{label}</span>
      <span className="font-mono font-medium">{value}</span>
    </div>
  );
}

export default function DashboardPage() {
  const [health, setHealth] = useState<HealthResponse | null>(null);
  const [vectorStatus, setVectorStatus] = useState<VectorStatusResponse | null>(null);
  const [aiStatus, setAiStatus] = useState<AiStatusResponse | null>(null);
  const [sources, setSources] = useState<SourceListResponse | null>(null);
  const [errors, setErrors] = useState<Record<string, string>>({});

  useEffect(() => {
    getHealth()
      .then(setHealth)
      .catch((e) => setErrors((p) => ({ ...p, health: e.message })));
    getVectorStatus()
      .then(setVectorStatus)
      .catch((e) => setErrors((p) => ({ ...p, vector: e.message })));
    getAiStatus()
      .then(setAiStatus)
      .catch((e) => setErrors((p) => ({ ...p, ai: e.message })));
    listSources()
      .then(setSources)
      .catch((e) => setErrors((p) => ({ ...p, sources: e.message })));
  }, []);

  const totalSize = sources?.sources.reduce((s, src) => s + src.file_size_bytes, 0) ?? 0;
  const totalRows = sources?.sources.reduce((s, src) => s + src.row_count, 0) ?? 0;

  return (
    <div className="space-y-6">
      {/* Header */}
      <div>
        <h1 className="text-2xl font-bold">系统概览</h1>
        <p className="mt-1 text-sm text-muted-foreground">
          Lake Query 引擎运行状态与数据统计
        </p>
      </div>

      {/* Stats row */}
      <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <div className="rounded-xl border border-border bg-card p-5 shadow-sm">
          <div className="flex items-center gap-2 text-muted-foreground">
            <Database size={16} />
            <span className="text-xs font-medium uppercase tracking-wide">数据源</span>
          </div>
          <p className="mt-2 text-3xl font-bold">{sources?.total ?? "—"}</p>
        </div>
        <div className="rounded-xl border border-border bg-card p-5 shadow-sm">
          <div className="flex items-center gap-2 text-muted-foreground">
            <HardDrive size={16} />
            <span className="text-xs font-medium uppercase tracking-wide">存储空间</span>
          </div>
          <p className="mt-2 text-3xl font-bold">{sources ? formatBytes(totalSize) : "—"}</p>
        </div>
        <div className="rounded-xl border border-border bg-card p-5 shadow-sm">
          <div className="flex items-center gap-2 text-muted-foreground">
            <Activity size={16} />
            <span className="text-xs font-medium uppercase tracking-wide">总行数</span>
          </div>
          <p className="mt-2 text-3xl font-bold">{sources ? totalRows.toLocaleString() : "—"}</p>
        </div>
        <div className="rounded-xl border border-border bg-card p-5 shadow-sm">
          <div className="flex items-center gap-2 text-muted-foreground">
            <Search size={16} />
            <span className="text-xs font-medium uppercase tracking-wide">向量数</span>
          </div>
          <p className="mt-2 text-3xl font-bold">
            {vectorStatus?.vector_count?.toLocaleString() ?? "—"}
          </p>
        </div>
      </div>

      {/* Service status cards */}
      <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
        {/* Engine */}
        <StatusCard
          title="查询引擎"
          icon={<Server size={18} />}
          status={health ? "ok" : errors.health ? "error" : "loading"}
        >
          {health ? (
            <>
              <StatNumber label="状态" value={health.status} />
              <StatNumber label="版本" value={health.version} />
            </>
          ) : errors.health ? (
            <p className="text-destructive text-xs">{errors.health}</p>
          ) : (
            <p className="text-muted-foreground">连接中...</p>
          )}
        </StatusCard>

        {/* Vector */}
        <StatusCard
          title="向量引擎"
          icon={<Search size={18} />}
          status={
            vectorStatus
              ? vectorStatus.available
                ? "ok"
                : "error"
              : errors.vector
                ? "error"
                : "loading"
          }
        >
          {vectorStatus ? (
            <>
              <StatNumber
                label="状态"
                value={vectorStatus.available ? "在线" : "离线"}
              />
              <StatNumber label="Embedding" value={vectorStatus.embedding_provider} />
              <StatNumber
                label="向量数"
                value={vectorStatus.vector_count?.toLocaleString() ?? "N/A"}
              />
            </>
          ) : errors.vector ? (
            <p className="text-destructive text-xs">{errors.vector}</p>
          ) : (
            <p className="text-muted-foreground">连接中...</p>
          )}
        </StatusCard>

        {/* AI */}
        <StatusCard
          title="AI 规划器"
          icon={<Sparkles size={18} />}
          status={
            aiStatus
              ? aiStatus.available
                ? "ok"
                : "error"
              : errors.ai
                ? "error"
                : "loading"
          }
        >
          {aiStatus ? (
            <>
              <StatNumber
                label="状态"
                value={aiStatus.available ? "在线" : "离线"}
              />
              <StatNumber label="LLM" value={aiStatus.llm_model || "N/A"} />
              <StatNumber
                label="向量搜索"
                value={aiStatus.vector_search_available ? "可用" : "不可用"}
              />
            </>
          ) : errors.ai ? (
            <p className="text-destructive text-xs">{errors.ai}</p>
          ) : (
            <p className="text-muted-foreground">连接中...</p>
          )}
        </StatusCard>
      </div>
    </div>
  );
}
