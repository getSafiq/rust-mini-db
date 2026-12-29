use crate::compaction::compact_sstables;
use crate::error::{DbError, Result};
use crate::manifest::Manifest;
use crate::memtable::{EntryValue, MemTable};
use crate::sstable::SsTable;
use crate::wal::{WalRecord, WriteAheadLog};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use tracing::{debug, info};

/// Configuration options for opening a MiniDb instance.
#[derive(Debug, Clone)]
pub struct DbOptions {
    pub memtable_max_bytes: usize,
    pub sync_writes: bool,
    pub compaction_trigger_sstables: usize,
    pub bloom_bits_per_key: usize,
}

impl Default for DbOptions {
    fn default() -> Self {
        Self {
            memtable_max_bytes: 2 * 1024 * 1024,
            sync_writes: false,
            compaction_trigger_sstables: 4,
            bloom_bits_per_key: 10,
        }
    }
}

/// Atomic batch of write and delete operations.
#[derive(Debug, Default, Clone)]
pub struct WriteBatch {
    ops: Vec<WalRecord>,
}

impl WriteBatch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn put(&mut self, key: impl Into<Vec<u8>>, value: impl Into<Vec<u8>>) -> &mut Self {
        self.ops.push(WalRecord::Put {
            key: key.into(),
            value: value.into(),
        });
        self
    }

    pub fn delete(&mut self, key: impl Into<Vec<u8>>) -> &mut Self {
        self.ops.push(WalRecord::Delete { key: key.into() });
        self
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }
}

/// Runtime storage engine statistics.
#[derive(Debug, Clone, Serialize)]
pub struct DbStats {
    pub memtable_entries: usize,
    pub memtable_bytes: usize,
    pub sstable_count: usize,
    pub sstable_total_bytes: u64,
    pub wal_bytes: u64,
    pub compactions_completed: u64,
}

struct DbInner {
    dir: PathBuf,
    options: DbOptions,
    memtable: MemTable,
    wal: WriteAheadLog,
    sstables: Vec<SsTable>,
    manifest: Manifest,
    compactions_completed: u64,
}

/// Embedded LSM-tree key-value storage engine.
#[derive(Clone)]
pub struct MiniDb {
    inner: Arc<RwLock<DbInner>>,
}

impl MiniDb {
    pub fn open(dir: impl AsRef<Path>, options: DbOptions) -> Result<Self> {
        if options.memtable_max_bytes == 0 {
            return Err(DbError::InvalidOption(
                "memtable_max_bytes must be greater than 0".to_string(),
            ));
        }
        let dir = dir.as_ref().to_path_buf();
        std::fs::create_dir_all(&dir)?;

        let manifest = Manifest::load(&dir)?;
        let mut sstables = Vec::with_capacity(manifest.sstables.len());
        for &id in &manifest.sstables {
            let path = sst_path(&dir, id);
            sstables.push(SsTable::open(id, path)?);
        }

        let wal_path = dir.join("wal.log");
        let replayed = WriteAheadLog::replay(&wal_path)?;
        let mut memtable = MemTable::new();
        for rec in replayed {
            match rec {
                WalRecord::Put { key, value } => memtable.put(key, value),
                WalRecord::Delete { key } => memtable.delete(key),
            }
        }
        let wal = WriteAheadLog::open(&wal_path, options.sync_writes)?;

        info!(
            dir = %dir.display(),
            sstables = sstables.len(),
            replayed_entries = memtable.len(),
            "opened MiniDb"
        );

        Ok(Self {
            inner: Arc::new(RwLock::new(DbInner {
                dir,
                options,
                memtable,
                wal,
                sstables,
                manifest,
                compactions_completed: 0,
            })),
        })
    }

    pub fn put(&self, key: impl AsRef<[u8]>, value: impl AsRef<[u8]>) -> Result<()> {
        let mut guard = self.inner.write().expect("db lock poisoned");
        let k = key.as_ref().to_vec();
        let v = value.as_ref().to_vec();
        guard.wal.append(&WalRecord::Put {
            key: k.clone(),
            value: v.clone(),
        })?;
        guard.memtable.put(k, v);
        guard.maybe_flush_and_compact()
    }

    pub fn delete(&self, key: impl AsRef<[u8]>) -> Result<()> {
        let mut guard = self.inner.write().expect("db lock poisoned");
        let k = key.as_ref().to_vec();
        guard.wal.append(&WalRecord::Delete { key: k.clone() })?;
        guard.memtable.delete(k);
        guard.maybe_flush_and_compact()
    }

    pub fn write_batch(&self, batch: WriteBatch) -> Result<()> {
        let mut guard = self.inner.write().expect("db lock poisoned");
        for op in batch.ops {
            guard.wal.append(&op)?;
            match op {
                WalRecord::Put { key, value } => guard.memtable.put(key, value),
                WalRecord::Delete { key } => guard.memtable.delete(key),
            }
        }
        guard.maybe_flush_and_compact()
    }

    pub fn get(&self, key: impl AsRef<[u8]>) -> Result<Option<Vec<u8>>> {
        let key = key.as_ref();
        let guard = self.inner.read().expect("db lock poisoned");

        if let Some(entry) = guard.memtable.get(key) {
            return Ok(entry.clone());
        }

        for sst in &guard.sstables {
            if let Some(entry) = sst.get(key)? {
                return Ok(entry);
            }
        }
        Ok(None)
    }

