use criterion::{criterion_group, criterion_main, Criterion};
use rust_mini_db::{DbOptions, MiniDb};
use tempfile::tempdir;

fn bench_writes_and_reads(c: &mut Criterion) {
    let dir = tempdir().unwrap();
    let db = MiniDb::open(
        dir.path(),
        DbOptions {
            memtable_max_bytes: 512 * 1024,
            sync_writes: false,
            compaction_trigger_sstables: 4,
            bloom_bits_per_key: 10,
        },
    )
    .unwrap();

    let mut counter = 0u64;
    c.bench_function("minidb_put", |b| {
        b.iter(|| {
            let k = format!("key-{counter:010}");
            let v = format!("value-{counter:010}-payload");
            db.put(k.as_bytes(), v.as_bytes()).unwrap();
            counter += 1;
        });
    });

    c.bench_function("minidb_get_existing", |b| {
        let mut idx = 0u64;
        b.iter(|| {
            let k = format!("key-{:010}", idx % counter.max(1));
            let _ = db.get(k.as_bytes()).unwrap();
            idx += 1;
        });
    });

    c.bench_function("minidb_get_missing_bloom", |b| {
        let mut idx = 0u64;
        b.iter(|| {
            let k = format!("absent-{idx:010}");
            let _ = db.get(k.as_bytes()).unwrap();
            idx += 1;
        });
    });
}

criterion_group!(benches, bench_writes_and_reads);
criterion_main!(benches);
