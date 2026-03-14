use anyhow::{Context, Result};
use lake_core::metadata::{ColumnSchema, DataSourceMeta, DataSourceType, TableSchema};
use std::path::Path;
use tracing::info;

/// 文档数据导入器 — 支持 PDF/Word/TXT/MD/HTML
pub struct DocIngester;

/// 文档分析结果
pub struct DocAnalysis {
    /// 提取的文本内容
    pub text: String,
    /// 文件类型描述
    pub file_type: String,
    /// 文件大小（字节）
    pub file_size: u64,
    /// 提取的文本字符数
    pub text_length: usize,
    /// 页数（PDF 专用，其他为 0）
    pub page_count: usize,
}

impl DocIngester {
    /// 分析文档文件，提取文本内容
    pub fn analyze(file_path: &Path) -> Result<DocAnalysis> {
        let file_size = std::fs::metadata(file_path)
            .with_context(|| format!("Cannot read file metadata: {:?}", file_path))?
            .len();

        let ext = file_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();

        let (text, file_type, page_count) = match ext.as_str() {
            "pdf" => Self::extract_pdf(file_path)?,
            "docx" => Self::extract_docx(file_path)?,
            "txt" | "md" | "markdown" | "rst" | "log" => Self::extract_text(file_path)?,
            "html" | "htm" => Self::extract_html(file_path)?,
            _ => anyhow::bail!("Unsupported document format: .{}", ext),
        };

        let text_length = text.len();
        info!(
            "Document analysis complete: {:?} - type={}, text_length={}, pages={}",
            file_path, file_type, text_length, page_count
        );

        Ok(DocAnalysis {
            text,
            file_type,
            file_size,
            text_length,
            page_count,
        })
    }

    /// 提取 PDF 文本
    fn extract_pdf(file_path: &Path) -> Result<(String, String, usize)> {
        info!("Extracting text from PDF: {:?}", file_path);

        let bytes = std::fs::read(file_path)
            .with_context(|| format!("Failed to read PDF: {:?}", file_path))?;

        let text = pdf_extract::extract_text_from_mem(&bytes)
            .with_context(|| format!("Failed to extract PDF text: {:?}", file_path))?;

        // 尝试获取页数
        let page_count = text.matches('\u{0C}').count().max(1); // form feed 分割页面

        let text = Self::clean_text(&text);
        Ok((text, "pdf".to_string(), page_count))
    }

    /// 提取 Word (docx) 文本
    fn extract_docx(file_path: &Path) -> Result<(String, String, usize)> {
        info!("Extracting text from DOCX: {:?}", file_path);

        let bytes = std::fs::read(file_path)
            .with_context(|| format!("Failed to read DOCX: {:?}", file_path))?;

        let docx = docx_rs::read_docx(&bytes)
            .map_err(|e| anyhow::anyhow!("Failed to parse DOCX: {:?}", e))?;

        let mut text = String::new();
        Self::extract_docx_content(&docx, &mut text);

        let text = Self::clean_text(&text);
        Ok((text, "docx".to_string(), 0))
    }

    /// 递归提取 docx 内容
    fn extract_docx_content(docx: &docx_rs::Docx, output: &mut String) {
        for child in &docx.document.children {
            match child {
                docx_rs::DocumentChild::Paragraph(p) => {
                    for run_child in &p.children {
                        if let docx_rs::ParagraphChild::Run(run) = run_child {
                            for run_child_inner in &run.children {
                                if let docx_rs::RunChild::Text(t) = run_child_inner {
                                    output.push_str(&t.text);
                                }
                            }
                        }
                    }
                    output.push('\n');
                }
                docx_rs::DocumentChild::Table(table) => {
                    for row in &table.rows {
                        let docx_rs::TableChild::TableRow(row) = row;
                        for cell in &row.cells {
                            let docx_rs::TableRowChild::TableCell(cell) = cell;
                            for child in &cell.children {
                                if let docx_rs::TableCellContent::Paragraph(p) = child {
                                    for run_child in &p.children {
                                        if let docx_rs::ParagraphChild::Run(run) = run_child {
                                            for run_child_inner in &run.children {
                                                if let docx_rs::RunChild::Text(t) = run_child_inner {
                                                    output.push_str(&t.text);
                                                }
                                            }
                                        }
                                    }
                                    output.push('\t');
                                }
                            }
                        }
                        output.push('\n');
                    }
                }
                _ => {}
            }
        }
    }

    /// 提取纯文本文件
    fn extract_text(file_path: &Path) -> Result<(String, String, usize)> {
        info!("Reading text file: {:?}", file_path);
        let text = std::fs::read_to_string(file_path)
            .with_context(|| format!("Failed to read text file: {:?}", file_path))?;
        let ext = file_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("txt");
        Ok((text, ext.to_string(), 0))
    }

    /// 提取 HTML 文本（简单去标签）
    fn extract_html(file_path: &Path) -> Result<(String, String, usize)> {
        info!("Extracting text from HTML: {:?}", file_path);
        let html = std::fs::read_to_string(file_path)
            .with_context(|| format!("Failed to read HTML file: {:?}", file_path))?;
        let text = Self::strip_html_tags(&html);
        Ok((text, "html".to_string(), 0))
    }

    /// 简单去除 HTML 标签
    fn strip_html_tags(html: &str) -> String {
        let mut result = String::with_capacity(html.len());
        let mut in_tag = false;
        let mut prev_space = false;

        for ch in html.chars() {
            match ch {
                '<' => in_tag = true,
                '>' => {
                    in_tag = false;
                    if !prev_space {
                        result.push(' ');
                        prev_space = true;
                    }
                }
                _ if !in_tag => {
                    if ch.is_whitespace() {
                        if !prev_space {
                            result.push(' ');
                            prev_space = true;
                        }
                    } else {
                        result.push(ch);
                        prev_space = false;
                    }
                }
                _ => {}
            }
        }

        result.trim().to_string()
    }

    /// 清理提取的文本
    fn clean_text(text: &str) -> String {
        text.lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// 创建数据源元数据
    pub fn create_metadata(
        table_name: &str,
        file_path: &Path,
        analysis: &DocAnalysis,
    ) -> DataSourceMeta {
        DataSourceMeta::new(
            table_name.to_string(),
            DataSourceType::Document,
            file_path.to_string_lossy().to_string(),
            TableSchema {
                table_name: table_name.to_string(),
                columns: vec![
                    ColumnSchema {
                        name: "text".to_string(),
                        data_type: "Utf8".to_string(),
                        nullable: false,
                    },
                    ColumnSchema {
                        name: "file_type".to_string(),
                        data_type: "Utf8".to_string(),
                        nullable: false,
                    },
                    ColumnSchema {
                        name: "text_length".to_string(),
                        data_type: "Int64".to_string(),
                        nullable: false,
                    },
                    ColumnSchema {
                        name: "page_count".to_string(),
                        data_type: "Int64".to_string(),
                        nullable: false,
                    },
                ],
            },
            1, // 1 document = 1 row (will have multiple chunks)
            analysis.file_size,
        )
    }
}
