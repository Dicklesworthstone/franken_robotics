#![forbid(unsafe_code)]

//! Private FrankenSQLite-backed adapter (`FsqliteLedger`) implementing the
//! `BD-009` (`INT-FSQL-01`) [`Ledger`] trait over `fs_ledger::Ledger`.
//!
//! No `fs_ledger` or `fsqlite` type is exposed in any public signature.
//! Single-writer exclusion is enforced both at compile time on a single handle
//! (`Txn<'a>` borrows `&'a mut FsqliteLedger`) and across handles/processes
//! via a process-local writer table paired with an OS advisory lock file
//! (`std::fs::File::try_lock`, released automatically by the kernel on
//! `SIGKILL`). Scratch/lock files are never deleted (`COMMON.md` 9b).

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions as FsOpenOptions, TryLockError};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use frob_core::canon::{self, CanonError, Canonical, Value as CanonValue};
use frob_core::json::{self, Limits};
use frob_core::stack::BUILT_UNDER;
use fs_ledger::{ContentHash, ExtensionTable, Ledger as FsLedger, LedgerError};

use super::{
    CommitSeq, DurabilityConfig, IntegrityReport, LEDGER_SCHEMA_ID, Ledger, LedgerRefusal,
    LedgerTxn, OpenOptions, RecoveryReport, SchemaVersion, TableId,
};

/// Active durability settings applied by `fs_ledger::Ledger::open` at the pin
/// (`../frankensim/crates/fs-ledger/src/lib.rs:3718-3721`).
const PIN_DURABILITY: DurabilityConfig = DurabilityConfig {
    journal_mode: "WAL",
    synchronous: "FULL",
    foreign_keys: true,
    engine_busy_timeout_ms: 5000,
};

const ROW_ARTIFACT_KIND: &str = "frob.ledger.row.v0";
const CONTROL_HEADER_KEY: &str = "frob/v0/$header";
const CONTROL_COMMIT_SEQ_KEY: &str = "frob/v0/$commit_seq";

const SQLITE_HEADER_MAGIC: &[u8; 16] = b"SQLite format 3\0";
const WAL_HEADER_SIZE: usize = 32;
const WAL_FRAME_HEADER_SIZE: usize = 24;
const WAL_MAGIC_LE: u32 = 0x377F_0682;
const WAL_MAGIC_BE: u32 = 0x377F_0683;

/// Process-local active writer set ensuring deterministic intra-process
/// exclusion across distinct [`FsqliteLedger`] handles opened on the same path.
fn active_writers() -> &'static Mutex<BTreeSet<PathBuf>> {
    static ACTIVE: OnceLock<Mutex<BTreeSet<PathBuf>>> = OnceLock::new();
    ACTIVE.get_or_init(|| Mutex::new(BTreeSet::new()))
}

struct WriterLockGuard {
    key: PathBuf,
    file: File,
}

impl Drop for WriterLockGuard {
    fn drop(&mut self) {
        let _ = self.file.unlock();
        let mut guard = active_writers()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.remove(&self.key);
    }
}

fn writer_lock_path(db_path: &Path) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push(".frob-writer.lock");
    PathBuf::from(os)
}

fn canonical_lock_key(db_path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(db_path) {
        return canon;
    }
    if let (Some(parent), Some(name)) = (db_path.parent(), db_path.file_name()) {
        let parent_dir = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        if let Ok(canon_parent) = fs::canonicalize(parent_dir) {
            return canon_parent.join(name);
        }
    }
    db_path.to_path_buf()
}

fn acquire_writer_lock(
    lock_path: &Path,
    key: &Path,
    timeout: Duration,
    context: &str,
) -> Result<WriterLockGuard, LedgerRefusal> {
    let deadline = Instant::now() + timeout;
    loop {
        let inserted = {
            let mut guard = active_writers()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.insert(key.to_path_buf())
        };

        if inserted {
            let file = match FsOpenOptions::new()
                .create(true)
                .read(true)
                .write(true)
                .truncate(false)
                .open(lock_path)
            {
                Ok(f) => f,
                Err(e) => {
                    let mut guard = active_writers()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.remove(key);
                    return Err(LedgerRefusal::io(
                        context,
                        format!("open writer lock `{}`: {e}", lock_path.display()),
                    ));
                }
            };

            match file.try_lock() {
                Ok(()) => {
                    return Ok(WriterLockGuard {
                        key: key.to_path_buf(),
                        file,
                    });
                }
                Err(TryLockError::WouldBlock) => {
                    let mut guard = active_writers()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.remove(key);
                }
                Err(TryLockError::Error(e)) => {
                    let mut guard = active_writers()
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.remove(key);
                    return Err(LedgerRefusal::io(
                        context,
                        format!("lock `{}`: {e}", lock_path.display()),
                    ));
                }
            }
        }

        if Instant::now() >= deadline {
            return Err(LedgerRefusal::busy(
                context,
                format!(
                    "single-writer lock on `{}` remained held past busy_timeout ({} ms)",
                    key.display(),
                    timeout.as_millis()
                ),
                None,
            ));
        }
        thread::sleep(Duration::from_millis(5));
    }
}

fn ext_table(table: TableId) -> ExtensionTable {
    match table {
        TableId::Meta => ExtensionTable::Requirements,
        TableId::Run | TableId::Execution | TableId::EnvelopeMeter => ExtensionTable::Scenarios,
        TableId::Episode => ExtensionTable::Constraints,
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[usize::from(b >> 4)] as char);
        out.push(HEX[usize::from(b & 0x0f)] as char);
    }
    out
}

fn ext_key(table: TableId, key: &[u8]) -> String {
    format!("frob/v0/{}/{}", table.as_str(), hex_encode(key))
}

struct HeaderDoc<'a> {
    schema: u32,
    creation_receipt: &'a str,
}

impl Canonical for HeaderDoc<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("creation_receipt", self.creation_receipt)?;
            o.int53("schema", i64::from(self.schema))?;
            Ok(())
        })
    }
}

struct CommitSeqDoc {
    commit_seq: u64,
}

impl Canonical for CommitSeqDoc {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.u64str("commit_seq", self.commit_seq)?;
            Ok(())
        })
    }
}

struct RowIndexDoc<'a> {
    hash_hex: &'a str,
    len: u64,
}

impl Canonical for RowIndexDoc<'_> {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.str("h", self.hash_hex)?;
            o.u64str("l", self.len)?;
            Ok(())
        })
    }
}

fn parse_header_doc(raw: &str) -> Result<(u32, String), LedgerRefusal> {
    let admitted = json::admit(raw.as_bytes(), &Limits::default()).map_err(|e| {
        LedgerRefusal::integrity(
            "meta.header",
            format!("stored header JSON is malformed: {e}"),
            None,
        )
    })?;
    let v = admitted.value();
    let schema_i = v
        .get("schema")
        .ok_or_else(|| {
            LedgerRefusal::integrity("meta.header", "stored header missing `schema`", None)
        })?
        .as_int53()
        .map_err(|e| {
            LedgerRefusal::integrity("meta.header", format!("invalid `schema`: {e}"), None)
        })?;
    let schema = u32::try_from(schema_i).map_err(|_| {
        LedgerRefusal::integrity(
            "meta.header",
            format!("schema version `{schema_i}` outside u32 range"),
            None,
        )
    })?;
    let receipt = v
        .get("creation_receipt")
        .and_then(|s| s.as_str())
        .ok_or_else(|| {
            LedgerRefusal::integrity(
                "meta.header",
                "stored header missing string `creation_receipt`",
                None,
            )
        })?;
    Ok((schema, receipt.to_owned()))
}

