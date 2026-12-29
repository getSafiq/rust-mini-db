use std::collections::BTreeMap;

/// Value stored in the MemTable: Some(bytes) for a live value, None for a tombstone deletion.
pub type EntryValue = Option<Vec<u8>>;

/// In-memory sorted write buffer backed by a BTreeMap.
#[derive(Debug, Default)]
pub struct MemTable {
    entries: BTreeMap<Vec<u8>, EntryValue>,
    approx_bytes: usize,
}

impl MemTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn put(&mut self, key: Vec<u8>, value: Vec<u8>) {
        let delta = key.len() + value.len();
        if let Some(Some(old_val)) = self.entries.insert(key, Some(value)) {
            self.approx_bytes = self.approx_bytes.saturating_sub(old_val.len());
        }
        self.approx_bytes += delta;
    }

    pub fn delete(&mut self, key: Vec<u8>) {
        let klen = key.len();
        match self.entries.insert(key, None) {
            Some(Some(old_val)) => {
                self.approx_bytes = self.approx_bytes.saturating_sub(old_val.len());
            }
            Some(None) => {}
            None => {
                self.approx_bytes += klen;
            }
        }
    }

    /// Returns None if absent, Some(None) if deleted (tombstone), or Some(Some(val)) if present.
    pub fn get(&self, key: &[u8]) -> Option<&EntryValue> {
        self.entries.get(key)
    }

    pub fn approx_bytes(&self) -> usize {
        self.approx_bytes
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&[u8], &EntryValue)> {
        self.entries.iter().map(|(k, v)| (k.as_slice(), v))
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.approx_bytes = 0;
    }
}
