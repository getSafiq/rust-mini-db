# rust-mini-db

[![CI](https://github.com/getSafiq/rust-mini-db/actions/workflows/ci.yml/badge.svg)](https://github.com/getSafiq/rust-mini-db/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-2021-orange.svg)](https://www.rust-lang.org/)

An embedded, persistent Log-Structured Merge-tree (LSM) key-value storage engine written from scratch in pure Rust. Features a CRC32-checksummed Write-Ahead Log (WAL) for crash recovery, in-memory `BTreeMap` MemTable, immutable SSTables with sparse indexes and Bloom filters, automatic compaction, atomic `WriteBatch`, a CLI, and Criterion benchmarks.

## Why / Benefits

- **Write-Optimized Durability:** Every mutation is sequentially appended to a CRC32-checksummed WAL before hitting memory, delivering high write throughput without random disk seeks.
- **Fast Negative Lookups:** Each SSTable embeds a Bloom filter (~1% false-positive rate at 10 bits/key) and a sparse in-memory index so missing keys avoid unnecessary disk reads.
- **Space Reclamation via Compaction:** Multi-SSTable merge compaction deduplicates overwritten keys and purges tombstones automatically when SSTable count crosses a threshold.
- **Zero External Runtime Dependencies:** Pure Rust library and single static binary—embed directly in services or run via CLI/Docker.

## Use Cases

- **Embedded metadata & state stores:** Persist local indices, job checkpoints, or feature flags inside a Rust service without operating a separate database.
- **Edge & IoT telemetry buffering:** High-throughput sequential writes with crash recovery on devices with intermittent power.
- **Storage engine education & prototyping:** Clean, readable LSM-tree architecture ideal for studying RocksDB/LevelDB internals in Rust.

## Who It's For

- Systems & backend engineers building embedded storage or caching layers in Rust
- Distributed systems developers needing a lightweight persistent KV store
- Engineers studying LSM trees, WAL recovery, Bloom filters, and SSTable compaction

## Features

- `put`, `get`, `delete`, range `scan(start..end)`, `prefix_scan(prefix)`, and atomic `WriteBatch`
- CRC32-verified Write-Ahead Log (`wal.log`) with optional `fsync` (`sync_writes`) and automatic crash recovery on `MiniDb::open`
- Immutable SSTables (`sst_XXXXXX.db`) with sparse key index, embedded Bloom filter, and magic footer
- Atomic `MANIFEST.json` updates via write-temp-and-rename
- Full merge-sort compaction dropping stale versions and tombstones
- Thread-safe concurrent access via `Arc<RwLock<_>>`
- CLI (`minidb`) with built-in `bench` command + Criterion benchmark suite (`cargo bench`)

## Architecture

```mermaid
flowchart TD
    Client[Library API / CLI] --> Write[put / delete / WriteBatch]
    Client --> Read[get / scan]

    Write --> WAL[Write-Ahead Log + CRC32]
    Write --> Mem[MemTable BTreeMap]
    Mem -->|size >= threshold| Flush[Flush to Immutable SSTable]
    Flush --> SST[SSTable: Data + Sparse Index + Bloom Filter]
    Flush --> Manifest[Atomic MANIFEST.json]
    SST -->|count >= trigger| Compact[Merge-Sort Compaction]
    Compact --> SST

    Read --> Mem
    Read -->|Bloom Filter + Sparse Index| SST
```

## Tech Stack

- **Language:** Rust (Edition 2021)
- **Checksums:** `crc32fast`
- **CLI & Env Config:** `clap`
- **Error Handling & Logging:** `thiserror`, `tracing`, `tracing-subscriber`
- **Benchmarks:** `criterion`

## Quick Start

### Local (Cargo)

```bash
git clone https://github.com/getSafiq/rust-mini-db.git
cd rust-mini-db
cargo build --release

./target/release/minidb --dir ./mydb put greeting "hello-lsm"
./target/release/minidb --dir ./mydb get greeting
./target/release/minidb --dir ./mydb scan --start a --end z
./target/release/minidb --dir ./mydb scan --prefix greet
./target/release/minidb --dir ./mydb stats
./target/release/minidb --dir ./mydb bench -n 20000
```

Use `scan --prefix <text>` for UTF-8 keys instead of `--start` or `--end`.
An empty prefix (`--prefix ""`) matches every live key. The library accepts
arbitrary bytes, including prefixes ending in `0xff`.

### Docker

```bash
docker build -t rust-mini-db .
docker run --rm -v "$(pwd)/data:/data" rust-mini-db put key1 value1
docker run --rm -v "$(pwd)/data:/data" rust-mini-db get key1
```

## Library Usage Example

```rust
use rust_mini_db::{DbOptions, MiniDb, WriteBatch};

fn main() -> rust_mini_db::Result<()> {
    let db = MiniDb::open("./data", DbOptions::default())?;
    db.put(b"user:100", b"Safiqul")?;

    let mut batch = WriteBatch::new();
    batch.put(b"user:101", b"Sumon").delete(b"user:99");
    db.write_batch(batch)?;

    if let Some(val) = db.get(b"user:100")? {
        println!("Found: {}", String::from_utf8_lossy(&val));
    }
    for (key, value) in db.prefix_scan(b"user:")? {
        println!("{key:?} = {value:?}");
    }
    db.compact()?;
    Ok(())
}
```

## Configuration

| Environment Variable | CLI Flag | Default | Description |
| --- | --- | --- | --- |
| `MINIDB_DIR` | `-d, --dir` | `./data` | Database storage directory |
| `MINIDB_MEMTABLE_BYTES` | `--memtable-bytes` | `2097152` (2 MiB) | MemTable flush threshold in bytes |
| `MINIDB_SYNC_WRITES` | `--sync-writes` | `false` | Call `fsync` after every WAL append |
| `RUST_LOG` | *(env only)* | `warn` | Tracing log filter |

## Testing & Benchmarks

```bash
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo bench
```

## Project Structure

```text
rust-mini-db/
├── benches/
│   └── engine_bench.rs    # Criterion microbenchmarks
├── src/
│   ├── bloom.rs           # Double-hashing Bloom filter
│   ├── compaction.rs      # Multi-SSTable merge compaction
│   ├── db.rs              # MiniDb engine, WriteBatch, concurrency
│   ├── error.rs           # Typed DbError definitions
│   ├── lib.rs             # Public library exports
│   ├── main.rs            # minidb CLI
│   ├── manifest.rs        # Atomic MANIFEST.json persistence
│   ├── memtable.rs        # In-memory BTreeMap write buffer
│   ├── sstable.rs         # Immutable SSTable writer/reader + sparse index
│   └── wal.rs             # CRC32-checksummed Write-Ahead Log
├── tests/
│   └── integration_tests.rs
├── Cargo.toml
├── Dockerfile
└── README.md
```

## Roadmap

- [ ] Multi-level (L0/L1/L2) size-tiered & leveled compaction with key-range overlap pruning
- [ ] Optional LZ4/Snappy block compression for SSTable data blocks
- [ ] Point-in-time read snapshots (MVCC sequence numbers)
- [ ] Prefix-compressed SSTable keys

## Contributing

Contributions are warmly welcome! Whether you want to optimize SSTable block encoding, add compression, improve benchmarks, or expand tests, we'd love to collaborate.

- Read our [Contributing Guide](CONTRIBUTING.md) to get started.
- Check out open [`good first issue`](https://github.com/getSafiq/rust-mini-db/labels/good%20first%20issue) issues for approachable tasks.
- Participation is governed by our [Code of Conduct](CODE_OF_CONDUCT.md).

## License

Licensed under the [MIT License](LICENSE).

## Author

**MD. Safiqul Islam Sumon**
- GitHub: [https://github.com/getSafiq](https://github.com/getSafiq)
- LinkedIn: [https://www.linkedin.com/in/safiqul-islam-sumon/](https://www.linkedin.com/in/safiqul-islam-sumon/)
