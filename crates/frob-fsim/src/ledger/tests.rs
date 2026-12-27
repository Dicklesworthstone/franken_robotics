#![forbid(unsafe_code)]

//! Unit tests for `frob_fsim::ledger` (`BD-009`, `INT-FSQL-01`).
//!
//! Scratch databases are placed under `${BIG_SCRATCH:-$TMPDIR}/frob-BrownHeron/`
//! and never deleted (`COMMON.md` 9b).

use std::fs::{self, OpenOptions as FsOpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::{
    CommitSeq, FsqliteLedger, Ledger, LedgerRefusalKind, LedgerTxn, OpenOptions, RecoveryReport,
    SchemaVersion, TableId,
};

/// Exercise the public `Ledger` / `LedgerTxn` trait surface generically (not just
/// `FsqliteLedger` inherent methods) so trait bounds remain compile-verified.
fn trait_roundtrip_put<L: Ledger>(
    ledger: &mut L,
    table: TableId,
    key: &[u8],
    val: &[u8],
) -> CommitSeq {
    let mut txn = ledger.begin().expect("trait begin");
    txn.put(table, key, val).expect("trait put");
    assert_eq!(
        txn.get(table, key).expect("trait get").as_deref(),
        Some(val)
    );
    txn.commit().expect("trait commit")
}

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch_db(tag: &str) -> PathBuf {
    let base = std::env::var_os("BIG_SCRATCH")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = base.join("frob-BrownHeron").join(format!(
        "bd009-unit-{tag}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create unit scratch directory");
    dir.join("ledger.db")
}

fn durable_snapshot(db_path: &Path) -> Vec<(String, Vec<u8>)> {
    let dir = db_path.parent().expect("db path has parent");
    let stem = db_path
        .file_name()
        .expect("db path has file name")
        .to_string_lossy()
        .into_owned();
    let mut entries: Vec<(String, Vec<u8>)> = fs::read_dir(dir)
        .expect("read scratch dir")
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            // Exclude volatile lock/shm scratch files (only compare durable db + wal).
            if name.starts_with(&stem)
                && !name.ends_with("-shm")
                && !name.ends_with(".fsqlite-shm")
                && !name.ends_with(".frob-writer.lock")
            {
                fs::read(e.path()).ok().map(|b| (name, b))
            } else {
                None
            }
        })
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries
}

fn flip_one_byte_at(path: &Path, offset: u64) {
    let mut f = FsOpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .expect("open file to flip one byte");
    let mut orig = [0u8; 1];
    f.seek(SeekFrom::Start(offset)).expect("seek read");
    std::io::Read::read_exact(&mut f, &mut orig).expect("read target byte");
    orig[0] ^= 0x01;
    f.seek(SeekFrom::Start(offset)).expect("seek write");
    f.write_all(&orig).expect("write flipped byte");
    f.sync_all().expect("sync flipped byte");
}

fn sidecar_file(db_path: &Path, suffix: &str) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn find_wal_sidecar(db_path: &Path) -> PathBuf {
    ["-wal", ".fsqlite-wal"]
        .into_iter()
        .map(|suffix| sidecar_file(db_path, suffix))
        .find(|p| fs::metadata(p).is_ok_and(|m| m.len() > 32))
        .expect("expected active WAL sidecar (> 32 bytes)")
}

fn find_payload_in_committed_wal_frame(wal_path: &Path, needle: &[u8]) -> u64 {
    let bytes = fs::read(wal_path).expect("read WAL sidecar");
    assert!(
        bytes.len() >= 32,
        "WAL sidecar `{}` must hold a full 32-byte header, got {} bytes",
        wal_path.display(),
        bytes.len()
    );
    let page_size = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    assert!(
        (512..=65536).contains(&page_size) && page_size.is_power_of_two(),
        "unexpected WAL page size {page_size}"
    );
    let hdr_salt1 = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let hdr_salt2 = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    let frame_size = 24 + page_size;
    let pos = bytes
        .windows(needle.len())
        .position(|w| w == needle)
        .expect("committed sentinel payload must exist inside active WAL sidecar");
    assert!(
        pos >= 32,
        "sentinel matched inside WAL header at offset {pos}"
    );
    let rel = pos - 32;
    let frame_idx = rel / frame_size;
    let in_frame = rel % frame_size;
    assert!(
        in_frame >= 24 && in_frame + needle.len() <= frame_size,
        "sentinel at offset {pos} must reside inside a single WAL frame payload"
    );

    let mut off = 32 + frame_idx * frame_size;
    let mut saw_commit = false;
    while bytes.len().saturating_sub(off) >= frame_size {
        let f = &bytes[off..off + frame_size];
        let pno = u32::from_be_bytes([f[0], f[1], f[2], f[3]]);
        let db_size = u32::from_be_bytes([f[4], f[5], f[6], f[7]]);
        let s1 = u32::from_be_bytes([f[8], f[9], f[10], f[11]]);
        let s2 = u32::from_be_bytes([f[12], f[13], f[14], f[15]]);
        if pno == 0 || s1 != hdr_salt1 || s2 != hdr_salt2 {
            break;
        }
        if db_size > 0 {
            saw_commit = true;
            break;
        }
        off += frame_size;
    }
    assert!(
        saw_commit,
        "sentinel at offset {pos} in `{}` must belong to a committed WAL transaction",
        wal_path.display()
    );
    (pos + 8) as u64
}

fn sentinel_payload(sentinel: &[u8], tag: u8) -> Vec<u8> {
    let mut payload = Vec::with_capacity(512);
    payload.extend_from_slice(sentinel);
    payload.push(tag);
    payload.resize(512, tag.wrapping_mul(37).wrapping_add(13));
    payload
}

fn commit_single_run_store(tag: &str, schema: SchemaVersion, key: &[u8], val: &[u8]) -> PathBuf {
    let db = scratch_db(tag);
    {
        let mut ledger = FsqliteLedger::open(&db, schema, OpenOptions::default())
            .expect("open fresh single-commit ledger");
        let mut txn = ledger.begin().expect("begin single commit");
        txn.put(TableId::Run, key, val).expect("put single row");
        assert_eq!(txn.commit().expect("commit single row"), CommitSeq::new(1));
    }
    db
}

fn commit_prefix_and_sentinel_tail(
    ledger: &mut FsqliteLedger,
    prefix_key: &[u8],
    prefix_val: &[u8],
    tail_prefix: &str,
    sentinel: &[u8],
) {
    // Transaction 1: valid committed prefix.
    let mut txn1 = ledger.begin().expect("begin prefix txn");
    txn1.put(TableId::Run, prefix_key, prefix_val)
        .expect("put prefix run");
    txn1.put(TableId::Episode, b"r:prefix/0/0", prefix_val)
        .expect("put prefix episode");
    assert_eq!(txn1.commit().expect("commit prefix txn"), CommitSeq::new(1));

    // Transaction 2: committed tail rows residing in the active WAL.
    let mut txn2 = ledger.begin().expect("begin sentinel tail txn");
    txn2.put(
        TableId::Run,
        tail_prefix.as_bytes(),
        &sentinel_payload(sentinel, 0),
    )
    .expect("put tail run");
    for i in 1u8..=4 {
        txn2.put(
            TableId::Episode,
            format!("{tail_prefix}/0/{i}").as_bytes(),
            &sentinel_payload(sentinel, i),
        )
        .expect("put tail episode");
    }
    assert_eq!(
        txn2.commit().expect("commit sentinel tail txn"),
        CommitSeq::new(2)
    );
}

fn create_prefix_and_sentinel_store(tag: &str, sentinel: &[u8]) -> (PathBuf, PathBuf) {
    let db = scratch_db(tag);
    {
        let mut ledger = FsqliteLedger::open(&db, SchemaVersion::M0, OpenOptions::default())
            .expect("open fresh prefix+tail ledger");
        commit_prefix_and_sentinel_tail(
            &mut ledger,
            b"r:prefix",
            b"committed-prefix-row",
            "r:tail",
            sentinel,
        );
    }
    let wal = find_wal_sidecar(&db);
    (db, wal)
}

fn assert_open_refuses_integrity_preserving_durable_bytes(
    open_path: &Path,
    snapshot_db: &Path,
    opts: OpenOptions,
    expected_context: &str,
) {
    let before = durable_snapshot(snapshot_db);
    let err = FsqliteLedger::open(open_path, SchemaVersion::M0, opts)
        .expect_err("corrupted WAL must be refused directly on open");
    assert!(
        err.is_integrity(),
        "expected Integrity refusal, got: {err:?}"
    );
    assert!(
        !err.is_retryable(),
        "Integrity refusal must never be retryable"
    );
    assert_eq!(err.context, expected_context);
    assert_eq!(
        before,
        durable_snapshot(snapshot_db),
        "refused open must preserve database and WAL bytes bit-for-bit"
    );
}

fn assert_clean_reopen_row(
    reopened: &FsqliteLedger,
    expected_report: RecoveryReport,
    key: &[u8],
    expected_val: &[u8],
    expected_seq: u64,
) {
    assert_eq!(reopened.recovered(), expected_report);
    assert_eq!(
        reopened
            .get_committed(TableId::Run, key)
            .expect("read committed row"),
        Some(expected_val.to_vec())
    );
    assert_eq!(
        reopened.latest_commit_seq().expect("commit seq"),
        CommitSeq::new(expected_seq)
    );
    assert!(
        reopened
            .integrity_check()
            .expect("integrity check")
            .is_clean()
    );
}

#[test]
fn open_write_read() {
    let db = scratch_db("open-write-read");
    let rows: Vec<(TableId, Vec<u8>, Vec<u8>)> = (0u8..8)
        .map(|i| {
            let table = if i == 0 {
                TableId::Run
            } else if i == 7 {
                TableId::Meta
            } else {
                TableId::Episode
            };
            let key = format!("row-key-{i:02}").into_bytes();
            let val = format!(
                "canonical-payload-{i:02}-{:064x}",
                u64::from(i) * 0x9E37_79B9
            )
            .into_bytes();
            (table, key, val)
        })
        .collect();

    {
        let mut ledger = FsqliteLedger::open(&db, SchemaVersion::M0, OpenOptions::default())
            .expect("open fresh ledger");
        assert_eq!(ledger.durability_config().journal_mode, "WAL");
        assert_eq!(ledger.durability_config().synchronous, "FULL");

        let mut txn = ledger.begin().expect("begin transaction");
        for (table, key, val) in &rows {
            txn.put(*table, key, val).expect("put row");
        }
        // Read-your-own-writes inside the open transaction.
        for (table, key, val) in &rows {
            assert_eq!(
                txn.get(*table, key).expect("get inside txn").as_deref(),
                Some(val.as_slice())
            );
        }
        let seq = txn.commit().expect("commit transaction");
        assert_eq!(seq, CommitSeq::new(1));
        assert_eq!(seq.to_json_string(), "1");

        let seq2 = trait_roundtrip_put(&mut ledger, TableId::Meta, b"trait-check", b"trait-ok");
        assert_eq!(seq2, CommitSeq::new(2));
    }

    // Reopen and verify all 8 rows read back byte-identical and integrity_check is clean.
    let reopened =
        FsqliteLedger::open(&db, SchemaVersion::M0, OpenOptions::default()).expect("reopen ledger");
    let report = reopened
        .integrity_check()
        .expect("integrity check after reopen");
    assert!(
        report.is_clean(),
        "expected clean integrity report, got {report:?}"
    );
    for (table, key, val) in &rows {
        let got = reopened
            .get_committed(*table, key)
            .expect("read committed row")
            .expect("row must exist after reopen");
        assert_eq!(
            &got,
            val,
            "row bytes must match byte-for-byte for {:?}",
            String::from_utf8_lossy(key)
        );
    }
}

