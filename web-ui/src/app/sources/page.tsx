"use client";

import { useEffect, useState, useCallback } from "react";
import {
  Database,
  FileSpreadsheet,
  FileJson,
  Trash2,
  Plus,
  RefreshCw,
  ChevronDown,
  ChevronRight,
  Loader2,
} from "lucide-react";
import { toast } from "sonner";
import {
  listSources,
  ingestCsv,
  ingestJson,
  removeSource,
  type Source,
} from "@/lib/api";
import { cn, formatBytes, formatDate } from "@/lib/utils";

export default function SourcesPage() {
  const [sources, setSources] = useState<Source[]>([]);
  const [loading, setLoading] = useState(true);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [showImport, setShowImport] = useState(false);
  const [importType, setImportType] = useState<"csv" | "json">("csv");
  const [filePath, setFilePath] = useState("");
  const [tableName, setTableName] = useState("");
  const [importing, setImporting] = useState(false);

  const refresh = useCallback(async () => {
    setLoading(true);
    try {
      const res = await listSources();
      setSources(res.sources);
    } catch (e) {
      toast.error("获取数据源失败", { description: String(e) });
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => { refresh(); }, [refresh]);

  const toggleExpand = (id: string) => {
    setExpanded((prev) => {
      const next = new Set(prev);
      next.has(id) ? next.delete(id) : next.add(id);
      return next;
    });
  };

  const handleDelete = async (tableName: string) => {
    if (!confirm(`确定删除数据源 "${tableName}"？`)) return;
    try {
      await removeSource(tableName);
      toast.success(`"${tableName}" 已删除`);
      refresh();
    } catch (e) {
      toast.error("删除失败", { description: String(e) });
    }
  };

  const handleImport = async () => {
    if (!filePath.trim()) {
      toast.error("请输入文件路径");
      return;
    }
    setImporting(true);
    try {
      const body = {
        file_path: filePath.trim(),
        ...(tableName.trim() && { table_name: tableName.trim() }),
      };
      const res = importType === "csv" ? await ingestCsv(body) : await ingestJson(body);
      toast.success(res.message);
      setFilePath("");
      setTableName("");
      setShowImport(false);
      refresh();
    } catch (e) {
      toast.error("导入失败", { description: String(e) });
    } finally {
      setImporting(false);
    }
  };

  const typeIcon = (type: string) => {
    if (type === "csv") return <FileSpreadsheet size={16} className="text-success" />;
    if (type === "json" || type === "ndjson") return <FileJson size={16} className="text-accent" />;
    return <Database size={16} className="text-muted-foreground" />;
  };

  return (
    <div className="space-y-6">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="text-2xl font-bold">数据源管理</h1>
          <p className="mt-1 text-sm text-muted-foreground">
            管理已导入的 CSV、JSON 数据表
          </p>
        </div>
        <div className="flex gap-2">
          <button
            onClick={refresh}
            className="inline-flex items-center gap-2 rounded-lg border border-border bg-card px-4 py-2 text-sm font-medium transition-colors hover:bg-muted"
          >
            <RefreshCw size={16} className={loading ? "animate-spin" : ""} />
            刷新
          </button>
          <button
            onClick={() => setShowImport(!showImport)}
            className="inline-flex items-center gap-2 rounded-lg bg-primary px-4 py-2 text-sm font-medium text-primary-foreground transition-colors hover:bg-primary/90"
          >
            <Plus size={16} />
            导入数据
          </button>
        </div>
      </div>

      {/* Import form */}
      {showImport && (
        <div className="rounded-xl border border-border bg-card p-5 shadow-sm">
          <h3 className="mb-4 text-sm font-semibold">导入新数据源</h3>
          <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
            {/* Type selector */}
            <div>
              <label className="mb-1.5 block text-xs font-medium text-muted-foreground">
                类型
              </label>
              <div className="flex rounded-lg border border-border">
                <button
                  onClick={() => setImportType("csv")}
                  className={cn(
                    "flex-1 rounded-l-lg px-3 py-2 text-sm font-medium transition-colors",
                    importType === "csv"
                      ? "bg-primary text-primary-foreground"
                      : "hover:bg-muted"
                  )}
                >
                  CSV
                </button>
                <button
                  onClick={() => setImportType("json")}
                  className={cn(
                    "flex-1 rounded-r-lg px-3 py-2 text-sm font-medium transition-colors",
                    importType === "json"
                      ? "bg-primary text-primary-foreground"
                      : "hover:bg-muted"
                  )}
                >
                  JSON
                </button>
              </div>
            </div>

            {/* File path */}
            <div className="sm:col-span-2">
              <label className="mb-1.5 block text-xs font-medium text-muted-foreground">
                文件路径（服务器端绝对路径）
              </label>
              <input
                type="text"
                placeholder="/path/to/data.csv"
                value={filePath}
                onChange={(e) => setFilePath(e.target.value)}
                className="w-full rounded-lg border border-border bg-background px-3 py-2 text-sm font-mono placeholder:text-muted-foreground focus:border-primary focus:outline-none focus:ring-1 focus:ring-primary"
              />
            </div>

            {/* Table name */}
            <div>
              <label className="mb-1.5 block text-xs font-medium text-muted-foreground">
                表名（可选）
              </label>
              <input
                type="text"
                placeholder="自动从文件名推导"
                value={tableName}
                onChange={(e) => setTableName(e.target.value)}
                className="w-full rounded-lg border border-border bg-background px-3 py-2 text-sm placeholder:text-muted-foreground focus:border-primary focus:outline-none focus:ring-1 focus:ring-primary"
              />
            </div>
          </div>

          <div className="mt-4 flex justify-end gap-2">
            <button
              onClick={() => setShowImport(false)}
              className="rounded-lg border border-border px-4 py-2 text-sm font-medium transition-colors hover:bg-muted"
            >
              取消
            </button>
            <button
              onClick={handleImport}
              disabled={importing}
              className="inline-flex items-center gap-2 rounded-lg bg-primary px-4 py-2 text-sm font-medium text-primary-foreground transition-colors hover:bg-primary/90 disabled:opacity-50"
            >
              {importing && <Loader2 size={14} className="animate-spin" />}
              导入
            </button>
          </div>
        </div>
      )}

      {/* Sources list */}
      {loading && sources.length === 0 ? (
        <div className="flex items-center justify-center py-20 text-muted-foreground">
          <Loader2 className="mr-2 animate-spin" size={20} />
          加载中...
        </div>
      ) : sources.length === 0 ? (
        <div className="rounded-xl border border-dashed border-border py-20 text-center text-muted-foreground">
          <Database size={40} className="mx-auto mb-3 opacity-40" />
          <p className="text-sm">暂无数据源，点击上方"导入数据"开始</p>
        </div>
      ) : (
        <div className="space-y-2">
          {sources.map((src) => {
            const isOpen = expanded.has(src.id);
            return (
              <div
                key={src.id}
                className="rounded-xl border border-border bg-card shadow-sm"
              >
                {/* Row header */}
                <div
                  className="flex cursor-pointer items-center gap-3 px-5 py-3.5"
                  onClick={() => toggleExpand(src.id)}
                >
                  {isOpen ? (
                    <ChevronDown size={16} className="text-muted-foreground" />
                  ) : (
                    <ChevronRight size={16} className="text-muted-foreground" />
                  )}
                  {typeIcon(src.source_type)}
                  <span className="font-mono text-sm font-semibold">
                    {src.table_name}
                  </span>
                  <span className="rounded-full bg-muted px-2 py-0.5 text-xs text-muted-foreground uppercase">
                    {src.source_type}
                  </span>
                  <span className="ml-auto hidden text-xs text-muted-foreground sm:block">
                    {src.row_count.toLocaleString()} 行 · {formatBytes(src.file_size_bytes)} · {formatDate(src.created_at)}
                  </span>
                  <button
                    onClick={(e) => {
                      e.stopPropagation();
                      handleDelete(src.table_name);
                    }}
                    className="rounded-md p-1.5 text-muted-foreground transition-colors hover:bg-destructive/10 hover:text-destructive"
                  >
                    <Trash2 size={15} />
                  </button>
                </div>

                {/* Expanded: column details */}
                {isOpen && (
                  <div className="border-t border-border px-5 py-4">
                    <p className="mb-2 text-xs font-medium text-muted-foreground uppercase tracking-wide">
                      字段列表 ({src.columns.length})
                    </p>
                    <div className="overflow-x-auto">
                      <table className="w-full text-left text-sm">
                        <thead>
                          <tr className="border-b border-border text-xs text-muted-foreground">
                            <th className="pb-2 pr-4 font-medium">名称</th>
                            <th className="pb-2 pr-4 font-medium">类型</th>
                            <th className="pb-2 font-medium">可空</th>
                          </tr>
                        </thead>
                        <tbody>
                          {src.columns.map((col) => (
                            <tr key={col.name} className="border-b border-border/50 last:border-0">
                              <td className="py-1.5 pr-4 font-mono text-xs">{col.name}</td>
                              <td className="py-1.5 pr-4">
                                <span className="rounded bg-muted px-1.5 py-0.5 font-mono text-xs">
                                  {col.data_type}
                                </span>
                              </td>
                              <td className="py-1.5 text-xs">
                                {col.nullable ? "是" : "否"}
                              </td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </div>
                    <p className="mt-3 text-xs text-muted-foreground">
                      路径: <code className="font-mono">{src.file_path}</code>
                    </p>
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
