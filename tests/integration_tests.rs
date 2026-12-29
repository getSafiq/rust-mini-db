use rust_mini_db::{DbOptions, MiniDb, WriteBatch};
use std::thread;
use tempfile::tempdir;

#[test]
fn wal_crash_recovery_without_flush() {
    let dir = tempdir().unwrap();
    {
        let db = MiniDb::open(dir.path(), DbOptions::default()).unwrap();
        db.put(b"user:1", b"alice").unwrap();
        db.put(b"user:2", b"bob").unwrap();
        db.delete(b"user:1").unwrap();
    }

    let reopened = MiniDb::open(dir.path(), DbOptions::default()).unwrap();
    assert_eq!(reopened.get(b"user:1").unwrap(), None);
    assert_eq!(reopened.get(b"user:2").unwrap(), Some(b"bob".to_vec()));
}

#[test]
fn flush_compaction_overwrites_and_tombstones() {
    let dir = tempdir().unwrap();
    let opts = DbOptions {
        memtable_max_bytes: 256,
        sync_writes: false,
        compaction_trigger_sstables: 10,
        bloom_bits_per_key: 10,
    };
    let db = MiniDb::open(dir.path(), opts.clone()).unwrap();

    for i in 0..80u32 {
        db.put(format!("k{i:03}"), format!("v1-{i}")).unwrap();
    }
    for i in 0..40u32 {
        db.put(format!("k{i:03}"), format!("v2-{i}")).unwrap();
    }
    for i in 40..60u32 {
        db.delete(format!("k{i:03}")).unwrap();
    }
    db.flush().unwrap();

    let before = db.stats();
    assert!(before.sstable_count > 1);

    db.compact().unwrap();
    let after = db.stats();
    assert_eq!(after.sstable_count, 1);
    assert!(after.compactions_completed >= 1);

    drop(db);
    let reopened = MiniDb::open(dir.path(), opts).unwrap();
    for i in 0..40u32 {
        assert_eq!(
            reopened.get(format!("k{i:03}")).unwrap(),
            Some(format!("v2-{i}").into_bytes())
        );
    }
    for i in 40..60u32 {
        assert_eq!(reopened.get(format!("k{i:03}")).unwrap(), None);
    }
    for i in 60..80u32 {
        assert_eq!(
            reopened.get(format!("k{i:03}")).unwrap(),
            Some(format!("v1-{i}").into_bytes())
        );
    }
}

#[test]
fn range_scan_across_memtable_and_sstables() {
    let dir = tempdir().unwrap();
    let db = MiniDb::open(dir.path(), DbOptions::default()).unwrap();

    db.put(b"a", b"1").unwrap();
    db.put(b"b", b"2").unwrap();
    db.put(b"c", b"3").unwrap();
    db.flush().unwrap();

    db.put(b"b", b"22").unwrap();
    db.delete(b"c").unwrap();
    db.put(b"d", b"4").unwrap();

    let scanned = db.scan(Some(b"a"), Some(b"e")).unwrap();
    assert_eq!(
        scanned,
        vec![
            (b"a".to_vec(), b"1".to_vec()),
            (b"b".to_vec(), b"22".to_vec()),
            (b"d".to_vec(), b"4".to_vec()),
        ]
    );
}

#[test]
fn write_batch_and_concurrent_access() {
    let dir = tempdir().unwrap();
    let db = MiniDb::open(
        dir.path(),
        DbOptions {
            memtable_max_bytes: 1024,
            compaction_trigger_sstables: 3,
            ..Default::default()
        },
    )
    .unwrap();

    let mut batch = WriteBatch::new();
    batch
        .put(b"batch:1", b"one")
        .put(b"batch:2", b"two")
        .delete(b"batch:1");
    assert_eq!(batch.len(), 3);
    db.write_batch(batch).unwrap();
    assert_eq!(db.get(b"batch:1").unwrap(), None);
    assert_eq!(db.get(b"batch:2").unwrap(), Some(b"two".to_vec()));

    let mut handles = Vec::new();
    for t in 0..4u32 {
        let db_clone = db.clone();
        handles.push(thread::spawn(move || {
            for i in 0..50u32 {
                let k = format!("t{t}-k{i:03}");
                let v = format!("val-{t}-{i}");
                db_clone.put(&k, &v).unwrap();
                assert_eq!(db_clone.get(&k).unwrap(), Some(v.into_bytes()));
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
}

#[test]
fn prefix_scan_merges_updates_and_tombstones() {
    let dir = tempdir().unwrap();
    let db = MiniDb::open(dir.path(), DbOptions::default()).unwrap();
    db.put(b"user", b"before").unwrap();
    db.put(b"user:1", b"original").unwrap();
    db.put(b"user:2", b"removed").unwrap();
    db.put(b"user;", b"after").unwrap();
    db.flush().unwrap();

    db.put(b"user:1", b"updated").unwrap();
    db.delete(b"user:2").unwrap();
    db.put(b"user:", b"exact").unwrap();
    let expected = vec![
        (b"user:".to_vec(), b"exact".to_vec()),
        (b"user:1".to_vec(), b"updated".to_vec()),
    ];

    assert_eq!(db.prefix_scan(b"user:").unwrap(), expected);
    db.compact().unwrap();
    assert_eq!(db.prefix_scan(b"user:").unwrap(), expected);
    assert_eq!(db.prefix_scan(b"").unwrap(), db.scan(None, None).unwrap());
    assert!(db.prefix_scan(b"unknown").unwrap().is_empty());
}

#[test]
fn cli_prefix_scan_filters_keys_and_rejects_range_bounds() {
    let dir = tempdir().unwrap();
    {
        let db = MiniDb::open(dir.path(), DbOptions::default()).unwrap();
        db.put("café:1", "one").unwrap();
        db.put("cafeteria", "two").unwrap();
        db.put("tea", "three").unwrap();
    }

    let scan = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_minidb"))
            .arg("--dir")
            .arg(dir.path())
            .arg("scan")
            .args(args)
            .output()
            .unwrap()
    };
    let output = scan(&["--prefix", "café"]);
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        "café:1 = one"
    );

    for bound in ["--start", "--end"] {
        let invalid = scan(&["--prefix", "café", bound, "tea"]);
        assert_eq!(invalid.status.code(), Some(2));
        let error = String::from_utf8(invalid.stderr).unwrap();
        assert!(error.contains("--prefix") && error.contains(bound));
    }
}

#[test]
fn binary_prefix_scan_matches_only_the_requested_keys() {
    let dir = tempdir().unwrap();
    let db = MiniDb::open(dir.path(), DbOptions::default()).unwrap();
    let keys: &[&[u8]] = &[b"a", b"a\xff", b"a\xff\0", b"b", b"\xff", b"\xff\xff"];
    for key in keys {
        db.put(key, b"value").unwrap();
    }
    db.flush().unwrap();

    for prefix in [b"a\xff".as_slice(), b"\xff", b"\xff\xff"] {
        let matches: Vec<_> = db
            .prefix_scan(prefix)
            .unwrap()
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        let expected: Vec<_> = keys
            .iter()
            .copied()
            .filter(|key| key.starts_with(prefix))
            .collect();
        assert_eq!(matches, expected);
    }
}