#[test]
fn rollback_on_drop() {
    let db = scratch_db("rollback-on-drop");
    let mut ledger =
        FsqliteLedger::open(&db, SchemaVersion::M0, OpenOptions::default()).expect("open ledger");

    {
        let mut txn = ledger.begin().expect("begin doomed txn");
        txn.put(TableId::Run, b"doomed-run", b"must-not-persist")
            .expect("put doomed run");
        txn.put(TableId::Episode, b"doomed-ep", b"also-must-not-persist")
            .expect("put doomed episode");
        // Drop `txn` without calling `commit()`.
    }

    assert_eq!(
        ledger
            .get_committed(TableId::Run, b"doomed-run")
            .expect("read doomed run"),
        None,
        "dropped transaction must leave no row in run table"
    );
    assert_eq!(
        ledger
            .get_committed(TableId::Episode, b"doomed-ep")
            .expect("read doomed episode"),
        None,
        "dropped transaction must leave no row in episode table"
    );
    assert_eq!(
        ledger.latest_commit_seq().expect("latest seq"),
        CommitSeq::new(0),
        "rolled-back transaction must not advance commit_seq"
    );

    // Reopen to confirm nothing leaked to durable storage either.
    drop(ledger);
    let reopened =
        FsqliteLedger::open(&db, SchemaVersion::M0, OpenOptions::default()).expect("reopen");
    assert_eq!(
        reopened
            .get_committed(TableId::Run, b"doomed-run")
            .expect("read"),
        None
    );
    assert_eq!(
        reopened
            .get_committed(TableId::Episode, b"doomed-ep")
            .expect("read"),
        None
    );
    assert_eq!(
        reopened.latest_commit_seq().expect("seq"),
        CommitSeq::new(0)
    );
}

#[test]
fn commit_seq_monotone() {
    let db = scratch_db("commit-seq-monotone");
    let mut ledger =
        FsqliteLedger::open(&db, SchemaVersion::M0, OpenOptions::default()).expect("open ledger");

    for expected in 1u64..=1000 {
        let mut txn = ledger.begin().expect("begin");
        let key = format!("k{expected:04}").into_bytes();
        let val = expected.to_le_bytes();
        txn.put(TableId::Episode, &key, &val).expect("put");
        let seq = txn.commit().expect("commit");
        assert_eq!(
            seq,
            CommitSeq::new(expected),
            "commit_seq must advance monotonically with no gap"
        );
    }

    assert_eq!(
        ledger.latest_commit_seq().expect("latest seq"),
        CommitSeq::new(1000)
    );
    drop(ledger);

    let reopened =
        FsqliteLedger::open(&db, SchemaVersion::M0, OpenOptions::default()).expect("reopen");
    assert_eq!(
        reopened.latest_commit_seq().expect("reopened seq"),
        CommitSeq::new(1000)
    );
}

#[test]
fn newer_schema_refused() {
    let db = scratch_db("newer-schema-refused");
    {
        let mut newer = FsqliteLedger::open(&db, SchemaVersion::new(2), OpenOptions::default())
            .expect("create v2 ledger");
        let mut txn = newer.begin().expect("begin v2");
        txn.put(TableId::Run, b"run-v2", b"written-by-v2")
            .expect("put v2");
        txn.commit().expect("commit v2");
    }
    thread::sleep(Duration::from_millis(30));

    let before = durable_snapshot(&db);
    let err = FsqliteLedger::open(&db, SchemaVersion::M0, OpenOptions::default())
        .expect_err("older binary (v1) must refuse v2 ledger");
    assert!(
        err.is_newer_schema(),
        "expected NewerSchema refusal, got: {err:?}"
    );
    assert_eq!(
        err.kind,
        LedgerRefusalKind::NewerSchema {
            found: 2,
            supported: 1
        }
    );
    assert!(!err.is_retryable(), "NewerSchema must never be retryable");

    let after = durable_snapshot(&db);
    assert_eq!(
        before, after,
        "refused newer-schema open must leave durable files byte-identical"
    );
}

#[test]
fn corruption_detected() {
    // Subcase A: flip one byte inside a committed data page containing our written row payload.
    let db_data = scratch_db("corruption-data-page");
    let sentinel = b"FROB_CORRUPTION_SENTINEL_PAYLOAD_BD009_INT_FSQL_01_DATA_PAGE";
    {
        let mut ledger = FsqliteLedger::open(&db_data, SchemaVersion::M0, OpenOptions::default())
            .expect("open ledger for data-page corruption test");
        let mut txn = ledger.begin().expect("begin");
        for i in 0u8..8 {
            let mut payload = Vec::with_capacity(512);
            payload.extend_from_slice(sentinel);
            payload.push(i);
            payload.resize(512, i.wrapping_mul(37).wrapping_add(11));
            txn.put(TableId::Episode, format!("ep-{i}").as_bytes(), &payload)
                .expect("put row");
        }
        txn.commit().expect("commit");
    }
    // Wait briefly for detached worker thread shutdown to settle on disk.
    thread::sleep(Duration::from_millis(50));

    let wal_path = {
        let mut os = db_data.as_os_str().to_os_string();
        os.push("-wal");
        PathBuf::from(os)
    };
    let (target_file, offset) = [db_data.as_path(), wal_path.as_path()]
        .into_iter()
        .find_map(|p| {
            let bytes = fs::read(p).ok()?;
            let pos = bytes.windows(sentinel.len()).position(|w| w == sentinel)?;
            Some((p.to_path_buf(), pos as u64 + 12))
        })
        .expect("committed sentinel payload must exist on disk in db or wal file");
    flip_one_byte_at(&target_file, offset);

    match FsqliteLedger::open(&db_data, SchemaVersion::M0, OpenOptions::default()) {
        Err(ref err) => {
            assert!(
                !err.is_retryable(),
                "corruption refusal on open must not be retryable: {err:?}"
            );
        }
        Ok(reopened) => match reopened.integrity_check() {
            Err(ref err) => {
                assert!(
                    err.is_integrity(),
                    "expected Integrity refusal, got: {err:?}"
                );
                assert!(
                    !err.is_retryable(),
                    "Integrity refusal must never be retryable"
                );
            }
            Ok(report) => {
                assert!(
                    !report.is_clean(),
                    "flipped byte in committed data page must be reported, got clean report: {report:?}"
                );
            }
        },
    }

    // Subcase B: flip one byte in the middle of the active closed ledger file.
    let db_mid = scratch_db("corruption-mid-file");
    {
        let mut ledger = FsqliteLedger::open(&db_mid, SchemaVersion::M0, OpenOptions::default())
            .expect("open ledger for mid-file corruption test");
        let mut txn = ledger.begin().expect("begin");
        for i in 0u8..8 {
            let payload = vec![0xA5u8 ^ i; 1024];
            txn.put(TableId::Episode, format!("mid-{i}").as_bytes(), &payload)
                .expect("put mid row");
        }
        txn.commit().expect("commit");
    }
    thread::sleep(Duration::from_millis(50));

    let wal_mid = {
        let mut os = db_mid.as_os_str().to_os_string();
        os.push("-wal");
        PathBuf::from(os)
    };
    let active_file = if fs::metadata(&wal_mid).map_or(0, |m| m.len()) > 32 {
        wal_mid
    } else {
        db_mid.clone()
    };
    let len = fs::metadata(&active_file).expect("stat active file").len();
    assert!(len > 64, "active ledger file must be non-empty");
    flip_one_byte_at(&active_file, len / 2);

    match FsqliteLedger::open(&db_mid, SchemaVersion::M0, OpenOptions::default()) {
        Err(ref err) => {
            assert!(
                !err.is_retryable(),
                "mid-file corruption refusal on open must not be retryable: {err:?}"
            );
        }
        Ok(reopened) => match reopened.integrity_check() {
            Err(ref err) => {
                assert!(
                    err.is_integrity(),
                    "expected Integrity refusal, got: {err:?}"
                );
                assert!(!err.is_retryable());
            }
            Ok(report) => {
                assert!(
                    !report.is_clean(),
                    "flipped byte at middle of closed file ({}) must be detected, got: {report:?}",
                    active_file.display()
                );
            }
        },
    }
}

#[test]
fn second_writer_refused() {
    let db = scratch_db("second-writer-refused");
    let opts = OpenOptions::default().with_busy_timeout(Duration::from_secs(1));

    let mut h1 = FsqliteLedger::open(&db, SchemaVersion::M0, opts.clone()).expect("open handle 1");
    let mut h2 = FsqliteLedger::open(&db, SchemaVersion::M0, opts).expect("open handle 2");

    let mut txn1 = h1.begin().expect("handle 1 begins first");
    txn1.put(TableId::Run, b"run-1", b"from-handle-1")
        .expect("handle 1 puts row");

    // Second handle must fail with typed Busy within bounded wait (~1 s), never hang/deadlock.
    let started = Instant::now();
    let err = h2
        .begin()
        .err()
        .expect("handle 2 begin must be refused while handle 1 holds transaction");
    let elapsed = started.elapsed();
    assert!(err.is_busy(), "expected Busy refusal, got: {err:?}");
    assert!(err.is_retryable(), "Busy refusal must be retryable");
    assert!(
        elapsed >= Duration::from_millis(800) && elapsed < Duration::from_secs(5),
        "expected bounded wait around 1 s busy_timeout, elapsed = {elapsed:?}"
    );

    // After handle 1 commits, handle 2's begin must succeed and observe handle 1's row.
    let seq1 = txn1.commit().expect("handle 1 commits");
    assert_eq!(seq1, CommitSeq::new(1));

    let mut txn2 = h2.begin().expect("handle 2 begins after handle 1 commit");
    assert_eq!(
        txn2.get(TableId::Run, b"run-1")
            .expect("handle 2 reads handle 1 row"),
        Some(b"from-handle-1".to_vec())
    );
    txn2.put(TableId::Run, b"run-2", b"from-handle-2")
        .expect("handle 2 puts row");
    let seq2 = txn2.commit().expect("handle 2 commits");
    assert_eq!(seq2, CommitSeq::new(2));
}

#[test]
fn committed_wal_corruption_refused_on_open_preserving_bytes() {
    let tail_sentinel = b"FROB_KEPD8_COMMITTED_TAIL_SENTINEL_V1";
    let (db, wal) = create_prefix_and_sentinel_store("wal-committed-tail-refused", tail_sentinel);
    let offset = find_payload_in_committed_wal_frame(&wal, tail_sentinel);
    flip_one_byte_at(&wal, offset);

    // Direct reopen without calling integrity_check() must refuse as non-retryable Integrity
    // even though Transaction 1 forms a valid committed prefix.
    assert_open_refuses_integrity_preserving_durable_bytes(
        &db,
        &db,
        OpenOptions::default(),
        "open.wal_integrity",
    );

    // Repeating open must still refuse identically and never erase corruption evidence.
    assert_open_refuses_integrity_preserving_durable_bytes(
        &db,
        &db,
        OpenOptions::default(),
        "open.wal_integrity",
    );
}

#[test]
fn invalid_full_wal_header_refused_on_open_without_reinit() {
    let db = commit_single_run_store(
        "wal-invalid-full-header",
        SchemaVersion::new(2),
        b"r:v2",
        b"written-under-v2",
    );
    let wal = find_wal_sidecar(&db);
    // Flip a byte inside the full 32-byte WAL header (magic + header checksum).
    flip_one_byte_at(&wal, 0);

    // Older M0 binary must refuse as Integrity without truncating WAL or re-initializing schema=1.
    assert_open_refuses_integrity_preserving_durable_bytes(
        &db,
        &db,
        OpenOptions::default(),
        "open.wal_integrity",
    );
}

#[test]
fn rollback_journal_cannot_hide_committed_wal_corruption_and_clean_journal_recovers() {
    // Control A: legitimate non-empty cleared rollback journal alongside a clean WAL recovers
    // committed rows cleanly.
    let db_clean = commit_single_run_store(
        "journal-clean-recovery",
        SchemaVersion::M0,
        b"r:journal-clean",
        b"survives-journal-recovery",
    );
    fs::write(sidecar_file(&db_clean, "-journal"), [0u8; 512])
        .expect("write cleared rollback journal");

    let reopened = FsqliteLedger::open(&db_clean, SchemaVersion::M0, OpenOptions::default())
        .expect("clean ledger with cleared rollback journal must recover");
    assert_clean_reopen_row(
        &reopened,
        RecoveryReport::RolledBackIncompleteTxn,
        b"r:journal-clean",
        b"survives-journal-recovery",
        1,
    );

    // Control B: a non-empty rollback journal MUST NOT hide committed WAL corruption.
    let sentinel = b"FROB_KEPD8_JOURNAL_MASK_SENTINEL_V1";
    let (db_corrupt, wal) =
        create_prefix_and_sentinel_store("journal-cannot-hide-wal-corruption", sentinel);
    let offset = find_payload_in_committed_wal_frame(&wal, sentinel);
    flip_one_byte_at(&wal, offset);
    fs::write(sidecar_file(&db_corrupt, "-journal"), [0u8; 512])
        .expect("write rollback journal sidecar");

    assert_open_refuses_integrity_preserving_durable_bytes(
        &db_corrupt,
        &db_corrupt,
        OpenOptions::default(),
        "open.wal_integrity",
    );
}