fn parse_commit_seq_doc(raw: &str) -> Result<u64, LedgerRefusal> {
    let admitted = json::admit(raw.as_bytes(), &Limits::default()).map_err(|e| {
        LedgerRefusal::integrity(
            "meta.commit_seq",
            format!("stored commit_seq JSON is malformed: {e}"),
            None,
        )
    })?;
    admitted
        .value()
        .get("commit_seq")
        .ok_or_else(|| {
            LedgerRefusal::integrity(
                "meta.commit_seq",
                "stored commit_seq document missing `commit_seq`",
                None,
            )
        })?
        .as_u64str()
        .map_err(|e| {
            LedgerRefusal::integrity(
                "meta.commit_seq",
                format!("invalid `commit_seq` u64 string: {e}"),
                None,
            )
        })
}

fn parse_row_index_doc(raw: &str) -> Result<(ContentHash, u64), LedgerRefusal> {
    let admitted = json::admit(raw.as_bytes(), &Limits::default()).map_err(|e| {
        LedgerRefusal::integrity(
            "row.index",
            format!("stored row index JSON is malformed: {e}"),
            None,
        )
    })?;
    let v = admitted.value();
    let hash_hex = v
        .get("h")
        .and_then(|x| x.as_str())
        .ok_or_else(|| LedgerRefusal::integrity("row.index", "row index missing `h`", None))?;
    let hash = ContentHash::from_hex(hash_hex).ok_or_else(|| {
        LedgerRefusal::integrity(
            "row.index",
            format!("invalid row content hash `{hash_hex}`"),
            None,
        )
    })?;
    let len = v
        .get("l")
        .ok_or_else(|| LedgerRefusal::integrity("row.index", "row index missing `l`", None))?
        .as_u64str()
        .map_err(|e| {
            LedgerRefusal::integrity("row.index", format!("invalid row length `l`: {e}"), None)
        })?;
    Ok((hash, len))
}

fn map_fs_ledger_err(context: &str, err: LedgerError) -> LedgerRefusal {
    let upstream = err.to_string();
    match err {
        LedgerError::Busy { detail, .. } => LedgerRefusal::busy(context, detail, Some(upstream)),
        LedgerError::FutureSchema { found, supported } => LedgerRefusal::newer_schema(
            u32::try_from(found).unwrap_or(u32::MAX),
            u32::try_from(supported).unwrap_or(u32::MAX),
            Some(upstream),
        ),
        LedgerError::Corrupt { detail, .. } => {
            LedgerRefusal::integrity(context, detail, Some(upstream))
        }
        LedgerError::Open { detail, .. } => {
            if looks_like_corruption(&detail) {
                LedgerRefusal::integrity(context, detail, Some(upstream))
            } else {
                LedgerRefusal::open_failed(context, detail, Some(upstream))
            }
        }
        LedgerError::Sql { detail, .. } => {
            if looks_like_corruption(&detail) {
                LedgerRefusal::integrity(context, detail, Some(upstream))
            } else {
                LedgerRefusal::upstream(context, detail, upstream)
            }
        }
        other => {
            let text = other.to_string();
            if looks_like_corruption(&text) {
                LedgerRefusal::integrity(context, text, Some(upstream))
            } else {
                LedgerRefusal::upstream(context, text, upstream)
            }
        }
    }
}

fn looks_like_corruption(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("corrupt")
        || lower.contains("malformed")
        || lower.contains("not a database")
        || lower.contains("checksum")
        || lower.contains("hash mismatch")
        || lower.contains("schema mismatch")
        || lower.contains("instance identity")
}

// ---------------------------------------------------------------------------
// Read-only SQLite / WAL file auditing (recovery classification + corruption)
// ---------------------------------------------------------------------------

fn sidecar_path(db_path: &Path, suffix: &str) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

fn sidecar_bases<'a>(raw: &'a Path, canonical: &'a Path) -> (&'a Path, Option<&'a Path>) {
    if raw != canonical && fs::symlink_metadata(raw).is_ok_and(|m| m.file_type().is_symlink()) {
        (canonical, Some(raw))
    } else {
        (canonical, None)
    }
}

fn for_each_sidecar<E>(
    primary_base: &Path,
    alias_base: Option<&Path>,
    suffix: &str,
    mut f: impl FnMut(&Path) -> Result<(), E>,
) -> Result<(), E> {
    let primary = sidecar_path(primary_base, suffix);
    f(&primary)?;
    if let Some(alias_base) = alias_base {
        let alias = sidecar_path(alias_base, suffix);
        if alias != primary {
            let alias_canon = match fs::canonicalize(&alias) {
                Ok(p) => Some(p),
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
                Err(_) => None,
            };
            if alias_canon.is_none() || alias_canon != fs::canonicalize(&primary).ok() {
                f(&alias)?;
            }
        }
    }
    Ok(())
}

fn read_be_u32(slice: &[u8]) -> u32 {
    u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]])
}

fn wal_checksum_step(data: &[u8], init: (u32, u32), big_endian: bool) -> (u32, u32) {
    let (mut s0, mut s1) = init;
    for chunk in data.as_chunks::<8>().0 {
        let w0 = if big_endian {
            u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
        } else {
            u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
        };
        let w1 = if big_endian {
            u32::from_be_bytes([chunk[4], chunk[5], chunk[6], chunk[7]])
        } else {
            u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]])
        };
        s0 = s0.wrapping_add(w0).wrapping_add(s1);
        s1 = s1.wrapping_add(w1).wrapping_add(s0);
    }
    (s0, s1)
}

fn is_valid_sqlite_page_size(page_size: u32) -> bool {
    (512..=65536).contains(&page_size) && page_size.is_power_of_two()
}

struct WalFinding {
    fatal_on_open: bool,
    detail: String,
}

struct WalInspection {
    frames_checked: u64,
    saw_commit_frame: bool,
    uncommitted_after_commit: bool,
    finding: Option<WalFinding>,
}

fn has_later_current_salt_commit_frame(
    wal_bytes: &[u8],
    start_offset: usize,
    frame_size: usize,
    hdr_salt1: u32,
    hdr_salt2: u32,
) -> bool {
    let mut probe_off = start_offset;
    while wal_bytes.len().saturating_sub(probe_off) >= frame_size {
        let f = &wal_bytes[probe_off..probe_off + frame_size];
        let pno = read_be_u32(&f[0..4]);
        let db_size = read_be_u32(&f[4..8]);
        let s1 = read_be_u32(&f[8..12]);
        let s2 = read_be_u32(&f[12..16]);
        if pno != 0 && db_size > 0 && s1 == hdr_salt1 && s2 == hdr_salt2 {
            return true;
        }
        probe_off += frame_size;
    }
    false
}

