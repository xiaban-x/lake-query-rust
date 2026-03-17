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
  Mail,
} from "lucide-react";
import { toast } from "sonner";
import {
  listSources,
  ingestCsv,
  ingestJson,
  ingestEmail,
  getSourceIngestStatus,
  removeSource,
  type Source,
  type IngestTask,
} from "@/lib/api";
import { cn, formatBytes, formatDate } from "@/lib/utils";

export default function SourcesPage() {
  const [sources, setSources] = useState<Source[]>([]);
  const [loading, setLoading] = useState(true);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [showImport, setShowImport] = useState(false);
  const [importType, setImportType] = useState<"csv" | "json" | "email">("csv");
  const [filePath, setFilePath] = useState("");
  const [tableName, setTableName] = useState("");
  // Email import fields
  const [emailHost, setEmailHost] = useState("");
  const [emailUser, setEmailUser] = useState("");
  const [emailPassword, setEmailPassword] = useState("");
  const [emailMailbox, setEmailMailbox] = useState("INBOX");
  const [emailMax, setEmailMax] = useState(50);
  const [importing, setImporting] = useState(false);
  // Email import polling state
  const [emailTask, setEmailTask] = useState<IngestTask | null>(null);
  const [emailPolling, setEmailPolling] = useState(false);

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
    setImporting(true);
    try {
      if (importType === "email") {
        // Email import - async with polling
        if (!emailHost.trim() || !emailUser.trim() || !emailPassword.trim() || !tableName.trim()) {
          toast.error("请填写所有必填字段（服务器、用户名、密码、表名）");
          setImporting(false);
          return;
        }
        const res = await ingestEmail({
          host: emailHost.trim(),
          username: emailUser.trim(),
          password: emailPassword.trim(),
          mailbox: emailMailbox.trim() || "INBOX",
          source_name: tableName.trim(),
          max_emails: emailMax,
        });
        toast.success("邮件导入已启动，正在后台处理...");
        
        // Start polling
        setEmailPolling(true);
        const sourceName = tableName.trim();
        
        // Reset form
        setFilePath("");
        setTableName("");
        setEmailHost("");
        setEmailUser("");
        setEmailPassword("");
        setEmailMailbox("INBOX");
        setEmailMax(50);
        setShowImport(false);
        
        // Polling function
        const pollStatus = async () => {
          try {
            const statusRes = await getSourceIngestStatus(sourceName);
            setEmailTask(statusRes.task);
            
            if (statusRes.task.status === "completed") {
              setEmailPolling(false);
              toast.success(`邮件导入完成：${statusRes.task.parsed_count} 封已处理，${statusRes.task.vectorized_count} 个向量`);
              refresh();
            } else if (statusRes.task.status === "failed") {
              setEmailPolling(false);
              toast.error(`导入失败: ${statusRes.task.error}`);
              refresh();
            } else {
              // Continue polling
              setTimeout(pollStatus, 2000);
            }
          } catch (e) {
            console.error("Polling error:", e);
            setTimeout(pollStatus, 2000);
          }
        };
        
        pollStatus();
        setImporting(false);
        return;
      } else {
        // CSV/JSON import
        if (!filePath.trim()) {
          toast.error("请输入文件路径");
          setImporting(false);
          return;
        }
        const body = {
          file_path: filePath.trim(),
          ...(tableName.trim() && { table_name: tableName.trim() }),
        };
        const res = importType === "csv" ? await ingestCsv(body) : await ingestJson(body);
        toast.success(res.message);
        // Reset form
        setFilePath("");
        setTableName("");
        setShowImport(false);
        refresh();
      }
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
            管理已导入的 CSV、JSON、邮件数据源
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
                    "flex-1 rounded-l-lg px-2 py-2 text-xs font-medium transition-colors",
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
                    "flex-1 px-2 py-2 text-xs font-medium transition-colors",
                    importType === "json"
                      ? "bg-primary text-primary-foreground"
                      : "hover:bg-muted"
                  )}
                >
                  JSON
                </button>
                <button
                  onClick={() => setImportType("email")}
                  className={cn(
                    "flex-1 rounded-r-lg px-2 py-2 text-xs font-medium transition-colors flex items-center justify-center gap-1",
                    importType === "email"
                      ? "bg-primary text-primary-foreground"
                      : "hover:bg-muted"
                  )}
                >
                  <Mail size={12} />
                  邮件
                </button>
              </div>
            </div>

            {/* Conditional fields based on import type */}
            {importType === "email" ? (
              <>
                {/* Email: IMAP server */}
                <div>
                  <label className="mb-1.5 block text-xs font-medium text-muted-foreground">
                    IMAP 服务器 *
                  </label>
                  <input
                    type="text"
                    placeholder="imap.example.com"
                    value={emailHost}
                    onChange={(e) => setEmailHost(e.target.value)}
                    className="w-full rounded-lg border border-border bg-background px-3 py-2 text-sm placeholder:text-muted-foreground focus:border-primary focus:outline-none focus:ring-1 focus:ring-primary"
                  />
                </div>
                {/* Email: username */}
                <div>
                  <label className="mb-1.5 block text-xs font-medium text-muted-foreground">
                    用户名 *
                  </label>
                  <input
                    type="text"
                    placeholder="your@email.com"
                    value={emailUser}
                    onChange={(e) => setEmailUser(e.target.value)}
                    className="w-full rounded-lg border border-border bg-background px-3 py-2 text-sm placeholder:text-muted-foreground focus:border-primary focus:outline-none focus:ring-1 focus:ring-primary"
                  />
                </div>
                {/* Email: password */}
                <div>
                  <label className="mb-1.5 block text-xs font-medium text-muted-foreground">
                    密码/App 密钥 *
                  </label>
                  <input
                    type="password"
                    placeholder="••••••••"
                    value={emailPassword}
                    onChange={(e) => setEmailPassword(e.target.value)}
                    className="w-full rounded-lg border border-border bg-background px-3 py-2 text-sm placeholder:text-muted-foreground focus:border-primary focus:outline-none focus:ring-1 focus:ring-primary"
                  />
                </div>
                {/* Email: mailbox */}
                <div>
                  <label className="mb-1.5 block text-xs font-medium text-muted-foreground">
                    文件夹
                  </label>
                  <input
                    type="text"
                    placeholder="INBOX"
                    value={emailMailbox}
                    onChange={(e) => setEmailMailbox(e.target.value)}
                    className="w-full rounded-lg border border-border bg-background px-3 py-2 text-sm placeholder:text-muted-foreground focus:border-primary focus:outline-none focus:ring-1 focus:ring-primary"
                  />
                </div>
              </>
            ) : (
              /* File path (CSV/JSON) */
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
            )}

            {/* Table name (common for all types) */}
            <div>
              <label className="mb-1.5 block text-xs font-medium text-muted-foreground">
                表名 {importType === "email" ? "*" : "（可选）"}
              </label>
              <input
                type="text"
                placeholder={importType === "email" ? "my_emails" : "自动从文件名推导"}
                value={tableName}
                onChange={(e) => setTableName(e.target.value)}
                className="w-full rounded-lg border border-border bg-background px-3 py-2 text-sm placeholder:text-muted-foreground focus:border-primary focus:outline-none focus:ring-1 focus:ring-primary"
              />
            </div>

            {/* Max emails (email only) */}
            {importType === "email" && (
              <div>
                <label className="mb-1.5 block text-xs font-medium text-muted-foreground">
                  最大邮件数
                </label>
                <input
                  type="number"
                  min={1}
                  max={1000}
                  value={emailMax}
                  onChange={(e) => setEmailMax(parseInt(e.target.value) || 50)}
                  className="w-full rounded-lg border border-border bg-background px-3 py-2 text-sm placeholder:text-muted-foreground focus:border-primary focus:outline-none focus:ring-1 focus:ring-primary"
                />
              </div>
            )}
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

      {/* Email import progress */}
      {emailTask && (
        <div className="rounded-xl border border-primary/30 bg-primary/5 p-4 shadow-sm">
          <div className="flex items-center justify-between mb-2">
            <div className="flex items-center gap-2">
              <Mail size={18} className="text-primary" />
              <span className="font-medium">邮件导入进度</span>
              <span className="text-xs text-muted-foreground">({emailTask.source_name})</span>
            </div>
            {emailPolling && <Loader2 size={14} className="animate-spin text-primary" />}
          </div>
          
          <div className="flex items-center gap-2 mb-2">
            <div className="flex-1 h-2 bg-muted rounded-full overflow-hidden">
              <div 
                className="h-full bg-primary transition-all duration-300"
                style={{ 
                  width: emailTask.status === 'completed' ? '100%' : 
                         emailTask.status === 'failed' ? '100%' :
                         `${Math.min(100, (emailTask.parsed_count / Math.max(1, emailTask.total_found)) * 100)}%` 
                }}
              />
            </div>
            <span className="text-xs text-muted-foreground whitespace-nowrap">
              {emailTask.status === 'pending' && '等待中'}
              {emailTask.status === 'running' && `处理中 ${emailTask.parsed_count}/${emailTask.total_found}`}
              {emailTask.status === 'completed' && '完成'}
              {emailTask.status === 'failed' && '失败'}
            </span>
          </div>
          
          <div className="flex gap-4 text-xs text-muted-foreground">
            <span>发现: {emailTask.total_found}</span>
            <span>已解析: {emailTask.parsed_count}</span>
            <span>已向量化: {emailTask.vectorized_count}</span>
          </div>
          
          {emailTask.status === 'failed' && emailTask.error && (
            <p className="mt-2 text-xs text-destructive">{emailTask.error}</p>
          )}
          
          {emailTask.status === 'completed' && (
            <button
              onClick={() => setEmailTask(null)}
              className="mt-2 text-xs text-primary hover:underline"
            >
              关闭
            </button>
          )}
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
