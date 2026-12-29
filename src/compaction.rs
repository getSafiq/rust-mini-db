use crate::error::Result;
use crate::memtable::EntryValue;
use crate::sstable::SsTable;
use std::collections::BTreeMap;
use std::path::Path;

/// Merge all SSTables (newest-first) into a single compacted SSTable, dropping obsolete
/// versions and tombstones.
pub fn compact_sstables(
    sstables: &[SsTable],
    new_id: u64,
    output_path: &Path,
    bloom_bits_per_key: usize,
) -> Result<Option<SsTable>> {
    let mut merged: BTreeMap<Vec<u8>, EntryValue> = BTreeMap::new();
    for sst in sstables.iter().rev() {
        for (key, val) in sst.scan_all()? {
            merged.insert(key, val);
        }
    }

    let live_entries: BTreeMap<Vec<u8>, EntryValue> = merged
        .into_iter()
        .filter(|(_, val)| val.is_some())
        .collect();

    if live_entries.is_empty() {
        return Ok(None);
    }

    let compacted = SsTable::write(
        new_id,
        output_path,
        live_entries.iter().map(|(k, v)| (k.as_slice(), v)),
        bloom_bits_per_key,
    )?;
    Ok(Some(compacted))
}
