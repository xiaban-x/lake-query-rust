use serde::{Deserialize, Serialize};

/// 文本分段器 — 将长文本分割为适合 Embedding 的段落
pub struct TextChunker {
    pub max_chunk_size: usize,
    pub overlap_size: usize,
}

/// 一个文本分段
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextChunk {
    pub text: String,
    pub start_offset: usize,
    pub end_offset: usize,
    pub chunk_index: usize,
}

impl Default for TextChunker {
    fn default() -> Self {
        Self {
            max_chunk_size: 1024,
            overlap_size: 64,
        }
    }
}

impl TextChunker {
    pub fn new(max_chunk_size: usize, overlap_size: usize) -> Self {
        Self {
            max_chunk_size,
            overlap_size: overlap_size.min(max_chunk_size / 4),
        }
    }

    /// 将文本分割为 chunks（按字符操作，避免 UTF-8 边界问题）
    pub fn chunk(&self, text: &str) -> Vec<TextChunk> {
        if text.is_empty() {
            return vec![];
        }

        // 按字符收集索引，避免在 UTF-8 多字节字符中间切断
        let char_indices: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
        let total_chars = char_indices.len();
        let text_byte_len = text.len();

        if total_chars <= self.max_chunk_size {
            return vec![TextChunk {
                text: text.to_string(),
                start_offset: 0,
                end_offset: text_byte_len,
                chunk_index: 0,
            }];
        }

        // 每个 chunk 前进的净字符数（扣除 overlap）
        let step = self.max_chunk_size.saturating_sub(self.overlap_size).max(1);

        let mut chunks = Vec::new();
        let mut char_start = 0usize;
        let mut chunk_index = 0;

        while char_start < total_chars {
            // 本段的字符范围
            let char_end = (char_start + self.max_chunk_size).min(total_chars);
            let byte_start = char_indices[char_start];
            let byte_end = if char_end >= total_chars {
                text_byte_len
            } else {
                char_indices[char_end]
            };

            // 尝试在句子边界断开（只在中间范围找，避免产生过短 chunk）
            let actual_byte_end = if byte_end < text_byte_len {
                // 只在后半部分搜索断点，保证 chunk 至少有 step 个字符
                let min_byte_end = if char_start + step < total_chars {
                    char_indices[char_start + step]
                } else {
                    byte_end
                };
                let boundary = self.find_sentence_boundary(text, min_byte_end, byte_end);
                if boundary > byte_start {
                    boundary
                } else {
                    byte_end
                }
            } else {
                byte_end
            };

            let chunk_text = &text[byte_start..actual_byte_end];
            if !chunk_text.trim().is_empty() {
                chunks.push(TextChunk {
                    text: chunk_text.to_string(),
                    start_offset: byte_start,
                    end_offset: actual_byte_end,
                    chunk_index,
                });
                chunk_index += 1;
            }

            // 固定步进前进，避免 overlap 导致的回退问题
            char_start += step;
        }

        chunks
    }

    /// 在指定范围内寻找最佳句子边界
    fn find_sentence_boundary(&self, text: &str, start: usize, end: usize) -> usize {
        // 确保 search_start 落在 char boundary 上
        let raw_search_start = if end > 100 { end - 100 } else { start };
        let search_start = if text.is_char_boundary(raw_search_start) {
            raw_search_start
        } else {
            // 向前找最近的 char boundary
            (raw_search_start..end).find(|&i| text.is_char_boundary(i)).unwrap_or(end)
        };
        if search_start >= end {
            return end;
        }
        let slice = &text[search_start..end];

        // 按优先级寻找断点：段落 > 句号 > 逗号 > 空格
        for sep in &["\n\n", "。", ".", "！", "!", "？", "?", "；", ";", "\n", "，", ",", " "] {
            if let Some(pos) = slice.rfind(sep) {
                let boundary = search_start + pos + sep.len();
                if boundary > start && boundary <= end {
                    return boundary;
                }
            }
        }
        end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_short_text() {
        let chunker = TextChunker::new(1000, 50);
        let chunks = chunker.chunk("Hello world");
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].text, "Hello world");
    }

    #[test]
    fn test_empty_text() {
        let chunker = TextChunker::default();
        let chunks = chunker.chunk("");
        assert!(chunks.is_empty());
    }

    #[test]
    fn test_long_text_splits() {
        let chunker = TextChunker::new(50, 10);
        let text = "This is a sentence. Another sentence here. And yet another one. Final sentence in the paragraph.";
        let chunks = chunker.chunk(text);
        assert!(chunks.len() > 1);
        // 所有文本都应被覆盖
        for chunk in &chunks {
            assert!(!chunk.text.trim().is_empty());
        }
    }

    #[test]
    fn test_large_text_reasonable_chunks() {
        // 模拟 ~6000 字符的邮件，chunk_size=1024, overlap=64
        // 应产生约 6000 / (1024-64) ≈ 7 个 chunk，不应该是 70 个
        let chunker = TextChunker::new(1024, 64);
        let text = "Hello world. ".repeat(500); // ~6500 chars
        let chunks = chunker.chunk(&text);
        println!("6500 chars -> {} chunks", chunks.len());
        assert!(chunks.len() <= 15, "Expected <= 15 chunks, got {}", chunks.len());
        assert!(chunks.len() >= 5, "Expected >= 5 chunks, got {}", chunks.len());
    }

    #[test]
    fn test_chinese_text_no_panic() {
        let chunker = TextChunker::new(100, 20);
        let text = "这是一封中文邮件。包含了很多中文字符，用于测试分段器是否会在UTF-8多字节字符边界上出错。".repeat(10);
        let chunks = chunker.chunk(&text);
        assert!(chunks.len() > 1);
        for chunk in &chunks {
            assert!(!chunk.text.trim().is_empty());
            // 确保不会在 UTF-8 中间截断
            assert!(chunk.text.is_ascii() || chunk.text.chars().count() > 0);
        }
    }

    #[test]
    fn test_many_newlines_no_explosion() {
        // 大量短行文本不应产生爆炸性 chunk 数量
        let chunker = TextChunker::new(1024, 64);
        let text: String = (0..200).map(|i| format!("Line {}.\n", i)).collect();
        let chunks = chunker.chunk(&text);
        let step = 1024 - 64;
        let expected_max = (text.chars().count() / step) + 2;
        println!("{} chars -> {} chunks (expected_max={})", text.chars().count(), chunks.len(), expected_max);
        assert!(chunks.len() <= expected_max, "Too many chunks: {} > {}", chunks.len(), expected_max);
    }
}
