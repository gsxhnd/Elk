//! Snapshot cache (docs/plan/02: cache/repos.json enables instant startup).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::CacheError;
use crate::model::RepoSnapshot;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SnapshotCacheFile {
    pub snapshots: HashMap<PathBuf, RepoSnapshot>,
}

/// JSON cache of the last light snapshots, one file per application home.
pub struct SnapshotCache {
    path: PathBuf,
}

impl SnapshotCache {
    /// `cache_dir` is normally `~/.config/elk/cache`.
    pub fn new(cache_dir: &Path) -> Self {
        SnapshotCache {
            path: cache_dir.join("repos.json"),
        }
    }

    /// Load cached snapshots; missing / corrupt cache yields empty.
    pub fn load(&self) -> HashMap<PathBuf, RepoSnapshot> {
        match std::fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice::<SnapshotCacheFile>(&bytes)
                .map(|file| file.snapshots)
                .unwrap_or_default(),
            Err(_) => HashMap::new(),
        }
    }

    pub fn save(&self, snapshots: &HashMap<PathBuf, RepoSnapshot>) -> Result<(), CacheError> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = SnapshotCacheFile {
            snapshots: snapshots.clone(),
        };
        std::fs::write(&self.path, serde_json::to_vec(&file)?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = SnapshotCache::new(tmp.path());
        let mut map = HashMap::new();
        map.insert(PathBuf::from("/some/repo"), RepoSnapshot::placeholder());
        cache.save(&map).unwrap();
        let loaded = cache.load();
        assert_eq!(loaded.len(), 1);
        assert_eq!(
            loaded.get(&PathBuf::from("/some/repo")),
            Some(&RepoSnapshot::placeholder())
        );
    }

    #[test]
    fn corrupt_cache_yields_empty() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("repos.json"), b"not json").unwrap();
        let cache = SnapshotCache::new(tmp.path());
        assert!(cache.load().is_empty());
    }
}