#[test]
fn partial_uncommitted_wal_tail_recovers_committed_rows() {
    // Subcase A: partial trailing uncommitted frame (< frame_size bytes) appended after a commit.
    let db_partial = commit_single_run_store(
        "wal-partial-uncommitted-tail",
        SchemaVersion::M0,
        b"r:torn-a",
        b"committed-before-partial-tail",
    );
    let wal_partial = find_wal_sidecar(&db_partial);
    {
        let mut f = FsOpenOptions::new()
            .append(true)
            .open(&wal_partial)
            .expect("open wal append");
        f.write_all(&[0x5Au8; 137])
            .expect("append partial trailing frame bytes");
        f.sync_all().expect("sync partial tail");
    }

    let mut reopened = FsqliteLedger::open(&db_partial, SchemaVersion::M0, OpenOptions::default())
        .expect("partial uncommitted WAL tail must recover cleanly");
    assert_clean_reopen_row(
        &reopened,
        RecoveryReport::RolledBackIncompleteTxn,
        b"r:torn-a",
        b"committed-before-partial-tail",
        1,
    );
    let mut next_txn = reopened.begin().expect("begin follow-up txn");
    next_txn
        .put(TableId::Run, b"r:after-torn-a", b"next-commit-ok")
        .expect("put follow-up");
    assert_eq!(
        next_txn.commit().expect("commit follow-up"),
        CommitSeq::new(2)
    );

    // Subcase B: full torn uncommitted trailing frame (db_size == 0, current salt, bad checksum).
    let db_uncommitted = commit_single_run_store(
        "wal-full-uncommitted-torn-frame",
        SchemaVersion::M0,
        b"r:torn-b",
        b"committed-before-uncommitted-frame",
    );
    let wal_uncommitted = find_wal_sidecar(&db_uncommitted);
    {
        let existing = fs::read(&wal_uncommitted).expect("read wal");
        let page_size =
            u32::from_be_bytes([existing[8], existing[9], existing[10], existing[11]]) as usize;
        let mut torn_frame = vec![0xCCu8; 24 + page_size];
        torn_frame[0..4].copy_from_slice(&1u32.to_be_bytes());
        torn_frame[4..8].copy_from_slice(&0u32.to_be_bytes());
        torn_frame[8..16].copy_from_slice(&existing[16..24]);
        torn_frame[16..24].copy_from_slice(&0xDEAD_BEEF_CAFE_BABEu64.to_be_bytes());
        let mut f = FsOpenOptions::new()
            .append(true)
            .open(&wal_uncommitted)
            .expect("open wal append");
        f.write_all(&torn_frame)
            .expect("append torn uncommitted frame");
        f.sync_all().expect("sync torn uncommitted frame");
    }

    let mut reopened_b =
        FsqliteLedger::open(&db_uncommitted, SchemaVersion::M0, OpenOptions::default())
            .expect("full torn uncommitted WAL frame must recover cleanly");
    assert_clean_reopen_row(
        &reopened_b,
        RecoveryReport::RolledBackIncompleteTxn,
        b"r:torn-b",
        b"committed-before-uncommitted-frame",
        1,
    );
    let mut next_txn_b = reopened_b.begin().expect("begin follow-up txn b");
    next_txn_b
        .put(TableId::Run, b"r:after-torn-b", b"next-commit-b-ok")
        .expect("put follow-up b");
    assert_eq!(
        next_txn_b.commit().expect("commit follow-up b"),
        CommitSeq::new(2)
    );
}

#[test]
fn clean_recovery_and_new_store_controls() {
    let db = scratch_db("clean-recovery-and-new-store");
    {
        let mut fresh = FsqliteLedger::open(&db, SchemaVersion::M0, OpenOptions::default())
            .expect("open brand-new store");
        assert_eq!(fresh.recovered(), RecoveryReport::Clean);
        assert_eq!(fresh.latest_commit_seq().expect("seq"), CommitSeq::new(0));
        assert!(fresh.integrity_check().expect("integrity").is_clean());

        let mut txn1 = fresh.begin().expect("begin 1");
        txn1.put(TableId::Run, b"r:clean-1", b"payload-1")
            .expect("put 1");
        assert_eq!(txn1.commit().expect("commit 1"), CommitSeq::new(1));

        let mut txn2 = fresh.begin().expect("begin 2");
        txn2.put(TableId::Run, b"r:clean-2", b"payload-2")
            .expect("put 2");
        assert_eq!(txn2.commit().expect("commit 2"), CommitSeq::new(2));
    }

    let reopened = FsqliteLedger::open(
        &db,
        SchemaVersion::M0,
        OpenOptions::default().with_create_if_missing(false),
    )
    .expect("reopen clean committed store");
    assert!(matches!(
        reopened.recovered(),
        RecoveryReport::ReplayedLog | RecoveryReport::Clean
    ));
    assert_eq!(
        reopened
            .get_committed(TableId::Run, b"r:clean-1")
            .expect("read 1"),
        Some(b"payload-1".to_vec())
    );
    assert_eq!(
        reopened
            .get_committed(TableId::Run, b"r:clean-2")
            .expect("read 2"),
        Some(b"payload-2".to_vec())
    );
    assert_eq!(
        reopened.latest_commit_seq().expect("seq"),
        CommitSeq::new(2)
    );
    assert!(reopened.integrity_check().expect("integrity").is_clean());
}

#[cfg(unix)]
#[test]
fn symlink_access_recovers_clean_and_refuses_corrupted_wal() {
    use std::os::unix::fs::symlink;

    // Part A: clean symlink open reads committed rows and never creates an alias-named lock.
    let (db_clean, _) =
        create_prefix_and_sentinel_store("symlink-wal-clean", b"FROB_KEPD8_SYMLINK_CLEAN_V1");
    let dir_clean = db_clean.parent().expect("scratch dir");
    let alias_clean = dir_clean.join("alias.db");
    symlink("ledger.db", &alias_clean).expect("create relative clean symlink");

    {
        let reopened = FsqliteLedger::open(
            &alias_clean,
            SchemaVersion::M0,
            OpenOptions::default().with_create_if_missing(false),
        )
        .expect("clean symlink open must succeed");
        assert_eq!(
            reopened
                .get_committed(TableId::Run, b"r:prefix")
                .expect("read prefix through symlink"),
            Some(b"committed-prefix-row".to_vec())
        );
        assert!(
            reopened
                .get_committed(TableId::Run, b"r:tail")
                .expect("read tail through symlink")
                .is_some()
        );
        assert_eq!(
            reopened.latest_commit_seq().expect("seq through symlink"),
            CommitSeq::new(2)
        );
        assert!(
            reopened
                .integrity_check()
                .expect("integrity through symlink")
                .is_clean()
        );
        assert!(!dir_clean.join("alias.db.frob-writer.lock").exists());
    }

    // Part B: corrupt a committed WAL frame on a fresh closed target and reopen via symlink.
    let sentinel = b"FROB_KEPD8_SYMLINK_WAL_SENTINEL_V1";
    let (db_corrupt, wal) = create_prefix_and_sentinel_store("symlink-wal-corrupt", sentinel);
    let dir_corrupt = db_corrupt.parent().expect("scratch dir");
    let alias_corrupt = dir_corrupt.join("alias.db");
    symlink("ledger.db", &alias_corrupt).expect("create relative corrupt symlink");

    let offset = find_payload_in_committed_wal_frame(&wal, sentinel);
    flip_one_byte_at(&wal, offset);

    assert_open_refuses_integrity_preserving_durable_bytes(
        &alias_corrupt,
        &db_corrupt,
        OpenOptions::default().with_create_if_missing(false),
        "open.wal_integrity",
    );
    assert!(
        fs::symlink_metadata(&alias_corrupt)
            .expect("symlink metadata")
            .file_type()
            .is_symlink()
    );
    assert!(!dir_corrupt.join("alias.db.frob-writer.lock").exists());
}

