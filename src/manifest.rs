use crate::error::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Durable manifest tracking active SSTables (ordered newest-first) and next SSTable ID.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub next_sst_id: u64,
    pub sstables: Vec<u64>,
}

impl Default for Manifest {
    fn default() -> Self {
        Self {
            next_sst_id: 1,
            sstables: Vec::new(),
        }
    }
}

impl Manifest {
    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join("MANIFEST.json");
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = std::fs::read_to_string(path)?;
        Ok(serde_json::from_str(&raw)?)
    }

    /// Persist manifest atomically via temp file + rename.
    pub fn save(&self, dir: &Path) -> Result<()> {
        let tmp = dir.join("MANIFEST.json.tmp");
        let target = dir.join("MANIFEST.json");
        let data = serde_json::to_string_pretty(self)?;
        std::fs::write(&tmp, data)?;
        std::fs::rename(tmp, target)?;
        Ok(())
    }
}
