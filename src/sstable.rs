use crate::bloom::BloomFilter;
use crate::error::{DbError, Result};
use crate::memtable::EntryValue;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 4] = b"MDB1";
const FOOTER_LEN: usize = 28;
const SPARSE_INDEX_INTERVAL: usize = 16;

#[derive(Debug, Clone)]
struct IndexEntry {
    key: Vec<u8>,
    offset: u64,
}

/// Immutable on-disk Sorted String Table with sparse index and Bloom filter.
#[derive(Debug)]
pub struct SsTable {
    pub id: u64,
    pub path: PathBuf,
    index: Vec<IndexEntry>,
    bloom: BloomFilter,
    data_end_offset: u64,
    entry_count: u64,
    file_size: u64,
}

impl SsTable {
    /// Write a sorted sequence of (key, Option<value>) entries to an SSTable file.
    pub fn write<'a, I>(
        id: u64,
        path: impl AsRef<Path>,
        entries: I,
        bloom_bits_per_key: usize,
    ) -> Result<Self>
    where
        I: IntoIterator<Item = (&'a [u8], &'a EntryValue)>,
    {
        let path = path.as_ref().to_path_buf();
        let file = File::create(&path)?;
        let mut writer = BufWriter::new(file);

        let mut index = Vec::new();
        let mut all_keys: Vec<Vec<u8>> = Vec::new();
        let mut offset: u64 = 0;
        let mut count: u64 = 0;

        for (i, (key, val)) in entries.into_iter().enumerate() {
            if i % SPARSE_INDEX_INTERVAL == 0 {
                index.push(IndexEntry {
                    key: key.to_vec(),
                    offset,
                });
            }
            all_keys.push(key.to_vec());

            let (is_tombstone, vbytes): (u8, &[u8]) = match val {
                Some(v) => (0, v.as_slice()),
                None => (1, &[]),
            };
            let klen = key.len() as u32;
            let vlen = vbytes.len() as u32;

            writer.write_all(&klen.to_le_bytes())?;
            writer.write_all(&[is_tombstone])?;
            writer.write_all(&vlen.to_le_bytes())?;
            writer.write_all(key)?;
            writer.write_all(vbytes)?;

            offset += 9 + key.len() as u64 + vbytes.len() as u64;
            count += 1;
        }

        let index_offset = offset;
        writer.write_all(&(index.len() as u32).to_le_bytes())?;
        for entry in &index {
            writer.write_all(&(entry.key.len() as u32).to_le_bytes())?;
            writer.write_all(&entry.key)?;
            writer.write_all(&entry.offset.to_le_bytes())?;
        }
        writer.flush()?;

        let bloom_offset = writer.stream_position()?;
        let key_refs: Vec<&[u8]> = all_keys.iter().map(|k| k.as_slice()).collect();
        let bloom = BloomFilter::build(&key_refs, bloom_bits_per_key);
        let bloom_bytes = bloom.to_bytes();
        writer.write_all(&(bloom_bytes.len() as u32).to_le_bytes())?;
        writer.write_all(&bloom_bytes)?;

        writer.write_all(&index_offset.to_le_bytes())?;
        writer.write_all(&bloom_offset.to_le_bytes())?;
        writer.write_all(&count.to_le_bytes())?;
        writer.write_all(MAGIC)?;
        writer.flush()?;
        writer.get_ref().sync_all()?;

        let file_size = writer.get_ref().metadata()?.len();

        Ok(Self {
            id,
            path,
            index,
            bloom,
            data_end_offset: index_offset,
            entry_count: count,
            file_size,
        })
    }

    /// Open an existing SSTable file and load its sparse index and Bloom filter into memory.
    pub fn open(id: u64, path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let mut file = File::open(&path)?;
        let file_size = file.metadata()?.len();
        if file_size < FOOTER_LEN as u64 {
            return Err(DbError::InvalidFormat(
                "SSTable shorter than footer".to_string(),
            ));
        }

        file.seek(SeekFrom::End(-(FOOTER_LEN as i64)))?;
        let mut footer = [0u8; FOOTER_LEN];
        file.read_exact(&mut footer)?;
        if &footer[24..28] != MAGIC {
            return Err(DbError::InvalidFormat(
                "invalid SSTable magic bytes".to_string(),
            ));
        }

        let index_offset = u64::from_le_bytes(footer[0..8].try_into().unwrap());
        let bloom_offset = u64::from_le_bytes(footer[8..16].try_into().unwrap());
        let entry_count = u64::from_le_bytes(footer[16..24].try_into().unwrap());

        file.seek(SeekFrom::Start(index_offset))?;
        let mut reader = BufReader::new(file);
        let mut idx_len_buf = [0u8; 4];
        reader.read_exact(&mut idx_len_buf)?;
        let idx_len = u32::from_le_bytes(idx_len_buf) as usize;

        let mut index = Vec::with_capacity(idx_len);
        for _ in 0..idx_len {
            let mut klen_buf = [0u8; 4];
            reader.read_exact(&mut klen_buf)?;
            let klen = u32::from_le_bytes(klen_buf) as usize;
            let mut key = vec![0u8; klen];
            reader.read_exact(&mut key)?;
            let mut off_buf = [0u8; 8];
            reader.read_exact(&mut off_buf)?;
            let offset = u64::from_le_bytes(off_buf);
            index.push(IndexEntry { key, offset });
        }

        reader.seek(SeekFrom::Start(bloom_offset))?;
        let mut blen_buf = [0u8; 4];
        reader.read_exact(&mut blen_buf)?;
        let blen = u32::from_le_bytes(blen_buf) as usize;
        let mut bloom_bytes = vec![0u8; blen];
        reader.read_exact(&mut bloom_bytes)?;
        let bloom = BloomFilter::from_bytes(&bloom_bytes)
            .ok_or_else(|| DbError::InvalidFormat("corrupt bloom filter".to_string()))?;

        Ok(Self {
            id,
            path,
            index,
            bloom,
            data_end_offset: index_offset,
            entry_count,
            file_size,
        })
    }

    /// Point lookup using Bloom filter pre-check + binary search on the sparse index.
    pub fn get(&self, target_key: &[u8]) -> Result<Option<EntryValue>> {
        if self.index.is_empty() || !self.bloom.may_contain(target_key) {
            return Ok(None);
        }

        let pos = match self
            .index
            .binary_search_by(|entry| entry.key.as_slice().cmp(target_key))
        {
            Ok(i) => i,
            Err(0) => return Ok(None),
            Err(i) => i - 1,
        };

        let start_offset = self.index[pos].offset;
        let end_offset = self
            .index
            .get(pos + 1)
            .map(|e| e.offset)
            .unwrap_or(self.data_end_offset);

        let mut file = File::open(&self.path)?;
        file.seek(SeekFrom::Start(start_offset))?;
        let mut reader = BufReader::new(file);
        let mut cur = start_offset;

        while cur < end_offset {
            let (key, val, bytes_read) = read_entry(&mut reader)?;
            cur += bytes_read;
            match key.as_slice().cmp(target_key) {
                std::cmp::Ordering::Equal => return Ok(Some(val)),
                std::cmp::Ordering::Greater => return Ok(None),
                std::cmp::Ordering::Less => {}
            }
        }
        Ok(None)
    }

    /// Read all entries from this SSTable in sorted key order.
    pub fn scan_all(&self) -> Result<Vec<(Vec<u8>, EntryValue)>> {
        let file = File::open(&self.path)?;
        let mut reader = BufReader::new(file);
        let mut out = Vec::with_capacity(self.entry_count as usize);
        let mut cur = 0u64;
        while cur < self.data_end_offset {
            let (key, val, bytes_read) = read_entry(&mut reader)?;
            cur += bytes_read;
            out.push((key, val));
        }
        Ok(out)
    }

    pub fn entry_count(&self) -> u64 {
        self.entry_count
    }

    pub fn file_size(&self) -> u64 {
        self.file_size
    }
}

