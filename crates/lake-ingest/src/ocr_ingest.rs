use anyhow::{Context, Result};
use lake_core::metadata::{ColumnSchema, DataSourceMeta, DataSourceType, TableSchema};
use std::path::Path;
use tracing::info;

/// 图片 OCR 数据导入器 — 基于 Tesseract 进行文字识别
pub struct OcrIngester;

/// OCR 分析结果
pub struct OcrAnalysis {
    /// OCR 识别出的文本
    pub text: String,
    /// 图片宽度
    pub width: u32,
    /// 图片高度
    pub height: u32,
    /// 文件大小
    pub file_size: u64,
    /// 使用的语言
    pub language: String,
}

impl OcrIngester {
    /// 分析图片文件，执行 OCR 文字识别
    ///
    /// - `file_path`: 图片文件路径
    /// - `language`: Tesseract 语言包 (如 "eng", "chi_sim", "eng+chi_sim")
    pub fn analyze(file_path: &Path, language: &str) -> Result<OcrAnalysis> {
        let file_size = std::fs::metadata(file_path)
            .with_context(|| format!("Cannot read file metadata: {:?}", file_path))?
            .len();

        info!("Running OCR on image: {:?} (lang={})", file_path, language);

        // 1. 加载并预处理图片
        let img = image::open(file_path)
            .with_context(|| format!("Failed to open image: {:?}", file_path))?;

        let width = img.width();
        let height = img.height();

        // 预处理：转灰度
        let gray = img.to_luma8();

        // 2. 保存预处理后的临时文件给 Tesseract
        let temp_path = std::env::temp_dir().join(format!(
            "lake_ocr_{}.png",
            uuid::Uuid::new_v4()
        ));
        gray.save(&temp_path)
            .with_context(|| "Failed to save preprocessed image")?;

        // 3. 执行 Tesseract OCR
        let text = Self::run_tesseract(&temp_path, language)?;

        // 4. 清理临时文件
        let _ = std::fs::remove_file(&temp_path);

        let text = text.trim().to_string();
        info!(
            "OCR complete: {:?} - {}x{}, text_length={}",
            file_path, width, height, text.len()
        );

        Ok(OcrAnalysis {
            text,
            width,
            height,
            file_size,
            language: language.to_string(),
        })
    }

    /// 调用 Tesseract 执行 OCR
    fn run_tesseract(image_path: &Path, language: &str) -> Result<String> {
        let mut lt = leptess::LepTess::new(None, language)
            .map_err(|e| anyhow::anyhow!("Failed to initialize Tesseract: {:?}", e))?;

        lt.set_image(image_path.to_str().unwrap_or_default())
            .map_err(|e| anyhow::anyhow!("Failed to set image for OCR: {:?}", e))?;

        let text = lt
            .get_utf8_text()
            .map_err(|e| anyhow::anyhow!("OCR text extraction failed: {:?}", e))?;

        Ok(text)
    }

    /// 检查 Tesseract 是否可用
    pub fn is_available() -> bool {
        // 尝试初始化 Tesseract，如果失败说明系统未安装
        leptess::LepTess::new(None, "eng").is_ok()
    }

    /// 创建数据源元数据
    pub fn create_metadata(
        table_name: &str,
        file_path: &Path,
        analysis: &OcrAnalysis,
    ) -> DataSourceMeta {
        DataSourceMeta::new(
            table_name.to_string(),
            DataSourceType::Image,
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
                        name: "width".to_string(),
                        data_type: "Int64".to_string(),
                        nullable: false,
                    },
                    ColumnSchema {
                        name: "height".to_string(),
                        data_type: "Int64".to_string(),
                        nullable: false,
                    },
                    ColumnSchema {
                        name: "language".to_string(),
                        data_type: "Utf8".to_string(),
                        nullable: false,
                    },
                ],
            },
            1,
            analysis.file_size,
        )
    }
}
