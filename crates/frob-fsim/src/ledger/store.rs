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
use fs_ledger::{
    ContentHash, ExtensionTable, Ledger as FsLedger, LedgerError,
    SCHEMA_VERSION as ENGINE_SCHEMA_VERSION,
};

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
const WAL_FORMAT_VERSION: u32 = 3_007_000;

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

const MAX_SYMLINK_DEPTH: usize = 40;

/// Resolve `db_path` to its canonical physical target path.
///
/// Uses `fs::canonicalize` directly on the fast path so every existing DB
/// resolves in one OS lookup (preserving OS case normalization on
/// case-insensitive filesystems). When the target does not yet exist,
/// canonicalizes the existing parent directory and follows any trailing
/// dangling symlink chain up to [`MAX_SYMLINK_DEPTH`] hops so direct and
/// aliased cold openers contend on one `.frob-writer.lock` and share one
/// SQLite WAL/SHM stem without creating alias-named sidecars.
fn resolve_canonical_target(db_path: &Path) -> Result<PathBuf, LedgerRefusal> {
    let mut current = db_path.to_path_buf();
    for _ in 0..=MAX_SYMLINK_DEPTH {
        match fs::canonicalize(&current) {
            Ok(canonical) => return Ok(canonical),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => {
                return Err(LedgerRefusal::io(
                    "open.resolve_path",
                    format!("canonicalize `{}`: {e}", current.display()),
                ));
            }
        }

        let Some(file_name) = current.file_name() else {
            return Err(LedgerRefusal::open_failed(
                "open.resolve_path",
                format!("ledger path `{}` has no final file name", db_path.display()),
                None,
            ));
        };
        let parent_dir = match current.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let canonical_parent = fs::canonicalize(parent_dir).map_err(|e| {
            if e.kind() == ErrorKind::NotFound {
                LedgerRefusal::open_failed(
                    "open.resolve_path",
                    format!(
                        "parent directory `{}` of `{}` does not exist",
                        parent_dir.display(),
                        db_path.display()
                    ),
                    None,
                )
            } else {
                LedgerRefusal::io(
                    "open.resolve_path",
                    format!("canonicalize parent `{}`: {e}", parent_dir.display()),
                )
            }
        })?;
        let candidate = canonical_parent.join(file_name);

        match fs::symlink_metadata(&candidate) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let target = fs::read_link(&candidate).map_err(|e| {
                    LedgerRefusal::io(
                        "open.resolve_path",
                        format!("read symlink `{}`: {e}", candidate.display()),
                    )
                })?;
                current = if target.is_absolute() {
                    target
                } else {
                    canonical_parent.join(target)
                };
            }
            Ok(_) => {
                // Target appeared concurrently between canonicalize and metadata;
                // loop once more so fs::canonicalize returns the OS-canonical path.
                current = candidate;
            }
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(candidate),
            Err(e) => {
                return Err(LedgerRefusal::io(
                    "open.resolve_path",
                    format!("inspect `{}`: {e}", candidate.display()),
                ));
            }
        }
    }

    Err(LedgerRefusal::io(
        "open.resolve_path",
        format!(
            "too many symbolic link hops (> {MAX_SYMLINK_DEPTH}) resolving `{}`",
            db_path.display()
        ),
    ))
}

/// Shared overflow-safe wait deadline for a single `open` or `begin` call.
///
/// `until == None` represents an unbounded wait when `Instant::now().checked_add`
/// overflows (for example `Duration::MAX`).
#[derive(Clone, Copy)]
struct LockDeadline {
    until: Option<Instant>,
    configured: Duration,
}

impl LockDeadline {
    fn from_timeout(timeout: Duration) -> Self {
        Self {
            until: Instant::now().checked_add(timeout),
            configured: timeout,
        }
    }

    fn is_expired(self, now: Instant) -> bool {
        self.until.is_some_and(|end| now >= end)
    }

    fn next_sleep(self, now: Instant) -> Duration {
        const POLL: Duration = Duration::from_millis(5);
        self.until
            .map_or(POLL, |end| end.saturating_duration_since(now).min(POLL))
    }
}

fn acquire_writer_lock(
    lock_path: &Path,
    key: &Path,
    timeout: Duration,
    context: &str,
) -> Result<WriterLockGuard, LedgerRefusal> {
    acquire_writer_lock_until(lock_path, key, LockDeadline::from_timeout(timeout), context)
}

// The main database path has already been resolved. Files derived from
// that path must themselves be ordinary files, including when a new
// database is opened beside leftover sidecars.
fn regular_metadata(path: &Path) -> std::io::Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            format!("expected a regular file at `{}`", path.display()),
        ));
    }
    Ok(metadata)
}

fn open_writer_lock_file(path: &Path) -> std::io::Result<File> {
    // Atomic creation never follows a dangling lock symlink. On a concurrent
    // first open, both processes must lock the same existing regular file.
    match File::create_new(path) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            regular_metadata(path)?;
            FsOpenOptions::new().read(true).write(true).open(path)
        }
        other => other,
    }
}