fn inspect_wal_bytes(wal_bytes: &[u8], label: &str) -> WalInspection {
    let mut out = WalInspection {
        frames_checked: 0,
        saw_commit_frame: false,
        uncommitted_after_commit: false,
        finding: None,
    };
    if wal_bytes.is_empty() {
        return out;
    }
    if wal_bytes.len() < WAL_HEADER_SIZE {
        // Fewer than 32 bytes cannot hold any committed frame (could be a torn
        // initial WAL header write). Record for integrity_check, but do not
        // refuse open as a full-header corruption.
        out.uncommitted_after_commit = true;
        out.finding = Some(WalFinding {
            fatal_on_open: false,
            detail: format!(
                "{label}: truncated WAL header ({} bytes < {WAL_HEADER_SIZE})",
                wal_bytes.len()
            ),
        });
        return out;
    }

    let magic = read_be_u32(&wal_bytes[0..4]);
    if magic != WAL_MAGIC_LE && magic != WAL_MAGIC_BE {
        out.finding = Some(WalFinding {
            fatal_on_open: true,
            detail: format!("{label}: invalid WAL magic {magic:#010x}"),
        });
        return out;
    }
    let big_endian = magic == WAL_MAGIC_BE;
    let page_size_u32 = read_be_u32(&wal_bytes[8..12]);
    if !is_valid_sqlite_page_size(page_size_u32) {
        out.finding = Some(WalFinding {
            fatal_on_open: true,
            detail: format!("{label}: invalid WAL page size {page_size_u32}"),
        });
        return out;
    }
    let page_size = page_size_u32 as usize;

    let hdr_salt1 = read_be_u32(&wal_bytes[16..20]);
    let hdr_salt2 = read_be_u32(&wal_bytes[20..24]);
    let hdr_stored = (
        read_be_u32(&wal_bytes[24..28]),
        read_be_u32(&wal_bytes[28..32]),
    );
    let hdr_calc = wal_checksum_step(&wal_bytes[0..24], (0, 0), big_endian);
    if hdr_stored != hdr_calc {
        out.finding = Some(WalFinding {
            fatal_on_open: true,
            detail: format!(
                "{label}: WAL header checksum mismatch (stored {hdr_stored:?}, computed {hdr_calc:?})"
            ),
        });
        return out;
    }

    let frame_size = WAL_FRAME_HEADER_SIZE + page_size;
    let mut offset = WAL_HEADER_SIZE;
    let mut running = hdr_calc;
    let mut frame_index: u64 = 0;

    while wal_bytes.len().saturating_sub(offset) >= frame_size {
        let frame = &wal_bytes[offset..offset + frame_size];
        let page_no = read_be_u32(&frame[0..4]);
        let db_size_after_commit = read_be_u32(&frame[4..8]);
        let salt1 = read_be_u32(&frame[8..12]);
        let salt2 = read_be_u32(&frame[12..16]);

        // Frames from an earlier checkpointed generation carry different salts;
        // zeroed/unallocated trailing space carries page_no == 0. However, a
        // zeroed page_no on a current-salt commit frame or any later current-salt
        // commit frame after a broken header proves committed WAL corruption
        // rather than a clean generation boundary.
        if page_no == 0 || salt1 != hdr_salt1 || salt2 != hdr_salt2 {
            let broken_commit_here = page_no == 0
                && db_size_after_commit > 0
                && salt1 == hdr_salt1
                && salt2 == hdr_salt2;
            let later_commit = has_later_current_salt_commit_frame(
                wal_bytes,
                offset + frame_size,
                frame_size,
                hdr_salt1,
                hdr_salt2,
            );
            if broken_commit_here || later_commit {
                out.finding = Some(WalFinding {
                    fatal_on_open: true,
                    detail: format!(
                        "{label}: WAL frame {frame_index} header discontinuity \
                         (page {page_no}, db_size {db_size_after_commit}) inside committed generation"
                    ),
                });
            }
            break;
        }

        let stored = (read_be_u32(&frame[16..20]), read_be_u32(&frame[20..24]));
        let step1 = wal_checksum_step(&frame[0..8], running, big_endian);
        let computed = wal_checksum_step(&frame[WAL_FRAME_HEADER_SIZE..], step1, big_endian);
        out.frames_checked = out.frames_checked.saturating_add(1);

        if stored != computed {
            // Distinguish a torn trailing uncommitted frame (which SIGKILL can
            // produce during an incomplete write) from corruption inside a
            // committed transaction (where this frame or any later current-salt
            // frame carries db_size_after_commit > 0).
            let committed_affected = db_size_after_commit > 0
                || has_later_current_salt_commit_frame(
                    wal_bytes,
                    offset + frame_size,
                    frame_size,
                    hdr_salt1,
                    hdr_salt2,
                );
            if committed_affected {
                out.finding = Some(WalFinding {
                    fatal_on_open: true,
                    detail: format!(
                        "{label}: WAL frame {frame_index} (page {page_no}) checksum mismatch \
                         (stored {stored:?}, computed {computed:?})"
                    ),
                });
            } else {
                out.uncommitted_after_commit = true;
            }
            break;
        }

        running = computed;
        if db_size_after_commit > 0 {
            out.saw_commit_frame = true;
            out.uncommitted_after_commit = false;
        } else {
            out.uncommitted_after_commit = true;
        }
        offset += frame_size;
        frame_index = frame_index.saturating_add(1);
    }

    if offset < wal_bytes.len() && wal_bytes.len() - offset < frame_size {
        // Partial trailing frame bytes beyond the last complete frame.
        out.uncommitted_after_commit = true;
    }

    out
}

fn validate_sqlite_main_header(db_path: &Path) -> Result<(), LedgerRefusal> {
    let file = match File::open(db_path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            return Err(LedgerRefusal::io(
                "sqlite.header",
                format!("read `{}`: {e}", db_path.display()),
            ));
        }
    };
    let mut bytes = Vec::with_capacity(100);
    file.take(100).read_to_end(&mut bytes).map_err(|e| {
        LedgerRefusal::io(
            "sqlite.header",
            format!("read `{}`: {e}", db_path.display()),
        )
    })?;
    if bytes.is_empty() {
        return Ok(());
    }
    if bytes.len() < 100 {
        return Err(LedgerRefusal::integrity(
            "sqlite.header",
            format!(
                "database file `{}` is truncated ({} bytes < 100-byte SQLite header)",
                db_path.display(),
                bytes.len()
            ),
            None,
        ));
    }
    if &bytes[0..16] != SQLITE_HEADER_MAGIC {
        return Err(LedgerRefusal::integrity(
            "sqlite.header",
            format!(
                "database file `{}` failed SQLite magic header check",
                db_path.display()
            ),
            None,
        ));
    }
    let raw_ps = u16::from_be_bytes([bytes[16], bytes[17]]);
    let page_size = if raw_ps == 1 {
        65536u32
    } else {
        u32::from(raw_ps)
    };
    if !is_valid_sqlite_page_size(page_size) {
        return Err(LedgerRefusal::integrity(
            "sqlite.header",
            format!(
                "database file `{}` declares invalid page size {page_size}",
                db_path.display()
            ),
            None,
        ));
    }
    Ok(())
}

