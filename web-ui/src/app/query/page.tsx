"use client";

import { useState, useEffect, useRef, useCallback } from "react";
import { Play, Loader2, Download, Clock, Rows3, Columns3 } from "lucide-react";
import { toast } from "sonner";
import { executeQuery, listTables, type QueryResponse } from "@/lib/api";
import { formatMs } from "@/lib/utils";
import dynamic from "next/dynamic";

const MonacoEditor = dynamic(() => import("@monaco-editor/react"), {
  ssr: false,
  loading: () => (
    <div className="flex h-[300px] items-center justify-center rounded-lg border border-border bg-muted text-sm text-muted-foreground">
      加载编辑器...
    </div>
  ),
});

export default function QueryPage() {
  const [sql, setSql] = useState("SELECT 1 AS hello;");
  const [result, setResult] = useState<QueryResponse | null>(null);
  const [executing, setExecuting] = useState(false);
  const [tables, setTables] = useState<string[]>([]);
  const editorRef = useRef<unknown>(null);

  useEffect(() => {
    listTables()
      .then((r) => setTables(r.tables))
      .catch(() => {});
  }, []);

  const run = useCallback(async () => {
    const query = sql.trim();
    if (!query) return;
    setExecuting(true);
    setResult(null);
    try {
      const res = await executeQuery({ sql: query });
      setResult(res);
    } catch (e) {
      toast.error("查询失败", { description: String(e) });
    } finally {
      setExecuting(false);
    }
  }, [sql]);

  const handleEditorMount = (editor: unknown) => {
    editorRef.current = editor;
    // Ctrl/Cmd + Enter to run
    (editor as { addCommand: (keybinding: number, handler: () => void) => void }).addCommand(
      // Monaco.KeyMod.CtrlCmd | Monaco.KeyCode.Enter = 2048 | 3
      2048 | 3,
      () => run()
    );
  };

  const exportCsv = () => {
    if (!result || result.rows.length === 0) return;
    const headers = result.columns.join(",");
    const rows = result.rows.map((row) =>
      result.columns
        .map((col) => {
          const val = row[col];
          const str = val === null || val === undefined ? "" : String(val);
          return str.includes(",") || str.includes('"') || str.includes("\n")
            ? `"${str.replace(/"/g, '""')}"`
            : str;
        })
        .join(",")
    );
    const csv = [headers, ...rows].join("\n");
    const blob = new Blob([csv], { type: "text/csv;charset=utf-8;" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = "query_result.csv";
    a.click();
    URL.revokeObjectURL(url);
  };

  return (
    <div className="space-y-4">
      {/* Header */}
      <div>
        <h1 className="text-2xl font-bold">SQL 查询</h1>
        <p className="mt-1 text-sm text-muted-foreground">
          使用 DataFusion SQL 引擎查询数据 · <kbd className="rounded border border-border bg-muted px-1.5 py-0.5 text-xs">Ctrl+Enter</kbd> 执行
        </p>
      </div>

      {/* Available tables */}
      {tables.length > 0 && (
        <div className="flex flex-wrap items-center gap-2">
          <span className="text-xs font-medium text-muted-foreground">可用表:</span>
          {tables.map((t) => (
            <button
              key={t}
              onClick={() => setSql(`SELECT * FROM ${t} LIMIT 100;`)}
              className="rounded-md bg-muted px-2 py-1 font-mono text-xs text-foreground transition-colors hover:bg-primary/10 hover:text-primary"
            >
              {t}
            </button>
          ))}
        </div>
      )}

      {/* Editor + run */}
      <div className="overflow-hidden rounded-xl border border-border bg-card shadow-sm">
        <div className="border-b border-border px-4 py-2 flex items-center justify-between">
          <span className="text-xs font-medium text-muted-foreground">SQL 编辑器</span>
          <button
            onClick={run}
            disabled={executing}
            className="inline-flex items-center gap-2 rounded-lg bg-primary px-4 py-1.5 text-sm font-medium text-primary-foreground transition-colors hover:bg-primary/90 disabled:opacity-50"
          >
            {executing ? (
              <Loader2 size={14} className="animate-spin" />
            ) : (
              <Play size={14} />
            )}
            {executing ? "执行中..." : "运行"}
          </button>
        </div>
        <MonacoEditor
          height="260px"
          language="sql"
          theme="vs-dark"
          value={sql}
          onChange={(val) => setSql(val || "")}
          onMount={handleEditorMount}
          options={{
            minimap: { enabled: false },
            fontSize: 14,
            fontFamily: "var(--font-geist-mono), monospace",
            lineNumbers: "on",
            scrollBeyondLastLine: false,
            padding: { top: 12, bottom: 12 },
            wordWrap: "on",
            automaticLayout: true,
            tabSize: 2,
          }}
        />
      </div>

      {/* Results */}
      {result && (
        <div className="overflow-hidden rounded-xl border border-border bg-card shadow-sm">
          {/* Result header */}
          <div className="flex flex-wrap items-center gap-4 border-b border-border px-4 py-2.5">
            <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
              <Rows3 size={14} />
              <span>{result.row_count.toLocaleString()} 行</span>
            </div>
            <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
              <Columns3 size={14} />
              <span>{result.columns.length} 列</span>
            </div>
            <div className="flex items-center gap-1.5 text-xs text-muted-foreground">
              <Clock size={14} />
              <span>{formatMs(result.elapsed_ms)}</span>
            </div>
            <button
              onClick={exportCsv}
              className="ml-auto inline-flex items-center gap-1.5 rounded-md border border-border px-3 py-1 text-xs font-medium transition-colors hover:bg-muted"
            >
              <Download size={12} />
              导出 CSV
            </button>
          </div>

          {/* Table */}
          <div className="overflow-x-auto">
            <table className="w-full text-left text-sm">
              <thead>
                <tr className="border-b border-border bg-muted/50">
                  {result.columns.map((col) => (
                    <th
                      key={col}
                      className="whitespace-nowrap px-4 py-2.5 font-mono text-xs font-semibold text-muted-foreground"
                    >
                      {col}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {result.rows.map((row, i) => (
                  <tr
                    key={i}
                    className="border-b border-border/50 transition-colors hover:bg-muted/30 last:border-0"
                  >
                    {result.columns.map((col) => (
                      <td key={col} className="whitespace-nowrap px-4 py-2 font-mono text-xs">
                        {row[col] === null ? (
                          <span className="italic text-muted-foreground">null</span>
                        ) : (
                          String(row[col])
                        )}
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      )}
    </div>
  );
}
