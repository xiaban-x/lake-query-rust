use lake_engine::LakeQueryEngine;
use lake_storage::{LocalFileStore, MetadataCatalog};
use std::sync::Arc;
use tokio::sync::RwLock;

/// 应用全局状态
pub struct AppState {
    pub engine: Arc<RwLock<LakeQueryEngine>>,
    pub catalog: Arc<MetadataCatalog>,
    pub file_store: Arc<LocalFileStore>,
}

impl AppState {
    pub fn new(
        engine: LakeQueryEngine,
        catalog: Arc<MetadataCatalog>,
        file_store: LocalFileStore,
    ) -> Self {
        Self {
            engine: Arc::new(RwLock::new(engine)),
            catalog,
            file_store: Arc::new(file_store),
        }
    }
}