struct PreOpenInspection {
    report: RecoveryReport,
    wal_findings: Vec<WalFinding>,
}

fn inspect_recovery_before_open(db_path: &Path) -> Result<PreOpenInspection, LedgerRefusal> {
    if !db_path.exists() {
        return Ok(PreOpenInspection {
            report: RecoveryReport::Clean,
            wal_findings: Vec::new(),
        });
    }
    validate_sqlite_main_header(db_path)?;

    let canonical = canonical_lock_key(db_path);
    let (primary_base, alias_base) = sidecar_bases(db_path, &canonical);

    // Record rollback-journal recovery state, but never skip WAL inspection:
    // a rollback journal must not hide committed WAL corruption.
    let mut report = RecoveryReport::Clean;
    let _ = for_each_sidecar(primary_base, alias_base, "-journal", |journal| {
        if fs::metadata(journal).is_ok_and(|meta| meta.len() > 0) {
            report = RecoveryReport::RolledBackIncompleteTxn;
        }
        Ok::<(), ()>(())
    });

    let mut wal_findings = Vec::new();
    for suffix in ["-wal", ".fsqlite-wal"] {
        for_each_sidecar(primary_base, alias_base, suffix, |wal| {
            let bytes = match fs::read(wal) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
                Err(e) => {
                    return Err(LedgerRefusal::io(
                        "open.wal_inspect",
                        format!("read `{}`: {e}", wal.display()),
                    ));
                }
            };
            if !bytes.is_empty() {
                let insp = inspect_wal_bytes(&bytes, suffix);
                if let Some(finding) = insp.finding {
                    wal_findings.push(finding);
                }
                if insp.uncommitted_after_commit {
                    report = RecoveryReport::RolledBackIncompleteTxn;
                } else if insp.saw_commit_frame && report == RecoveryReport::Clean {
                    report = RecoveryReport::ReplayedLog;
                }
            }
            Ok(())
        })?;
    }

    Ok(PreOpenInspection {
        report,
        wal_findings,
    })
}

// ---------------------------------------------------------------------------
// FsqliteLedger + Txn
// ---------------------------------------------------------------------------

/// In-process FrankenSQLite-backed [`Ledger`] adapter (`BD-009`, `INT-FSQL-01`).
pub struct FsqliteLedger {
    inner: FsLedger,
    path: PathBuf,
    lock_path: PathBuf,
    lock_key: PathBuf,
    busy_timeout: Duration,
    schema: SchemaVersion,
    recovered: RecoveryReport,
    pre_open_wal_findings: Vec<String>,
    cached_commit_seq: u64,
}

impl std::fmt::Debug for FsqliteLedger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FsqliteLedger")
            .field("path", &self.path)
            .field("schema", &self.schema)
            .field("recovered", &self.recovered)
            .field("cached_commit_seq", &self.cached_commit_seq)
            .finish_non_exhaustive()
    }
}

impl FsqliteLedger {
    /// Open or create the ledger at `path` for `schema`.
    pub fn open(
        path: &Path,
        schema: SchemaVersion,
        opts: OpenOptions,
    ) -> Result<Self, LedgerRefusal> {
        Self::open_with_recovery_checkpoint(path, schema, opts, |_| Ok(()))
    }

    pub(super) fn open_with_recovery_checkpoint(
        path: &Path,
        schema: SchemaVersion,
        opts: OpenOptions,
        checkpoint: impl FnOnce(RecoveryReport) -> std::io::Result<()>,
    ) -> Result<Self, LedgerRefusal> {
        let path_str = path.to_str().ok_or_else(|| {
            LedgerRefusal::invalid_input("open", "ledger path must be valid UTF-8")
        })?;
        if path_str.trim().is_empty() {
            return Err(LedgerRefusal::invalid_input("open", "ledger path is empty"));
        }
        if schema.as_u32() == 0 {
            return Err(LedgerRefusal::invalid_input(
                "open",
                "schema version must be >= 1",
            ));
        }

        let existed = path.exists();
        if !existed && !opts.create_if_missing {
            return Err(LedgerRefusal::open_failed(
                "open",
                format!(
                    "ledger `{}` does not exist and create_if_missing is false",
                    path.display()
                ),
                None,
            ));
        }

        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && !parent.exists()
        {
            if opts.create_if_missing {
                fs::create_dir_all(parent).map_err(|e| {
                    LedgerRefusal::io(
                        "open",
                        format!("create parent directory `{}`: {e}", parent.display()),
                    )
                })?;
            } else {
                return Err(LedgerRefusal::open_failed(
                    "open",
                    format!("parent directory `{}` does not exist", parent.display()),
                    None,
                ));
            }
        }

        // 1. Inspect existing on-disk header & WAL before opening (zero writes).
        //    When lock-free inspection sees WAL corruption findings, re-verify
        //    under the single-writer lock before handing the ledger to the
        //    engine so an active writer mid-commit is never misclassified as
        //    corruption, while confirmed invalid full WAL headers and corrupted
        //    committed WAL frames are refused as non-retryable Integrity before
        //    opening can truncate or initialize durable data.
        let mut inspection = inspect_recovery_before_open(path)?;
        if !inspection.wal_findings.is_empty() {
            let verify_key = canonical_lock_key(path);
            let verify_lock_path = writer_lock_path(&verify_key);
            let _verify_guard = acquire_writer_lock(
                &verify_lock_path,
                &verify_key,
                opts.busy_timeout,
                "open.wal_verify",
            )?;
            inspection = inspect_recovery_before_open(path)?;
            let fatal: Vec<&str> = inspection
                .wal_findings
                .iter()
                .filter(|f| f.fatal_on_open)
                .map(|f| f.detail.as_str())
                .collect();
            if !fatal.is_empty() {
                return Err(LedgerRefusal::integrity(
                    "open.wal_integrity",
                    format!("confirmed WAL corruption before open: {}", fatal.join("; ")),
                    None,
                ));
            }
        }
        let recovered = inspection.report;
        let pre_open_wal_findings: Vec<String> = inspection
            .wal_findings
            .into_iter()
            .map(|f| f.detail)
            .collect();
        checkpoint(recovered)
            .map_err(|e| LedgerRefusal::io("open.recovery_checkpoint", e.to_string()))?;

        // 2. Open underlying FrankenSQLite-backed ledger (refuses newer engine
        //    `PRAGMA user_version` BEFORE applying pragmas or migrating).
        let inner = FsLedger::open(path_str).map_err(|e| map_fs_ledger_err("open", e))?;

        let lock_key = canonical_lock_key(path);
        // A file symlink gives the same database a different caller-visible name.
        // Use the resolved identity for the OS lock too: the process-local writer
        // set alone cannot exclude another process opening the symlink spelling.
        // Resolve after open so a newly created database has the same identity as
        // later opens (including paths through a symlinked parent directory).
        let lock_path = writer_lock_path(&lock_key);

        // 3. Read our M0 header READ-ONLY before writing anything.
        //    If the file holds a newer SchemaVersion, refuse immediately with
        //    zero writes to durable state.
        let existing_header = inner
            .get_extension(ExtensionTable::Requirements, CONTROL_HEADER_KEY)
            .map_err(|e| map_fs_ledger_err("open.read_header", e))?;

        let cached_commit_seq = if let Some(raw_header) = existing_header {
            let (stored_schema, _receipt) = parse_header_doc(&raw_header)?;
            if stored_schema > schema.as_u32() {
                return Err(LedgerRefusal::newer_schema(
                    stored_schema,
                    schema.as_u32(),
                    None,
                ));
            }
            match inner
                .get_extension(ExtensionTable::Requirements, CONTROL_COMMIT_SEQ_KEY)
                .map_err(|e| map_fs_ledger_err("open.read_commit_seq", e))?
            {
                Some(raw_seq) => parse_commit_seq_doc(&raw_seq)?,
                None => 0,
            }
        } else {
            // Brand-new ledger initialization: briefly hold the single-writer lock
            // while stamping M0 header and commit_seq = 0 atomically.
            let _init_guard =
                acquire_writer_lock(&lock_path, &lock_key, opts.busy_timeout, "open.init")?;
            // Re-check after acquiring lock in case a concurrent initializer raced.
            if let Some(raw_header) = inner
                .get_extension(ExtensionTable::Requirements, CONTROL_HEADER_KEY)
                .map_err(|e| map_fs_ledger_err("open.recheck_header", e))?
            {
                let (stored_schema, _receipt) = parse_header_doc(&raw_header)?;
                if stored_schema > schema.as_u32() {
                    return Err(LedgerRefusal::newer_schema(
                        stored_schema,
                        schema.as_u32(),
                        None,
                    ));
                }
                match inner
                    .get_extension(ExtensionTable::Requirements, CONTROL_COMMIT_SEQ_KEY)
                    .map_err(|e| map_fs_ledger_err("open.read_commit_seq", e))?
                {
                    Some(raw_seq) => parse_commit_seq_doc(&raw_seq)?,
                    None => 0,
                }
            } else {
                let receipt = opts
                    .creation_receipt
                    .unwrap_or_else(|| BUILT_UNDER.receipt.to_string());
                let header_bytes = canon::to_canonical(&HeaderDoc {
                    schema: schema.as_u32(),
                    creation_receipt: &receipt,
                })
                .map_err(|e| LedgerRefusal::invalid_input("open.init_header", e.to_string()))?;
                let seq_bytes = canon::to_canonical(&CommitSeqDoc { commit_seq: 0 })
                    .map_err(|e| LedgerRefusal::invalid_input("open.init_seq", e.to_string()))?;

                inner
                    .begin()
                    .map_err(|e| map_fs_ledger_err("open.init_begin", e))?;
                let init_res = (|| -> Result<(), LedgerRefusal> {
                    inner
                        .put_extension(
                            ExtensionTable::Requirements,
                            CONTROL_HEADER_KEY,
                            header_bytes.as_str(),
                        )
                        .map_err(|e| map_fs_ledger_err("open.init_header", e))?;
                    inner
                        .put_extension(
                            ExtensionTable::Requirements,
                            CONTROL_COMMIT_SEQ_KEY,
                            seq_bytes.as_str(),
                        )
                        .map_err(|e| map_fs_ledger_err("open.init_seq", e))?;
                    Ok(())
                })();
                match init_res {
                    Ok(()) => {
                        if let Err(e) = inner.commit() {
                            let _ = inner.rollback();
                            return Err(map_fs_ledger_err("open.init_commit", e));
                        }
                    }
                    Err(err) => {
                        let _ = inner.rollback();
                        return Err(err);
                    }
                }
                0
            }
        };

        Ok(Self {
            inner,
            path: path.to_path_buf(),
            lock_path,
            lock_key,
            busy_timeout: opts.busy_timeout,
            schema,
            recovered,
            pre_open_wal_findings,
            cached_commit_seq,
        })
    }