#[test]
fn concurrent_writer_and_reader_opens_have_no_false_corruption_or_hang() {
    // Subcase A: reader opening while an active writer holds an uncommitted transaction succeeds
    // promptly without waiting on the writer lock or falsely reporting corruption.
    let db = commit_single_run_store(
        "concurrent-writer-reader",
        SchemaVersion::M0,
        b"r:seed",
        b"seed-payload",
    );

    {
        let mut writer = FsqliteLedger::open(&db, SchemaVersion::M0, OpenOptions::default())
            .expect("open writer");
        let mut txn = writer.begin().expect("begin active writer txn");
        txn.put(TableId::Run, b"r:in-flight", b"uncommitted-payload")
            .expect("put in-flight");

        let reader = FsqliteLedger::open(
            &db,
            SchemaVersion::M0,
            OpenOptions::default().with_busy_timeout(Duration::from_millis(300)),
        )
        .expect("reader open must succeed while writer holds uncommitted transaction");
        assert_eq!(
            reader
                .get_committed(TableId::Run, b"r:seed")
                .expect("read seed"),
            Some(b"seed-payload".to_vec())
        );
        assert_eq!(
            reader
                .get_committed(TableId::Run, b"r:in-flight")
                .expect("read in-flight"),
            None
        );
        drop(reader);
        assert_eq!(
            txn.commit().expect("commit active writer txn"),
            CommitSeq::new(2)
        );
    }

    // Subcase B: writer thread commits in batches around a bounded mpsc handshake while the test
    // thread concurrently reopens and reads. Channel timeouts + disconnect-on-drop guarantee:
    // (1) bounded failure if the writer errors or panics at any step,
    // (2) at least one verified reader open+read while the writer is still live mid-batch, and
    // (3) non-vacuous reader success (zero false Integrity refusals, monotone final CommitSeq).
    let (started_tx, started_rx) = mpsc::channel::<Result<(), String>>();
    let (ack_tx, ack_rx) = mpsc::channel::<()>();
    let (done_tx, done_rx) = mpsc::channel::<Result<u64, String>>();

    let writer_db = db.clone();
    let writer_handle = thread::spawn(move || {
        let mut ledger =
            match FsqliteLedger::open(&writer_db, SchemaVersion::M0, OpenOptions::default()) {
                Ok(ledger) => ledger,
                Err(err) => {
                    let _ = started_tx.send(Err(format!("writer open failed: {err:?}")));
                    return;
                }
            };
        let commit_batch =
            |ledger: &mut FsqliteLedger, range: std::ops::Range<u64>| -> Result<(), String> {
                for i in range {
                    let mut txn = ledger
                        .begin()
                        .map_err(|e| format!("writer begin {i} failed: {e:?}"))?;
                    let payload = vec![(i as u8).wrapping_mul(19).wrapping_add(7); 512];
                    txn.put(TableId::Episode, format!("r:w/{i:02}").as_bytes(), &payload)
                        .map_err(|e| format!("writer put {i} failed: {e:?}"))?;
                    let seq = txn
                        .commit()
                        .map_err(|e| format!("writer commit {i} failed: {e:?}"))?;
                    if seq != CommitSeq::new(3 + i) {
                        return Err(format!(
                            "writer commit {i} expected seq {}, got {seq}",
                            3 + i
                        ));
                    }
                }
                Ok(())
            };

        if let Err(err) = commit_batch(&mut ledger, 0..5) {
            let _ = started_tx.send(Err(err));
            return;
        }
        if started_tx.send(Ok(())).is_err() {
            return;
        }

        let res = (|| -> Result<u64, String> {
            commit_batch(&mut ledger, 5..10)?;
            ack_rx
                .recv_timeout(Duration::from_secs(5))
                .map_err(|e| format!("writer timed out waiting for live reader ack: {e}"))?;
            commit_batch(&mut ledger, 10..20)?;
            Ok(22)
        })();
        let _ = done_tx.send(res);
    });

    let started = started_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("writer must start within bounded timeout");
    assert!(started.is_ok(), "writer failed before ready: {started:?}");

    let mut ack_tx = Some(ack_tx);
    let mut done_result: Option<Result<u64, String>> = None;
    let mut ok_opens = 0usize;
    let mut ok_reads = 0usize;
    let mut live_ok_reads = 0usize;
    let deadline = Instant::now() + Duration::from_secs(15);

    while done_result.is_none() || ok_reads < 5 {
        assert!(
            Instant::now() < deadline,
            "concurrent reader loop timed out (ok_opens={ok_opens}, ok_reads={ok_reads}, live_ok_reads={live_ok_reads})"
        );
        let opts = OpenOptions::default().with_busy_timeout(Duration::from_secs(2));
        match FsqliteLedger::open(&db, SchemaVersion::M0, opts) {
            Ok(reader) => {
                ok_opens += 1;
                match reader.get_committed(TableId::Run, b"r:seed") {
                    Ok(val) => {
                        assert_eq!(
                            val.as_deref(),
                            Some(b"seed-payload".as_slice()),
                            "seed row must never vanish during concurrent writes"
                        );
                        ok_reads += 1;
                        if done_result.is_none() {
                            live_ok_reads += 1;
                            if let Some(tx) = ack_tx.take() {
                                let _ = tx.send(());
                            }
                        }
                    }
                    Err(err) => assert!(
                        err.is_busy() && err.is_retryable(),
                        "unexpected non-busy read refusal during concurrent writes: {err:?}"
                    ),
                }
            }
            Err(err) => assert!(
                err.is_busy() && err.is_retryable(),
                "concurrent writer must never trigger false non-busy/Integrity refusal on open: {err:?}"
            ),
        }
        if done_result.is_none() {
            match done_rx.try_recv() {
                Ok(res) => {
                    let failed = res.is_err();
                    done_result = Some(res);
                    if failed {
                        break;
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    done_result = Some(Err("writer exited without sending done result".to_owned()));
                    break;
                }
            }
        }
    }
    drop(ack_tx);

    let writer_final_seq = done_result
        .expect("writer result recorded")
        .expect("writer must complete all 20 commits cleanly");
    assert_eq!(writer_final_seq, 22);
    assert!(
        live_ok_reads >= 1 && ok_opens >= 5 && ok_reads >= 5,
        "expected non-vacuous live reader progress (ok_opens={ok_opens}, ok_reads={ok_reads}, live_ok_reads={live_ok_reads})"
    );
    writer_handle.join().expect("writer thread join");

    let final_reopen = FsqliteLedger::open(&db, SchemaVersion::M0, OpenOptions::default())
        .expect("final reopen after concurrent loop");
    assert_eq!(
        final_reopen.latest_commit_seq().expect("final seq"),
        CommitSeq::new(22)
    );
    assert_eq!(
        final_reopen
            .get_committed(TableId::Run, b"r:seed")
            .expect("final seed"),
        Some(b"seed-payload".to_vec())
    );
    for i in 0u64..20 {
        assert!(
            final_reopen
                .get_committed(TableId::Episode, format!("r:w/{i:02}").as_bytes())
                .expect("read writer row")
                .is_some(),
            "writer row {i} must persist after concurrent opens"
        );
    }
    assert!(
        final_reopen
            .integrity_check()
            .expect("final integrity check")
            .is_clean()
    );

    // Subcase C: if WAL appears suspect while an active writer holds the single-writer lock,
    // open must return bounded retryable Busy (never hang, never false Integrity, never truncate),
    // and then refuse as non-retryable Integrity once the writer releases the lock.
    let db_busy = scratch_db("busy-verify-while-writer-locked");
    let busy_sentinel = b"FROB_KEPD8_BUSY_VERIFY_SENTINEL_V1";
    let mut holder = FsqliteLedger::open(&db_busy, SchemaVersion::M0, OpenOptions::default())
        .expect("open busy-verify ledger");
    commit_prefix_and_sentinel_tail(&mut holder, b"r:b1", b"prefix-b1", "r:b2", busy_sentinel);

    let wal_busy = find_wal_sidecar(&db_busy);
    let offset_busy = find_payload_in_committed_wal_frame(&wal_busy, busy_sentinel);
    let held_txn = holder.begin().expect("hold single-writer lock");
    flip_one_byte_at(&wal_busy, offset_busy);

    let timeout = Duration::from_millis(150);
    let started = Instant::now();
    let busy_err = FsqliteLedger::open(
        &db_busy,
        SchemaVersion::M0,
        OpenOptions::default().with_busy_timeout(timeout),
    )
    .expect_err("open seeing suspect WAL while writer lock is held must return Busy");
    let elapsed = started.elapsed();
    assert!(
        busy_err.is_busy(),
        "expected Busy while active writer holds lock, got: {busy_err:?}"
    );
    assert!(busy_err.is_retryable());
    assert_eq!(busy_err.context, "open.wal_verify");
    assert!(
        elapsed >= Duration::from_millis(100) && elapsed < Duration::from_secs(3),
        "expected bounded wait around 150 ms busy_timeout, elapsed = {elapsed:?}"
    );

    // Release the read-only held transaction (dropping writer lock without touching committed WAL);
    // the next open confirms corruption under the lock and refuses as non-retryable Integrity.
    drop(held_txn);
    assert_open_refuses_integrity_preserving_durable_bytes(
        &db_busy,
        &db_busy,
        OpenOptions::default().with_busy_timeout(timeout),
        "open.wal_integrity",
    );
    drop(holder);
}

fn acquire_external_writer_flock(db_path: &Path) -> std::fs::File {
    let lock_path = sidecar_file(db_path, ".frob-writer.lock");
    let file = FsOpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .expect("open external writer lock");
    file.try_lock()
        .expect("acquire external writer OS flock on lock sidecar");
    file
}

fn zero_user_version_in_store_and_wal(db_path: &Path) {
    let mut main_bytes = fs::read(db_path).expect("read main db");
    if main_bytes.len() >= 100 {
        main_bytes[60..64].copy_from_slice(&0u32.to_be_bytes());
        fs::write(db_path, &main_bytes).expect("write zeroed user_version main db");
    }
    for suffix in ["-wal", ".fsqlite-wal"] {
        let wal_path = sidecar_file(db_path, suffix);
        let Ok(mut wal) = fs::read(&wal_path) else {
            continue;
        };
        if wal.len() < 32 {
            continue;
        }
        let magic = u32::from_be_bytes([wal[0], wal[1], wal[2], wal[3]]);
        let big_endian = magic == 0x377F_0683;
        let page_size = u32::from_be_bytes([wal[8], wal[9], wal[10], wal[11]]) as usize;
        let hdr_salt1 = u32::from_be_bytes([wal[16], wal[17], wal[18], wal[19]]);
        let hdr_salt2 = u32::from_be_bytes([wal[20], wal[21], wal[22], wal[23]]);
        let mut running = (
            u32::from_be_bytes([wal[24], wal[25], wal[26], wal[27]]),
            u32::from_be_bytes([wal[28], wal[29], wal[30], wal[31]]),
        );
        let frame_size = 24 + page_size;
        let mut off = 32usize;
        while wal.len().saturating_sub(off) >= frame_size {
            let f = &mut wal[off..off + frame_size];
            let pno = u32::from_be_bytes([f[0], f[1], f[2], f[3]]);
            let s1 = u32::from_be_bytes([f[8], f[9], f[10], f[11]]);
            let s2 = u32::from_be_bytes([f[12], f[13], f[14], f[15]]);
            if pno == 0 || s1 != hdr_salt1 || s2 != hdr_salt2 {
                break;
            }
            if pno == 1 {
                f[24 + 60..24 + 64].copy_from_slice(&0u32.to_be_bytes());
            }
            let step1 = super::store::wal_checksum_step(&f[0..8], running, big_endian);
            let computed = super::store::wal_checksum_step(&f[24..], step1, big_endian);
            f[16..20].copy_from_slice(&computed.0.to_be_bytes());
            f[20..24].copy_from_slice(&computed.1.to_be_bytes());
            running = computed;
            off += frame_size;
        }
        fs::write(&wal_path, &wal).expect("write re-checksummed v0 wal");
    }
}

#[test]
fn cold_open_barrier_serializes_fresh_target_and_dangling_symlinks() {
    let db = scratch_db("cold-open-barrier");
    #[cfg(unix)]
    let (alias, alias_chain) = {
        use std::os::unix::fs::symlink;
        let dir = db.parent().expect("scratch dir");
        let alias = dir.join("alias.db");
        let alias_chain = dir.join("alias_chain.db");
        symlink("ledger.db", &alias).expect("create dangling symlink");
        symlink("alias.db", &alias_chain).expect("create chained dangling symlink");
        (alias, alias_chain)
    };

    const OPENERS: usize = 8;
    let barrier = Arc::new(Barrier::new(OPENERS));
    let mut handles = Vec::with_capacity(OPENERS);
    let expected_receipts: Vec<String> = (0..OPENERS)
        .map(|i| format!("cold-open-receipt-{i:02}"))
        .collect();

    for (idx, expected_receipt) in expected_receipts.iter().enumerate() {
        let barrier = Arc::clone(&barrier);
        #[cfg(unix)]
        let open_path = match idx % 4 {
            0 | 1 => db.clone(),
            2 => alias.clone(),
            _ => alias_chain.clone(),
        };
        #[cfg(not(unix))]
        let open_path = db.clone();
        let receipt = expected_receipt.clone();

        handles.push(thread::spawn(move || {
            barrier.wait();
            let opts = OpenOptions::default()
                .with_busy_timeout(Duration::from_secs(10))
                .with_creation_receipt(receipt);
            let ledger = FsqliteLedger::open(&open_path, SchemaVersion::M0, opts)
                .map_err(|e| format!("opener {idx} ({}) failed: {e:?}", open_path.display()))?;
            let header = ledger
                .read_control_header()
                .map_err(|e| format!("opener {idx} read header failed: {e:?}"))?;
            let seq = ledger
                .latest_commit_seq()
                .map_err(|e| format!("opener {idx} latest_commit_seq failed: {e:?}"))?;
            let report = ledger
                .integrity_check()
                .map_err(|e| format!("opener {idx} integrity_check failed: {e:?}"))?;
            if !report.is_clean() {
                return Err(format!("opener {idx} integrity not clean: {report:?}"));
            }
            Ok::<((u32, String), CommitSeq), String>((header, seq))
        }));
    }

    let mut observed_headers = Vec::with_capacity(OPENERS);
    for (idx, handle) in handles.into_iter().enumerate() {
        let (header, seq) = handle
            .join()
            .unwrap_or_else(|_| panic!("opener thread {idx} panicked"))
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(header.0, SchemaVersion::M0.as_u32());
        assert_eq!(
            seq,
            CommitSeq::new(0),
            "concurrent cold opens must leave commit_seq at 0"
        );
        observed_headers.push(header);
    }

    let winning = &observed_headers[0];
    assert!(
        expected_receipts.contains(&winning.1),
        "winning receipt `{}` must match one real opener",
        winning.1
    );
    for header in &observed_headers {
        assert_eq!(
            header, winning,
            "every concurrent opener must observe one consistent M0 header"
        );
    }

    #[cfg(unix)]
    {
        for link in [&alias, &alias_chain] {
            assert!(
                fs::symlink_metadata(link)
                    .expect("symlink remains")
                    .file_type()
                    .is_symlink()
            );
            for suffix in [
                ".frob-writer.lock",
                "-wal",
                ".fsqlite-wal",
                "-shm",
                ".fsqlite-shm",
            ] {
                assert!(
                    !sidecar_file(link, suffix).exists(),
                    "dangling symlink must never create alias sidecar `{}`",
                    sidecar_file(link, suffix).display()
                );
            }
        }
    }

    // Reopen cleanly (both direct and via alias), confirm header + seq + subsequent commit.
    let mut reopened = FsqliteLedger::open(
        &db,
        SchemaVersion::M0,
        OpenOptions::default().with_create_if_missing(false),
    )
    .expect("reopen after concurrent cold open");
    assert_eq!(reopened.read_control_header().expect("header"), *winning);
    assert_eq!(
        reopened.latest_commit_seq().expect("seq"),
        CommitSeq::new(0)
    );
    assert!(reopened.integrity_check().expect("integrity").is_clean());
    let mut txn = reopened.begin().expect("begin post-cold-open txn");
    txn.put(TableId::Run, b"r:post-cold", b"ok")
        .expect("put post-cold");
    assert_eq!(txn.commit().expect("commit post-cold"), CommitSeq::new(1));

    #[cfg(unix)]
    {
        let via_alias = FsqliteLedger::open(
            &alias,
            SchemaVersion::M0,
            OpenOptions::default().with_create_if_missing(false),
        )
        .expect("reopen through alias after cold open");
        assert_eq!(
            via_alias.read_control_header().expect("alias header"),
            *winning
        );
        assert_eq!(
            via_alias
                .get_committed(TableId::Run, b"r:post-cold")
                .expect("read post-cold via alias"),
            Some(b"ok".to_vec())
        );
    }
}

#[cfg(unix)]
#[test]
fn cold_open_independent_flock_contends_bounded_across_target_and_dangling_alias() {
    use std::os::unix::fs::symlink;

    let db = scratch_db("cold-open-external-flock");
    let dir = db.parent().expect("scratch dir");
    let alias = dir.join("alias.db");
    symlink("ledger.db", &alias).expect("create dangling symlink");

    // Hold the target OS flock directly (simulating an independent client process).
    let external_lock = acquire_external_writer_flock(&db);
    let before = durable_snapshot(&db);
    let timeout = Duration::from_millis(150);

    for open_path in [&db, &alias] {
        let started = Instant::now();
        let err = FsqliteLedger::open(
            open_path,
            SchemaVersion::M0,
            OpenOptions::default().with_busy_timeout(timeout),
        )
        .expect_err("cold open under held external flock must return Busy");
        let elapsed = started.elapsed();
        assert!(err.is_busy(), "expected Busy, got: {err:?}");
        assert!(err.is_retryable());
        assert_eq!(err.context, "open.init");
        assert!(
            elapsed >= Duration::from_millis(100) && elapsed < Duration::from_secs(3),
            "expected bounded wait around 150 ms, elapsed = {elapsed:?}"
        );
        assert_eq!(
            before,
            durable_snapshot(&db),
            "contended cold open must not create durable files"
        );
        assert!(!dir.join("alias.db.frob-writer.lock").exists());
    }

    drop(external_lock);

    let opened = FsqliteLedger::open(
        &alias,
        SchemaVersion::M0,
        OpenOptions::default()
            .with_busy_timeout(timeout)
            .with_creation_receipt("after-external-release"),
    )
    .expect("dangling alias cold open succeeds once external flock releases");
    assert_eq!(
        opened.read_control_header().expect("header"),
        (
            SchemaVersion::M0.as_u32(),
            "after-external-release".to_owned()
        )
    );
    assert_eq!(opened.latest_commit_seq().expect("seq"), CommitSeq::new(0));
    assert!(opened.integrity_check().expect("integrity").is_clean());
    assert!(!dir.join("alias.db.frob-writer.lock").exists());
    assert!(!dir.join("alias.db-wal").exists());
}

#[test]
fn partial_and_v0_headers_return_busy_under_held_lock_then_settle_after_release() {
    let timeout = Duration::from_millis(150);

    // Part A: Partially written (<100-byte) header returns bounded Busy under a held lock,
    // then non-retryable Integrity preserving bytes once released.
    let db_partial = scratch_db("partial-header-lock-lifecycle");
    let mut partial = [0u8; 50];
    partial[0..16].copy_from_slice(b"SQLite format 3\0");
    fs::write(&db_partial, partial).expect("write partial SQLite header");
    let snap_partial = durable_snapshot(&db_partial);

    let lock_partial = acquire_external_writer_flock(&db_partial);
    let started = Instant::now();
    let busy_err = FsqliteLedger::open(
        &db_partial,
        SchemaVersion::M0,
        OpenOptions::default().with_busy_timeout(timeout),
    )
    .expect_err("partial header under held lock must return Busy");
    let elapsed = started.elapsed();
    assert!(busy_err.is_busy(), "expected Busy, got {busy_err:?}");
    assert!(busy_err.is_retryable());
    assert_eq!(busy_err.context, "open.init");
    assert!(elapsed >= Duration::from_millis(100) && elapsed < Duration::from_secs(3));
    assert_eq!(snap_partial, durable_snapshot(&db_partial));

    drop(lock_partial);
    assert_open_refuses_integrity_preserving_durable_bytes(
        &db_partial,
        &db_partial,
        OpenOptions::default().with_busy_timeout(timeout),
        "sqlite.header",
    );

    // Part B: Clean empty v0 header returns bounded Busy under a held lock; after release,
    // create_if_missing=false refuses without mutating, and create_if_missing=true initializes.
    let db_v0 = scratch_db("v0-header-lock-lifecycle");
    let empty_v0_page1 = super::store::test_sqlite_header_page(4096, 0, true);
    fs::write(&db_v0, &empty_v0_page1).expect("write clean empty v0 db");
    let snap_v0 = durable_snapshot(&db_v0);

    let lock_v0 = acquire_external_writer_flock(&db_v0);
    let started = Instant::now();
    let v0_busy = FsqliteLedger::open(
        &db_v0,
        SchemaVersion::M0,
        OpenOptions::default().with_busy_timeout(timeout),
    )
    .expect_err("v0 header under held lock must return Busy");
    let elapsed = started.elapsed();
    assert!(v0_busy.is_busy(), "expected Busy, got {v0_busy:?}");
    assert!(v0_busy.is_retryable());
    assert_eq!(v0_busy.context, "open.init");
    assert!(elapsed >= Duration::from_millis(100) && elapsed < Duration::from_secs(3));
    assert_eq!(snap_v0, durable_snapshot(&db_v0));

    drop(lock_v0);
    let existing_err = FsqliteLedger::open(
        &db_v0,
        SchemaVersion::M0,
        OpenOptions::default()
            .with_create_if_missing(false)
            .with_busy_timeout(timeout),
    )
    .expect_err("create_if_missing=false must refuse uninitialized v0 store");
    assert_eq!(existing_err.kind, LedgerRefusalKind::OpenFailed);
    assert!(!existing_err.is_retryable());
    assert_eq!(snap_v0, durable_snapshot(&db_v0));

    let mut initialized = FsqliteLedger::open(
        &db_v0,
        SchemaVersion::M0,
        OpenOptions::default().with_creation_receipt("v0-clean-init"),
    )
    .expect("clean empty v0 store initializes once lock is released");
    assert_eq!(
        initialized.latest_commit_seq().expect("seq"),
        CommitSeq::new(0)
    );
    assert!(initialized.integrity_check().expect("integrity").is_clean());
    let mut txn = initialized.begin().expect("begin on initialized v0");
    txn.put(TableId::Run, b"r:v0", b"ok").expect("put");
    assert_eq!(txn.commit().expect("commit"), CommitSeq::new(1));

    // Part C: A committed WAL frame whose page 1 still carries user_version == 0 (or touches
    // only page 2) must NOT bypass cold-init serialization, and a valid orphaned WAL next to
    // a symlink alias must NOT grant lock-free readiness when the physical target is v0.
    let db_v0_wal = scratch_db("v0-wal-commit-lock-lifecycle");
    fs::write(&db_v0_wal, &empty_v0_page1).expect("write v0 main db");
    let v0_wal = super::store::test_wal_with_pages(
        4096,
        0x2468_ACE0,
        0x1357_9BDF,
        &[(1, 1, &empty_v0_page1)],
    );
    fs::write(sidecar_file(&db_v0_wal, "-wal"), &v0_wal).expect("write v0 committed wal");
    let snap_v0_wal = durable_snapshot(&db_v0_wal);

    let lock_v0_wal = acquire_external_writer_flock(&db_v0_wal);
    let started = Instant::now();
    let v0_wal_busy = FsqliteLedger::open(
        &db_v0_wal,
        SchemaVersion::M0,
        OpenOptions::default().with_busy_timeout(timeout),
    )
    .expect_err("v0 db with v0 WAL commit under held lock must still return Busy");
    let elapsed = started.elapsed();
    assert!(v0_wal_busy.is_busy(), "expected Busy, got {v0_wal_busy:?}");
    assert!(v0_wal_busy.is_retryable());
    assert_eq!(v0_wal_busy.context, "open.init");
    assert!(elapsed >= Duration::from_millis(100) && elapsed < Duration::from_secs(3));
    assert_eq!(snap_v0_wal, durable_snapshot(&db_v0_wal));

    drop(lock_v0_wal);
    let v0_wal_existing_err = FsqliteLedger::open(
        &db_v0_wal,
        SchemaVersion::M0,
        OpenOptions::default()
            .with_create_if_missing(false)
            .with_busy_timeout(timeout),
    )
    .expect_err("create_if_missing=false must refuse v0 db even with a v0 WAL commit");
    assert_eq!(v0_wal_existing_err.kind, LedgerRefusalKind::OpenFailed);
    assert!(!v0_wal_existing_err.is_retryable());
    assert_eq!(snap_v0_wal, durable_snapshot(&db_v0_wal));

    let db_v0_p2_wal = scratch_db("v0-page2-wal-commit-lock-lifecycle");
    fs::write(&db_v0_p2_wal, &empty_v0_page1).expect("write v0 main db for page2 wal");
    let page2_wal = super::store::test_wal_with_pages(
        4096,
        0x2468_ACE0,
        0x1357_9BDF,
        &[(2, 2, &[0x33u8; 4096])],
    );
    fs::write(sidecar_file(&db_v0_p2_wal, "-wal"), &page2_wal).expect("write page2 committed wal");
    let snap_v0_p2_wal = durable_snapshot(&db_v0_p2_wal);

    let lock_v0_p2 = acquire_external_writer_flock(&db_v0_p2_wal);
    let started = Instant::now();
    let v0_p2_busy = FsqliteLedger::open(
        &db_v0_p2_wal,
        SchemaVersion::M0,
        OpenOptions::default().with_busy_timeout(timeout),
    )
    .expect_err("v0 db with non-page-1 WAL commit under held lock must still return Busy");
    let elapsed = started.elapsed();
    assert!(v0_p2_busy.is_busy(), "expected Busy, got {v0_p2_busy:?}");
    assert!(v0_p2_busy.is_retryable());
    assert_eq!(v0_p2_busy.context, "open.init");
    assert!(elapsed >= Duration::from_millis(100) && elapsed < Duration::from_secs(3));
    assert_eq!(snap_v0_p2_wal, durable_snapshot(&db_v0_p2_wal));
    drop(lock_v0_p2);

    let cur_uv =
        i32::try_from(super::store::TEST_ENGINE_SCHEMA_VERSION).expect("schema version fits i32");
    let cur_page1 = super::store::test_sqlite_header_page(4096, cur_uv, true);
    let cur_wal =
        super::store::test_wal_with_pages(4096, 0x2468_ACE0, 0x1357_9BDF, &[(1, 1, &cur_page1)]);

    // Unused legacy `.fsqlite-wal` (never opened by FrankenSQLite) with genuine valid WAL bytes
    // must NOT promote a v0 target to lock-free or existing-only, yet corruption in it is still
    // refused before open.
    let db_legacy_wal = scratch_db("v0-unused-legacy-fsqlite-wal");
    fs::write(&db_legacy_wal, &empty_v0_page1).expect("write v0 target for legacy wal");
    let legacy_wal_path = sidecar_file(&db_legacy_wal, ".fsqlite-wal");
    fs::write(&legacy_wal_path, &cur_wal).expect("write valid legacy .fsqlite-wal");
    let snap_legacy = durable_snapshot(&db_legacy_wal);

    let lock_legacy = acquire_external_writer_flock(&db_legacy_wal);
    let started = Instant::now();
    let legacy_busy = FsqliteLedger::open(
        &db_legacy_wal,
        SchemaVersion::M0,
        OpenOptions::default().with_busy_timeout(timeout),
    )
    .expect_err("unused .fsqlite-wal must not bypass cold-init lock when target is v0");
    let elapsed = started.elapsed();
    assert!(legacy_busy.is_busy(), "expected Busy, got {legacy_busy:?}");
    assert!(legacy_busy.is_retryable());
    assert_eq!(legacy_busy.context, "open.init");
    assert!(elapsed >= Duration::from_millis(100) && elapsed < Duration::from_secs(3));
    assert_eq!(snap_legacy, durable_snapshot(&db_legacy_wal));

    drop(lock_legacy);
    let legacy_existing_err = FsqliteLedger::open(
        &db_legacy_wal,
        SchemaVersion::M0,
        OpenOptions::default()
            .with_create_if_missing(false)
            .with_busy_timeout(timeout),
    )
    .expect_err("create_if_missing=false must refuse v0 target despite unused .fsqlite-wal");
    assert_eq!(legacy_existing_err.kind, LedgerRefusalKind::OpenFailed);
    assert!(!legacy_existing_err.is_retryable());
    assert_eq!(snap_legacy, durable_snapshot(&db_legacy_wal));

    flip_one_byte_at(&legacy_wal_path, 32 + 24 + 8);
    assert_open_refuses_integrity_preserving_durable_bytes(
        &db_legacy_wal,
        &db_legacy_wal,
        OpenOptions::default().with_busy_timeout(timeout),
        "open.wal_integrity",
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let db_orphan = scratch_db("v0-orphan-alias-wal");
        let dir_orphan = db_orphan.parent().expect("orphan dir");
        let alias_orphan = dir_orphan.join("alias.db");
        fs::write(&db_orphan, &empty_v0_page1).expect("write v0 target");
        symlink("ledger.db", &alias_orphan).expect("create symlink to v0 target");
        fs::write(sidecar_file(&alias_orphan, "-wal"), &cur_wal)
            .expect("write orphaned alias WAL claiming current schema");
        let snap_orphan = durable_snapshot(&db_orphan);

        let lock_orphan = acquire_external_writer_flock(&db_orphan);
        let started = Instant::now();
        let orphan_busy = FsqliteLedger::open(
            &alias_orphan,
            SchemaVersion::M0,
            OpenOptions::default().with_busy_timeout(timeout),
        )
        .expect_err("orphaned alias WAL must not bypass cold-init lock when target is v0");
        let elapsed = started.elapsed();
        assert!(orphan_busy.is_busy(), "expected Busy, got {orphan_busy:?}");
        assert!(orphan_busy.is_retryable());
        assert_eq!(orphan_busy.context, "open.init");
        assert!(elapsed >= Duration::from_millis(100) && elapsed < Duration::from_secs(3));
        assert_eq!(snap_orphan, durable_snapshot(&db_orphan));

        drop(lock_orphan);
        let orphan_existing_err = FsqliteLedger::open(
            &alias_orphan,
            SchemaVersion::M0,
            OpenOptions::default()
                .with_create_if_missing(false)
                .with_busy_timeout(timeout),
        )
        .expect_err("create_if_missing=false must refuse v0 target despite orphaned alias WAL");
        assert_eq!(orphan_existing_err.kind, LedgerRefusalKind::OpenFailed);
        assert!(!orphan_existing_err.is_retryable());
        assert_eq!(snap_orphan, durable_snapshot(&db_orphan));
    }

    // Part D: Downgraded/alien v0 store (pre-existing tables with user_version zeroed to 0)
    // returns Busy under held lock, then refuses with non-retryable Integrity (no silent repair).
    let db_alien = commit_single_run_store(
        "alien-v0-schema-mismatch",
        SchemaVersion::M0,
        b"r:alien",
        b"payload",
    );
    zero_user_version_in_store_and_wal(&db_alien);
    let snap_alien = durable_snapshot(&db_alien);

    let lock_alien = acquire_external_writer_flock(&db_alien);
    let started = Instant::now();
    let alien_busy = FsqliteLedger::open(
        &db_alien,
        SchemaVersion::M0,
        OpenOptions::default().with_busy_timeout(timeout),
    )
    .expect_err("alien v0 under held lock must return Busy");
    let elapsed = started.elapsed();
    assert!(alien_busy.is_busy(), "expected Busy, got {alien_busy:?}");
    assert!(alien_busy.is_retryable());
    assert_eq!(alien_busy.context, "open.init");
    assert!(elapsed >= Duration::from_millis(100) && elapsed < Duration::from_secs(3));
    assert_eq!(snap_alien, durable_snapshot(&db_alien));

    drop(lock_alien);
    let alien_err = FsqliteLedger::open(
        &db_alien,
        SchemaVersion::M0,
        OpenOptions::default().with_busy_timeout(timeout),
    )
    .expect_err("alien v0 with pre-existing objects must refuse without silent schema repair");
    assert!(
        alien_err.is_integrity(),
        "expected Integrity for alien v0 SchemaMismatch, got {alien_err:?}"
    );
    assert!(!alien_err.is_retryable());
}

#[test]
fn existing_only_open_refuses_missing_dangling_empty_and_preserves_initialized_readers() {
    // 1. Missing target leaves zero files (not even `.frob-writer.lock`).
    let missing = scratch_db("existing-only-missing");
    let missing_dir = missing.parent().expect("missing parent");
    let err = FsqliteLedger::open(
        &missing,
        SchemaVersion::M0,
        OpenOptions::default().with_create_if_missing(false),
    )
    .expect_err("missing target must fail with create_if_missing=false");
    assert_eq!(err.kind, LedgerRefusalKind::OpenFailed);
    assert!(!err.is_retryable());
    assert!(!missing.exists());
    assert!(!sidecar_file(&missing, ".frob-writer.lock").exists());
    assert_eq!(
        fs::read_dir(missing_dir).expect("read dir").count(),
        0,
        "missing existing-only open must leave scratch dir empty"
    );

    // 2. Dangling symlink leaves zero files and keeps symlink untouched.
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let db = scratch_db("existing-only-dangling");
        let dir = db.parent().expect("dir");
        let alias = dir.join("alias.db");
        symlink("ledger.db", &alias).expect("create dangling symlink");

        let err = FsqliteLedger::open(
            &alias,
            SchemaVersion::M0,
            OpenOptions::default().with_create_if_missing(false),
        )
        .expect_err("dangling symlink must fail with create_if_missing=false");
        assert_eq!(err.kind, LedgerRefusalKind::OpenFailed);
        assert!(!err.is_retryable());
        assert!(!db.exists());
        assert!(!sidecar_file(&db, ".frob-writer.lock").exists());
        assert!(!sidecar_file(&alias, ".frob-writer.lock").exists());
        assert!(
            fs::symlink_metadata(&alias)
                .expect("symlink remains")
                .file_type()
                .is_symlink()
        );
    }

    // 3. Empty 0-byte regular file is refused without mutating bytes.
    let empty = scratch_db("existing-only-empty");
    fs::write(&empty, []).expect("create empty 0-byte file");
    let snap_empty = durable_snapshot(&empty);
    let err = FsqliteLedger::open(
        &empty,
        SchemaVersion::M0,
        OpenOptions::default().with_create_if_missing(false),
    )
    .expect_err("empty 0-byte file must fail with create_if_missing=false");
    assert_eq!(err.kind, LedgerRefusalKind::OpenFailed);
    assert!(!err.is_retryable());
    assert_eq!(snap_empty, durable_snapshot(&empty));

    // 4. Freshly initialized DB with live writer holding `.frob-writer.lock` still allows
    //    existing-only readers to open promptly without waiting on `busy_timeout`.
    let live = commit_single_run_store(
        "existing-only-live-reader",
        SchemaVersion::M0,
        b"r:live-seed",
        b"live-seed-val",
    );
    let mut writer =
        FsqliteLedger::open(&live, SchemaVersion::M0, OpenOptions::default()).expect("open writer");
    let mut txn = writer.begin().expect("hold writer lock");
    txn.put(TableId::Run, b"r:uncommitted", b"hidden")
        .expect("stage uncommitted row");

    let reader_timeout = Duration::from_secs(2);
    let started = Instant::now();
    let reader = FsqliteLedger::open(
        &live,
        SchemaVersion::M0,
        OpenOptions::default()
            .with_create_if_missing(false)
            .with_busy_timeout(reader_timeout),
    )
    .expect("existing-only reader must open promptly while live writer holds lock");
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "initialized reader must not block on writer lock, elapsed={:?}",
        started.elapsed()
    );
    assert_eq!(
        reader
            .get_committed(TableId::Run, b"r:live-seed")
            .expect("read seed"),
        Some(b"live-seed-val".to_vec())
    );
    assert_eq!(
        reader
            .get_committed(TableId::Run, b"r:uncommitted")
            .expect("read uncommitted"),
        None
    );
    drop(reader);
    assert_eq!(txn.commit().expect("commit writer"), CommitSeq::new(2));
}