fn read_entry<R: Read>(reader: &mut R) -> Result<(Vec<u8>, EntryValue, u64)> {
    let mut header = [0u8; 9];
    reader.read_exact(&mut header)?;
    let klen = u32::from_le_bytes(header[0..4].try_into().unwrap()) as usize;
    let is_tombstone = header[4];
    let vlen = u32::from_le_bytes(header[5..9].try_into().unwrap()) as usize;

    let mut key = vec![0u8; klen];
    reader.read_exact(&mut key)?;
    let mut value = vec![0u8; vlen];
    reader.read_exact(&mut value)?;

    let entry = if is_tombstone == 1 { None } else { Some(value) };
    Ok((key, entry, 9 + klen as u64 + vlen as u64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use tempfile::tempdir;

    #[test]
    fn write_open_lookup_and_scan_sstable() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("sst_000001.db");

        let mut map: BTreeMap<Vec<u8>, EntryValue> = BTreeMap::new();
        for i in 0..100u32 {
            let k = format!("k{i:04}").into_bytes();
            let v = if i % 10 == 0 {
                None
            } else {
                Some(format!("val-{i}").into_bytes())
            };
            map.insert(k, v);
        }

        let written =
            SsTable::write(1, &path, map.iter().map(|(k, v)| (k.as_slice(), v)), 10).unwrap();
        assert_eq!(written.entry_count(), 100);

        let reopened = SsTable::open(1, &path).unwrap();
        assert_eq!(
            reopened.get(b"k0005").unwrap(),
            Some(Some(b"val-5".to_vec()))
        );
        assert_eq!(reopened.get(b"k0010").unwrap(), Some(None));
        assert_eq!(reopened.get(b"missing").unwrap(), None);
        assert_eq!(reopened.scan_all().unwrap().len(), 100);
    }
}
