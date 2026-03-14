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
            max_chunk_size: 512,
            overlap_size: 50,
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

    /// 将文本分割为 chunks
    pub fn chunk(&self, text: &str) -> Vec<TextChunk> {
        if text.is_empty() {
            return vec![];
        }
        if text.len() <= self.max_chunk_size {
            return vec![TextChunk {
                text: text.to_string(),
                start_offset: 0,
                end_offset: text.len(),
                chunk_index: 0,
            }];
        }

        let mut chunks = Vec::new();
        let mut start = 0;
        let mut chunk_index = 0;

        while start < text.len() {
            let end = (start + self.max_chunk_size).min(text.len());
            // 尝试在句子边界断开
            let actual_end = if end < text.len() {
                self.find_sentence_boundary(text, start, end)
            } else {
                end
            };

            let chunk_text = &text[start..actual_end];
            if !chunk_text.trim().is_empty() {
                chunks.push(TextChunk {
                    text: chunk_text.to_string(),
                    start_offset: start,
                    end_offset: actual_end,
                    chunk_index,
                });
                chunk_index += 1;
            }

            // 带重叠向前移动
            start = if actual_end >= self.overlap_size {
                actual_end - self.overlap_size
            } else {
                actual_end
            };

            // 防止无限循环
            if start >= actual_end && actual_end < text.len() {
                start = actual_end;
            }
        }

        chunks
    }

    /// 在指定范围内寻找最佳句子边界
    fn find_sentence_boundary(&self, text: &str, start: usize, end: usize) -> usize {
        let search_start = if end > 100 { end - 100 } else { start };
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
}
