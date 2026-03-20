use anyhow::{Context, Result};
use qdrant_client::qdrant::{
    CreateCollectionBuilder, Distance, PointStruct, VectorParamsBuilder,
    SearchPointsBuilder, UpsertPointsBuilder,
    Filter, Condition, DeletePointsBuilder,
};
use qdrant_client::Qdrant;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tracing::info;

/// Qdrant 向量存储管理
pub struct QdrantVectorStore {
    client: Qdrant,
    collection_name: String,
    dimension: usize,
}

/// 存储到 Qdrant 的文档 payload
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentPayload {
    /// 数据源 ID
    pub source_id: String,
    /// 数据源类型 (document / email / image)
    pub source_type: String,
    /// 原始文件路径
    pub file_path: String,
    /// 文本内容（chunk 原文）
    pub text: String,
    /// 在原文中的 chunk 索引
    pub chunk_index: usize,
    /// 文档标题 / 文件名
    pub title: String,
    /// 额外元数据 (JSON 格式存储)
    pub metadata: String,
}

impl QdrantVectorStore {
    /// 连接到 Qdrant 服务
    pub async fn new(url: &str, collection_name: &str, dimension: usize) -> Result<Self> {
        info!("Connecting to Qdrant at {} (collection: {})", url, collection_name);

        let client = Qdrant::from_url(url)
            .timeout(std::time::Duration::from_secs(10))
            .skip_compatibility_check() // 跳过客户端-服务器版本兼容性检查
            .build()
            .context("Failed to connect to Qdrant")?;

        let store = Self {
            client,
            collection_name: collection_name.to_string(),
            dimension,
        };

        // 确保 collection 存在
        store.ensure_collection().await?;

        Ok(store)
    }

    /// 确保向量 collection 存在
    async fn ensure_collection(&self) -> Result<()> {
        let exists = match self.client.collection_exists(&self.collection_name).await {
            Ok(v) => v,
            Err(e) => {
                tracing::error!("Failed to check collection existence: {:?}", e);
                return Err(anyhow::anyhow!("Failed to check collection existence: {}", e));
            }
        };

        if !exists {
            info!("Creating Qdrant collection: {} (dim={})", self.collection_name, self.dimension);

            match self.client
                .create_collection(
                    CreateCollectionBuilder::new(&self.collection_name)
                        .vectors_config(VectorParamsBuilder::new(
                            self.dimension as u64,
                            Distance::Cosine,
                        )),
                )
                .await
            {
                Ok(_) => {},
                Err(e) => {
                    tracing::error!("Failed to create Qdrant collection, detail: {:?}", e);
                    return Err(anyhow::anyhow!("Failed to create Qdrant collection: {}", e));
                }
            }

            info!("Qdrant collection '{}' created", self.collection_name);
        } else {
            info!("Qdrant collection '{}' already exists", self.collection_name);
        }

        Ok(())
    }

    /// 批量插入向量点
    pub async fn upsert_points(
        &self,
        ids: &[String],
        embeddings: &[Vec<f32>],
        payloads: &[DocumentPayload],
    ) -> Result<()> {
        if ids.len() != embeddings.len() || ids.len() != payloads.len() {
            anyhow::bail!("ids, embeddings, payloads length mismatch");
        }

        // 确保 collection 存在（防止运行期间被外部删除）
        self.ensure_collection().await?;

        let points: Vec<PointStruct> = ids
            .iter()
            .zip(embeddings.iter())
            .zip(payloads.iter())
            .map(|((id, embedding), payload)| {
                let payload_map: HashMap<String, qdrant_client::qdrant::Value> = vec![
                    ("source_id".to_string(), payload.source_id.clone().into()),
                    ("source_type".to_string(), payload.source_type.clone().into()),
                    ("file_path".to_string(), payload.file_path.clone().into()),
                    ("text".to_string(), payload.text.clone().into()),
                    ("chunk_index".to_string(), (payload.chunk_index as i64).into()),
                    ("title".to_string(), payload.title.clone().into()),
                    ("metadata".to_string(), payload.metadata.clone().into()),
                ]
                .into_iter()
                .collect();

                PointStruct::new(id.clone(), embedding.clone(), payload_map)
            })
            .collect();

        let num_points = points.len();
        self.client
            .upsert_points(UpsertPointsBuilder::new(&self.collection_name, points).wait(true))
            .await
            .context("Failed to upsert points to Qdrant")?;

        info!("Upserted {} points to Qdrant collection '{}'", num_points, self.collection_name);
        Ok(())
    }

    /// 向量相似度搜索
    pub async fn search(
        &self,
        query_vector: Vec<f32>,
        top_k: u64,
        source_type_filter: Option<&str>,
    ) -> Result<Vec<SearchHit>> {
        // 确保 collection 存在（防止运行期间被外部删除）
        self.ensure_collection().await?;

        let mut builder = SearchPointsBuilder::new(
            &self.collection_name,
            query_vector,
            top_k,
        )
        .with_payload(true);

        // 添加过滤条件
        if let Some(source_type) = source_type_filter {
            builder = builder.filter(Filter::must([
                Condition::matches("source_type", source_type.to_string()),
            ]));
        }

        let results = self
            .client
            .search_points(builder)
            .await
            .context("Qdrant search failed")?;

        let hits: Vec<SearchHit> = results
            .result
            .into_iter()
            .map(|point| {
                let payload = &point.payload;
                SearchHit {
                    id: point.id
                        .and_then(|pid| pid.point_id_options)
                        .map(|opts| match opts {
                            qdrant_client::qdrant::point_id::PointIdOptions::Uuid(u) => u,
                            qdrant_client::qdrant::point_id::PointIdOptions::Num(n) => n.to_string(),
                        })
                        .unwrap_or_default(),
                    score: point.score,
                    text: payload
                        .get("text")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    source_id: payload
                        .get("source_id")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    source_type: payload
                        .get("source_type")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    file_path: payload
                        .get("file_path")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    title: payload
                        .get("title")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                    chunk_index: payload
                        .get("chunk_index")
                        .and_then(|v| v.as_integer())
                        .map(|i| i as usize)
                        .unwrap_or(0),
                    metadata: payload
                        .get("metadata")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_default(),
                }
            })
            .collect();

        info!("Search returned {} results", hits.len());
        Ok(hits)
    }

    /// 按 source_id 删除所有点
    pub async fn delete_by_source_id(&self, source_id: &str) -> Result<()> {
        self.client
            .delete_points(
                DeletePointsBuilder::new(&self.collection_name)
                    .points(Filter::must([
                        Condition::matches("source_id", source_id.to_string()),
                    ]))
                    .wait(true),
            )
            .await
            .context("Failed to delete points from Qdrant")?;

        info!("Deleted points for source_id={} from Qdrant", source_id);
        Ok(())
    }

    /// 获取 collection 中的点数
    pub async fn count(&self) -> Result<u64> {
        let info = self
            .client
            .collection_info(&self.collection_name)
            .await
            .context("Failed to get collection info")?;

        Ok(info.result.map(|r| r.points_count.unwrap_or(0)).unwrap_or(0))
    }
}

/// 搜索结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub id: String,
    pub score: f32,
    pub text: String,
    pub source_id: String,
    pub source_type: String,
    pub file_path: String,
    pub title: String,
    pub chunk_index: usize,
    pub metadata: String,
}