fn acquire_writer_lock_until(
    lock_path: &Path,
    key: &Path,
    deadline: LockDeadline,
    context: &str,
) -> Result<WriterLockGuard, LedgerRefusal> {
    loop {
        let inserted = {
            let mut guard = active_writers()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.insert(key.to_path_buf())
        };

        if inserted {
            let file = match open_writer_lock_file(lock_path) {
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

        let now = Instant::now();
        if deadline.is_expired(now) {
            return Err(LedgerRefusal::busy(
                context,
                format!(
                    "single-writer lock on `{}` remained held past busy_timeout ({} ms)",
                    key.display(),
                    deadline.configured.as_millis()
                ),
                None,
            ));
        }
        thread::sleep(deadline.next_sleep(now));
    }
}

fn ext_table(table: TableId) -> ExtensionTable {
    match table {
        TableId::Meta => ExtensionTable::Requirements,
        TableId::Run | TableId::Execution | TableId::EnvelopeMeter => ExtensionTable::Scenarios,
        TableId::Episode | TableId::Cell => ExtensionTable::Constraints,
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
        LedgerError::Corrupt { detail, .. }
        | LedgerError::OpCorrupt { detail, .. }
        | LedgerError::TuneCorrupt { detail, .. }
        | LedgerError::InstanceIdentityCorrupt { detail } => {
            LedgerRefusal::integrity(context, detail, Some(upstream))
        }
        LedgerError::SchemaMismatch {
            claimed_version,
            violations,
        } => LedgerRefusal::integrity(
            context,
            format!(
                "schema v{claimed_version} mismatch ({} violation(s)): {}",
                violations.len(),
                violations.join("; ")
            ),
            Some(upstream),
        ),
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

pub(super) fn wal_checksum_step(data: &[u8], init: (u32, u32), big_endian: bool) -> (u32, u32) {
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
    committed_page1_user_version: Option<i64>,
    committed_page1_wal_format: Option<bool>,
    finding: Option<WalFinding>,
}

// The pager uses the same database header in the main file and in page 1
// of a committed WAL transaction. Validate both before trusting user_version.
fn parse_sqlite_page1_header(header: &[u8]) -> Result<(u32, i64, bool), String> {
    if header.len() < 100 || &header[0..16] != SQLITE_HEADER_MAGIC {
        return Err("failed SQLite magic header check".to_owned());
    }
    let raw_ps = u16::from_be_bytes([header[16], header[17]]);
    let page_size = if raw_ps == 1 {
        65536u32
    } else {
        u32::from(raw_ps)
    };
    if !is_valid_sqlite_page_size(page_size) {
        return Err(format!("declares invalid page size {page_size}"));
    }
    let user_version = i64::from(i32::from_be_bytes([
        header[60], header[61], header[62], header[63],
    ]));
    // Match the pager's journal_mode_from_database_header. A mixed
    // read/write pair is corruption, not a request to switch to WAL.
    let wal_format = match (header[18], header[19]) {
        (1, 1) => false,
        (2, 2) => true,
        (write, read) => {
            return Err(format!(
                "has incompatible format versions: write={write}, read={read}"
            ));
        }
    };
    Ok((page_size, user_version, wal_format))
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

fn inspect_wal_bytes(
    wal_bytes: &[u8],
    label: &str,
    database_page_size: Option<u32>,
) -> WalInspection {
    let mut out = WalInspection {
        frames_checked: 0,
        saw_commit_frame: false,
        uncommitted_after_commit: false,
        committed_page1_user_version: None,
        committed_page1_wal_format: None,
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
    let version = read_be_u32(&wal_bytes[4..8]);
    if version != WAL_FORMAT_VERSION {
        out.finding = Some(WalFinding {
            fatal_on_open: true,
            detail: format!("{label}: unsupported WAL format version {version}"),
        });
        return out;
    }
    let page_size_u32 = read_be_u32(&wal_bytes[8..12]);
    if !is_valid_sqlite_page_size(page_size_u32) {
        out.finding = Some(WalFinding {
            fatal_on_open: true,
            detail: format!("{label}: invalid WAL page size {page_size_u32}"),
        });
        return out;
    }
    // The engine refuses to attach this WAL to a pager with a different
    // page size. Never use such a WAL as evidence of an initialized ledger.
    if let Some(expected) = database_page_size
        && expected != page_size_u32
    {
        out.finding = Some(WalFinding {
            fatal_on_open: true,
            detail: format!(
                "{label}: WAL page size {page_size_u32} differs from database page size {expected}"
            ),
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
    let mut pending_page1 = None;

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
        if page_no == 1 {
            // Only the last image of page 1 in a committed transaction is
            // visible. Ignore superseded frames and an uncommitted tail.
            pending_page1 = Some((frame_index, &frame[WAL_FRAME_HEADER_SIZE..]));
        }
        if db_size_after_commit > 0 {
            out.saw_commit_frame = true;
            out.uncommitted_after_commit = false;
            if let Some((index, page)) = pending_page1.take() {
                let problem = match parse_sqlite_page1_header(page) {
                    Ok((size, uv, wf)) if size == page_size_u32 => {
                        out.committed_page1_user_version = Some(uv);
                        out.committed_page1_wal_format = Some(wf);
                        None
                    }
                    Ok((size, _, _)) => Some(format!(
                        "declares page size {size} but the WAL uses {page_size_u32}"
                    )),
                    Err(detail) => Some(detail),
                };
                if let Some(detail) = problem {
                    out.finding = Some(WalFinding {
                        fatal_on_open: true,
                        detail: format!("{label}: committed WAL frame {index} (page 1) {detail}"),
                    });
                    break;
                }
            }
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

enum MainHeaderState {
    Missing,
    Empty,
    Partial {
        len: usize,
    },
    Invalid {
        detail: String,
    },
    Valid {
        page_size: u32,
        user_version: i64,
        wal_format: bool,
    },
}

impl MainHeaderState {
    fn page_size(&self) -> Option<u32> {
        match self {
            Self::Valid { page_size, .. } => Some(*page_size),
            _ => None,
        }
    }
}

fn inspect_sqlite_main_header(db_path: &Path) -> Result<MainHeaderState, LedgerRefusal> {
    let file = match regular_metadata(db_path).and_then(|_| File::open(db_path)) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(MainHeaderState::Missing),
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
        return Ok(MainHeaderState::Empty);
    }
    if bytes.len() < 100 {
        return Ok(MainHeaderState::Partial { len: bytes.len() });
    }
    Ok(match parse_sqlite_page1_header(&bytes) {
        Ok((page_size, user_version, wal_format)) => MainHeaderState::Valid {
            page_size,
            user_version,
            wal_format,
        },
        Err(detail) => MainHeaderState::Invalid {
            detail: format!("database file `{}` {detail}", db_path.display()),
        },
    })
}

fn validate_sqlite_main_header(db_path: &Path) -> Result<Option<u32>, LedgerRefusal> {
    let main = inspect_sqlite_main_header(db_path)?;
    match main {
        MainHeaderState::Missing | MainHeaderState::Empty | MainHeaderState::Valid { .. } => {
            Ok(main.page_size())
        }
        MainHeaderState::Partial { len } => Err(LedgerRefusal::integrity(
            "sqlite.header",
            format!(
                "database file `{}` is truncated ({len} bytes < 100-byte SQLite header)",
                db_path.display()
            ),
            None,
        )),
        MainHeaderState::Invalid { detail } => {
            Err(LedgerRefusal::integrity("sqlite.header", detail, None))
        }
    }
}

struct PreOpenInspection {
    main: MainHeaderState,
    report: RecoveryReport,
    wal_findings: Vec<WalFinding>,
    incomplete_engine_wal: bool,
    committed_wal_page1_user_version: Option<i64>,
    committed_wal_page1_wal_format: Option<bool>,
}

impl PreOpenInspection {
    fn effective_schema_state(&self) -> Option<(i64, bool)> {
        match self.main {
            MainHeaderState::Valid {
                user_version,
                wal_format: false,
                ..
            } => {
                // The pager reads user_version from the main file in Delete
                // mode. Even a current or newer page 1 in a leftover WAL
                // cannot authorize a migration or bypass the writer lock.
                Some((user_version, false))
            }
            MainHeaderState::Valid {
                user_version,
                wal_format: true,
                ..
            } => {
                let effective_uv = self
                    .committed_wal_page1_user_version
                    .unwrap_or(user_version);
                let effective_wal = self.committed_wal_page1_wal_format.unwrap_or(true);
                Some((effective_uv, effective_wal))
            }
            MainHeaderState::Missing
            | MainHeaderState::Empty
            | MainHeaderState::Partial { .. }
            | MainHeaderState::Invalid { .. } => None,
        }
    }

    /// True iff on-disk headers prove the database already carries the current
    /// WAL-mode `fs-ledger` schema with clean WAL metadata, so `FsLedger::open`
    /// can run read-only without blocking on a live writer.
    ///
    /// A committed WAL frame alone is NOT sufficient: `effective_user_version`
    /// must actually be stamped (`== ENGINE_SCHEMA_VERSION`) in the main header
    /// or a committed WAL page-1 frame. Negative and newer versions serialize
    /// under the writer lock so torn headers are confirmed before refusing
    /// without opening the engine.
    fn is_ready_for_lock_free_open(&self) -> bool {
        self.wal_findings.is_empty()
            && self
                .effective_schema_state()
                .is_some_and(|(uv, wal)| uv == ENGINE_SCHEMA_VERSION && wal)
    }

    /// True iff no `fs-ledger` schema version has been stamped on disk yet.
    fn is_uninitialized(&self) -> bool {
        match self.main {
            MainHeaderState::Missing | MainHeaderState::Empty => true,
            MainHeaderState::Valid { .. } => {
                self.effective_schema_state().is_some_and(|(uv, _)| uv == 0)
            }
            MainHeaderState::Partial { .. } | MainHeaderState::Invalid { .. } => false,
        }
    }
}

fn confirm_no_pre_open_corruption(
    inspection: &PreOpenInspection,
    db_path: &Path,
) -> Result<(), LedgerRefusal> {
    match &inspection.main {
        MainHeaderState::Partial { len } => {
            return Err(LedgerRefusal::integrity(
                "sqlite.header",
                format!(
                    "database file `{}` is truncated ({len} bytes < 100-byte SQLite header)",
                    db_path.display()
                ),
                None,
            ));
        }
        MainHeaderState::Invalid { detail } => {
            return Err(LedgerRefusal::integrity(
                "sqlite.header",
                detail.clone(),
                None,
            ));
        }
        MainHeaderState::Missing | MainHeaderState::Empty | MainHeaderState::Valid { .. } => {}
    }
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
    Ok(())
}

/// Refuse an engine `user_version` this build cannot read before opening a
/// FrankenSQLite connection (which would otherwise mint namespace and
/// migration sidecars before `FsLedger::open` reads `PRAGMA user_version`).
fn refuse_unreadable_engine_version(
    inspection: &PreOpenInspection,
    db_path: &Path,
) -> Result<(), LedgerRefusal> {
    match inspection.effective_schema_state() {
        Some((version, _)) if version < 0 => Err(LedgerRefusal::integrity(
            "open",
            format!(
                "ledger `{}` claims negative engine schema version {version}",
                db_path.display()
            ),
            None,
        )),
        Some((version, _)) if version > ENGINE_SCHEMA_VERSION => Err(LedgerRefusal::newer_schema(
            u32::try_from(version).unwrap_or(u32::MAX),
            u32::try_from(ENGINE_SCHEMA_VERSION).unwrap_or(u32::MAX),
            None,
        )),
        _ => Ok(()),
    }
}

fn validate_pre_open_under_lock(
    inspection: &PreOpenInspection,
    db_path: &Path,
    create_if_missing: bool,
) -> Result<(), LedgerRefusal> {
    confirm_no_pre_open_corruption(inspection, db_path)?;
    refuse_unreadable_engine_version(inspection, db_path)?;
    if !create_if_missing && inspection.is_uninitialized() {
        return Err(LedgerRefusal::open_failed(
            "open",
            format!(
                "ledger `{}` is not initialized and create_if_missing is false",
                db_path.display()
            ),
            None,
        ));
    }
    // A zero-length WAL can be attached in place. The pinned engine
    // replaces a short, nonempty header during recovery, even before it
    // can tell us whether the database belongs to this application.
    if !create_if_missing && inspection.incomplete_engine_wal {
        return Err(LedgerRefusal::open_failed(
            "open",
            format!(
                "ledger `{}` needs a writable open to recover its truncated WAL header",
                db_path.display()
            ),
            None,
        ));
    }
    // An export cannot establish M0 ownership until it reads the control
    // header. FsLedger::open would switch journal mode or migrate first.
    // Leave those operations to a writable open.
    if !create_if_missing
        && let Some((version, wal)) = inspection.effective_schema_state()
        && (1..=ENGINE_SCHEMA_VERSION).contains(&version)
        && (!wal || version < ENGINE_SCHEMA_VERSION)
    {
        return Err(LedgerRefusal::open_failed(
            "open",
            format!(
                "ledger `{}` needs a writable open before export (engine version {version}, WAL {wal})",
                db_path.display()
            ),
            None,
        ));
    }
    Ok(())
}

fn inspect_on_disk_before_open(
    raw_path: &Path,
    target_path: &Path,
) -> Result<PreOpenInspection, LedgerRefusal> {
    let main = inspect_sqlite_main_header(target_path)?;
    // A missing main database does not imply absent sidecars. Recheck any
    // suspect WAL with the creation lock held before touching the target.
    let (primary_base, alias_base) = sidecar_bases(raw_path, target_path);

    // Record rollback-journal recovery state, but never skip WAL inspection:
    // a rollback journal must not hide committed WAL corruption.
    let mut report = RecoveryReport::Clean;
    for suffix in ["-journal", "-shm"] {
        for_each_sidecar(primary_base, alias_base, suffix, |file| {
            match regular_metadata(file) {
                Ok(meta) if suffix == "-journal" && meta.len() > 0 => {
                    report = RecoveryReport::RolledBackIncompleteTxn;
                }
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => {
                    return Err(LedgerRefusal::io(
                        "open.sidecar",
                        format!("inspect `{}`: {e}", file.display()),
                    ));
                }
            }
            Ok(())
        })?;
    }

    let mut wal_findings = Vec::new();
    let mut incomplete_engine_wal = false;
    let mut committed_wal_page1_user_version = None;
    let mut committed_wal_page1_wal_format = None;
    let engine_wal = sidecar_path(primary_base, "-wal");
    for suffix in ["-wal", ".fsqlite-wal"] {
        for_each_sidecar(primary_base, alias_base, suffix, |wal| {
            let bytes = match regular_metadata(wal).and_then(|_| fs::read(wal)) {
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
                if wal == engine_wal.as_path() && bytes.len() < WAL_HEADER_SIZE {
                    incomplete_engine_wal = true;
                }
                let insp = inspect_wal_bytes(&bytes, suffix, main.page_size());
                if let Some(finding) = insp.finding {
                    wal_findings.push(finding);
                }
                // Only `<target>-wal` is opened by FrankenSQLite
                // (`fsqlite-core/src/connection.rs::wal_path_for_db_path`);
                // never trust page-1 schema metadata from `.fsqlite-wal` or an
                // alias-named sidecar for lock-free / initialized decisions.
                if wal == engine_wal.as_path() && insp.committed_page1_user_version.is_some() {
                    committed_wal_page1_user_version = insp.committed_page1_user_version;
                    committed_wal_page1_wal_format = insp.committed_page1_wal_format;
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
        main,
        report,
        wal_findings,
        incomplete_engine_wal,
        committed_wal_page1_user_version,
        committed_wal_page1_wal_format,
    })
}

fn validate_existing_header(
    inner: &FsLedger,
    raw_header: &str,
    schema: SchemaVersion,
) -> Result<u64, LedgerRefusal> {
    let (stored_schema, _receipt) = parse_header_doc(raw_header)?;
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
        Some(raw_seq) => parse_commit_seq_doc(&raw_seq),
        None => Ok(0),
    }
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
        Self::open_impl(
            path,
            schema,
            opts,
            None::<fn(RecoveryReport) -> std::io::Result<()>>,
        )
    }

    pub(super) fn open_with_recovery_checkpoint(
        path: &Path,
        schema: SchemaVersion,
        opts: OpenOptions,
        checkpoint: impl FnOnce(RecoveryReport) -> std::io::Result<()>,
    ) -> Result<Self, LedgerRefusal> {
        Self::open_impl(path, schema, opts, Some(checkpoint))
    }

    fn open_impl(
        path: &Path,
        schema: SchemaVersion,
        opts: OpenOptions,
        checkpoint: Option<impl FnOnce(RecoveryReport) -> std::io::Result<()>>,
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

        let deadline = LockDeadline::from_timeout(opts.busy_timeout);

        // Fast path: one `fs::canonicalize` resolves every existing DB (and live
        // symlink, preserving OS case) without redundant `metadata`/`parent`
        // lookups. Only on ENOENT do we create missing parents (if permitted)
        // and resolve trailing dangling symlinks.
        let lock_key = match fs::canonicalize(path) {
            Ok(canonical) => canonical,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                if !opts.create_if_missing {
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
                    fs::create_dir_all(parent).map_err(|e| {
                        LedgerRefusal::io(
                            "open",
                            format!("create parent directory `{}`: {e}", parent.display()),
                        )
                    })?;
                }
                resolve_canonical_target(path)?
            }
            Err(e) => {
                return Err(LedgerRefusal::io(
                    "open",
                    format!("inspect ledger path `{}`: {e}", path.display()),
                ));
            }
        };
        let target_path_str = lock_key.to_str().ok_or_else(|| {
            LedgerRefusal::invalid_input("open", "resolved ledger path must be valid UTF-8")
        })?;
        let lock_path = writer_lock_path(&lock_key);

        // 1. Inspect existing on-disk header & WAL before opening (zero writes).
        //    An already-initialized WAL database at the current `fs-ledger`
        //    schema with clean WAL opens lock-free so readers never block
        //    behind a live writer. Any missing, empty, partially written, v0,
        //    older, negative, newer, non-WAL, or WAL-suspect state serializes
        //    under the single-writer lock first so concurrent cold openers
        //    never race inside `FsLedger::open` or misclassify in-flight
        //    creation bytes as corruption, while confirmed corruption or
        //    unreadable schema versions are refused before opening can write
        //    durable data or engine sidecars.
        let mut inspection = inspect_on_disk_before_open(path, &lock_key)?;
        let mut needs_cold_lock = !inspection.is_ready_for_lock_free_open();
        if needs_cold_lock {
            let lock_context = if !inspection.wal_findings.is_empty() {
                "open.wal_verify"
            } else {
                "open.init"
            };
            let verify_guard =
                acquire_writer_lock_until(&lock_path, &lock_key, deadline, lock_context)?;
            inspection = inspect_on_disk_before_open(path, &lock_key)?;
            validate_pre_open_under_lock(&inspection, path, opts.create_if_missing)?;
            needs_cold_lock = !inspection.is_ready_for_lock_free_open();
            // Always release the writer lock before invoking the recovery
            // checkpoint callback (`recover-kill` pauses indefinitely there).
            drop(verify_guard);
        }

        let mut recovered = inspection.report;
        let mut pre_open_wal_findings: Vec<String> = inspection
            .wal_findings
            .into_iter()
            .map(|f| f.detail)
            .collect();
        let mut post_lock_context = "open.init";
        if let Some(checkpoint) = checkpoint {
            checkpoint(recovered)
                .map_err(|e| LedgerRefusal::io("open.recovery_checkpoint", e.to_string()))?;

            // Re-check lock-free opens after an actual recovery checkpoint in
            // case a concurrent header or WAL mutation invalidated readiness
            // while the callback paused. Ordinary `FsqliteLedger::open` passes
            // `None` so healthy readers never pay a second full WAL scan.
            if !needs_cold_lock {
                let refreshed = inspect_on_disk_before_open(path, &lock_key)?;
                if refreshed.is_ready_for_lock_free_open() {
                    recovered = refreshed.report;
                } else {
                    if !refreshed.wal_findings.is_empty() {
                        post_lock_context = "open.wal_verify";
                    }
                    needs_cold_lock = true;
                }
            }
        }

        // Re-acquire the single-writer lock when this open still needs to
        // create, migrate, or validate a mutated header/WAL, holding it across
        // both `FsLedger::open` and M0 header publication.
        let mut init_guard = if needs_cold_lock {
            let guard =
                acquire_writer_lock_until(&lock_path, &lock_key, deadline, post_lock_context)?;
            let refreshed = inspect_on_disk_before_open(path, &lock_key)?;
            validate_pre_open_under_lock(&refreshed, path, opts.create_if_missing)?;
            let ready = refreshed.is_ready_for_lock_free_open();
            recovered = refreshed.report;
            pre_open_wal_findings = refreshed
                .wal_findings
                .into_iter()
                .map(|f| f.detail)
                .collect();
            if ready {
                // Another initializer completed while `checkpoint` ran.
                drop(guard);
                None
            } else {
                Some(guard)
            }
        } else {
            None
        };

        // 2. Open underlying FrankenSQLite-backed ledger (refuses newer engine
        //    `PRAGMA user_version` BEFORE applying pragmas or migrating).
        let inner = FsLedger::open(target_path_str).map_err(|e| map_fs_ledger_err("open", e))?;

        // 3. Read our M0 header READ-ONLY before writing anything.
        //    If the file holds a newer SchemaVersion, refuse immediately with
        //    zero writes to durable state.
        let existing_header = inner
            .get_extension(ExtensionTable::Requirements, CONTROL_HEADER_KEY)
            .map_err(|e| map_fs_ledger_err("open.read_header", e))?;

        let cached_commit_seq = if let Some(raw_header) = existing_header {
            validate_existing_header(&inner, &raw_header, schema)?
        } else {
            // Brand-new ledger initialization (or completing M0 header after a
            // peer finished engine schema init): hold the single-writer lock
            // while stamping M0 header and commit_seq = 0 atomically. Reuse
            // `init_guard` when already held from cold open to avoid
            // self-deadlock.
            let acquired_here = init_guard.is_none();
            if acquired_here {
                init_guard = Some(acquire_writer_lock_until(
                    &lock_path,
                    &lock_key,
                    deadline,
                    "open.init",
                )?);
            }
            // Re-check after acquiring lock in case a concurrent initializer raced.
            let rechecked_header = if acquired_here {
                inner
                    .get_extension(ExtensionTable::Requirements, CONTROL_HEADER_KEY)
                    .map_err(|e| map_fs_ledger_err("open.recheck_header", e))?
            } else {
                None
            };
            if let Some(raw_header) = rechecked_header {
                validate_existing_header(&inner, &raw_header, schema)?
            } else if !opts.create_if_missing {
                return Err(LedgerRefusal::open_failed(
                    "open.init",
                    format!(
                        "ledger `{}` is missing its M0 header and create_if_missing is false",
                        path.display()
                    ),
                    None,
                ));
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
        drop(init_guard);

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

        // 1. Inspect the target we opened even if the caller's symlink moved.
        let page_size = match validate_sqlite_main_header(&self.lock_key) {
            Ok(size) => size,
            Err(err) => {
                findings.push(err.to_string());
                None
            }
        };

        // 2. Audit any active WAL sidecar's header + frame cumulative checksums
        //    so a flipped byte in a committed WAL frame is reported rather than
        //    silently truncated by SQLite recovery.
        let (primary_base, alias_base) = sidecar_bases(&self.path, &self.lock_key);
        for suffix in ["-wal", ".fsqlite-wal"] {
            let _ = for_each_sidecar(primary_base, alias_base, suffix, |wal| {
                match regular_metadata(wal).and_then(|_| fs::read(wal)) {
                    Ok(bytes) => {
                        let insp = inspect_wal_bytes(&bytes, suffix, page_size);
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

    #[cfg(test)]
    pub(super) fn read_control_header(&self) -> Result<(u32, String), LedgerRefusal> {
        let raw = self
            .inner
            .get_extension(ExtensionTable::Requirements, CONTROL_HEADER_KEY)
            .map_err(|e| map_fs_ledger_err("test.read_header", e))?
            .ok_or_else(|| {
                LedgerRefusal::integrity("test.read_header", "missing M0 control header", None)
            })?;
        parse_header_doc(&raw)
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
        if matches!(table, TableId::EnvelopeMeter | TableId::Cell)
            && self.get(table, key)?.is_some()
        {
            return Err(LedgerRefusal::invalid_input(
                table.as_str(),
                "a row of this table is written once",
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
pub(super) const TEST_ENGINE_SCHEMA_VERSION: i64 = ENGINE_SCHEMA_VERSION;

#[cfg(test)]
pub(super) fn test_sqlite_header_page(
    page_size: usize,
    user_version: i32,
    wal_format: bool,
) -> Vec<u8> {
    let mut page = vec![0u8; page_size];
    page[0..16].copy_from_slice(SQLITE_HEADER_MAGIC);
    let raw_ps = if page_size == 65536 {
        1u16
    } else {
        u16::try_from(page_size).expect("valid SQLite page size fits u16")
    };
    page[16..18].copy_from_slice(&raw_ps.to_be_bytes());
    let mode_byte = if wal_format { 2u8 } else { 1u8 };
    page[18] = mode_byte;
    page[19] = mode_byte;
    page[21..24].copy_from_slice(&[64, 32, 32]);
    page[24..28].copy_from_slice(&1u32.to_be_bytes());
    page[28..32].copy_from_slice(&1u32.to_be_bytes());
    page[44..48].copy_from_slice(&4u32.to_be_bytes());
    page[56..60].copy_from_slice(&1u32.to_be_bytes());
    page[60..64].copy_from_slice(&user_version.to_be_bytes());
    page[92..96].copy_from_slice(&1u32.to_be_bytes());
    page[96..100].copy_from_slice(&3_052_000u32.to_be_bytes());
    page[100] = 0x0D;
    let cell_off = if page_size >= 65536 {
        0u16
    } else {
        u16::try_from(page_size).expect("valid SQLite page size fits u16")
    };
    page[105..107].copy_from_slice(&cell_off.to_be_bytes());
    page
}

#[cfg(test)]
pub(super) fn test_wal_with_pages(
    page_size: usize,
    salt1: u32,
    salt2: u32,
    frames: &[(u32, u32, &[u8])],
) -> Vec<u8> {
    let page_size_u32 = u32::try_from(page_size).expect("valid SQLite page size fits u32");
    let mut hdr = [0u8; WAL_HEADER_SIZE];
    hdr[0..4].copy_from_slice(&WAL_MAGIC_LE.to_be_bytes());
    hdr[4..8].copy_from_slice(&WAL_FORMAT_VERSION.to_be_bytes());
    hdr[8..12].copy_from_slice(&page_size_u32.to_be_bytes());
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
    for &(page_no, db_size_after_commit, page_bytes) in frames {
        assert_eq!(page_bytes.len(), page_size);
        let mut frame = vec![0u8; frame_size];
        frame[0..4].copy_from_slice(&page_no.to_be_bytes());
        frame[4..8].copy_from_slice(&db_size_after_commit.to_be_bytes());
        frame[8..12].copy_from_slice(&salt1.to_be_bytes());
        frame[12..16].copy_from_slice(&salt2.to_be_bytes());
        frame[WAL_FRAME_HEADER_SIZE..].copy_from_slice(page_bytes);
        let step1 = wal_checksum_step(&frame[0..8], running, false);
        let computed = wal_checksum_step(&frame[WAL_FRAME_HEADER_SIZE..], step1, false);
        frame[16..20].copy_from_slice(&computed.0.to_be_bytes());
        frame[20..24].copy_from_slice(&computed.1.to_be_bytes());
        running = computed;
        wal.extend_from_slice(&frame);
    }
    wal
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
        header[18..20].copy_from_slice(&[1, 1]);
        let mut f = File::create(&large).expect("create large sparse");
        f.write_all(&header).expect("write header");
        f.set_len(128 * 1024 * 1024).expect("set sparse len");
        validate_sqlite_main_header(&large).expect("valid header passes without full-file read");

        let mixed = scratch_file("mixed_journal_mode");
        for pair in [[1, 2], [2, 1], [0, 0]] {
            header[18..20].copy_from_slice(&pair);
            fs::write(&mixed, header).expect("write invalid journal versions");
            assert!(validate_sqlite_main_header(&mixed).is_err());
        }
        header[18..20].copy_from_slice(&[2, 2]);
        fs::write(&mixed, header).expect("write valid WAL version");
        validate_sqlite_main_header(&mixed).expect("valid WAL version passes");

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
        let first = test_sqlite_header_page(page_size, 1, true);
        let base = test_wal_with_pages(
            page_size,
            salt1,
            salt2,
            &[(1, 2, &first), (2, 0, &[0x22; 512]), (3, 3, &[0x33; 512])],
        );

        let is_fatal =
            |insp: &WalInspection| insp.finding.as_ref().is_some_and(|f| f.fatal_on_open);
        let inspect = |bytes: &[u8]| inspect_wal_bytes(bytes, "-wal", Some(512));

        // 1. Clean 2-transaction WAL.
        let clean = inspect(&base);
        assert!(clean.finding.is_none());
        assert!(clean.saw_commit_frame);
        assert!(!clean.uncommitted_after_commit);
        assert_eq!(clean.frames_checked, 3);

        // 2. Valid committed prefix + corrupted non-commit frame inside committed txn 2.
        let mut bad_mid = base.clone();
        bad_mid[WAL_HEADER_SIZE + frame_size + WAL_FRAME_HEADER_SIZE + 7] ^= 0x01;
        assert!(is_fatal(&inspect(&bad_mid)));

        // 3. Valid committed prefix + corrupted commit frame of txn 2.
        let mut bad_commit = base.clone();
        bad_commit[WAL_HEADER_SIZE + 2 * frame_size + WAL_FRAME_HEADER_SIZE + 13] ^= 0x01;
        assert!(is_fatal(&inspect(&bad_commit)));

        // 4. Valid committed prefix + corrupted salt1 on frame 1 before committed frame 2.
        let mut bad_salt = base.clone();
        bad_salt[WAL_HEADER_SIZE + frame_size + 8] ^= 0x01;
        assert!(is_fatal(&inspect(&bad_salt)));

        // 5. Zeroed page_no on final current-salt commit frame.
        let mut zero_commit_page = base.clone();
        zero_commit_page[WAL_HEADER_SIZE + 2 * frame_size..WAL_HEADER_SIZE + 2 * frame_size + 4]
            .copy_from_slice(&0u32.to_be_bytes());
        assert!(is_fatal(&inspect(&zero_commit_page)));

        // 6. Invalid full WAL header (magic, page size, header checksum).
        let mut bad_magic = base.clone();
        bad_magic[0] ^= 0x01;
        assert!(is_fatal(&inspect(&bad_magic)));

        let mut bad_ps = base.clone();
        bad_ps[8..12].copy_from_slice(&500u32.to_be_bytes());
        assert!(is_fatal(&inspect(&bad_ps)));

        let mut bad_hdr_cksum = base.clone();
        bad_hdr_cksum[31] ^= 0x01;
        assert!(is_fatal(&inspect(&bad_hdr_cksum)));

        // 7. Truncated < 32-byte WAL header is not a full header: non-fatal on open,
        //    still recorded as uncommitted and noted for integrity_check.
        let short_hdr = inspect(&base[..16]);
        assert!(!is_fatal(&short_hdr));
        assert!(short_hdr.finding.is_some());
        assert!(short_hdr.uncommitted_after_commit);

        // 8. Valid committed prefix + partial trailing frame (< frame_size).
        let mut partial_tail = base.clone();
        partial_tail.extend_from_slice(&[0x5Au8; 137]);
        let insp_partial = inspect(&partial_tail);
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
        let insp_torn = inspect(&torn_uncommitted);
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
        let insp_stale = inspect(&recycled_tail);
        assert!(insp_stale.finding.is_none());
        assert!(insp_stale.saw_commit_frame);
        assert!(!insp_stale.uncommitted_after_commit);
    }

    #[test]
    fn wal_header_must_match_the_pager_before_accepting_any_frame() {
        let first = test_sqlite_header_page(512, 5, true);
        let mut wal = test_wal_with_pages(512, 23, 47, &[(1, 1, &first)]);
        let mismatch = inspect_wal_bytes(&wal, "-wal", Some(4096));
        let finding = mismatch.finding.expect("incompatible WAL");
        assert!(finding.fatal_on_open && finding.detail.contains("database page size 4096"));
        assert_eq!(mismatch.committed_page1_user_version, None);

        // Keep a complete checksummed header that cannot be mistaken for a
        // torn frame. Even with no frames, a new format is not this engine's WAL.
        let header = &mut wal[..WAL_HEADER_SIZE];
        header[4..8].copy_from_slice(&3_007_001u32.to_be_bytes());
        let sum = wal_checksum_step(&header[..24], (0, 0), false);
        header[24..28].copy_from_slice(&sum.0.to_be_bytes());
        header[28..32].copy_from_slice(&sum.1.to_be_bytes());
        let unknown = inspect_wal_bytes(header, "-wal", Some(512));
        let finding = unknown.finding.expect("unsupported WAL format");
        assert!(finding.fatal_on_open && finding.detail.contains("format version 3007001"));
    }

    #[test]
    fn wal_page_one_must_be_valid_only_when_visible_at_commit() {
        const SIZE: usize = 512;
        let good = test_sqlite_header_page(SIZE, 5, true);
        let inspect = |frames: &[(u32, u32, &[u8])]| {
            let wal = test_wal_with_pages(SIZE, 23, 47, frames);
            inspect_wal_bytes(&wal, "-wal", Some(512))
        };
        for (offset, value) in [(0, 0), (16, 4), (18, 1), (19, 1)] {
            let mut bad = good.clone();
            bad[offset] = value;
            // The WAL checksum is correct. It is the database header (magic,
            // declared page size or journal format) that is inconsistent.
            let committed = inspect(&[(1, 0, &bad), (2, 2, &[0; SIZE])]);
            let finding = committed.finding.expect("corrupt committed page 1");
            assert!(finding.fatal_on_open);
            assert!(finding.detail.contains("frame 0 (page 1)"));
            assert_eq!(committed.committed_page1_user_version, None);

            let replaced = inspect(&[(1, 0, &bad), (1, 1, &good)]);
            assert!(replaced.finding.is_none());
            assert_eq!(replaced.committed_page1_user_version, Some(5));
            assert_eq!(replaced.committed_page1_wal_format, Some(true));

            let interrupted = inspect(&[(1, 1, &good), (1, 0, &bad)]);
            assert!(interrupted.finding.is_none());
            assert!(interrupted.uncommitted_after_commit);
            assert_eq!(interrupted.committed_page1_user_version, Some(5));
        }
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

    #[cfg(unix)]
    #[test]
    fn resolve_canonical_target_handles_dangling_symlinks_chains_and_loops() {
        use std::os::unix::fs::symlink;

        let db = scratch_file("resolve-target");
        let dir = db.parent().expect("scratch dir");
        let direct = dir.join("ledger.db");
        let alias = dir.join("alias.db");
        let alias_chain = dir.join("alias2.db");
        let sub = dir.join("sub");
        fs::create_dir_all(&sub).expect("create sub");
        let link_dir = dir.join("link_sub");
        let sub_up_alias = sub.join("up_alias.db");

        symlink("ledger.db", &alias).expect("dangling relative symlink");
        symlink("alias.db", &alias_chain).expect("chained dangling symlink");
        symlink("sub", &link_dir).expect("parent dir symlink");
        symlink("../ledger.db", &sub_up_alias).expect("parent-traversal dangling symlink");

        let expected = resolve_canonical_target(&direct).expect("resolve direct");
        assert_eq!(
            resolve_canonical_target(&alias).expect("resolve dangling alias"),
            expected
        );
        assert_eq!(
            resolve_canonical_target(&alias_chain).expect("resolve chained dangling alias"),
            expected
        );
        assert_eq!(
            resolve_canonical_target(&sub_up_alias).expect("resolve up-alias"),
            expected
        );
        assert_eq!(
            resolve_canonical_target(&link_dir.join("up_alias.db"))
                .expect("resolve through symlinked parent dir"),
            expected
        );

        // Existing target takes the direct fs::canonicalize fast path and matches.
        fs::write(&direct, []).expect("create direct file");
        assert_eq!(
            resolve_canonical_target(&alias).expect("resolve live alias"),
            expected
        );

        let loop_a = dir.join("loop_a.db");
        let loop_b = dir.join("loop_b.db");
        symlink("loop_b.db", &loop_a).expect("loop a");
        symlink("loop_a.db", &loop_b).expect("loop b");
        let loop_err = resolve_canonical_target(&loop_a).expect_err("symlink loop must fail");
        assert_eq!(loop_err.context, "open.resolve_path");
        assert!(!loop_err.is_retryable());

        let missing_parent_up = dir.join("no_such_dir").join("..").join("ledger.db");
        let up_err = resolve_canonical_target(&missing_parent_up)
            .expect_err("traversing parent of missing component must fail");
        assert_eq!(up_err.context, "open.resolve_path");
        assert!(!up_err.is_retryable());
    }

    #[test]
    fn wal_commit_alone_does_not_prove_initialized_user_schema() {
        use crate::ledger::LedgerRefusalKind;

        const PAGE_SIZE: usize = 512;
        let salt1 = 0x1020_3040u32;
        let salt2 = 0x5060_7080u32;
        let cur_uv = i32::try_from(ENGINE_SCHEMA_VERSION).expect("schema version fits i32");
        let page1_v0 = test_sqlite_header_page(PAGE_SIZE, 0, true);
        let page1_cur = test_sqlite_header_page(PAGE_SIZE, cur_uv, true);
        let page2_data = [0x42u8; PAGE_SIZE];

        let inspect_with_wal = |main: MainHeaderState, wal_bytes: &[u8]| {
            let insp = inspect_wal_bytes(wal_bytes, "-wal", main.page_size());
            PreOpenInspection {
                main,
                incomplete_engine_wal: false,
                report: if insp.uncommitted_after_commit {
                    RecoveryReport::RolledBackIncompleteTxn
                } else if insp.saw_commit_frame {
                    RecoveryReport::ReplayedLog
                } else {
                    RecoveryReport::Clean
                },
                wal_findings: insp.finding.into_iter().collect(),
                committed_wal_page1_user_version: insp.committed_page1_user_version,
                committed_wal_page1_wal_format: insp.committed_page1_wal_format,
            }
        };

        // 1. Committed WAL frame touching only page 2 leaves user_version == 0.
        let wal_page2_only = test_wal_with_pages(PAGE_SIZE, salt1, salt2, &[(2, 2, &page2_data)]);
        let state_p2 = inspect_with_wal(
            MainHeaderState::Valid {
                page_size: 512,
                user_version: 0,
                wal_format: true,
            },
            &wal_page2_only,
        );
        assert_eq!(state_p2.report, RecoveryReport::ReplayedLog);
        assert_eq!(state_p2.committed_wal_page1_user_version, None);
        assert!(!state_p2.is_ready_for_lock_free_open());
        assert!(state_p2.is_uninitialized());

        // 2. Committed WAL frame on page 1 still stamped user_version == 0.
        let wal_p1_v0 = test_wal_with_pages(PAGE_SIZE, salt1, salt2, &[(1, 1, &page1_v0)]);
        let state_p1_v0 = inspect_with_wal(
            MainHeaderState::Valid {
                page_size: 512,
                user_version: 0,
                wal_format: true,
            },
            &wal_p1_v0,
        );
        assert_eq!(state_p1_v0.committed_wal_page1_user_version, Some(0));
        assert!(!state_p1_v0.is_ready_for_lock_free_open());
        assert!(state_p1_v0.is_uninitialized());

        // 3. Uncommitted WAL frame (db_size == 0) stamping ENGINE_SCHEMA_VERSION must NOT count.
        let wal_uncommitted = test_wal_with_pages(PAGE_SIZE, salt1, salt2, &[(1, 0, &page1_cur)]);
        let state_uncommitted = inspect_with_wal(
            MainHeaderState::Valid {
                page_size: 512,
                user_version: 0,
                wal_format: true,
            },
            &wal_uncommitted,
        );
        assert_eq!(state_uncommitted.committed_wal_page1_user_version, None);
        assert!(!state_uncommitted.is_ready_for_lock_free_open());

        // 4. Committed WAL frame stamping ENGINE_SCHEMA_VERSION + WAL format proves initialized,
        //    even if followed by an uncommitted v0 page-1 frame.
        let wal_committed_then_uncommitted = test_wal_with_pages(
            PAGE_SIZE,
            salt1,
            salt2,
            &[(1, 1, &page1_cur), (1, 0, &page1_v0)],
        );
        let state_ready = inspect_with_wal(
            MainHeaderState::Valid {
                page_size: 512,
                user_version: 0,
                wal_format: true,
            },
            &wal_committed_then_uncommitted,
        );
        assert_eq!(
            state_ready.committed_wal_page1_user_version,
            Some(ENGINE_SCHEMA_VERSION)
        );
        assert!(state_ready.is_ready_for_lock_free_open());
        assert!(!state_ready.is_uninitialized());

        let needs_mode_change = inspect_with_wal(
            MainHeaderState::Valid {
                page_size: 512,
                user_version: 0,
                wal_format: false,
            },
            &wal_committed_then_uncommitted,
        );
        assert_eq!(needs_mode_change.effective_schema_state(), Some((0, false)));
        assert!(!needs_mode_change.is_ready_for_lock_free_open());
        assert!(needs_mode_change.is_uninitialized());

        // 5. Rollback-journal format at current version still serializes WAL upgrade;
        //    negative user_version is never treated as initialized.
        let non_wal = PreOpenInspection {
            incomplete_engine_wal: false,
            main: MainHeaderState::Valid {
                page_size: 512,
                user_version: ENGINE_SCHEMA_VERSION,
                wal_format: false,
            },
            report: RecoveryReport::Clean,
            wal_findings: Vec::new(),
            committed_wal_page1_user_version: None,
            committed_wal_page1_wal_format: None,
        };
        assert!(!non_wal.is_ready_for_lock_free_open());
        assert!(!non_wal.is_uninitialized());
        let path = Path::new("non-wal");
        assert!(validate_pre_open_under_lock(&non_wal, path, false).is_err());
        validate_pre_open_under_lock(&non_wal, path, true)
            .expect("normal opens still allow a serialized WAL upgrade");

        let future_uv = ENGINE_SCHEMA_VERSION + 1;
        let expected_newer = LedgerRefusalKind::NewerSchema {
            found: u32::try_from(future_uv).expect("future schema fits u32"),
            supported: u32::try_from(ENGINE_SCHEMA_VERSION).expect("current schema fits u32"),
        };
        for (user_version, wal_format, expected_kind) in [
            (-1, true, &LedgerRefusalKind::Integrity),
            (future_uv, false, &expected_newer),
            (future_uv, true, &expected_newer),
        ] {
            let unreadable = PreOpenInspection {
                incomplete_engine_wal: false,
                main: MainHeaderState::Valid {
                    page_size: 512,
                    user_version,
                    wal_format,
                },
                report: RecoveryReport::Clean,
                wal_findings: Vec::new(),
                committed_wal_page1_user_version: None,
                committed_wal_page1_wal_format: None,
            };
            assert!(!unreadable.is_ready_for_lock_free_open());
            assert!(!unreadable.is_uninitialized());
            for create in [false, true] {
                let err = validate_pre_open_under_lock(&unreadable, path, create)
                    .expect_err("unreadable user_version must refuse pre-open");
                assert_eq!(&err.kind, expected_kind);
                assert!(!err.is_retryable());
            }
        }

        // Committed WAL page 1 carrying a future schema overrides a current-version
        // main header so the lock-free check never makes a stale main-only decision.
        let page1_future =
            test_sqlite_header_page(PAGE_SIZE, cur_uv.checked_add(1).expect("fits i32"), true);
        let wal_future = test_wal_with_pages(PAGE_SIZE, salt1, salt2, &[(1, 1, &page1_future)]);
        let state_wal_future = inspect_with_wal(
            MainHeaderState::Valid {
                page_size: 512,
                user_version: ENGINE_SCHEMA_VERSION,
                wal_format: true,
            },
            &wal_future,
        );
        assert_eq!(
            state_wal_future.effective_schema_state(),
            Some((future_uv, true))
        );
        assert!(!state_wal_future.is_ready_for_lock_free_open());
        let err = validate_pre_open_under_lock(&state_wal_future, path, false)
            .expect_err("live WAL future user_version must refuse pre-open");
        assert_eq!(err.kind, expected_newer);
        assert!(!err.is_retryable());
    }

    #[test]
    fn engine_schema_without_m0_respects_an_independent_initializer() {
        use crate::ledger::LedgerRefusalKind;

        let db = scratch_file("engine-before-m0");
        let key = resolve_canonical_target(&db).expect("canonical target");
        // Hold only the OS lock, outside this process's active_writers set.
        let lock = File::create_new(writer_lock_path(&key)).expect("new writer lock");
        lock.try_lock().expect("independent initializer");
        let engine = FsLedger::open(key.to_str().expect("UTF-8 path")).expect("engine schema");
        let state = inspect_on_disk_before_open(&db, &key).expect("inspect engine");
        assert!(state.is_ready_for_lock_free_open());

        let options = OpenOptions::default().with_busy_timeout(Duration::ZERO);
        for create in [false, true] {
            let err = FsqliteLedger::open(
                &db,
                SchemaVersion::M0,
                options.clone().with_create_if_missing(create),
            )
            .expect_err("an engine schema alone does not authorize M0 publication");
            assert_eq!(err.kind, LedgerRefusalKind::Busy);
            assert_eq!(err.context, "open.init");
            assert!(err.is_retryable());
        }
        for key in [CONTROL_HEADER_KEY, CONTROL_COMMIT_SEQ_KEY] {
            assert!(
                engine
                    .get_extension(ExtensionTable::Requirements, key)
                    .expect("read M0 metadata")
                    .is_none()
            );
        }
        drop(engine);
        drop(lock);

        let existing = options.clone().with_create_if_missing(false);
        let err = FsqliteLedger::open(&db, SchemaVersion::M0, existing.clone())
            .expect_err("existing-only open must not fill in a missing M0 header");
        assert_eq!(err.kind, LedgerRefusalKind::OpenFailed);
        assert_eq!(err.context, "open.init");
        let mut initialized =
            FsqliteLedger::open(&db, SchemaVersion::M0, options).expect("publish M0");
        let held = initialized.begin().expect("hold live writer");
        let reader = FsqliteLedger::open(&db, SchemaVersion::M0, existing)
            .expect("readers need no writer lock after publication");
        assert_eq!(reader.latest_commit_seq().expect("seq"), CommitSeq::new(0));
        drop(held);
    }

    #[test]
    fn open_recovery_checkpoint_never_holds_writer_lock_and_skips_partial_header() {
        // Part A: Cold open invokes checkpoint without holding `.frob-writer.lock`,
        //         and Duration::MAX busy_timeout never overflows Instant arithmetic.
        let max_deadline = LockDeadline::from_timeout(Duration::MAX);
        assert!(!max_deadline.is_expired(Instant::now()));
        assert_eq!(
            max_deadline.next_sleep(Instant::now()),
            Duration::from_millis(5)
        );

        let db = scratch_file("recovery-checkpoint-unlocked");
        let lock_key = resolve_canonical_target(&db).expect("resolve target");
        let lock_path = writer_lock_path(&lock_key);
        let mut cold_probe_acquired = false;
        let fresh = FsqliteLedger::open_with_recovery_checkpoint(
            &db,
            SchemaVersion::M0,
            OpenOptions::default().with_busy_timeout(Duration::MAX),
            |report| {
                assert_eq!(report, RecoveryReport::Clean);
                let probe =
                    acquire_writer_lock(&lock_path, &lock_key, Duration::ZERO, "test.cold_probe")
                        .expect("writer lock must NOT be held during cold recovery checkpoint");
                drop(probe);
                cold_probe_acquired = true;
                Ok(())
            },
        )
        .expect("cold checkpoint open with Duration::MAX");
        assert!(cold_probe_acquired);
        drop(fresh);

        // Part B: Initialized reopen invokes checkpoint without holding `.frob-writer.lock`.
        let mut warm_probe_acquired = false;
        let warm = FsqliteLedger::open_with_recovery_checkpoint(
            &db,
            SchemaVersion::M0,
            OpenOptions::default(),
            |_| {
                let probe =
                    acquire_writer_lock(&lock_path, &lock_key, Duration::ZERO, "test.warm_probe")
                        .expect("writer lock must NOT be held during warm recovery checkpoint");
                drop(probe);
                warm_probe_acquired = true;
                Ok(())
            },
        )
        .expect("warm checkpoint open");
        assert!(warm_probe_acquired);
        drop(warm);

        // Part C: Confirmed partial (<100-byte) header refuses as Integrity BEFORE checkpoint.
        let db_partial = scratch_file("recovery-checkpoint-partial");
        let mut partial = [0u8; 50];
        partial[0..16].copy_from_slice(SQLITE_HEADER_MAGIC);
        fs::write(&db_partial, partial).expect("write partial header");

        let mut checkpoint_called = false;
        let err = FsqliteLedger::open_with_recovery_checkpoint(
            &db_partial,
            SchemaVersion::M0,
            OpenOptions::default(),
            |_| {
                checkpoint_called = true;
                Ok(())
            },
        )
        .expect_err("partial header must refuse before checkpoint");
        assert!(err.is_integrity(), "expected Integrity, got {err:?}");
        assert!(!err.is_retryable());
        assert_eq!(err.context, "sqlite.header");
        assert!(!checkpoint_called);
    }
}