fn current_engine_uv() -> i32 {
    i32::try_from(super::store::TEST_ENGINE_SCHEMA_VERSION).expect("schema version fits i32")
}

fn assert_bounded_busy_preserving_snapshot(
    open_path: &Path,
    snapshot_db: &Path,
    opts: OpenOptions,
    expected_context: &str,
) {
    let before = durable_snapshot(snapshot_db);
    let mut checkpoint_called = false;
    let started = Instant::now();
    let err =
        FsqliteLedger::open_with_recovery_checkpoint(open_path, SchemaVersion::M0, opts, |_| {
            checkpoint_called = true;
            Ok(())
        })
        .expect_err("contended open under held lock must return Busy");
    let elapsed = started.elapsed();
    assert!(err.is_busy(), "expected Busy, got {err:?}");
    assert!(err.is_retryable());
    assert_eq!(err.context, expected_context);
    assert!(
        !checkpoint_called,
        "recovery checkpoint must not fire when open fails with Busy"
    );
    assert!(
        elapsed >= Duration::from_millis(100) && elapsed < Duration::from_secs(3),
        "expected bounded wait around 150 ms, elapsed = {elapsed:?}"
    );
    assert_eq!(
        before,
        durable_snapshot(snapshot_db),
        "contended open must not mutate durable bytes"
    );
}