    /// Begin a single-writer transaction.
    pub fn begin(&mut self) -> Result<Txn<'_>, LedgerRefusal> {
        let writer_lock =
            acquire_writer_lock(&self.lock_path, &self.lock_key, self.busy_timeout, "begin")?;

        self.inner
            .begin()
            .map_err(|e| map_fs_ledger_err("begin", e))?;

        // Read authoritative commit sequence inside the transaction so cross-handle
        // or cross-process commits remain strictly monotone with zero gaps.
        let current_seq = match self
            .inner
            .get_extension(ExtensionTable::Requirements, CONTROL_COMMIT_SEQ_KEY)
        {
            Ok(Some(raw)) => match parse_commit_seq_doc(&raw) {
                Ok(seq) => seq,
                Err(err) => {
                    let _ = self.inner.rollback();
                    return Err(err);
                }
            },
            Ok(None) => 0,
            Err(e) => {
                let _ = self.inner.rollback();
                return Err(map_fs_ledger_err("begin.read_commit_seq", e));
            }
        };
        self.cached_commit_seq = current_seq;

        Ok(Txn {
            ledger: self,
            committed: false,
            base_seq: current_seq,
            _writer_lock: writer_lock,
        })
    }

    /// Perform a read-only point lookup outside an explicit write transaction.
    pub fn get_committed(
        &self,
        table: TableId,
        key: &[u8],
    ) -> Result<Option<Vec<u8>>, LedgerRefusal> {
        read_row(&self.inner, table, key)
    }

    /// Last committed sequence number currently visible in this ledger.
    pub fn latest_commit_seq(&self) -> Result<CommitSeq, LedgerRefusal> {
        match self
            .inner
            .get_extension(ExtensionTable::Requirements, CONTROL_COMMIT_SEQ_KEY)
            .map_err(|e| map_fs_ledger_err("latest_commit_seq", e))?
        {
            Some(raw) => Ok(CommitSeq::new(parse_commit_seq_doc(&raw)?)),
            None => Ok(CommitSeq::new(0)),
        }
    }

    /// Run structural, WAL-checksum, metadata, and BLAKE3 content integrity checks.
    pub fn integrity_check(&self) -> Result<IntegrityReport, LedgerRefusal> {
        let mut findings = self.pre_open_wal_findings.clone();
        let mut wal_frames_checked: u64 = 0;

        // 1. Validate main SQLite database header on disk.
        if let Err(err) = validate_sqlite_main_header(&self.path) {
            findings.push(err.to_string());
        }

        // 2. Audit any active WAL sidecar's header + frame cumulative checksums
        //    so a flipped byte in a committed WAL frame is reported rather than
        //    silently truncated by SQLite recovery.
        let (primary_base, alias_base) = sidecar_bases(&self.path, &self.lock_key);
        for suffix in ["-wal", ".fsqlite-wal"] {
            let _ = for_each_sidecar(primary_base, alias_base, suffix, |wal| {
                match fs::read(wal) {
                    Ok(bytes) => {
                        let insp = inspect_wal_bytes(&bytes, suffix);
                        wal_frames_checked = wal_frames_checked.saturating_add(insp.frames_checked);
                        if let Some(finding) = insp.finding {
                            findings.push(finding.detail);
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::NotFound => {}
                    Err(e) => {
                        findings.push(format!("failed reading WAL sidecar `{suffix}`: {e}"));
                    }
                }
                Ok::<(), ()>(())
            });
        }

        // 3. Structural & referential hygiene check in the underlying ledger.
        let lint = self
            .inner
            .lint()
            .map_err(|e| map_fs_ledger_err("integrity_check.lint", e))?;
        if !lint.is_clean() {
            findings.push(format!(
                "underlying ledger lint reported anomalies: {lint:?}"
            ));
        }

        // 4. Re-hash every stored row payload against its BLAKE3 content hash.
        let art = self
            .inner
            .verify_artifact_integrity()
            .map_err(|e| map_fs_ledger_err("integrity_check.artifacts", e))?;
        let artifacts_checked = art.checked;
        let corrupted_artifacts = art.corrupted;
        if !corrupted_artifacts.is_empty() {
            findings.push(format!(
                "{} stored row payload(s) failed BLAKE3 verification",
                corrupted_artifacts.len()
            ));
        }

        // 5. Verify M0 control records exist and parse cleanly.
        match self
            .inner
            .get_extension(ExtensionTable::Requirements, CONTROL_HEADER_KEY)
            .map_err(|e| map_fs_ledger_err("integrity_check.header", e))?
        {
            Some(raw) => {
                if let Err(err) = parse_header_doc(&raw) {
                    findings.push(err.to_string());
                }
            }
            None => findings.push("missing M0 control header record".to_owned()),
        }
        match self
            .inner
            .get_extension(ExtensionTable::Requirements, CONTROL_COMMIT_SEQ_KEY)
            .map_err(|e| map_fs_ledger_err("integrity_check.commit_seq", e))?
        {
            Some(raw) => {
                if let Err(err) = parse_commit_seq_doc(&raw) {
                    findings.push(err.to_string());
                }
            }
            None => findings.push("missing M0 control commit_seq record".to_owned()),
        }

        let clean = findings.is_empty() && corrupted_artifacts.is_empty();
        Ok(IntegrityReport {
            clean,
            artifacts_checked,
            corrupted_artifacts,
            wal_frames_checked,
            findings,
        })
    }

    /// Report what [`FsqliteLedger::open`] observed on disk.
    #[must_use]
    pub const fn recovered(&self) -> RecoveryReport {
        self.recovered
    }

    /// Durability settings active on the engine at the pin.
    #[must_use]
    pub const fn durability_config(&self) -> DurabilityConfig {
        PIN_DURABILITY
    }

    /// Schema identifier reported by the M0 ledger adapter.
    #[must_use]
    pub const fn ledger_schema(&self) -> &'static str {
        LEDGER_SCHEMA_ID
    }
}

