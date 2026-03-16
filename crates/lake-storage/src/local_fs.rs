use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use tracing::info;

/// 本地文件存储管理
///
/// 管理数据湖在本地文件系统上的存储目录结构：
/// ```text
/// {base_dir}/
/// ├── raw/          # 原始数据文件
/// ├── metadata/     # 元数据 (SQLite)
/// └── temp/         # 临时文件
/// ```
pub struct LocalFileStore {
    base_dir: PathBuf,
}

impl LocalFileStore {
    /// 初始化本地文件存储
    pub fn new(base_dir: &Path) -> Result<Self> {
        let store = Self {
            base_dir: base_dir.to_path_buf(),
        };
        store.ensure_dirs()?;
        info!("LocalFileStore initialized at {:?}", base_dir);
        Ok(store)
    }

    /// 确保目录结构存在
    fn ensure_dirs(&self) -> Result<()> {
        for sub in &["raw", "metadata", "temp"] {
            std::fs::create_dir_all(self.base_dir.join(sub))
                .with_context(|| format!("Failed to create {} directory", sub))?;
        }
        Ok(())
    }

    /// 获取基础目录
    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    /// 获取原始数据目录
    pub fn raw_dir(&self) -> PathBuf {
        self.base_dir.join("raw")
    }

    /// 获取元数据目录
    pub fn metadata_dir(&self) -> PathBuf {
        self.base_dir.join("metadata")
    }

    /// 获取临时文件目录
    pub fn temp_dir(&self) -> PathBuf {
        self.base_dir.join("temp")
    }

    /// 获取元数据数据库路径
    pub fn metadata_db_path(&self) -> PathBuf {
        self.metadata_dir().join("catalog.db")
    }

    /// 将文件存储到原始数据目录，返回存储后的**绝对路径**
    pub fn store_raw_file(&self, file_name: &str, content: &[u8]) -> Result<PathBuf> {
        let dest = self.raw_dir().join(file_name);
        std::fs::write(&dest, content)
            .with_context(|| format!("Failed to write file to {:?}", dest))?;
        let abs_dest = dest.canonicalize().unwrap_or_else(|_| dest.clone());
        info!("Stored raw file: {:?} ({} bytes)", abs_dest, content.len());
        Ok(abs_dest)
    }

    /// 从外部路径复制文件到原始数据目录
    ///
    /// 返回存储后的**绝对路径**（确保 DataFusion 等引擎能正确读取文件）。
    pub fn import_file(&self, source_path: &Path) -> Result<PathBuf> {
        let file_name = source_path
            .file_name()
            .ok_or_else(|| anyhow::anyhow!("Invalid file name"))?;
        let dest = self.raw_dir().join(file_name);
        std::fs::copy(source_path, &dest)
            .with_context(|| format!("Failed to copy {:?} to {:?}", source_path, dest))?;
        // 返回绝对路径，避免 DataFusion 等引擎因相对路径解析失败
        let abs_dest = dest.canonicalize()
            .unwrap_or_else(|_| dest.clone());
        info!("Imported file: {:?} -> {:?}", source_path, abs_dest);
        Ok(abs_dest)
    }

    /// 获取原始数据目录下某个文件的完整路径
    pub fn raw_file_path(&self, file_name: &str) -> PathBuf {
        self.raw_dir().join(file_name)
    }

    /// 列出原始数据目录中的所有文件
    pub fn list_raw_files(&self) -> Result<Vec<PathBuf>> {
        let mut files = Vec::new();
        for entry in std::fs::read_dir(self.raw_dir())? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                files.push(entry.path());
            }
        }
        Ok(files)
    }

    /// 删除原始数据文件
    pub fn remove_raw_file(&self, file_name: &str) -> Result<()> {
        let path = self.raw_file_path(file_name);
        if path.exists() {
            std::fs::remove_file(&path)?;
            info!("Removed raw file: {:?}", path);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_store_and_list() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = LocalFileStore::new(temp.path())?;

        // 确认目录结构创建
        assert!(store.raw_dir().exists());
        assert!(store.metadata_dir().exists());
        assert!(store.temp_dir().exists());

        // 存储文件
        let path = store.store_raw_file("test.csv", b"a,b\n1,2\n")?;
        assert!(path.exists());

        // 列出文件
        let files = store.list_raw_files()?;
        assert_eq!(files.len(), 1);

        // 删除文件
        store.remove_raw_file("test.csv")?;
        let files = store.list_raw_files()?;
        assert_eq!(files.len(), 0);

        Ok(())
    }

    #[test]
    fn test_import_file() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = LocalFileStore::new(temp.path())?;

        // 创建一个临时源文件
        let src = temp.path().join("external.csv");
        fs::write(&src, "x,y\n3,4\n")?;

        let imported = store.import_file(&src)?;
        assert!(imported.exists());
        assert_eq!(fs::read_to_string(&imported)?, "x,y\n3,4\n");

        Ok(())
    }
}