fn assert_existing_only_open_failed_preserving_snapshot(
    open_path: &Path,
    snapshot_db: &Path,
    timeout: Duration,
) {
    let before = durable_snapshot(snapshot_db);
    let err = FsqliteLedger::open(
        open_path,
        SchemaVersion::M0,
        OpenOptions::default()
            .with_create_if_missing(false)
            .with_busy_timeout(timeout),
    )
    .expect_err("create_if_missing=false must refuse with OpenFailed");
    assert_eq!(err.kind, LedgerRefusalKind::OpenFailed);
    assert!(!err.is_retryable());
    assert_eq!(err.context, "open");
    assert_eq!(
        before,
        durable_snapshot(snapshot_db),
        "refused existing-only open must preserve durable bytes"
    );
}

#[test]
fn delete_mode_v0_target_with_committed_wal_serializes_and_never_mutates_existing_only() {
    let timeout = Duration::from_millis(150);
    let delete_v0_page1 = super::store::test_sqlite_header_page(4096, 0, false);
    let cur_uv = current_engine_uv();
    let future_uv = cur_uv
        .checked_add(1)
        .expect("future schema version fits i32");

    // Part A: Delete-mode v0 main + committed `-wal` claiming ENGINE_SCHEMA_VERSION refuses
    // existing-only open without entering `FsLedger::open` or rewriting the header to WAL.
    let db_cur = scratch_db("delete-v0-cur-wal-existing-only");
    let wal_cur_page1 = super::store::test_sqlite_header_page(4096, cur_uv, true);
    fs::write(&db_cur, &delete_v0_page1).expect("write Delete-mode v0 main db");
    fs::write(
        sidecar_file(&db_cur, "-wal"),
        super::store::test_wal_with_pages(
            4096,
            0x2468_ACE0,
            0x1357_9BDF,
            &[(1, 1, &wal_cur_page1)],
        ),
    )
    .expect("write committed -wal claiming current schema");
    assert_existing_only_open_failed_preserving_snapshot(&db_cur, &db_cur, timeout);

    // Part B: Delete-mode v0 main + committed `-wal` claiming future schema (> ENGINE_SCHEMA_VERSION)
    // still contends on `.frob-writer.lock` (direct and via symlink alias), then refuses existing-only.
    let db_future = scratch_db("delete-v0-future-wal-lock-bypass");
    let wal_future_page1 = super::store::test_sqlite_header_page(4096, future_uv, true);
    fs::write(&db_future, &delete_v0_page1).expect("write Delete-mode v0 main db");
    fs::write(
        sidecar_file(&db_future, "-wal"),
        super::store::test_wal_with_pages(
            4096,
            0x2468_ACE0,
            0x1357_9BDF,
            &[(1, 1, &wal_future_page1)],
        ),
    )
    .expect("write committed -wal claiming future schema");
    #[cfg(unix)]
    let alias_future = {
        use std::os::unix::fs::symlink;
        let alias = db_future.parent().expect("scratch dir").join("alias.db");
        symlink("ledger.db", &alias).expect("create symlink alias to Delete-mode v0 target");
        alias
    };
    #[cfg(unix)]
    let open_paths: [&Path; 2] = [db_future.as_path(), alias_future.as_path()];
    #[cfg(not(unix))]
    let open_paths: [&Path; 1] = [db_future.as_path()];

    let external_lock = acquire_external_writer_flock(&db_future);
    for open_path in open_paths {
        for create in [false, true] {
            assert_bounded_busy_preserving_snapshot(
                open_path,
                &db_future,
                OpenOptions::default()
                    .with_create_if_missing(create)
                    .with_busy_timeout(timeout),
                "open.init",
            );
        }
    }
    #[cfg(unix)]
    assert!(!sidecar_file(&alias_future, ".frob-writer.lock").exists());
    drop(external_lock);

    for open_path in open_paths {
        assert_existing_only_open_failed_preserving_snapshot(open_path, &db_future, timeout);
    }
}