impl Ledger for FsqliteLedger {
    type Txn<'a> = Txn<'a>;

    fn open(path: &Path, schema: SchemaVersion, opts: OpenOptions) -> Result<Self, LedgerRefusal> {
        Self::open(path, schema, opts)
    }

    fn begin(&mut self) -> Result<Self::Txn<'_>, LedgerRefusal> {
        Self::begin(self)
    }

    fn integrity_check(&self) -> Result<IntegrityReport, LedgerRefusal> {
        Self::integrity_check(self)
    }

    fn recovered(&self) -> RecoveryReport {
        Self::recovered(self)
    }

    fn durability_config(&self) -> DurabilityConfig {
        Self::durability_config(self)
    }
}

fn read_row(
    inner: &FsLedger,
    table: TableId,
    key: &[u8],
) -> Result<Option<Vec<u8>>, LedgerRefusal> {
    let ek = ext_key(table, key);
    let Some(raw_index) = inner
        .get_extension(ext_table(table), &ek)
        .map_err(|e| map_fs_ledger_err("get.index", e))?
    else {
        return Ok(None);
    };
    let (hash, expected_len) = parse_row_index_doc(&raw_index)?;
    let bytes = inner
        .get_artifact(&hash)
        .map_err(|e| map_fs_ledger_err("get.artifact", e))?
        .ok_or_else(|| {
            LedgerRefusal::integrity(
                "get.artifact",
                format!(
                    "indexed row `{ek}` references missing content hash {}",
                    hash.to_hex()
                ),
                None,
            )
        })?;
    if bytes.len() as u64 != expected_len {
        return Err(LedgerRefusal::integrity(
            "get.artifact",
            format!(
                "indexed row `{ek}` length mismatch (expected {expected_len}, read {})",
                bytes.len()
            ),
            None,
        ));
    }
    Ok(Some(bytes))
}

/// Active single-writer transaction handle on [`FsqliteLedger`].
///
/// Dropping `Txn` without calling [`Txn::commit`] rolls back the underlying
/// database transaction and releases the single-writer lock.
pub struct Txn<'a> {
    ledger: &'a mut FsqliteLedger,
    committed: bool,
    base_seq: u64,
    _writer_lock: WriterLockGuard,
}

impl Txn<'_> {
    /// Stage canonical `row` bytes under `(table, key)`.
    pub fn put(&mut self, table: TableId, key: &[u8], row: &[u8]) -> Result<(), LedgerRefusal> {
        if table == TableId::EnvelopeMeter && self.get(table, key)?.is_some() {
            return Err(LedgerRefusal::invalid_input(
                "envelope_meter",
                "receipt is append-only",
            ));
        }
        let receipt = self
            .ledger
            .inner
            .put_artifact(ROW_ARTIFACT_KIND, row, None)
            .map_err(|e| map_fs_ledger_err("txn.put_artifact", e))?;
        let hash_hex = receipt.hash.to_hex();
        let body = canon::to_canonical(&RowIndexDoc {
            hash_hex: &hash_hex,
            len: receipt.len,
        })
        .map_err(|e| LedgerRefusal::invalid_input("txn.put_index_json", e.to_string()))?;
        self.ledger
            .inner
            .put_extension(ext_table(table), &ext_key(table, key), body.as_str())
            .map_err(|e| map_fs_ledger_err("txn.put_extension", e))?;
        Ok(())
    }

    /// Read the canonical row bytes currently visible for `(table, key)`.
    pub fn get(&self, table: TableId, key: &[u8]) -> Result<Option<Vec<u8>>, LedgerRefusal> {
        read_row(&self.ledger.inner, table, key)
    }

    /// Durably commit this transaction, returning its monotone [`CommitSeq`].
    pub fn commit(mut self) -> Result<CommitSeq, LedgerRefusal> {
        let next_seq = self.base_seq.checked_add(1).ok_or_else(|| {
            LedgerRefusal::invalid_input("txn.commit", "commit sequence overflowed u64::MAX")
        })?;
        let seq_body = canon::to_canonical(&CommitSeqDoc {
            commit_seq: next_seq,
        })
        .map_err(|e| LedgerRefusal::invalid_input("txn.commit_seq_json", e.to_string()))?;

        if let Err(e) = self.ledger.inner.put_extension(
            ExtensionTable::Requirements,
            CONTROL_COMMIT_SEQ_KEY,
            seq_body.as_str(),
        ) {
            let _ = self.ledger.inner.rollback();
            self.committed = true;
            return Err(map_fs_ledger_err("txn.commit_seq_write", e));
        }

        if let Err(e) = self.ledger.inner.commit() {
            let _ = self.ledger.inner.rollback();
            self.committed = true;
            return Err(map_fs_ledger_err("txn.commit", e));
        }

        self.committed = true;
        self.ledger.cached_commit_seq = next_seq;
        Ok(CommitSeq::new(next_seq))
    }
}