    pub fn scan(
        &self,
        start: Option<&[u8]>,
        end: Option<&[u8]>,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>> {
        let guard = self.inner.read().expect("db lock poisoned");
        let mut merged: BTreeMap<Vec<u8>, EntryValue> = BTreeMap::new();

        for sst in guard.sstables.iter().rev() {
            for (k, v) in sst.scan_all()? {
                if in_bounds(&k, start, end) {
                    merged.insert(k, v);
                }
            }
        }
        for (k, v) in guard.memtable.iter() {
            if in_bounds(k, start, end) {
                merged.insert(k.to_vec(), v.clone());
            }
        }

        Ok(merged
            .into_iter()
            .filter_map(|(k, v)| v.map(|val| (k, val)))
            .collect())
    }

    /// Return live key-value pairs whose keys start with `prefix`, in byte order.
    ///
    /// An empty prefix scans the entire database.
    pub fn prefix_scan(&self, prefix: &[u8]) -> Result<Vec<(Vec<u8>, Vec<u8>)>> {
        let end = prefix_end(prefix);
        self.scan(Some(prefix), end.as_deref())
    }

    pub fn flush(&self) -> Result<()> {
        let mut guard = self.inner.write().expect("db lock poisoned");
        guard.flush_memtable()
    }

    pub fn compact(&self) -> Result<()> {
        let mut guard = self.inner.write().expect("db lock poisoned");
        if !guard.memtable.is_empty() {
            guard.flush_memtable()?;
        }
        guard.run_compaction()
    }

    pub fn stats(&self) -> DbStats {
        let guard = self.inner.read().expect("db lock poisoned");
        DbStats {
            memtable_entries: guard.memtable.len(),
            memtable_bytes: guard.memtable.approx_bytes(),
            sstable_count: guard.sstables.len(),
            sstable_total_bytes: guard.sstables.iter().map(|s| s.file_size()).sum(),
            wal_bytes: guard.wal.size_bytes(),
            compactions_completed: guard.compactions_completed,
        }
    }
}

impl DbInner {
    fn maybe_flush_and_compact(&mut self) -> Result<()> {
        if self.memtable.approx_bytes() >= self.options.memtable_max_bytes {
            self.flush_memtable()?;
            if self.sstables.len() >= self.options.compaction_trigger_sstables {
                self.run_compaction()?;
            }
        }
        Ok(())
    }

    fn flush_memtable(&mut self) -> Result<()> {
        if self.memtable.is_empty() {
            return Ok(());
        }
        let id = self.manifest.next_sst_id;
        self.manifest.next_sst_id += 1;
        let path = sst_path(&self.dir, id);

        let sst = SsTable::write(
            id,
            &path,
            self.memtable.iter(),
            self.options.bloom_bits_per_key,
        )?;
        self.sstables.insert(0, sst);
        self.manifest.sstables.insert(0, id);
        self.manifest.save(&self.dir)?;

        self.memtable.clear();
        self.wal.reset()?;
        debug!(sst_id = id, "flushed MemTable to SSTable");
        Ok(())
    }

    fn run_compaction(&mut self) -> Result<()> {
        if self.sstables.len() <= 1 {
            return Ok(());
        }
        let old_ids: Vec<u64> = self.sstables.iter().map(|s| s.id).collect();
        let new_id = self.manifest.next_sst_id;
        self.manifest.next_sst_id += 1;
        let out_path = sst_path(&self.dir, new_id);

        let compacted = compact_sstables(
            &self.sstables,
            new_id,
            &out_path,
            self.options.bloom_bits_per_key,
        )?;

        self.sstables.clear();
        self.manifest.sstables.clear();
        if let Some(sst) = compacted {
            self.manifest.sstables.push(sst.id);
            self.sstables.push(sst);
        }
        self.manifest.save(&self.dir)?;

        for old_id in old_ids {
            let p = sst_path(&self.dir, old_id);
            let _ = std::fs::remove_file(p);
        }
        self.compactions_completed += 1;
        info!(new_sst_id = new_id, "compaction completed");
        Ok(())
    }
}

fn sst_path(dir: &Path, id: u64) -> PathBuf {
    dir.join(format!("sst_{id:06}.db"))
}

fn in_bounds(key: &[u8], start: Option<&[u8]>, end: Option<&[u8]>) -> bool {
    if let Some(s) = start {
        if key < s {
            return false;
        }
    }
    if let Some(e) = end {
        if key >= e {
            return false;
        }
    }
    true
}

// Increment the last non-0xff byte and discard the suffix. Empty and all-0xff
// prefixes have no finite upper bound.
fn prefix_end(prefix: &[u8]) -> Option<Vec<u8>> {
    let pos = prefix.iter().rposition(|&byte| byte != u8::MAX)?;
    let mut end = prefix[..=pos].to_vec();
    end[pos] += 1;
    Some(end)
}

#[cfg(test)]
mod tests {
    use super::prefix_end;

    #[test]
    fn exclusive_end_for_byte_prefixes() {
        assert_eq!(prefix_end(b"user:"), Some(b"user;".to_vec()));
        assert_eq!(prefix_end(b"a\xff\xff"), Some(b"b".to_vec()));
        assert_eq!(prefix_end(b"\xff\x00"), Some(vec![0xff, 1]));
        assert_eq!(prefix_end(b"\xff\xff"), None);
        assert_eq!(prefix_end(b""), None);
    }
}