#[test]
fn wal_only_corrupt_sidecar_without_main_db_refused_without_creating_or_clobbering() {
    let timeout = Duration::from_millis(150);
    let db = scratch_db("wal-only-corrupt-sidecar");
    let wal_path = sidecar_file(&db, "-wal");
    let wal_cur_page1 = super::store::test_sqlite_header_page(4096, current_engine_uv(), true);
    fs::write(
        &wal_path,
        super::store::test_wal_with_pages(
            4096,
            0x2468_ACE0,
            0x1357_9BDF,
            &[(1, 1, &wal_cur_page1)],
        ),
    )
    .expect("write WAL-only sidecar without main db");
    flip_one_byte_at(&wal_path, 32 + 24 + 8);
    assert!(!db.exists());
    assert_eq!(durable_snapshot(&db).len(), 1);

    #[cfg(unix)]
    let alias = {
        use std::os::unix::fs::symlink;
        let alias = db.parent().expect("scratch dir").join("alias.db");
        symlink("ledger.db", &alias).expect("create dangling symlink to WAL-only target");
        alias
    };
    #[cfg(unix)]
    let open_paths: [&Path; 2] = [db.as_path(), alias.as_path()];
    #[cfg(not(unix))]
    let open_paths: [&Path; 1] = [db.as_path()];

    for open_path in open_paths {
        assert_existing_only_open_failed_preserving_snapshot(open_path, &db, timeout);
        assert!(!db.exists());
        assert!(!sidecar_file(&db, ".frob-writer.lock").exists());
    }

    let external_lock = acquire_external_writer_flock(&db);
    for open_path in open_paths {
        assert_bounded_busy_preserving_snapshot(
            open_path,
            &db,
            OpenOptions::default().with_busy_timeout(timeout),
            "open.wal_verify",
        );
        assert!(!db.exists());
    }
    #[cfg(unix)]
    assert!(!sidecar_file(&alias, ".frob-writer.lock").exists());
    drop(external_lock);

    for open_path in open_paths {
        assert_open_refuses_integrity_preserving_durable_bytes(
            open_path,
            &db,
            OpenOptions::default().with_busy_timeout(timeout),
            "open.wal_integrity",
        );
        assert!(!db.exists());
    }
    #[cfg(unix)]
    {
        assert!(!sidecar_file(&alias, ".frob-writer.lock").exists());
        assert!(
            fs::symlink_metadata(&alias)
                .expect("dangling symlink remains")
                .file_type()
                .is_symlink()
        );
    }
}

#[test]
fn existing_only_refuses_delete_mode_or_older_uv_without_mutation_keeping_typed_uv() {
    let timeout = Duration::from_millis(150);
    let cur_uv = current_engine_uv();
    let future_uv = cur_uv
        .checked_add(1)
        .expect("future schema version fits i32");

    // 1. Current Delete-mode non-ledger without M0 contends under a held external flock, then
    //    refuses `create_if_missing = false` at `open` without rewriting the header or creating `-wal`.
    let db_delete = scratch_db("existing-only-delete-cur-non-ledger");
    fs::write(
        &db_delete,
        super::store::test_sqlite_header_page(4096, cur_uv, false),
    )
    .expect("write Delete-mode current-uv non-ledger");
    let external_lock = acquire_external_writer_flock(&db_delete);
    assert_bounded_busy_preserving_snapshot(
        &db_delete,
        &db_delete,
        OpenOptions::default()
            .with_create_if_missing(false)
            .with_busy_timeout(timeout),
        "open.init",
    );
    assert!(!sidecar_file(&db_delete, "-wal").exists());
    drop(external_lock);
    assert_existing_only_open_failed_preserving_snapshot(&db_delete, &db_delete, timeout);
    assert!(!sidecar_file(&db_delete, "-wal").exists());

    // 2. Older WAL-mode file (uv = 1, no M0) refuses migration under `create_if_missing = false`.
    let db_older = scratch_db("existing-only-older-uv-non-ledger");
    fs::write(
        &db_older,
        super::store::test_sqlite_header_page(4096, 1, true),
    )
    .expect("write older-uv WAL-mode non-ledger");
    assert_existing_only_open_failed_preserving_snapshot(&db_older, &db_older, timeout);
    assert!(!sidecar_file(&db_older, "-wal").exists());

    // 3. Negative and newer `user_version` refuse typed via public `open` before `FsLedger::open`
    //    in both journal modes and open modes without mutating durable state or leaving sidecars,
    //    and serialize under the writer lock when contended.
    let newer = LedgerRefusalKind::NewerSchema {
        found: u32::try_from(future_uv).expect("future schema fits u32"),
        supported: u32::try_from(cur_uv).expect("current schema fits u32"),
    };
    for (tag, uv, wal, expected_kind, check_bounded_busy) in [
        (
            "existing-only-negative-uv-delete",
            -1,
            false,
            &LedgerRefusalKind::Integrity,
            true,
        ),
        (
            "existing-only-negative-uv-wal",
            -1,
            true,
            &LedgerRefusalKind::Integrity,
            false,
        ),
        (
            "existing-only-newer-uv-delete",
            future_uv,
            false,
            &newer,
            false,
        ),
        ("existing-only-newer-uv-wal", future_uv, true, &newer, true),
    ] {
        let db = scratch_db(tag);
        fs::write(&db, super::store::test_sqlite_header_page(4096, uv, wal))
            .expect("write typed-uv header file");
        let before = durable_snapshot(&db);

        for create in [false, true] {
            let err = FsqliteLedger::open(
                &db,
                SchemaVersion::M0,
                OpenOptions::default()
                    .with_create_if_missing(create)
                    .with_busy_timeout(timeout),
            )
            .expect_err("negative/newer user_version must refuse");
            assert_eq!(&err.kind, expected_kind, "{tag} (create={create})");
            assert_eq!(err.context, "open", "{tag} (create={create})");
            assert!(!err.is_retryable());
            assert_eq!(before, durable_snapshot(&db), "{tag} (create={create})");
            assert!(!sidecar_file(&db, "-wal").exists());
        }

        let external_lock = acquire_external_writer_flock(&db);
        if check_bounded_busy {
            assert_bounded_busy_preserving_snapshot(
                &db,
                &db,
                OpenOptions::default()
                    .with_create_if_missing(false)
                    .with_busy_timeout(timeout),
                "open.init",
            );
        } else {
            let err = FsqliteLedger::open(
                &db,
                SchemaVersion::M0,
                OpenOptions::default()
                    .with_create_if_missing(true)
                    .with_busy_timeout(Duration::ZERO),
            )
            .expect_err("contended unreadable user_version must return Busy");
            assert!(err.is_busy(), "{tag}: expected Busy, got {err:?}");
            assert!(err.is_retryable());
            assert_eq!(err.context, "open.init");
            assert_eq!(before, durable_snapshot(&db), "{tag}");
        }
        drop(external_lock);
    }
}

#[test]
fn unreadable_uv_live_wal_and_checkpoint_mutation_refuse_without_sidecars() {
    let timeout = Duration::from_millis(150);
    let cur_uv = current_engine_uv();
    let future_uv = cur_uv
        .checked_add(1)
        .expect("future schema version fits i32");
    let newer = LedgerRefusalKind::NewerSchema {
        found: u32::try_from(future_uv).expect("future schema fits u32"),
        supported: u32::try_from(cur_uv).expect("current schema fits u32"),
    };
    let valid_wal_main = super::store::test_sqlite_header_page(4096, cur_uv, true);

    // 1. Live committed WAL page 1 overrides a current-version WAL-mode main header
    //    (serializes under lock and refuses before checkpoint/engine with zero sidecars).
    for (tag, wal_uv, expected_kind, check_bounded_busy) in [
        ("live-wal-override-future-uv", future_uv, &newer, true),
        (
            "live-wal-override-neg-uv",
            -1,
            &LedgerRefusalKind::Integrity,
            false,
        ),
    ] {
        let db = scratch_db(tag);
        let wal_page1 = super::store::test_sqlite_header_page(4096, wal_uv, true);
        fs::write(&db, &valid_wal_main).expect("write current-uv WAL-mode main db");
        fs::write(
            sidecar_file(&db, "-wal"),
            super::store::test_wal_with_pages(
                4096,
                0x2468_ACE0,
                0x1357_9BDF,
                &[(1, 1, &wal_page1)],
            ),
        )
        .expect("write committed WAL overriding page 1 user_version");
        let before = durable_snapshot(&db);

        for create in [false, true] {
            let mut checkpoint_called = false;
            let err = FsqliteLedger::open_with_recovery_checkpoint(
                &db,
                SchemaVersion::M0,
                OpenOptions::default()
                    .with_create_if_missing(create)
                    .with_busy_timeout(timeout),
                |_| {
                    checkpoint_called = true;
                    Ok(())
                },
            )
            .expect_err("live WAL unreadable user_version must refuse");
            assert_eq!(&err.kind, expected_kind, "{tag} (create={create})");
            assert_eq!(err.context, "open", "{tag} (create={create})");
            assert!(!err.is_retryable());
            assert!(!checkpoint_called);
            assert_eq!(before, durable_snapshot(&db), "{tag} (create={create})");
        }

        let external_lock = acquire_external_writer_flock(&db);
        if check_bounded_busy {
            assert_bounded_busy_preserving_snapshot(
                &db,
                &db,
                OpenOptions::default()
                    .with_create_if_missing(false)
                    .with_busy_timeout(timeout),
                "open.init",
            );
        } else {
            let err = FsqliteLedger::open(
                &db,
                SchemaVersion::M0,
                OpenOptions::default()
                    .with_create_if_missing(true)
                    .with_busy_timeout(Duration::ZERO),
            )
            .expect_err("contended live-WAL unreadable user_version must return Busy");
            assert!(err.is_busy(), "{tag}: expected Busy, got {err:?}");
            assert!(err.is_retryable());
            assert_eq!(err.context, "open.init");
            assert_eq!(before, durable_snapshot(&db), "{tag}");
        }
        drop(external_lock);
    }

    // 2. An uncommitted WAL page 1 claiming cur_uv cannot mask a future main header.
    let db_uncommitted = scratch_db("future-main-uncommitted-cur-wal");
    fs::write(
        &db_uncommitted,
        super::store::test_sqlite_header_page(4096, future_uv, true),
    )
    .expect("write future-uv WAL-mode main db");
    fs::write(
        sidecar_file(&db_uncommitted, "-wal"),
        super::store::test_wal_with_pages(
            4096,
            0x2468_ACE0,
            0x1357_9BDF,
            &[(1, 0, &valid_wal_main)],
        ),
    )
    .expect("write uncommitted cur_uv page 1 WAL");
    let before_uncommitted = durable_snapshot(&db_uncommitted);
    for create in [false, true] {
        let err = FsqliteLedger::open(
            &db_uncommitted,
            SchemaVersion::M0,
            OpenOptions::default()
                .with_create_if_missing(create)
                .with_busy_timeout(timeout),
        )
        .expect_err("uncommitted cur_uv WAL must not mask future main user_version");
        assert_eq!(err.kind, newer, "uncommitted WAL (create={create})");
        assert_eq!(err.context, "open");
        assert!(!err.is_retryable());
        assert_eq!(before_uncommitted, durable_snapshot(&db_uncommitted));
    }

    // 3. Concurrent header mutation during an actual recovery checkpoint on an initially
    //    lock-free WAL-mode file revalidates under lock and refuses before FsLedger::open.
    for (tag, mutated_uv, create, expected_kind) in [
        ("checkpoint-mutate-future-uv", future_uv, false, &newer),
        (
            "checkpoint-mutate-neg-uv",
            -1,
            true,
            &LedgerRefusalKind::Integrity,
        ),
    ] {
        let db = scratch_db(tag);
        fs::write(&db, &valid_wal_main).expect("write initial current-uv WAL header");
        let db_for_cb = db.clone();
        let mut snapshot_after_mutation = None;
        let err = FsqliteLedger::open_with_recovery_checkpoint(
            &db,
            SchemaVersion::M0,
            OpenOptions::default()
                .with_create_if_missing(create)
                .with_busy_timeout(timeout),
            |_| {
                fs::write(
                    &db_for_cb,
                    super::store::test_sqlite_header_page(4096, mutated_uv, true),
                )?;
                snapshot_after_mutation = Some(durable_snapshot(&db_for_cb));
                Ok(())
            },
        )
        .expect_err("concurrent header mutation during checkpoint must refuse");
        let expected_snapshot =
            snapshot_after_mutation.expect("checkpoint must have run and mutated header");
        assert_eq!(&err.kind, expected_kind, "{tag}");
        assert_eq!(err.context, "open", "{tag}");
        assert!(!err.is_retryable());
        assert_eq!(expected_snapshot, durable_snapshot(&db), "{tag}");
        assert!(!sidecar_file(&db, "-wal").exists());
    }
}