impl LedgerTxn for Txn<'_> {
    fn put(&mut self, table: TableId, key: &[u8], row: &[u8]) -> Result<(), LedgerRefusal> {
        Txn::put(self, table, key, row)
    }

    fn get(&self, table: TableId, key: &[u8]) -> Result<Option<Vec<u8>>, LedgerRefusal> {
        Txn::get(self, table, key)
    }

    fn commit(self) -> Result<CommitSeq, LedgerRefusal> {
        Txn::commit(self)
    }
}

impl Drop for Txn<'_> {
    fn drop(&mut self) {
        if !self.committed && self.ledger.inner.in_transaction() {
            let _ = self.ledger.inner.rollback();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, SeekFrom, Write};
    use std::sync::atomic::{AtomicU64, Ordering};

    fn scratch_file(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let dir = std::env::temp_dir().join(format!(
            "frob_fsim_store_header_{}_{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir.join(format!("{tag}.db"))
    }

    fn build_test_wal(
        page_size: usize,
        salt1: u32,
        salt2: u32,
        frames: &[(u32, u32, u8)],
    ) -> Vec<u8> {
        let mut hdr = [0u8; WAL_HEADER_SIZE];
        hdr[0..4].copy_from_slice(&WAL_MAGIC_LE.to_be_bytes());
        hdr[4..8].copy_from_slice(&3_007_000u32.to_be_bytes());
        hdr[8..12].copy_from_slice(&(page_size as u32).to_be_bytes());
        hdr[12..16].copy_from_slice(&1u32.to_be_bytes());
        hdr[16..20].copy_from_slice(&salt1.to_be_bytes());
        hdr[20..24].copy_from_slice(&salt2.to_be_bytes());
        let hdr_cksum = wal_checksum_step(&hdr[0..24], (0, 0), false);
        hdr[24..28].copy_from_slice(&hdr_cksum.0.to_be_bytes());
        hdr[28..32].copy_from_slice(&hdr_cksum.1.to_be_bytes());

        let frame_size = WAL_FRAME_HEADER_SIZE + page_size;
        let mut wal = Vec::with_capacity(WAL_HEADER_SIZE + frames.len() * frame_size);
        wal.extend_from_slice(&hdr);

        let mut running = hdr_cksum;
        for &(page_no, db_size_after_commit, fill) in frames {
            let mut frame = vec![fill; frame_size];
            frame[0..4].copy_from_slice(&page_no.to_be_bytes());
            frame[4..8].copy_from_slice(&db_size_after_commit.to_be_bytes());
            frame[8..12].copy_from_slice(&salt1.to_be_bytes());
            frame[12..16].copy_from_slice(&salt2.to_be_bytes());
            let step1 = wal_checksum_step(&frame[0..8], running, false);
            let computed = wal_checksum_step(&frame[WAL_FRAME_HEADER_SIZE..], step1, false);
            frame[16..20].copy_from_slice(&computed.0.to_be_bytes());
            frame[20..24].copy_from_slice(&computed.1.to_be_bytes());
            running = computed;
            wal.extend_from_slice(&frame);
        }
        wal
    }

    #[test]
    fn sqlite_header_check_reads_only_100_bytes_and_handles_edge_cases() {
        // Missing and empty files are allowed (brand-new DB).
        let missing = scratch_file("missing");
        validate_sqlite_main_header(&missing).expect("missing file allowed");

        let empty = scratch_file("empty");
        File::create(&empty).expect("create empty");
        validate_sqlite_main_header(&empty).expect("empty file allowed");

        // Truncated (< 100 bytes) refused.
        let truncated = scratch_file("truncated");
        fs::write(&truncated, &SQLITE_HEADER_MAGIC[..]).expect("write truncated");
        assert!(validate_sqlite_main_header(&truncated).is_err());

        // Bad magic refused.
        let bad_magic = scratch_file("bad_magic");
        fs::write(&bad_magic, [0u8; 100]).expect("write bad magic");
        assert!(validate_sqlite_main_header(&bad_magic).is_err());

        // Valid 100-byte header with 4096-byte page size passes even on a sparse 128 MiB file.
        let large = scratch_file("large_sparse");
        let mut header = [0u8; 100];
        header[0..16].copy_from_slice(SQLITE_HEADER_MAGIC);
        header[16..18].copy_from_slice(&4096u16.to_be_bytes());
        let mut f = File::create(&large).expect("create large sparse");
        f.write_all(&header).expect("write header");
        f.set_len(128 * 1024 * 1024).expect("set sparse len");
        validate_sqlite_main_header(&large).expect("valid header passes without full-file read");

        // Invalid page size (e.g. 500) refused.
        let bad_ps = scratch_file("bad_ps");
        header[16..18].copy_from_slice(&500u16.to_be_bytes());
        fs::write(&bad_ps, header).expect("write bad page size");
        assert!(validate_sqlite_main_header(&bad_ps).is_err());
    }

    #[test]
    fn wal_inspection_distinguishes_committed_corruption_from_uncommitted_tail() {
        let page_size = 512usize;
        let frame_size = WAL_FRAME_HEADER_SIZE + page_size;
        let salt1 = 0x1122_3344u32;
        let salt2 = 0x5566_7788u32;
        let base = build_test_wal(
            page_size,
            salt1,
            salt2,
            &[(1, 2, 0x11), (2, 0, 0x22), (3, 3, 0x33)],
        );

        let is_fatal =
            |insp: &WalInspection| insp.finding.as_ref().is_some_and(|f| f.fatal_on_open);

        // 1. Clean 2-transaction WAL.
        let clean = inspect_wal_bytes(&base, "-wal");
        assert!(clean.finding.is_none());
        assert!(clean.saw_commit_frame);
        assert!(!clean.uncommitted_after_commit);
        assert_eq!(clean.frames_checked, 3);

        // 2. Valid committed prefix + corrupted non-commit frame inside committed txn 2.
        let mut bad_mid = base.clone();
        bad_mid[WAL_HEADER_SIZE + frame_size + WAL_FRAME_HEADER_SIZE + 7] ^= 0x01;
        assert!(is_fatal(&inspect_wal_bytes(&bad_mid, "-wal")));

        // 3. Valid committed prefix + corrupted commit frame of txn 2.
        let mut bad_commit = base.clone();
        bad_commit[WAL_HEADER_SIZE + 2 * frame_size + WAL_FRAME_HEADER_SIZE + 13] ^= 0x01;
        assert!(is_fatal(&inspect_wal_bytes(&bad_commit, "-wal")));

        // 4. Valid committed prefix + corrupted salt1 on frame 1 before committed frame 2.
        let mut bad_salt = base.clone();
        bad_salt[WAL_HEADER_SIZE + frame_size + 8] ^= 0x01;
        assert!(is_fatal(&inspect_wal_bytes(&bad_salt, "-wal")));

        // 5. Zeroed page_no on final current-salt commit frame.
        let mut zero_commit_page = base.clone();
        zero_commit_page[WAL_HEADER_SIZE + 2 * frame_size..WAL_HEADER_SIZE + 2 * frame_size + 4]
            .copy_from_slice(&0u32.to_be_bytes());
        assert!(is_fatal(&inspect_wal_bytes(&zero_commit_page, "-wal")));

        // 6. Invalid full WAL header (magic, page size, header checksum).
        let mut bad_magic = base.clone();
        bad_magic[0] ^= 0x01;
        assert!(is_fatal(&inspect_wal_bytes(&bad_magic, "-wal")));

        let mut bad_ps = base.clone();
        bad_ps[8..12].copy_from_slice(&500u32.to_be_bytes());
        assert!(is_fatal(&inspect_wal_bytes(&bad_ps, "-wal")));

        let mut bad_hdr_cksum = base.clone();
        bad_hdr_cksum[31] ^= 0x01;
        assert!(is_fatal(&inspect_wal_bytes(&bad_hdr_cksum, "-wal")));

        // 7. Truncated < 32-byte WAL header is not a full header: non-fatal on open,
        //    still recorded as uncommitted and noted for integrity_check.
        let short_hdr = inspect_wal_bytes(&base[..16], "-wal");
        assert!(!is_fatal(&short_hdr));
        assert!(short_hdr.finding.is_some());
        assert!(short_hdr.uncommitted_after_commit);

        // 8. Valid committed prefix + partial trailing frame (< frame_size).
        let mut partial_tail = base.clone();
        partial_tail.extend_from_slice(&[0x5Au8; 137]);
        let insp_partial = inspect_wal_bytes(&partial_tail, "-wal");
        assert!(insp_partial.finding.is_none());
        assert!(insp_partial.saw_commit_frame);
        assert!(insp_partial.uncommitted_after_commit);

        // 9. Valid committed prefix + full torn uncommitted frame (db_size == 0, bad checksum).
        let mut torn_uncommitted = base.clone();
        let mut frame = vec![0xCCu8; frame_size];
        frame[0..4].copy_from_slice(&9u32.to_be_bytes());
        frame[4..8].copy_from_slice(&0u32.to_be_bytes());
        frame[8..12].copy_from_slice(&salt1.to_be_bytes());
        frame[12..16].copy_from_slice(&salt2.to_be_bytes());
        frame[16..24].copy_from_slice(&0xDEAD_BEEF_CAFE_BABEu64.to_be_bytes());
        torn_uncommitted.extend_from_slice(&frame);
        let insp_torn = inspect_wal_bytes(&torn_uncommitted, "-wal");
        assert!(insp_torn.finding.is_none());
        assert!(insp_torn.saw_commit_frame);
        assert!(insp_torn.uncommitted_after_commit);

        // 10. Valid committed prefix + stale older-generation recycled frame (different salt).
        let mut recycled_tail = base;
        let mut stale = vec![0x77u8; frame_size];
        stale[0..4].copy_from_slice(&4u32.to_be_bytes());
        stale[4..8].copy_from_slice(&5u32.to_be_bytes());
        stale[8..12].copy_from_slice(&(salt1 ^ 1).to_be_bytes());
        stale[12..16].copy_from_slice(&salt2.to_be_bytes());
        recycled_tail.extend_from_slice(&stale);
        let insp_stale = inspect_wal_bytes(&recycled_tail, "-wal");
        assert!(insp_stale.finding.is_none());
        assert!(insp_stale.saw_commit_frame);
        assert!(!insp_stale.uncommitted_after_commit);
    }

    #[test]
    fn open_recovery_checkpoint_fires_on_clean_and_skips_on_wal_corruption() {
        // Part A: healthy reopen invokes the recovery checkpoint before FsLedger::open.
        let db_clean = scratch_file("recovery-checkpoint-clean");
        {
            let mut ledger =
                FsqliteLedger::open(&db_clean, SchemaVersion::M0, OpenOptions::default())
                    .expect("open fresh clean ledger");
            let mut txn = ledger.begin().expect("begin");
            txn.put(TableId::Run, b"cp-clean", b"healthy-payload")
                .expect("put");
            txn.commit().expect("commit");
        }

        let mut clean_report = None;
        let reopened = FsqliteLedger::open_with_recovery_checkpoint(
            &db_clean,
            SchemaVersion::M0,
            OpenOptions::default(),
            |report| {
                clean_report = Some(report);
                Ok(())
            },
        )
        .expect("healthy checkpoint open");
        assert!(
            matches!(
                clean_report,
                Some(RecoveryReport::ReplayedLog | RecoveryReport::Clean)
            ),
            "expected checkpoint report on clean reopen, got {clean_report:?}"
        );
        drop(reopened);

        // Part B: corrupt a committed WAL frame payload byte on a fresh closed ledger;
        // open must refuse BEFORE invoking the recovery checkpoint.
        let db_corrupt = scratch_file("recovery-checkpoint-corrupt");
        let sentinel = b"FROB_KEPD8_CHECKPOINT_WAL_SENTINEL_V1";
        {
            let mut ledger =
                FsqliteLedger::open(&db_corrupt, SchemaVersion::M0, OpenOptions::default())
                    .expect("open fresh corrupt ledger");
            let mut txn = ledger.begin().expect("begin");
            for i in 0u8..4 {
                let mut payload = Vec::with_capacity(512);
                payload.extend_from_slice(sentinel);
                payload.push(i);
                payload.resize(512, 0x42 ^ i);
                txn.put(TableId::Run, format!("cp-{i}").as_bytes(), &payload)
                    .expect("put");
            }
            txn.commit().expect("commit");
        }

        let wal = ["-wal", ".fsqlite-wal"]
            .into_iter()
            .map(|s| sidecar_path(&db_corrupt, s))
            .find(|p| fs::metadata(p).is_ok_and(|m| m.len() > WAL_HEADER_SIZE as u64))
            .expect("active WAL sidecar must exist");
        let wal_bytes = fs::read(&wal).expect("read wal");
        let pos = wal_bytes
            .windows(sentinel.len())
            .position(|w| w == sentinel)
            .expect("sentinel payload must reside in WAL");
        let mut f = FsOpenOptions::new()
            .read(true)
            .write(true)
            .open(&wal)
            .expect("open wal rw");
        let target = (pos + 8) as u64;
        let mut b = [0u8; 1];
        f.seek(SeekFrom::Start(target)).expect("seek read");
        f.read_exact(&mut b).expect("read byte");
        b[0] ^= 0x01;
        f.seek(SeekFrom::Start(target)).expect("seek write");
        f.write_all(&b).expect("write flipped byte");
        f.sync_all().expect("sync flipped byte");

        let mut checkpoint_called = false;
        let err = FsqliteLedger::open_with_recovery_checkpoint(
            &db_corrupt,
            SchemaVersion::M0,
            OpenOptions::default(),
            |_| {
                checkpoint_called = true;
                Ok(())
            },
        )
        .expect_err("corrupted committed WAL must refuse before checkpoint");
        assert!(
            err.is_integrity(),
            "expected Integrity refusal, got {err:?}"
        );
        assert!(!err.is_retryable());
        assert!(
            !checkpoint_called,
            "recovery checkpoint must not fire when open refuses fatal WAL corruption"
        );
    }
}
