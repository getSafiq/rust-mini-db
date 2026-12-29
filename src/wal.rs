use crate::error::{DbError, Result};
use std::fs::{File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

const OP_PUT: u8 = 1;
const OP_DELETE: u8 = 2;

/// Operation persisted in the Write-Ahead Log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WalRecord {
    Put { key: Vec<u8>, value: Vec<u8> },
    Delete { key: Vec<u8> },
}

/// Append-only Write-Ahead Log with CRC32 checksummed frames for crash recovery.
pub struct WriteAheadLog {
    path: PathBuf,
    writer: BufWriter<File>,
    sync_writes: bool,
    size_bytes: u64,
}

impl WriteAheadLog {
    pub fn open(path: impl AsRef<Path>, sync_writes: bool) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .read(true)
            .open(&path)?;
        let size_bytes = file.metadata()?.len();
        Ok(Self {
            path,
            writer: BufWriter::new(file),
            sync_writes,
            size_bytes,
        })
    }

    pub fn append(&mut self, record: &WalRecord) -> Result<()> {
        let mut payload = Vec::new();
        match record {
            WalRecord::Put { key, value } => {
                payload.push(OP_PUT);
                payload.extend_from_slice(&(key.len() as u32).to_le_bytes());
                payload.extend_from_slice(&(value.len() as u32).to_le_bytes());
                payload.extend_from_slice(key);
                payload.extend_from_slice(value);
            }
            WalRecord::Delete { key } => {
                payload.push(OP_DELETE);
                payload.extend_from_slice(&(key.len() as u32).to_le_bytes());
                payload.extend_from_slice(&0u32.to_le_bytes());
                payload.extend_from_slice(key);
            }
        }

        let crc = crc32fast::hash(&payload);
        let len = payload.len() as u32;

        self.writer.write_all(&len.to_le_bytes())?;
        self.writer.write_all(&crc.to_le_bytes())?;
        self.writer.write_all(&payload)?;
        self.writer.flush()?;
        if self.sync_writes {
            self.writer.get_ref().sync_data()?;
        }
        self.size_bytes += 8 + payload.len() as u64;
        Ok(())
    }

    /// Replay all valid records from an existing WAL file.
    pub fn replay(path: impl AsRef<Path>) -> Result<Vec<WalRecord>> {
        let path = path.as_ref();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let file = File::open(path)?;
        let mut reader = BufReader::new(file);
        let mut records = Vec::new();

        loop {
            let mut header = [0u8; 8];
            match reader.read_exact(&mut header) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(DbError::Io(e)),
            }

            let len = u32::from_le_bytes(header[0..4].try_into().unwrap()) as usize;
            let expected_crc = u32::from_le_bytes(header[4..8].try_into().unwrap());

            let mut payload = vec![0u8; len];
            reader
                .read_exact(&mut payload)
                .map_err(|_| DbError::Corruption("truncated WAL record payload".to_string()))?;

            let actual_crc = crc32fast::hash(&payload);
            if actual_crc != expected_crc {
                return Err(DbError::Corruption(format!(
                    "WAL checksum mismatch: expected {expected_crc:#x}, got {actual_crc:#x}"
                )));
            }

            if payload.len() < 9 {
                return Err(DbError::Corruption(
                    "WAL payload shorter than header".to_string(),
                ));
            }
            let op = payload[0];
            let klen = u32::from_le_bytes(payload[1..5].try_into().unwrap()) as usize;
            let vlen = u32::from_le_bytes(payload[5..9].try_into().unwrap()) as usize;
            if 9 + klen + vlen != payload.len() {
                return Err(DbError::Corruption(
                    "WAL record length mismatch".to_string(),
                ));
            }
            let key = payload[9..9 + klen].to_vec();
            let value = payload[9 + klen..9 + klen + vlen].to_vec();

            match op {
                OP_PUT => records.push(WalRecord::Put { key, value }),
                OP_DELETE => records.push(WalRecord::Delete { key }),
                _ => {
                    return Err(DbError::Corruption(format!("unknown WAL op code: {op}")));
                }
            }
        }
        Ok(records)
    }

    /// Truncate the WAL after the active memtable has been safely flushed to an SSTable.
    pub fn reset(&mut self) -> Result<()> {
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&self.path)?;
        if self.sync_writes {
            file.sync_all()?;
        }
        self.writer = BufWriter::new(file);
        self.size_bytes = 0;
        Ok(())
    }

    pub fn size_bytes(&self) -> u64 {
        self.size_bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn wal_append_replay_and_detect_corruption() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("wal.log");
        {
            let mut wal = WriteAheadLog::open(&path, false).unwrap();
            wal.append(&WalRecord::Put {
                key: b"alpha".to_vec(),
                value: b"123".to_vec(),
            })
            .unwrap();
            wal.append(&WalRecord::Delete {
                key: b"alpha".to_vec(),
            })
            .unwrap();
        }
        let replayed = WriteAheadLog::replay(&path).unwrap();
        assert_eq!(replayed.len(), 2);
        assert_eq!(
            replayed[0],
            WalRecord::Put {
                key: b"alpha".to_vec(),
                value: b"123".to_vec()
            }
        );
        assert_eq!(
            replayed[1],
            WalRecord::Delete {
                key: b"alpha".to_vec()
            }
        );

        let mut raw = std::fs::read(&path).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 0xFF;
        std::fs::write(&path, raw).unwrap();
        assert!(matches!(
            WriteAheadLog::replay(&path),
            Err(DbError::Corruption(_))
        ));
    }
}