#[test]
fn wal_malformed_committed_page1_contends_then_refuses_integrity_without_mutation() {
    let timeout = Duration::from_millis(150);
    let cur_uv = current_engine_uv();
    let future_uv = cur_uv
        .checked_add(1)
        .expect("future schema version fits i32");
    let valid_wal_main = super::store::test_sqlite_header_page(4096, cur_uv, true);
    let page2 = [0x42u8; 4096];

    let mut mixed_future_page1 = super::store::test_sqlite_header_page(4096, future_uv, true);
    mixed_future_page1[18] = 1;
    mixed_future_page1[19] = 2;
    let mut bad_magic_page1 = super::store::test_sqlite_header_page(4096, cur_uv, true);
    bad_magic_page1[0] ^= 0xFF;
    let valid_wal_512_page1 = super::store::test_sqlite_header_page(512, cur_uv, true);

    let cases: [(&str, Vec<u8>); 3] = [
        (
            "wal-bad-p1-mixed-future",
            super::store::test_wal_with_pages(
                4096,
                0x2468_ACE0,
                0x1357_9BDF,
                &[(1, 0, &mixed_future_page1), (2, 2, &page2)],
            ),
        ),
        (
            "wal-bad-p1-bad-magic",
            super::store::test_wal_with_pages(
                4096,
                0x2468_ACE0,
                0x1357_9BDF,
                &[(1, 1, &bad_magic_page1), (2, 2, &page2)],
            ),
        ),
        (
            "wal-page-size-mismatch-512",
            super::store::test_wal_with_pages(
                512,
                0x2468_ACE0,
                0x1357_9BDF,
                &[(1, 1, &valid_wal_512_page1)],
            ),
        ),
    ];

    for (tag, wal) in cases {
        let db = scratch_db(tag);
        fs::write(&db, &valid_wal_main).expect("write valid WAL-mode main db");
        fs::write(sidecar_file(&db, "-wal"), &wal)
            .expect("write checksummed malformed or mismatched WAL");
        let before = durable_snapshot(&db);

        let external_lock = acquire_external_writer_flock(&db);
        for create in [false, true] {
            assert_bounded_busy_preserving_snapshot(
                &db,
                &db,
                OpenOptions::default()
                    .with_create_if_missing(create)
                    .with_busy_timeout(timeout),
                "open.wal_verify",
            );
        }
        drop(external_lock);

        for create in [false, true] {
            let mut checkpoint_called = false;
            let err = FsqliteLedger::open_with_recovery_checkpoint(
                &db,
                SchemaVersion::M0,
                OpenOptions::default()
                    .with_create_if_missing(create)
                    .with_busy_timeout(timeout),
                |_| {
                    checkpoint_called = true;
                    Ok(())
                },
            )
            .expect_err("malformed or mismatched WAL must refuse as Integrity");
            assert!(
                err.is_integrity(),
                "{tag} (create={create}): expected Integrity, got {err:?}"
            );
            assert!(!err.is_retryable());
            assert_eq!(err.context, "open.wal_integrity");
            assert!(!checkpoint_called);
            assert_eq!(before, durable_snapshot(&db));
        }
    }
}

#[test]
fn short_wal_refuses_existing_only_v21_nonledger_without_mutation_and_recovers_writable() {
    let timeout = Duration::from_millis(150);
    // 16-byte truncated WAL header prefix (< 32 bytes, no `-shm`).
    let short_wal: [u8; 16] = [
        0x37, 0x7F, 0x06, 0x82, 0x00, 0x2D, 0xE2, 0x78, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x00,
        0x01,
    ];

    // 1. Existing-only open on WAL-mode v21 non-ledger + 16-byte active `-wal` refuses
    //    `OpenFailed` at `open` without allowing `WalFile::create` to rewrite the 16-byte sidecar.
    let db_existing = scratch_db("short-wal-existing-only-v21-nonledger");
    fs::write(
        &db_existing,
        super::store::test_sqlite_header_page(4096, current_engine_uv(), true),
    )
    .expect("write WAL-mode v21 non-ledger");
    fs::write(sidecar_file(&db_existing, "-wal"), short_wal).expect("write 16-byte active -wal");
    assert_existing_only_open_failed_preserving_snapshot(&db_existing, &db_existing, timeout);

    // 2. Writable cold initialization/recovery (`create_if_missing = true`) with a torn 16-byte
    //    `-wal` remains compatible, commits cleanly, and reopens clean under existing-only mode.
    let db_init = scratch_db("short-wal-writable-init-recovery");
    fs::write(sidecar_file(&db_init, "-wal"), short_wal)
        .expect("write 16-byte torn -wal before writable init");
    {
        let mut initialized = FsqliteLedger::open(
            &db_init,
            SchemaVersion::M0,
            OpenOptions::default().with_busy_timeout(timeout),
        )
        .expect("writable open with 16-byte torn -wal must initialize and recover");
        assert_eq!(
            initialized.recovered(),
            RecoveryReport::RolledBackIncompleteTxn
        );
        assert_eq!(
            initialized.latest_commit_seq().expect("seq"),
            CommitSeq::new(0)
        );
        let mut txn = initialized.begin().expect("begin after short-wal recovery");
        txn.put(TableId::Run, b"r:after-short-wal", b"recovered")
            .expect("put after short-wal recovery");
        assert_eq!(txn.commit().expect("commit"), CommitSeq::new(1));
    }

    let reopened = FsqliteLedger::open(
        &db_init,
        SchemaVersion::M0,
        OpenOptions::default()
            .with_create_if_missing(false)
            .with_busy_timeout(timeout),
    )
    .expect("reopen after writable short-wal recovery");
    assert_eq!(
        reopened
            .get_committed(TableId::Run, b"r:after-short-wal")
            .expect("read recovered row"),
        Some(b"recovered".to_vec())
    );
    assert_eq!(
        reopened.latest_commit_seq().expect("reopened seq"),
        CommitSeq::new(1)
    );
    assert!(reopened.integrity_check().expect("integrity").is_clean());
}

#[cfg(unix)]
#[test]
fn symlinked_external_sidecars_refused_without_clobbering_while_main_aliases_work() {
    use std::os::unix::fs::symlink;

    let timeout = Duration::from_millis(150);
    let v0_main = super::store::test_sqlite_header_page(4096, 0, true);
    let sentinel_bytes = b"KEEP_EXT_FILE_16";

    // Table loop over every engine/lock sidecar with (a) an external regular sentinel on a v0
    // main db (provokes init/lock on both open modes) and (b) a dangling symlink to an absent
    // file on a missing main db (catches cold init creating the absent target).
    let targets: [(&str, bool, Option<&[u8]>); 2] = [
        ("sentinel", true, Some(sentinel_bytes.as_slice())),
        ("absent", false, None),
    ];
    for suffix in ["-wal", "-journal", "-shm", ".frob-writer.lock"] {
        for (mode_tag, write_v0_main, sentinel) in targets {
            let tag = format!(
                "symlink-sidecar-{}-{mode_tag}",
                suffix.trim_start_matches(['-', '.'])
            );
            let db = scratch_db(&tag);
            let dir = db.parent().expect("scratch dir");
            let external = dir.join("external_target.dat");
            if let Some(bytes) = sentinel {
                fs::write(&external, bytes).expect("write external sentinel file");
            }
            if write_v0_main {
                fs::write(&db, &v0_main).expect("write v0 WAL-mode main db");
            }
            let sidecar_link = sidecar_file(&db, suffix);
            symlink(&external, &sidecar_link).expect("symlink sidecar to scratch target");
            let before = durable_snapshot(&db);

            for create in [false, true] {
                let err = FsqliteLedger::open(
                    &db,
                    SchemaVersion::M0,
                    OpenOptions::default()
                        .with_create_if_missing(create)
                        .with_busy_timeout(timeout),
                )
                .expect_err("symlinked sidecar must refuse on open");
                let expected_kind = if !create && !write_v0_main {
                    LedgerRefusalKind::OpenFailed
                } else {
                    LedgerRefusalKind::Io
                };
                assert_eq!(
                    err.kind, expected_kind,
                    "{tag} (create={create}): expected {expected_kind:?}, got {err:?}"
                );
                assert!(!err.is_retryable());
                assert_eq!(before, durable_snapshot(&db));
                match sentinel {
                    Some(bytes) => assert_eq!(
                        fs::read(&external).expect("read external sentinel"),
                        bytes,
                        "{tag} (create={create}): external sentinel clobbered"
                    ),
                    None => assert!(
                        !external.exists(),
                        "{tag} (create={create}): dangling symlink created absent target"
                    ),
                }
                if !write_v0_main {
                    assert!(!db.exists(), "{tag} (create={create}): created main db");
                }
                assert!(
                    fs::symlink_metadata(&sidecar_link)
                        .expect("sidecar symlink remains")
                        .file_type()
                        .is_symlink()
                );
            }
        }
    }

    // Legitimate main-database symlink aliases remain supported for cold create and existing-only reopen.
    let db_alias_target = scratch_db("symlink-main-alias-preserved");
    let main_alias = db_alias_target
        .parent()
        .expect("scratch dir")
        .join("main_alias.db");
    symlink("ledger.db", &main_alias).expect("create legitimate main-db symlink alias");
    {
        let mut ledger = FsqliteLedger::open(
            &main_alias,
            SchemaVersion::M0,
            OpenOptions::default().with_busy_timeout(timeout),
        )
        .expect("legitimate main-db symlink cold open must succeed");
        let mut txn = ledger.begin().expect("begin via main alias");
        txn.put(TableId::Run, b"r:via-alias", b"ok")
            .expect("put via main alias");
        assert_eq!(txn.commit().expect("commit via alias"), CommitSeq::new(1));
    }
    let reopened = FsqliteLedger::open(
        &main_alias,
        SchemaVersion::M0,
        OpenOptions::default()
            .with_create_if_missing(false)
            .with_busy_timeout(timeout),
    )
    .expect("legitimate main-db symlink existing-only reopen must succeed");
    assert_eq!(
        reopened
            .get_committed(TableId::Run, b"r:via-alias")
            .expect("read via main alias"),
        Some(b"ok".to_vec())
    );
    assert_eq!(
        reopened.latest_commit_seq().expect("seq via alias"),
        CommitSeq::new(1)
    );
    assert!(reopened.integrity_check().expect("integrity").is_clean());
    assert!(!sidecar_file(&main_alias, "-wal").exists());
    assert!(!sidecar_file(&main_alias, ".frob-writer.lock").exists());
}
