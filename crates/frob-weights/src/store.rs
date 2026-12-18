//! Durable atomic generational ledger for promoted `AnchorBank`s, lineage edges,
//! idempotency replay/conflict records, and offline `weight-patch-audit` bundles
//! (`UWSP-04` local M1 canonical manifest, `frob-hcz7d`).
//!
//! Zero `unsafe`, zero external crates beyond `frob-core`, zero in-place truncation.
//!
//! # Layout (co-located with `<bank_path>`)
//!
//! For any regular anchor-bank path `<parent>/<name>`:
//! - `<parent>/.<name>.wsp-ledger/lock`: exclusive writer lock (`File::lock` + per-store
//!   in-process mutex) acquired before reading predecessor state or publishing.
//! - `<parent>/.<name>.wsp-ledger/head.json`: canonical `frob.wsp.anchor_ledger_head/1`
//!   pointer published by a single atomic `fs::rename` after all immutable generation
//!   artifacts are written and synced.
//! - `<parent>/.<name>.wsp-ledger/gens/g<06>-<post16>-<nonce>/`: write-once directory
//!   containing:
//!   - `bank.json` (`frob.wsp.anchor_bank/2`, lossless `f64` values, all batch boundaries
//!     and labels preserved)
//!   - `cert.frobcert` (canonical `frob.cert/1` `weight-patch-audit` bundle)
//!   - `lineage.json` (`frob.wsp.lineage_edge/1`, binding prior/post bank digests and
//!     cumulative lineage chain root)
//!   - `manifest.json` (`frob.wsp.generation/1`, binding BLAKE3 digests of every artifact)
//! - `<bank_path>` itself is atomically mirrored via sibling temp file + `sync_all` +
//!   `fs::rename` immediately after `head.json` is published, and healed on recovery if
//!   interrupted between `head.json` publication and the mirror rename.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};

use frob_core::id::hash_blob;
use frob_core::json::{Json, Limits, admit};

use crate::gauntlet::{GauntletEvalReport, GauntletRequest, promote_gauntlet};
use crate::project::AnchorBank;
use crate::{PatchId, WeightId, WeightsError, domain_hash_hex};

/// Schema tag for persisted canonical `AnchorBank` files.
pub const ANCHOR_BANK_FILE_SCHEMA: &str = "frob.wsp.anchor_bank/2";
/// Schema tag for the single-file atomic ledger head pointer.
pub const LEDGER_HEAD_SCHEMA: &str = "frob.wsp.anchor_ledger_head/1";
/// Schema tag for an immutable generation manifest.
pub const GENERATION_MANIFEST_SCHEMA: &str = "frob.wsp.generation/1";
/// Schema tag for an immutable lineage edge record.
pub const LINEAGE_EDGE_SCHEMA: &str = "frob.wsp.lineage_edge/1";

const MAX_STORE_JSON_BYTES: usize = 64 * 1024 * 1024;
const MAX_GRAM_MATRIX_BYTES: usize = 256 * 1024 * 1024;

static NONCE_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Boundary points around the single atomic publication rename (`head.json`), exposed for
/// crash-recovery tests and the explicit interim harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishBoundary {
    /// Immediately before the atomic `fs::rename` publishing `head.json`.
    BeforePublish,
    /// Immediately after `head.json` is published and synced, before mirroring `<bank_path>`.
    AfterPublish,
}

/// Authoritative `AnchorBank` resolved from `<bank_path>` and its co-located ledger.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenedBank {
    pub bank: AnchorBank,
    pub generation: u64,
    pub anchor_bank_digest: String,
    pub prior_anchor_bank_digest: Option<String>,
    pub lineage_merkle_root: Option<String>,
    pub lineage_chain_root: Option<String>,
    pub manifest_path: Option<PathBuf>,
    pub manifest_blake3: Option<String>,
    /// True when `head.json` published a newer generation whose `<bank_path>` mirror was
    /// interrupted before rename; callers reading still receive the authoritative generation.
    pub bank_file_needs_heal: bool,
}

/// Inputs governing concurrency control, idempotency, pinning, and batch append for a
/// durable promotion commit.
#[derive(Debug, Clone, Copy)]
pub struct PromotionCommitRequest<'a> {
    pub idempotency_key: Option<&'a str>,
    pub request_digest: &'a str,
    pub expected_parent: Option<&'a str>,
    pub pinned_anchor_bank_digest: Option<&'a str>,
    pub repaired_mcw_activations: &'a [Vec<f64>],
}

/// Raw inputs. Only [`PromotionPipeline::verify_inputs`] can advance them.
pub struct UnverifiedEval;

/// Structurally valid inputs. The bank and predecessor have not been read yet.
pub struct ValidatedEval;

/// The exclusive file and process locks travel with the authoritative snapshot.
/// Dropping a pending promotion releases both without publishing.
pub struct LockedPromotion {
    guard: StoreLockGuard,
    store_dir: PathBuf,
    bank: AnchorBank,
    generation: u64,
    chain_root: Option<String>,
    published_bank_file_blake3: Option<String>,
    idempotency_index: BTreeMap<String, IdempotencyEntry>,
    cert_index: BTreeMap<String, GenerationRef>,
    heal_bytes: Option<Vec<u8>>,
}

/// A fresh publication, distinct from an idempotent replay.
#[derive(Debug)]
pub struct PublishedGeneration(PromotionCommit);

impl PublishedGeneration {
    #[must_use]
    pub fn into_commit(self) -> PromotionCommit {
        self.0
    }
}

/// Only a fresh operation gets the right to publish. A replay is terminal.
pub enum LockOutcome<'a> {
    Replayed(PromotionCommit),
    Ready(PromotionPipeline<'a, LockedPromotion>),
}

/// A single promotion attempt. Neither the request nor its evaluation can be
/// substituted between transitions. The first two states are zero-sized.
///
/// A checked, locked attempt can publish once.
/// ```
/// use frob_weights::gauntlet::GauntletRequest;
/// use frob_weights::store::{LockOutcome, PromotionCommit, PromotionPipeline, UnverifiedEval};
/// use frob_weights::WeightsError;
/// fn commit(raw: PromotionPipeline<'_, UnverifiedEval>, request: GauntletRequest)
///     -> Result<PromotionCommit, WeightsError>
/// {
///     match raw.verify_inputs()?.acquire_lock_and_check_predecessor()? {
///         LockOutcome::Replayed(commit) => Ok(commit),
///         LockOutcome::Ready(locked) => Ok(locked
///             .execute_and_publish(|_| Ok(request), |_| Ok(()))?.into_commit()),
///     }
/// }
/// ```
///
/// An unverified report cannot publish.
/// ```compile_fail,E0599
/// use frob_weights::gauntlet::GauntletRequest;
/// use frob_weights::store::{PromotionPipeline, UnverifiedEval};
/// fn bypass(raw: PromotionPipeline<'_, UnverifiedEval>, request: GauntletRequest) {
///     let _ = raw.execute_and_publish(|_| Ok(request), |_| Ok(()));
/// }
/// ```
///
/// Input validation alone cannot publish.
/// ```compile_fail,E0599
/// use frob_weights::gauntlet::GauntletRequest;
/// use frob_weights::store::{PromotionPipeline, ValidatedEval};
/// fn bypass(checked: PromotionPipeline<'_, ValidatedEval>, request: GauntletRequest) {
///     let _ = checked.execute_and_publish(|_| Ok(request), |_| Ok(()));
/// }
/// ```
///
/// The exclusive snapshot cannot be spent twice, even on a failed attempt.
/// ```compile_fail,E0382
/// use frob_weights::gauntlet::GauntletRequest;
/// use frob_weights::store::{LockedPromotion, PromotionPipeline};
/// fn twice(locked: PromotionPipeline<'_, LockedPromotion>, a: GauntletRequest, b: GauntletRequest) {
///     let _ = locked.execute_and_publish(|_| Ok(a), |_| Ok(()));
///     let _ = locked.execute_and_publish(|_| Ok(b), |_| Ok(()));
/// }
/// ```
#[must_use]
pub struct PromotionPipeline<'a, State> {
    bank_path: &'a Path,
    eval_report: &'a GauntletEvalReport,
    commit_req: PromotionCommitRequest<'a>,
    state: State,
}

/// Durable result returned after committing (or replaying) a promotion generation.
#[derive(Debug, Clone, PartialEq)]
pub struct PromotionCommit {
    pub replayed: bool,
    pub generation: u64,
    pub patch_id: PatchId,
    pub parent_weight_id: WeightId,
    pub weight_id: WeightId,
    pub prior_anchor_bank_digest: String,
    pub anchor_bank_digest: String,
    pub lineage_merkle_root: String,
    pub lineage_chain_root: String,
    pub eval_receipt_digest: String,
    pub cert_bundle_json: String,
    pub cert_blake3: String,
    pub interim: bool,
    pub stages_run: usize,
    pub batch_count: usize,
    pub sample_count: usize,
    pub manifest_path: PathBuf,
    pub manifest_blake3: String,
}

/// Immutable committed generation resolved from an already-returned certificate bundle.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedGeneration {
    pub generation: u64,
    pub manifest_path: PathBuf,
    pub manifest_blake3: String,
    pub bank: AnchorBank,
    pub prior_anchor_bank_digest: String,
    pub anchor_bank_digest: String,
    pub lineage_merkle_root: String,
    pub lineage_chain_root: String,
    pub patch_id: PatchId,
    pub parent_weight_id: WeightId,
    pub weight_id: WeightId,
    pub eval_receipt_digest: String,
    pub cert_blake3: String,
    pub cert_bundle_json: String,
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GenerationRef {
    generation: u64,
    generation_dir: String,
    manifest_blake3: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct IdempotencyEntry {
    request_digest: String,
    generation: u64,
    generation_dir: String,
    manifest_blake3: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LedgerHead {
    generation: u64,
    anchor_bank_digest: String,
    prior_anchor_bank_digest: String,
    lineage_merkle_root: String,
    lineage_chain_root: String,
    generation_dir: String,
    manifest_blake3: String,
    published_bank_file_blake3: String,
    prior_bank_file_blake3: String,
    idempotency_index: BTreeMap<String, IdempotencyEntry>,
    cert_index: BTreeMap<String, GenerationRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GenerationManifest {
    generation: u64,
    prior_generation: u64,
    patch_id: PatchId,
    parent_weight_id: WeightId,
    weight_id: WeightId,
    prior_anchor_bank_digest: String,
    anchor_bank_digest: String,
    lineage_merkle_root: String,
    lineage_chain_root: String,
    eval_receipt_digest: String,
    bank_blake3: String,
    cert_blake3: String,
    lineage_blake3: String,
    idempotency_key: Option<String>,
    request_digest: String,
    interim: bool,
    stages_run: usize,
    batch_count: usize,
    sample_count: usize,
}

struct StoreLockGuard {
    _file: File,
    _process_guard: std::sync::RwLockWriteGuard<'static, ()>,
}

struct StoreReadGuard {
    _file: Option<File>,
    _process_guard: std::sync::RwLockReadGuard<'static, ()>,
}

fn process_locks() -> &'static Mutex<BTreeMap<PathBuf, &'static RwLock<()>>> {
    static LOCKS: OnceLock<Mutex<BTreeMap<PathBuf, &'static RwLock<()>>>> = OnceLock::new();
    LOCKS.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn get_process_rwlock(lock_key: PathBuf) -> &'static RwLock<()> {
    let mut map = process_locks()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    map.entry(lock_key)
        .or_insert_with(|| Box::leak(Box::new(RwLock::new(()))))
}

fn store_lock_key(bank_path: &Path) -> Result<(PathBuf, PathBuf), WeightsError> {
    let store_dir = store_dir_for_bank(bank_path)?;
    let parent = bank_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let canon_parent = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
    let store_name = store_dir
        .file_name()
        .ok_or_else(|| invalid_input("anchor_bank", "missing ledger store directory name"))?;
    let lock_key = canon_parent.join(store_name);
    Ok((store_dir, lock_key))
}

fn acquire_store_lock(bank_path: &Path) -> Result<(PathBuf, StoreLockGuard), WeightsError> {
    let (store_dir, lock_key) = store_lock_key(bank_path)?;
    let rw = get_process_rwlock(lock_key);
    let process_guard = rw
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    ensure_dir_no_symlink(&store_dir, "store_dir")?;
    let lock_path = store_dir.join("lock");
    check_absent_or_regular_no_symlink(&lock_path, "store.lock")?;
    let lock_file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .map_err(|e| invalid_input("store.lock", &format!("failed to open lock file: {e}")))?;
    lock_file
        .lock()
        .map_err(|e| invalid_input("store.lock", &format!("failed to lock store: {e}")))?;

    Ok((
        store_dir,
        StoreLockGuard {
            _file: lock_file,
            _process_guard: process_guard,
        },
    ))
}

fn acquire_store_read_lock(bank_path: &Path) -> Result<(PathBuf, StoreReadGuard), WeightsError> {
    let (store_dir, lock_key) = store_lock_key(bank_path)?;
    let rw = get_process_rwlock(lock_key);
    let process_guard = rw.read().unwrap_or_else(std::sync::PoisonError::into_inner);

    let lock_path = store_dir.join("lock");
    let file = match fs::symlink_metadata(&lock_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err(invalid_input(
                    "store.lock",
                    "store lock path must be a regular non-symlink file",
                ));
            }
            let f = File::open(&lock_path).map_err(|e| {
                invalid_input("store.lock", &format!("failed to open lock file: {e}"))
            })?;
            f.lock_shared().map_err(|e| {
                invalid_input("store.lock", &format!("failed to acquire shared lock: {e}"))
            })?;
            Some(f)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => {
            return Err(invalid_input(
                "store.lock",
                &format!("cannot inspect lock file: {e}"),
            ));
        }
    };

    Ok((
        store_dir,
        StoreReadGuard {
            _file: file,
            _process_guard: process_guard,
        },
    ))
}

fn invalid_input(context: &str, detail: &str) -> WeightsError {
    WeightsError::InvalidStoreInput {
        context: context.to_owned(),
        detail: detail.to_owned(),
    }
}

fn digest_mismatch(
    context: &str,
    expected: impl Into<String>,
    observed: impl Into<String>,
) -> WeightsError {
    WeightsError::DigestMismatch {
        context: context.to_owned(),
        expected: expected.into(),
        observed: observed.into(),
    }
}

fn is_lower_hex_64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn validate_safe_rel_name(name: &str, context: &str) -> Result<(), WeightsError> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(digest_mismatch(
            context,
            "safe relative generation dir",
            name,
        ));
    }
    Ok(())
}

/// Co-located canonical ledger directory for `bank_path`.
pub fn store_dir_for_bank(bank_path: &Path) -> Result<PathBuf, WeightsError> {
    let file_name = bank_path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty() && *n != "." && *n != "..")
        .ok_or_else(|| {
            invalid_input(
                "anchor_bank",
                "anchor bank path must name a regular UTF-8 file",
            )
        })?;
    let parent = bank_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    Ok(parent.join(format!(".{file_name}.wsp-ledger")))
}

// Resolve parent aliases before checking the reserved ledger namespace.
// The final component must never be followed through a symlink.
fn outside_ledger(path: &Path, context: &str) -> Result<PathBuf, WeightsError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = fs::canonicalize(parent)
        .map_err(|e| invalid_input(context, &format!("cannot resolve output directory: {e}")))?;
    if !parent.is_dir()
        || parent.ancestors().any(|dir| {
            dir.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| {
                    name.starts_with('.') && name.to_ascii_lowercase().ends_with(".wsp-ledger")
                })
        })
    {
        return Err(invalid_input(
            context,
            "expected a directory outside the anchor ledger",
        ));
    }
    let name = path
        .file_name()
        .ok_or_else(|| invalid_input(context, "expected a filename"))?;
    Ok(parent.join(name))
}

fn artifact_path(dest: &Path, context: &str) -> Result<PathBuf, WeightsError> {
    check_absent_or_regular_no_symlink(dest, context)?;
    let path = outside_ledger(dest, context)?;
    if store_dir_for_bank(&path)?
        .try_exists()
        .map_err(|e| invalid_input(context, &e.to_string()))?
    {
        return Err(invalid_input(
            context,
            "cannot overwrite an anchor bank with a ledger",
        ));
    }
    Ok(path)
}

/// Check explicit artifact outputs before starting a promotion. An atomic
/// rename is still destructive when the target is a checkpoint, a bank or
/// one of the files that establishes the authoritative generation.
pub fn check_artifact_destination<'a>(
    dest: &Path,
    context: &str,
    inputs: impl IntoIterator<Item = &'a str>,
) -> Result<(), WeightsError> {
    let path = artifact_path(dest, context)?;
    if path
        .try_exists()
        .map_err(|e| invalid_input(context, &e.to_string()))?
    {
        let target = fs::canonicalize(&path).map_err(|e| invalid_input(context, &e.to_string()))?;
        for input in inputs {
            let source =
                fs::canonicalize(input).map_err(|e| invalid_input(context, &e.to_string()))?;
            if target == source {
                return Err(invalid_input(
                    context,
                    "artifact output would overwrite an input",
                ));
            }
        }
    }
    Ok(())
}

fn check_regular_no_symlink(path: &Path, context: &str) -> Result<u64, WeightsError> {
    let meta = fs::symlink_metadata(path)
        .map_err(|e| invalid_input(context, &format!("cannot stat `{}`: {e}", path.display())))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(invalid_input(
            context,
            &format!("`{}` must be a regular non-symlink file", path.display()),
        ));
    }
    Ok(meta.len())
}

fn check_absent_or_regular_no_symlink(path: &Path, context: &str) -> Result<(), WeightsError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err(invalid_input(
                    context,
                    &format!(
                        "refusing symlink or non-regular file at `{}`",
                        path.display()
                    ),
                ));
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(invalid_input(
            context,
            &format!("cannot inspect `{}`: {e}", path.display()),
        )),
    }
}

fn ensure_dir_no_symlink(dir: &Path, context: &str) -> Result<(), WeightsError> {
    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err(invalid_input(
                    context,
                    &format!(
                        "`{}` must be a regular non-symlink directory",
                        dir.display()
                    ),
                ));
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir_all(dir).map_err(|err| {
            invalid_input(
                context,
                &format!("failed to create `{}`: {err}", dir.display()),
            )
        }),
        Err(e) => Err(invalid_input(
            context,
            &format!("cannot inspect `{}`: {e}", dir.display()),
        )),
    }
}

fn read_bounded_regular(path: &Path, cap: usize, context: &str) -> Result<Vec<u8>, WeightsError> {
    let len = check_regular_no_symlink(path, context)?;
    if len > cap as u64 {
        return Err(invalid_input(
            context,
            &format!("`{}` exceeds bounded cap ({cap} bytes)", path.display()),
        ));
    }
    let file = File::open(path)
        .map_err(|e| invalid_input(context, &format!("cannot read `{}`: {e}", path.display())))?;
    let mut out = Vec::with_capacity(len as usize);
    file.take(cap as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| invalid_input(context, &format!("cannot read `{}`: {e}", path.display())))?;
    if out.len() > cap {
        return Err(invalid_input(
            context,
            &format!("`{}` grew past bounded cap ({cap} bytes)", path.display()),
        ));
    }
    Ok(out)
}

fn check_publication_size(context: &str, bytes: usize) -> Result<(), WeightsError> {
    if bytes > MAX_STORE_JSON_BYTES {
        return Err(invalid_input(
            context,
            &format!("cannot reopen {bytes} bytes with store limit {MAX_STORE_JSON_BYTES}"),
        ));
    }
    Ok(())
}

fn sync_dir_best_effort(dir: &Path, context: &str) -> Result<(), WeightsError> {
    let f = match File::open(dir) {
        Ok(f) => f,
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::PermissionDenied
                    | io::ErrorKind::InvalidInput
                    | io::ErrorKind::Unsupported
            ) =>
        {
            return Ok(());
        }
        Err(e) => {
            return Err(invalid_input(
                context,
                &format!("failed to open dir `{}` for sync: {e}", dir.display()),
            ));
        }
    };
    match f.sync_all() {
        Ok(()) => Ok(()),
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::InvalidInput
                    | io::ErrorKind::PermissionDenied
                    | io::ErrorKind::Unsupported
            ) =>
        {
            Ok(())
        }
        Err(e) => Err(invalid_input(
            context,
            &format!("failed to sync dir `{}`: {e}", dir.display()),
        )),
    }
}

fn next_nonce() -> u64 {
    let seq = NONCE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let mixed = nanos ^ (pid << 32) ^ seq.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    mixed ^ (mixed >> 29)
}

fn write_new_file_synced(path: &Path, bytes: &[u8], context: &str) -> Result<(), WeightsError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| invalid_input(context, &format!("cannot create `{}`: {e}", path.display())))?;
    file.write_all(bytes)
        .map_err(|e| invalid_input(context, &format!("cannot write `{}`: {e}", path.display())))?;
    file.sync_all()
        .map_err(|e| invalid_input(context, &format!("cannot sync `{}`: {e}", path.display())))?;
    Ok(())
}

/// Save an immutable edit beside an optional checkpoint. Compare resolved
/// parents before creating either file, even if both paths are new.
pub fn create_patch_artifact(
    dest: &Path,
    bytes: &[u8],
    checkpoint: Option<&Path>,
) -> Result<(), WeightsError> {
    let context = "out_patch";
    let path = artifact_path(dest, context)?;
    if let Some(out) = checkpoint {
        let other = outside_ledger(out, "out")?;
        if path == other {
            return Err(invalid_input(context, "out_patch and out must be distinct"));
        }
    }
    // create_new also refuses an existing input, a symlink, or a concurrent
    // publisher. Reuse a saved edit via expect_patch, never by replacing it.
    write_new_file_synced(&path, bytes, context)?;
    sync_dir_best_effort(
        path.parent()
            .ok_or_else(|| invalid_input(context, "missing parent"))?,
        context,
    )
}

/// Atomically write `bytes` to `dest` via a sibling temp file + `sync_all` + `fs::rename`,
/// refusing to overwrite a symlink or non-regular path and never truncating `dest` in place.
pub fn atomic_write_regular_no_symlink(
    dest: &Path,
    bytes: &[u8],
    context: &str,
) -> Result<(), WeightsError> {
    check_absent_or_regular_no_symlink(dest, context)?;
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .ok_or_else(|| invalid_input(context, "destination path must have a valid filename"))?;
    let tmp = parent.join(format!(
        ".{name}.tmp.{}.{:016x}",
        std::process::id(),
        next_nonce()
    ));
    write_new_file_synced(&tmp, bytes, context)?;
    fs::rename(&tmp, dest).map_err(|e| {
        invalid_input(
            context,
            &format!(
                "failed to atomically rename `{}` -> `{}`: {e}",
                tmp.display(),
                dest.display()
            ),
        )
    })?;
    sync_dir_best_effort(parent, context)?;
    Ok(())
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn format_canonical_f64(value: f64) -> Result<String, WeightsError> {
    if !value.is_finite() {
        return Err(WeightsError::NonFinite {
            context: "store::format_canonical_f64".to_owned(),
        });
    }
    // Canonicalize -0.0 to 0.0 to match AnchorBank::hash_scalar.
    let clean = if value == 0.0 { 0.0 } else { value };
    let abs = clean.abs();
    if abs == 0.0 || (1e-6..1e15).contains(&abs) {
        Ok(format!("{clean}"))
    } else {
        Ok(format!("{clean:e}"))
    }
}

/// Serialize `bank` into canonical `frob.wsp.anchor_bank/2` JSON preserving every batch
/// boundary, label (including empty batches and repeated labels), and exact IEEE-754 `f64`
/// activation value (with `-0.0` normalized to `0.0`).
pub fn serialize_anchor_bank_json(bank: &AnchorBank) -> Result<String, WeightsError> {
    let digest = bank.digest_hex();
    let mut batches_json = Vec::with_capacity(bank.batch_labels.len());
    for (label, &count) in bank.batch_labels.iter().zip(bank.batch_lengths().iter()) {
        batches_json.push(format!(
            "{{\"count\":{count},\"label\":{}}}",
            json_escape(label)
        ));
    }
    let mut samples_json = Vec::with_capacity(bank.samples().len());
    for row in bank.samples() {
        if row.len() != bank.dim {
            return Err(WeightsError::ShapeMismatch {
                context: "serialize_anchor_bank_json".to_owned(),
                expected: vec![bank.dim],
                observed: vec![row.len()],
            });
        }
        let mut elems = Vec::with_capacity(row.len());
        for &v in row {
            elems.push(format_canonical_f64(v)?);
        }
        samples_json.push(format!("[{}]", elems.join(",")));
    }
    Ok(format!(
        "{{\"anchor_bank_digest\":{},\"batches\":[{}],\"dim\":{},\"execution_authorized\":false,\"hardware_safety_signoff\":false,\"samples\":[{}],\"schema\":{},\"sim_to_real_certified\":false}}",
        json_escape(&digest),
        batches_json.join(","),
        bank.dim,
        samples_json.join(","),
        json_escape(ANCHOR_BANK_FILE_SCHEMA),
    ))
}

fn require_false_auth_if_present(obj: &Json<'_>, context: &str) -> Result<(), WeightsError> {
    for key in [
        "execution_authorized",
        "hardware_safety_signoff",
        "sim_to_real_certified",
    ] {
        if let Some(node) = obj.get(key)
            && node.as_bool() != Some(false)
        {
            return Err(digest_mismatch(
                &format!("{context}.{key}"),
                "false",
                format!("{node:?}"),
            ));
        }
    }
    Ok(())
}

fn req_false_auth_strict(obj: &Json<'_>, context: &str) -> Result<(), WeightsError> {
    for key in [
        "execution_authorized",
        "hardware_safety_signoff",
        "sim_to_real_certified",
    ] {
        if obj.get(key).and_then(|n| n.as_bool()) != Some(false) {
            return Err(digest_mismatch(
                &format!("{context}.{key}"),
                "false",
                "missing-or-non-false",
            ));
        }
    }
    Ok(())
}

/// Parse an `AnchorBank` from JSON bytes, validating every vector atomically and checking
/// any embedded `anchor_bank_digest` against `frob.anchor_bank/2`.
pub fn parse_anchor_bank_bytes(
    bytes: &[u8],
    for_promotion: bool,
) -> Result<AnchorBank, WeightsError> {
    let admitted = admit(bytes, &Limits::default())
        .map_err(|e| invalid_input("anchor_bank", &format!("invalid JSON: {e}")))?;
    let doc = admitted.value();
    if doc.as_object().is_none() {
        return Err(invalid_input("anchor_bank", "expected JSON object"));
    }
    if let Some(schema_node) = doc.get("schema") {
        let schema = schema_node
            .as_str()
            .ok_or_else(|| invalid_input("anchor_bank.schema", "expected string schema"))?;
        if schema != ANCHOR_BANK_FILE_SCHEMA {
            return Err(invalid_input(
                "anchor_bank.schema",
                &format!("expected `{ANCHOR_BANK_FILE_SCHEMA}`, got `{schema}`"),
            ));
        }
    }
    require_false_auth_if_present(doc, "anchor_bank")?;

    let samples: Vec<Vec<f64>> = match doc.get("samples") {
        Some(node) => {
            let arr = node
                .as_array()
                .ok_or_else(|| invalid_input("anchor_bank.samples", "expected 2D array"))?;
            let mut rows = Vec::with_capacity(arr.len());
            for row_node in arr {
                let row_arr = row_node.as_array().ok_or_else(|| {
                    invalid_input("anchor_bank.samples", "expected numeric row array")
                })?;
                let mut row = Vec::with_capacity(row_arr.len());
                for item in row_arr {
                    let (_, v) = item.as_f64_lexeme().map_err(|e| {
                        invalid_input(
                            "anchor_bank.samples",
                            &format!("expected finite number: {e}"),
                        )
                    })?;
                    if !v.is_finite() {
                        return Err(WeightsError::NonFinite {
                            context: "anchor_bank.samples".to_owned(),
                        });
                    }
                    row.push(if v == 0.0 { 0.0 } else { v });
                }
                rows.push(row);
            }
            rows
        }
        None if for_promotion => Vec::new(),
        None => return Err(invalid_input("anchor_bank", "missing `samples`")),
    };
    if !for_promotion && samples.is_empty() {
        return Err(invalid_input("anchor_bank", "empty samples"));
    }
    // Resolve identical `dim` across patch, eval, and promote: infer from the first sample
    // whenever samples are present, and require explicit `dim > 0` for an empty promotion bank.
    let default_dim = samples.first().map_or(0, Vec::len);
    let dim = match doc.get("dim") {
        None => default_dim,
        Some(node) => {
            let raw = node
                .as_int53()
                .map_err(|_| invalid_input("anchor_bank.dim", "expected non-negative integer"))?;
            usize::try_from(raw)
                .map_err(|_| invalid_input("anchor_bank.dim", "expected non-negative integer"))?
        }
    };
    if dim == 0 || samples.iter().any(|row| row.len() != dim) {
        return Err(invalid_input(
            "anchor_bank",
            "expected dim > 0 matching every sample",
        ));
    }
    if dim
        .checked_mul(dim)
        .is_none_or(|n| n > MAX_GRAM_MATRIX_BYTES / size_of::<f64>())
    {
        return Err(invalid_input(
            "anchor_bank",
            "Gram matrix exceeds the in-memory archive limit",
        ));
    }

    let mut bank = AnchorBank::new(dim);
    if let Some(layout) = doc.get("batches") {
        let batches = layout
            .as_array()
            .ok_or_else(|| invalid_input("anchor_bank.batches", "expected an array"))?;
        let mut remaining = samples.as_slice();
        for batch in batches {
            let label = batch
                .get("label")
                .and_then(|n| n.as_str())
                .ok_or_else(|| invalid_input("anchor_bank.batches", "missing string label"))?;
            let count_raw = batch
                .get("count")
                .and_then(|n| n.as_int53().ok())
                .ok_or_else(|| {
                    invalid_input("anchor_bank.batches", "expected non-negative count")
                })?;
            let count = usize::try_from(count_raw)
                .map_err(|_| invalid_input("anchor_bank.batches", "expected non-negative count"))?;
            let (rows, rest) = remaining.split_at_checked(count).ok_or_else(|| {
                invalid_input("anchor_bank.batches", "batch exceeds sample count")
            })?;
            bank.push_batch(label, rows)?;
            remaining = rest;
        }
        if !remaining.is_empty() {
            return Err(invalid_input(
                "anchor_bank.batches",
                "unassigned sample rows",
            ));
        }
    } else if !samples.is_empty() {
        bank.push_batch("initial", &samples)?;
    }

    if let Some(declared) = doc.get("anchor_bank_digest") {
        let expected = declared.as_str().ok_or_else(|| {
            invalid_input(
                "anchor_bank.anchor_bank_digest",
                "expected 64-lowercase-hex string",
            )
        })?;
        bank.verify_digest(expected)?;
    }
    Ok(bank)
}

fn req_str<'a>(obj: &'a Json<'a>, key: &str, ctx: &str) -> Result<&'a str, WeightsError> {
    obj.get(key)
        .and_then(|n| n.as_str())
        .ok_or_else(|| digest_mismatch(&format!("{ctx}.{key}"), "string", "missing"))
}

fn req_hex64(obj: &Json<'_>, key: &str, ctx: &str) -> Result<String, WeightsError> {
    let val = req_str(obj, key, ctx)?;
    if !is_lower_hex_64(val) {
        return Err(digest_mismatch(
            &format!("{ctx}.{key}"),
            "64 lowercase hex characters",
            val,
        ));
    }
    Ok(val.to_owned())
}

fn req_u64(obj: &Json<'_>, key: &str, ctx: &str) -> Result<u64, WeightsError> {
    let raw = obj
        .get(key)
        .and_then(|n| n.as_int53().ok())
        .ok_or_else(|| digest_mismatch(&format!("{ctx}.{key}"), "non-negative int53", "missing"))?;
    u64::try_from(raw).map_err(|_| digest_mismatch(&format!("{ctx}.{key}"), "u64", raw.to_string()))
}

fn req_bool(obj: &Json<'_>, key: &str, ctx: &str) -> Result<bool, WeightsError> {
    obj.get(key)
        .and_then(|n| n.as_bool())
        .ok_or_else(|| digest_mismatch(&format!("{ctx}.{key}"), "bool", "missing"))
}

fn parse_weight_id(raw: &str, ctx: &str) -> Result<WeightId, WeightsError> {
    let hex = raw
        .strip_prefix("w:")
        .ok_or_else(|| digest_mismatch(ctx, "w:<64-hex>", raw))?;
    WeightId::from_hex_str(hex)
}

fn parse_patch_id(raw: &str, ctx: &str) -> Result<PatchId, WeightsError> {
    let hex = raw
        .strip_prefix("wp:")
        .ok_or_else(|| digest_mismatch(ctx, "wp:<64-hex>", raw))?;
    PatchId::from_hex_str(hex)
}

fn parse_head_bytes(bytes: &[u8]) -> Result<LedgerHead, WeightsError> {
    let admitted = admit(bytes, &Limits::default())
        .map_err(|e| digest_mismatch("ledger_head.json", "valid canonical JSON", e.to_string()))?;
    let doc = admitted.value();
    let schema = req_str(doc, "schema", "ledger_head")?;
    if schema != LEDGER_HEAD_SCHEMA {
        return Err(digest_mismatch(
            "ledger_head.schema",
            LEDGER_HEAD_SCHEMA,
            schema,
        ));
    }
    req_false_auth_strict(doc, "ledger_head")?;
    let generation = req_u64(doc, "generation", "ledger_head")?;
    if generation == 0 {
        return Err(digest_mismatch("ledger_head.generation", ">=1", "0"));
    }
    let anchor_bank_digest = req_hex64(doc, "anchor_bank_digest", "ledger_head")?;
    let prior_anchor_bank_digest = req_hex64(doc, "prior_anchor_bank_digest", "ledger_head")?;
    let lineage_merkle_root = req_hex64(doc, "lineage_merkle_root", "ledger_head")?;
    let lineage_chain_root = req_hex64(doc, "lineage_chain_root", "ledger_head")?;
    let generation_dir = req_str(doc, "generation_dir", "ledger_head")?.to_owned();
    validate_safe_rel_name(&generation_dir, "ledger_head.generation_dir")?;
    let manifest_blake3 = req_hex64(doc, "manifest_blake3", "ledger_head")?;
    let published_bank_file_blake3 = req_hex64(doc, "published_bank_file_blake3", "ledger_head")?;
    let prior_bank_file_blake3 = req_hex64(doc, "prior_bank_file_blake3", "ledger_head")?;

    let mut idempotency_index = BTreeMap::new();
    let idem_obj = doc
        .get("idempotency_index")
        .and_then(|n| n.as_object())
        .ok_or_else(|| digest_mismatch("ledger_head.idempotency_index", "object", "missing"))?;
    for member in idem_obj {
        let entry = &member.value.value;
        let gen_dir = req_str(entry, "generation_dir", "ledger_head.idempotency_index")?.to_owned();
        validate_safe_rel_name(&gen_dir, "ledger_head.idempotency_index.generation_dir")?;
        idempotency_index.insert(
            member.name.clone(),
            IdempotencyEntry {
                request_digest: req_hex64(
                    entry,
                    "request_digest",
                    "ledger_head.idempotency_index",
                )?,
                generation: req_u64(entry, "generation", "ledger_head.idempotency_index")?,
                generation_dir: gen_dir,
                manifest_blake3: req_hex64(
                    entry,
                    "manifest_blake3",
                    "ledger_head.idempotency_index",
                )?,
            },
        );
    }

    let mut cert_index = BTreeMap::new();
    let cert_obj = doc
        .get("cert_index")
        .and_then(|n| n.as_object())
        .ok_or_else(|| digest_mismatch("ledger_head.cert_index", "object", "missing"))?;
    for member in cert_obj {
        if !is_lower_hex_64(&member.name) {
            return Err(digest_mismatch(
                "ledger_head.cert_index",
                "64 lowercase hex cert key",
                &member.name,
            ));
        }
        let entry = &member.value.value;
        let gen_dir = req_str(entry, "generation_dir", "ledger_head.cert_index")?.to_owned();
        validate_safe_rel_name(&gen_dir, "ledger_head.cert_index.generation_dir")?;
        cert_index.insert(
            member.name.clone(),
            GenerationRef {
                generation: req_u64(entry, "generation", "ledger_head.cert_index")?,
                generation_dir: gen_dir,
                manifest_blake3: req_hex64(entry, "manifest_blake3", "ledger_head.cert_index")?,
            },
        );
    }

    Ok(LedgerHead {
        generation,
        anchor_bank_digest,
        prior_anchor_bank_digest,
        lineage_merkle_root,
        lineage_chain_root,
        generation_dir,
        manifest_blake3,
        published_bank_file_blake3,
        prior_bank_file_blake3,
        idempotency_index,
        cert_index,
    })
}

fn serialize_head_json(head: &LedgerHead) -> String {
    let mut cert_entries = Vec::with_capacity(head.cert_index.len());
    for (cert_b3, gref) in &head.cert_index {
        cert_entries.push(format!(
            "{}:{{\"generation\":{},\"generation_dir\":{},\"manifest_blake3\":{}}}",
            json_escape(cert_b3),
            gref.generation,
            json_escape(&gref.generation_dir),
            json_escape(&gref.manifest_blake3),
        ));
    }
    let mut idem_entries = Vec::with_capacity(head.idempotency_index.len());
    for (key, entry) in &head.idempotency_index {
        idem_entries.push(format!(
            "{}:{{\"generation\":{},\"generation_dir\":{},\"manifest_blake3\":{},\"request_digest\":{}}}",
            json_escape(key),
            entry.generation,
            json_escape(&entry.generation_dir),
            json_escape(&entry.manifest_blake3),
            json_escape(&entry.request_digest),
        ));
    }
    format!(
        "{{\"anchor_bank_digest\":{},\"cert_index\":{{{}}},\"execution_authorized\":false,\"generation\":{},\"generation_dir\":{},\"hardware_safety_signoff\":false,\"idempotency_index\":{{{}}},\"lineage_chain_root\":{},\"lineage_merkle_root\":{},\"manifest_blake3\":{},\"prior_anchor_bank_digest\":{},\"prior_bank_file_blake3\":{},\"published_bank_file_blake3\":{},\"schema\":{},\"sim_to_real_certified\":false}}",
        json_escape(&head.anchor_bank_digest),
        cert_entries.join(","),
        head.generation,
        json_escape(&head.generation_dir),
        idem_entries.join(","),
        json_escape(&head.lineage_chain_root),
        json_escape(&head.lineage_merkle_root),
        json_escape(&head.manifest_blake3),
        json_escape(&head.prior_anchor_bank_digest),
        json_escape(&head.prior_bank_file_blake3),
        json_escape(&head.published_bank_file_blake3),
        json_escape(LEDGER_HEAD_SCHEMA),
    )
}

fn parse_manifest_bytes(bytes: &[u8]) -> Result<GenerationManifest, WeightsError> {
    let admitted = admit(bytes, &Limits::default())
        .map_err(|e| digest_mismatch("generation_manifest.json", "valid JSON", e.to_string()))?;
    let doc = admitted.value();
    let schema = req_str(doc, "schema", "generation_manifest")?;
    if schema != GENERATION_MANIFEST_SCHEMA {
        return Err(digest_mismatch(
            "generation_manifest.schema",
            GENERATION_MANIFEST_SCHEMA,
            schema,
        ));
    }
    req_false_auth_strict(doc, "generation_manifest")?;
    let idempotency_key = match doc.get("idempotency_key") {
        None => {
            return Err(digest_mismatch(
                "generation_manifest.idempotency_key",
                "string or null",
                "missing",
            ));
        }
        Some(n) if n.is_null() => None,
        Some(n) => Some(
            n.as_str()
                .ok_or_else(|| {
                    digest_mismatch(
                        "generation_manifest.idempotency_key",
                        "string or null",
                        "non-string",
                    )
                })?
                .to_owned(),
        ),
    };
    Ok(GenerationManifest {
        generation: req_u64(doc, "generation", "generation_manifest")?,
        prior_generation: req_u64(doc, "prior_generation", "generation_manifest")?,
        patch_id: parse_patch_id(
            req_str(doc, "patch_id", "generation_manifest")?,
            "generation_manifest.patch_id",
        )?,
        parent_weight_id: parse_weight_id(
            req_str(doc, "parent_weight_id", "generation_manifest")?,
            "generation_manifest.parent_weight_id",
        )?,
        weight_id: parse_weight_id(
            req_str(doc, "weight_id", "generation_manifest")?,
            "generation_manifest.weight_id",
        )?,
        prior_anchor_bank_digest: req_hex64(
            doc,
            "prior_anchor_bank_digest",
            "generation_manifest",
        )?,
        anchor_bank_digest: req_hex64(doc, "anchor_bank_digest", "generation_manifest")?,
        lineage_merkle_root: req_hex64(doc, "lineage_merkle_root", "generation_manifest")?,
        lineage_chain_root: req_hex64(doc, "lineage_chain_root", "generation_manifest")?,
        eval_receipt_digest: req_hex64(doc, "eval_receipt_digest", "generation_manifest")?,
        bank_blake3: req_hex64(doc, "bank_blake3", "generation_manifest")?,
        cert_blake3: req_hex64(doc, "cert_blake3", "generation_manifest")?,
        lineage_blake3: req_hex64(doc, "lineage_blake3", "generation_manifest")?,
        idempotency_key,
        request_digest: req_hex64(doc, "request_digest", "generation_manifest")?,
        interim: req_bool(doc, "interim", "generation_manifest")?,
        stages_run: req_u64(doc, "stages_run", "generation_manifest")? as usize,
        batch_count: req_u64(doc, "batch_count", "generation_manifest")? as usize,
        sample_count: req_u64(doc, "sample_count", "generation_manifest")? as usize,
    })
}

fn serialize_manifest_json(m: &GenerationManifest) -> String {
    let idem_json = match &m.idempotency_key {
        Some(k) => json_escape(k),
        None => "null".to_owned(),
    };
    format!(
        "{{\"anchor_bank_digest\":{},\"bank_blake3\":{},\"batch_count\":{},\"cert_blake3\":{},\"eval_receipt_digest\":{},\"execution_authorized\":false,\"generation\":{},\"hardware_safety_signoff\":false,\"idempotency_key\":{idem_json},\"interim\":{},\"lineage_blake3\":{},\"lineage_chain_root\":{},\"lineage_merkle_root\":{},\"parent_weight_id\":{},\"patch_id\":{},\"prior_anchor_bank_digest\":{},\"prior_generation\":{},\"request_digest\":{},\"sample_count\":{},\"schema\":{},\"sim_to_real_certified\":false,\"stages_run\":{},\"weight_id\":{}}}",
        json_escape(&m.anchor_bank_digest),
        json_escape(&m.bank_blake3),
        m.batch_count,
        json_escape(&m.cert_blake3),
        json_escape(&m.eval_receipt_digest),
        m.generation,
        m.interim,
        json_escape(&m.lineage_blake3),
        json_escape(&m.lineage_chain_root),
        json_escape(&m.lineage_merkle_root),
        json_escape(m.parent_weight_id.as_str()),
        json_escape(m.patch_id.as_str()),
        json_escape(&m.prior_anchor_bank_digest),
        m.prior_generation,
        json_escape(&m.request_digest),
        m.sample_count,
        json_escape(GENERATION_MANIFEST_SCHEMA),
        m.stages_run,
        json_escape(m.weight_id.as_str()),
    )
}

#[allow(clippy::too_many_arguments)]
fn serialize_lineage_edge_json(
    generation: u64,
    prior_generation: u64,
    prior_anchor_bank_digest: &str,
    anchor_bank_digest: &str,
    parent_weight_id: &WeightId,
    weight_id: &WeightId,
    patch_id: &PatchId,
    eval_receipt_digest: &str,
    lineage_merkle_root: &str,
    prior_lineage_chain_root: Option<&str>,
    lineage_chain_root: &str,
    cert_blake3: &str,
    idempotency_key: Option<&str>,
    request_digest: &str,
    batch_count: usize,
    sample_count: usize,
    appended_sample_count: usize,
) -> String {
    let prior_chain_json = match prior_lineage_chain_root {
        Some(r) => json_escape(r),
        None => "null".to_owned(),
    };
    let idem_json = match idempotency_key {
        Some(k) => json_escape(k),
        None => "null".to_owned(),
    };
    format!(
        "{{\"anchor_bank_digest\":{},\"appended_sample_count\":{},\"batch_count\":{},\"cert_blake3\":{},\"eval_receipt_digest\":{},\"execution_authorized\":false,\"generation\":{},\"hardware_safety_signoff\":false,\"idempotency_key\":{idem_json},\"lineage_chain_root\":{},\"lineage_merkle_root\":{},\"parent_weight_id\":{},\"patch_id\":{},\"prior_anchor_bank_digest\":{},\"prior_generation\":{},\"prior_lineage_chain_root\":{prior_chain_json},\"request_digest\":{},\"sample_count\":{},\"schema\":{},\"sim_to_real_certified\":false,\"weight_id\":{}}}",
        json_escape(anchor_bank_digest),
        appended_sample_count,
        batch_count,
        json_escape(cert_blake3),
        json_escape(eval_receipt_digest),
        generation,
        json_escape(lineage_chain_root),
        json_escape(lineage_merkle_root),
        json_escape(parent_weight_id.as_str()),
        json_escape(patch_id.as_str()),
        json_escape(prior_anchor_bank_digest),
        prior_generation,
        json_escape(request_digest),
        sample_count,
        json_escape(LINEAGE_EDGE_SCHEMA),
        json_escape(weight_id.as_str()),
    )
}

fn compute_lineage_chain_root(
    prior_chain_root: Option<&str>,
    generation: u64,
    prior_anchor_bank_digest: &str,
    anchor_bank_digest: &str,
    lineage_merkle_root: &str,
    cert_blake3: &str,
) -> String {
    let prior = prior_chain_root.unwrap_or("genesis");
    let preimage = format!(
        "{prior}|{generation}|{prior_anchor_bank_digest}|{anchor_bank_digest}|{lineage_merkle_root}|{cert_blake3}"
    );
    domain_hash_hex("frob.wsp.lineage_chain/1", preimage.as_bytes())
}

struct VerifiedGenerationArtifacts {
    manifest_path: PathBuf,
    manifest_blake3: String,
    manifest: GenerationManifest,
    bank_bytes: Vec<u8>,
    bank: AnchorBank,
    cert_bundle_json: String,
}

impl LedgerHead {
    fn check_certificate_binding(
        &self,
        dir: &str,
        verified: &VerifiedGenerationArtifacts,
    ) -> Result<(), WeightsError> {
        let manifest = &verified.manifest;
        let binding = self.cert_index.get(&manifest.cert_blake3);
        if !binding.is_some_and(|entry| {
            entry.generation == manifest.generation
                && entry.generation_dir == dir
                && entry.manifest_blake3 == verified.manifest_blake3
        }) {
            return Err(digest_mismatch(
                "ledger_head.cert_index",
                format!("{} -> {dir}", manifest.cert_blake3),
                binding.map_or("missing", |entry| entry.generation_dir.as_str()),
            ));
        }
        Ok(())
    }
}

fn load_and_verify_generation(
    store_dir: &Path,
    generation_dir: &str,
    expected_manifest_blake3: &str,
    for_promotion: bool,
) -> Result<VerifiedGenerationArtifacts, WeightsError> {
    validate_safe_rel_name(generation_dir, "generation_dir")?;
    let gen_root = store_dir.join("gens").join(generation_dir);
    let manifest_path = gen_root.join("manifest.json");
    let manifest_bytes =
        read_bounded_regular(&manifest_path, MAX_STORE_JSON_BYTES, "generation.manifest")?;
    let observed_manifest_b3 = hash_blob(&manifest_bytes).to_hex();
    if observed_manifest_b3 != expected_manifest_blake3 {
        return Err(digest_mismatch(
            "generation.manifest_blake3",
            expected_manifest_blake3,
            observed_manifest_b3,
        ));
    }
    let manifest = parse_manifest_bytes(&manifest_bytes)?;

    let bank_path = gen_root.join("bank.json");
    let bank_bytes = read_bounded_regular(&bank_path, MAX_STORE_JSON_BYTES, "generation.bank")?;
    let observed_bank_b3 = hash_blob(&bank_bytes).to_hex();
    if observed_bank_b3 != manifest.bank_blake3 {
        return Err(digest_mismatch(
            "generation.bank_blake3",
            &manifest.bank_blake3,
            observed_bank_b3,
        ));
    }
    let bank = parse_anchor_bank_bytes(&bank_bytes, for_promotion)?;
    bank.verify_digest(&manifest.anchor_bank_digest)?;
    if bank.batch_labels.len() != manifest.batch_count || bank.sample_count != manifest.sample_count
    {
        return Err(digest_mismatch(
            "generation.bank_counts",
            format!("{}/{}", manifest.batch_count, manifest.sample_count),
            format!("{}/{}", bank.batch_labels.len(), bank.sample_count),
        ));
    }

    let cert_path = gen_root.join("cert.frobcert");
    let cert_bytes = read_bounded_regular(&cert_path, MAX_STORE_JSON_BYTES, "generation.cert")?;
    let observed_cert_b3 = hash_blob(&cert_bytes).to_hex();
    if observed_cert_b3 != manifest.cert_blake3 {
        return Err(digest_mismatch(
            "generation.cert_blake3",
            &manifest.cert_blake3,
            observed_cert_b3,
        ));
    }
    let cert_bundle_json = String::from_utf8(cert_bytes)
        .map_err(|_| digest_mismatch("generation.cert_utf8", "valid UTF-8", "invalid UTF-8"))?;

    let lineage_path = gen_root.join("lineage.json");
    let lineage_bytes =
        read_bounded_regular(&lineage_path, MAX_STORE_JSON_BYTES, "generation.lineage")?;
    let observed_lineage_b3 = hash_blob(&lineage_bytes).to_hex();
    if observed_lineage_b3 != manifest.lineage_blake3 {
        return Err(digest_mismatch(
            "generation.lineage_blake3",
            &manifest.lineage_blake3,
            observed_lineage_b3,
        ));
    }

    Ok(VerifiedGenerationArtifacts {
        manifest_path,
        manifest_blake3: observed_manifest_b3,
        manifest,
        bank_bytes,
        bank,
        cert_bundle_json,
    })
}

fn load_ledger_head_if_present(store_dir: &Path) -> Result<Option<LedgerHead>, WeightsError> {
    let head_path = store_dir.join("head.json");
    match fs::symlink_metadata(&head_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err(digest_mismatch(
                    "ledger_head",
                    "regular non-symlink head.json",
                    "symlink-or-non-regular",
                ));
            }
            let bytes = read_bounded_regular(&head_path, MAX_STORE_JSON_BYTES, "ledger_head")?;
            Ok(Some(parse_head_bytes(&bytes)?))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(invalid_input(
            "ledger_head",
            &format!("cannot inspect `{}`: {e}", head_path.display()),
        )),
    }
}

/// Open the authoritative `AnchorBank` for `bank_path`.
///
/// - When no committed ledger head exists yet, parses `bank_path` directly (generation `0`).
/// - When a committed ledger head exists, cryptographically verifies `head.json` ->
///   `manifest.json` -> `bank.json`/`cert.frobcert`/`lineage.json`, and checks that
///   `bank_path` matches either `published_bank_file_blake3` (normal) or
///   `prior_bank_file_blake3` (interrupted between publication and mirror rename). Any
///   other external tamper or divergence on `bank_path` is refused with `FROB-REF-503`.
pub fn open_authoritative_bank(
    bank_path: &Path,
    for_promotion: bool,
) -> Result<OpenedBank, WeightsError> {
    let (store_dir, _read_guard) = acquire_store_read_lock(bank_path)?;
    let head = load_ledger_head_if_present(&store_dir)?;
    open_authoritative_bank_locked(bank_path, &store_dir, head.as_ref(), for_promotion)
        .map(|(opened, _)| opened)
}

// Keep the already verified HEAD bytes only when an interrupted mirror needs
// repair. Writers must heal with those bytes, even when replaying an older key.
fn open_authoritative_bank_locked(
    bank_path: &Path,
    store_dir: &Path,
    head: Option<&LedgerHead>,
    for_promotion: bool,
) -> Result<(OpenedBank, Option<Vec<u8>>), WeightsError> {
    let file_bytes = read_bounded_regular(bank_path, MAX_STORE_JSON_BYTES, "anchor_bank")?;
    let file_b3 = hash_blob(&file_bytes).to_hex();

    if let Some(head) = head {
        drop(file_bytes);
        let verified = load_and_verify_generation(
            store_dir,
            &head.generation_dir,
            &head.manifest_blake3,
            for_promotion,
        )?;
        if verified.manifest.generation != head.generation
            || verified.manifest.anchor_bank_digest != head.anchor_bank_digest
            || verified.manifest.prior_anchor_bank_digest != head.prior_anchor_bank_digest
            || verified.manifest.lineage_merkle_root != head.lineage_merkle_root
            || verified.manifest.lineage_chain_root != head.lineage_chain_root
            || verified.manifest.bank_blake3 != head.published_bank_file_blake3
        {
            return Err(digest_mismatch(
                "ledger_head.manifest_consistency",
                &head.anchor_bank_digest,
                &verified.manifest.anchor_bank_digest,
            ));
        }

        head.check_certificate_binding(&head.generation_dir, &verified)?;
        let needs_heal = if file_b3 == head.published_bank_file_blake3 {
            false
        } else if file_b3 == head.prior_bank_file_blake3 {
            true
        } else {
            return Err(digest_mismatch(
                "anchor_bank.mirror_integrity",
                &head.published_bank_file_blake3,
                file_b3,
            ));
        };

        let opened = OpenedBank {
            bank: verified.bank,
            generation: head.generation,
            anchor_bank_digest: head.anchor_bank_digest.clone(),
            prior_anchor_bank_digest: Some(head.prior_anchor_bank_digest.clone()),
            lineage_merkle_root: Some(head.lineage_merkle_root.clone()),
            lineage_chain_root: Some(head.lineage_chain_root.clone()),
            manifest_path: Some(verified.manifest_path),
            manifest_blake3: Some(verified.manifest_blake3),
            bank_file_needs_heal: needs_heal,
        };
        return Ok((opened, needs_heal.then_some(verified.bank_bytes)));
    }

    let bank = parse_anchor_bank_bytes(&file_bytes, for_promotion)?;
    let anchor_bank_digest = bank.digest_hex();
    let opened = OpenedBank {
        bank,
        generation: 0,
        anchor_bank_digest,
        prior_anchor_bank_digest: None,
        lineage_merkle_root: None,
        lineage_chain_root: None,
        manifest_path: None,
        manifest_blake3: None,
        bank_file_needs_heal: false,
    };
    Ok((opened, None))
}

/// Compute a canonical domain-separated BLAKE3 digest for a direct Rust promotion request
/// (covering identity, evaluation receipt, predecessor/pin expectations, and repaired samples).
#[must_use]
pub fn compute_promotion_request_digest(
    patch_id: &PatchId,
    parent_weight_id: &WeightId,
    weight_id: &WeightId,
    eval_receipt_digest: &str,
    expected_parent: Option<&str>,
    pinned_anchor_bank_digest: Option<&str>,
    repaired_mcw_activations: &[Vec<f64>],
) -> String {
    let mut buf = Vec::new();
    let push_str = |b: &mut Vec<u8>, s: &str| {
        b.extend_from_slice(&(s.len() as u64).to_le_bytes());
        b.extend_from_slice(s.as_bytes());
    };
    let push_opt = |b: &mut Vec<u8>, opt: Option<&str>| match opt {
        Some(s) => {
            b.push(1);
            push_str(b, s);
        }
        None => b.push(0),
    };
    push_str(&mut buf, patch_id.as_str());
    push_str(&mut buf, parent_weight_id.as_str());
    push_str(&mut buf, weight_id.as_str());
    push_str(&mut buf, eval_receipt_digest);
    push_opt(&mut buf, expected_parent);
    push_opt(&mut buf, pinned_anchor_bank_digest);
    buf.extend_from_slice(&(repaired_mcw_activations.len() as u64).to_le_bytes());
    for row in repaired_mcw_activations {
        buf.extend_from_slice(&(row.len() as u64).to_le_bytes());
        for &v in row {
            let clean = if v == 0.0 { 0.0 } else { v };
            buf.extend_from_slice(&clean.to_bits().to_le_bytes());
        }
    }
    domain_hash_hex("frob.wsp.promote_request/1", &buf)
}

fn expected_parent_matches(expected: &str, current: &OpenedBank) -> bool {
    if expected == current.anchor_bank_digest {
        return true;
    }
    if expected == format!("gen:{}", current.generation) {
        return true;
    }
    if current
        .lineage_merkle_root
        .as_deref()
        .is_some_and(|r| r == expected)
    {
        return true;
    }
    if current
        .lineage_chain_root
        .as_deref()
        .is_some_and(|r| r == expected)
    {
        return true;
    }
    false
}

/// Validate and atomically commit a promotion generation under the exclusive store lock.
pub fn commit_promotion<F>(
    bank_path: &Path,
    eval_report: &GauntletEvalReport,
    commit_req: &PromotionCommitRequest<'_>,
    build_request: F,
) -> Result<PromotionCommit, WeightsError>
where
    F: FnOnce(&AnchorBank) -> Result<GauntletRequest, WeightsError>,
{
    commit_promotion_with_hook(
        bank_path,
        eval_report,
        commit_req,
        build_request,
        |_| Ok(()),
    )
}

/// Validate and atomically commit a promotion generation under the exclusive store lock,
/// invoking `on_boundary` immediately before and immediately after the atomic `head.json`
/// publication rename.
pub fn commit_promotion_with_hook<F, H>(
    bank_path: &Path,
    eval_report: &GauntletEvalReport,
    commit_req: &PromotionCommitRequest<'_>,
    build_request: F,
    on_boundary: H,
) -> Result<PromotionCommit, WeightsError>
where
    F: FnOnce(&AnchorBank) -> Result<GauntletRequest, WeightsError>,
    H: FnMut(PublishBoundary) -> Result<(), WeightsError>,
{
    let checked = PromotionPipeline::new(bank_path, eval_report, *commit_req).verify_inputs()?;
    match checked.acquire_lock_and_check_predecessor()? {
        LockOutcome::Replayed(commit) => Ok(commit),
        LockOutcome::Ready(locked) => locked
            .execute_and_publish(build_request, on_boundary)
            .map(PublishedGeneration::into_commit),
    }
}

impl<'a> PromotionPipeline<'a, UnverifiedEval> {
    pub fn new(
        bank_path: &'a Path,
        eval_report: &'a GauntletEvalReport,
        commit_req: PromotionCommitRequest<'a>,
    ) -> Self {
        Self {
            bank_path,
            eval_report,
            commit_req,
            state: UnverifiedEval,
        }
    }

    /// Reject malformed reports before creating a ledger or taking a lock.
    /// Full evaluation binding still runs against the locked bank in Stage 5.
    pub fn verify_inputs(self) -> Result<PromotionPipeline<'a, ValidatedEval>, WeightsError> {
        let Self {
            bank_path,
            eval_report,
            commit_req,
            ..
        } = self;
        if !is_lower_hex_64(commit_req.request_digest) {
            return Err(invalid_input(
                "request_digest",
                "expected 64-lowercase-hex BLAKE3 request digest",
            ));
        }
        // Validate bank_path before acquiring lock (refuse symlinks or missing files cleanly).
        let _ = check_regular_no_symlink(bank_path, "anchor_bank")?;
        outside_ledger(bank_path, "anchor_bank")?;
        if eval_report.eval_receipt_digest.trim().is_empty() {
            return Err(invalid_input(
                "eval_receipt_digest",
                "missing evaluation receipt digest",
            ));
        }
        for (field, value) in [
            ("held_out_regression", Some(eval_report.held_out_regression)),
            (
                "detectors.replay_max_abs_diff",
                eval_report.detectors.replay_max_abs_diff,
            ),
            (
                "measured_anchors.max_leakage",
                eval_report
                    .measured_anchors
                    .as_ref()
                    .map(|obs| obs.max_leakage),
            ),
        ] {
            if value.is_some_and(|metric| !metric.is_finite()) {
                return Err(WeightsError::NonFinite {
                    context: field.to_owned(),
                });
            }
        }
        Ok(PromotionPipeline {
            bank_path,
            eval_report,
            commit_req,
            state: ValidatedEval,
        })
    }
}

impl<'a> PromotionPipeline<'a, ValidatedEval> {
    /// Resolve retries before checking the predecessor, since a successful
    /// promotion may itself have advanced that predecessor.
    pub fn acquire_lock_and_check_predecessor(self) -> Result<LockOutcome<'a>, WeightsError> {
        let Self {
            bank_path,
            eval_report,
            commit_req,
            ..
        } = self;
        let (store_dir, guard) = acquire_store_lock(bank_path)?;
        let existing_head = load_ledger_head_if_present(&store_dir)?;
        let (current, heal_bytes) =
            open_authoritative_bank_locked(bank_path, &store_dir, existing_head.as_ref(), true)?;

        // 1. Check idempotency key FIRST under the commit lock so retries of already-committed
        //    operations (including after a crash-after-publish or after a later promotion B)
        //    return the exact immutable generation without a second append, while reusing the
        //    same key with changed inputs refuses with FROB-REF-803.
        if let (Some(key), Some(head)) = (commit_req.idempotency_key, existing_head.as_ref())
            && let Some(entry) = head.idempotency_index.get(key)
        {
            if entry.request_digest != commit_req.request_digest {
                return Err(WeightsError::IdempotencyConflict {
                    key: key.to_owned(),
                    expected_digest: entry.request_digest.clone(),
                    observed_digest: commit_req.request_digest.to_owned(),
                });
            }
            drop(current);
            let replayed = load_and_verify_generation(
                &store_dir,
                &entry.generation_dir,
                &entry.manifest_blake3,
                true,
            )?;
            if replayed.manifest.generation != entry.generation {
                return Err(digest_mismatch(
                    "idempotency_replay.generation",
                    entry.generation.to_string(),
                    replayed.manifest.generation.to_string(),
                ));
            }
            // The mutable index is a locator, not evidence of which bank this
            // request promoted. Check the immutable record before returning a
            // certificate or repairing the mirror.
            let manifest = &replayed.manifest;
            if manifest.idempotency_key.as_deref() != Some(key)
                || manifest.request_digest != commit_req.request_digest
                || manifest.eval_receipt_digest != eval_report.eval_receipt_digest
                || eval_report
                    .measured_anchors
                    .as_ref()
                    .is_some_and(|obs| obs.bank_digest != manifest.prior_anchor_bank_digest)
            {
                return Err(digest_mismatch(
                    "idempotency_replay.request_binding",
                    commit_req.request_digest,
                    &manifest.request_digest,
                ));
            }
            head.check_certificate_binding(&entry.generation_dir, &replayed)?;
            // If `<bank_path>` was left stale after a crash right after the latest HEAD publish,
            // heal `<bank_path>` atomically to the authoritative HEAD's bank (never downgrading!).
            if let Some(bytes) = heal_bytes {
                atomic_write_regular_no_symlink(bank_path, &bytes, "anchor_bank.heal")?;
            }
            return Ok(LockOutcome::Replayed(PromotionCommit {
                replayed: true,
                generation: replayed.manifest.generation,
                patch_id: replayed.manifest.patch_id,
                parent_weight_id: replayed.manifest.parent_weight_id,
                weight_id: replayed.manifest.weight_id,
                prior_anchor_bank_digest: replayed.manifest.prior_anchor_bank_digest,
                anchor_bank_digest: replayed.manifest.anchor_bank_digest,
                lineage_merkle_root: replayed.manifest.lineage_merkle_root,
                lineage_chain_root: replayed.manifest.lineage_chain_root,
                eval_receipt_digest: replayed.manifest.eval_receipt_digest,
                cert_bundle_json: replayed.cert_bundle_json,
                cert_blake3: replayed.manifest.cert_blake3,
                interim: replayed.manifest.interim,
                stages_run: replayed.manifest.stages_run,
                batch_count: replayed.manifest.batch_count,
                sample_count: replayed.manifest.sample_count,
                manifest_path: replayed.manifest_path,
                manifest_blake3: replayed.manifest_blake3,
            }));
        }

        // 2. Predecessor check under the same commit lock (`FROB-REF-804`).
        if let Some(expected) = commit_req.expected_parent
            && !expected_parent_matches(expected, &current)
        {
            return Err(WeightsError::StalePredecessor {
                expected: expected.to_owned(),
                observed: current.anchor_bank_digest,
            });
        }

        // 3. Optional bank pin and eval-measured bank identity checks under the commit lock (`FROB-REF-503`).
        if let Some(pin) = commit_req.pinned_anchor_bank_digest {
            current.bank.verify_digest(pin)?;
        }
        if let Some(obs) = &eval_report.measured_anchors {
            current.bank.verify_digest(&obs.bank_digest)?;
        }

        // Move only the head fields needed for publication. Neither the bank
        // nor its growing indexes need to be cloned or boxed across the transition.
        let (published_bank_file_blake3, idempotency_index, cert_index) = existing_head
            .map(|head| {
                (
                    Some(head.published_bank_file_blake3),
                    head.idempotency_index,
                    head.cert_index,
                )
            })
            .unwrap_or_default();
        Ok(LockOutcome::Ready(PromotionPipeline {
            bank_path,
            eval_report,
            commit_req,
            state: LockedPromotion {
                guard,
                store_dir,
                bank: current.bank,
                generation: current.generation,
                chain_root: current.lineage_chain_root,
                published_bank_file_blake3,
                idempotency_index,
                cert_index,
                heal_bytes,
            },
        }))
    }
}

impl PromotionPipeline<'_, LockedPromotion> {
    /// Consume the locked snapshot. The guard spans both boundary callbacks,
    /// the atomic head rename, and the subsequent mirror write.
    pub fn execute_and_publish<F, H>(
        self,
        build_request: F,
        mut on_boundary: H,
    ) -> Result<PublishedGeneration, WeightsError>
    where
        F: FnOnce(&AnchorBank) -> Result<GauntletRequest, WeightsError>,
        H: FnMut(PublishBoundary) -> Result<(), WeightsError>,
    {
        let Self {
            bank_path,
            eval_report,
            commit_req,
            state,
        } = self;
        let LockedPromotion {
            guard: _lock_guard,
            store_dir,
            bank: mut next_bank,
            generation,
            chain_root,
            published_bank_file_blake3,
            mut idempotency_index,
            mut cert_index,
            heal_bytes,
        } = state;

        // 4. Build the gauntlet request against the locked authoritative bank and run Stage 5.
        let greq = build_request(&next_bank)?;
        let promo = promote_gauntlet(
            &greq,
            eval_report,
            &mut next_bank,
            commit_req.repaired_mcw_activations,
        )?;

        // An empty repair can reproduce identical certificate bytes under another key.
        // A retry already returned above. A new operation must never redirect an
        // issued certificate to a different manifest, even if the bank is unchanged.
        if let Some(prior) = cert_index.get(&promo.cert_blake3) {
            return Err(invalid_input(
                "idempotency_key",
                &format!(
                    "certificate already belongs to generation {}. Retry with the original operation key",
                    prior.generation
                ),
            ));
        }

        // 5. Serialize the cumulative bank and self-verify lossless round-trip BEFORE writing head.
        let bank_json = serialize_anchor_bank_json(&next_bank)?;
        let rebuilt = parse_anchor_bank_bytes(bank_json.as_bytes(), true)?;
        rebuilt.verify_digest(&promo.anchor_bank_digest)?;
        if rebuilt != next_bank {
            return Err(digest_mismatch(
                "anchor_bank.roundtrip",
                &promo.anchor_bank_digest,
                rebuilt.digest_hex(),
            ));
        }

        drop(rebuilt);
        let next_generation = generation
            .checked_add(1)
            .ok_or_else(|| invalid_input("generation", "generation counter overflow"))?;
        // The mirror will contain the previously published bank at the publication
        // boundary, even if it still needs healing after a crash.
        let prior_bank_file_blake3 = match published_bank_file_blake3 {
            Some(digest) => digest,
            None => hash_blob(&read_bounded_regular(
                bank_path,
                MAX_STORE_JSON_BYTES,
                "anchor_bank",
            )?)
            .to_hex(),
        };

        let bank_blake3 = hash_blob(bank_json.as_bytes()).to_hex();
        let cert_blake3 = promo.cert_blake3.clone();
        let lineage_chain_root = compute_lineage_chain_root(
            chain_root.as_deref(),
            next_generation,
            &promo.prior_anchor_bank_digest,
            &promo.anchor_bank_digest,
            &promo.lineage_merkle_root,
            &cert_blake3,
        );
        let lineage_json = serialize_lineage_edge_json(
            next_generation,
            generation,
            &promo.prior_anchor_bank_digest,
            &promo.anchor_bank_digest,
            &promo.parent_weight_id,
            &promo.weight_id,
            &promo.patch_id,
            &promo.eval_receipt_digest,
            &promo.lineage_merkle_root,
            chain_root.as_deref(),
            &lineage_chain_root,
            &cert_blake3,
            commit_req.idempotency_key,
            commit_req.request_digest,
            next_bank.batch_labels.len(),
            next_bank.sample_count,
            commit_req.repaired_mcw_activations.len(),
        );
        let lineage_blake3 = hash_blob(lineage_json.as_bytes()).to_hex();

        let manifest = GenerationManifest {
            generation: next_generation,
            prior_generation: generation,
            patch_id: promo.patch_id.clone(),
            parent_weight_id: promo.parent_weight_id.clone(),
            weight_id: promo.weight_id.clone(),
            prior_anchor_bank_digest: promo.prior_anchor_bank_digest.clone(),
            anchor_bank_digest: promo.anchor_bank_digest.clone(),
            lineage_merkle_root: promo.lineage_merkle_root.clone(),
            lineage_chain_root: lineage_chain_root.clone(),
            eval_receipt_digest: promo.eval_receipt_digest.clone(),
            bank_blake3: bank_blake3.clone(),
            cert_blake3: cert_blake3.clone(),
            lineage_blake3,
            idempotency_key: commit_req.idempotency_key.map(str::to_owned),
            request_digest: commit_req.request_digest.to_owned(),
            interim: promo.interim,
            stages_run: promo.stages.len(),
            batch_count: next_bank.batch_labels.len(),
            sample_count: next_bank.sample_count,
        };
        let manifest_json = serialize_manifest_json(&manifest);
        let manifest_blake3 = hash_blob(manifest_json.as_bytes()).to_hex();

        // 6. Build the complete next head before making any generation files.
        let post_prefix = &promo.anchor_bank_digest[..16];
        let generation_dir = format!("g{next_generation:06}-{post_prefix}-{:016x}", next_nonce());
        if let Some(key) = commit_req.idempotency_key {
            idempotency_index.insert(
                key.to_owned(),
                IdempotencyEntry {
                    request_digest: commit_req.request_digest.to_owned(),
                    generation: next_generation,
                    generation_dir: generation_dir.clone(),
                    manifest_blake3: manifest_blake3.clone(),
                },
            );
        }
        cert_index.insert(
            cert_blake3.clone(),
            GenerationRef {
                generation: next_generation,
                generation_dir: generation_dir.clone(),
                manifest_blake3: manifest_blake3.clone(),
            },
        );

        let next_head = LedgerHead {
            generation: next_generation,
            anchor_bank_digest: promo.anchor_bank_digest.clone(),
            prior_anchor_bank_digest: promo.prior_anchor_bank_digest.clone(),
            lineage_merkle_root: promo.lineage_merkle_root.clone(),
            lineage_chain_root: lineage_chain_root.clone(),
            generation_dir,
            manifest_blake3: manifest_blake3.clone(),
            published_bank_file_blake3: bank_blake3,
            prior_bank_file_blake3,
            idempotency_index,
            cert_index,
        };
        let head_json = serialize_head_json(&next_head);
        // The two indexes grow on every promotion, even for a fixed-size bank.
        // Publishing an unreadable head would strand all prior generations.
        check_publication_size("ledger_head", head_json.len())?;
        let files = [
            ("bank.json", bank_json.as_bytes(), "generation.bank"),
            (
                "cert.frobcert",
                promo.cert_bundle_json.as_bytes(),
                "generation.cert",
            ),
            (
                "lineage.json",
                lineage_json.as_bytes(),
                "generation.lineage",
            ),
            (
                "manifest.json",
                manifest_json.as_bytes(),
                "generation.manifest",
            ),
        ];
        for (_, bytes, context) in files {
            check_publication_size(context, bytes.len())?;
        }

        // 7. Heal only after validation, then sync the immutable generation before
        // staging the new head. A crash before publication still leaves the old head.
        if let Some(bytes) = heal_bytes {
            atomic_write_regular_no_symlink(bank_path, &bytes, "anchor_bank.heal")?;
        }
        let gens_dir = store_dir.join("gens");
        ensure_dir_no_symlink(&gens_dir, "store.gens")?;
        let gen_root = gens_dir.join(&next_head.generation_dir);
        fs::create_dir(&gen_root).map_err(|e| {
            invalid_input(
                "store.generation_dir",
                &format!("failed to create `{}`: {e}", gen_root.display()),
            )
        })?;
        for (name, bytes, context) in files {
            write_new_file_synced(&gen_root.join(name), bytes, context)?;
        }
        let manifest_path = gen_root.join("manifest.json");
        sync_dir_best_effort(&gen_root, "store.generation_dir")?;
        sync_dir_best_effort(&gens_dir, "store.gens")?;

        let head_tmp = store_dir.join(format!(
            ".head.tmp.{}.{:016x}",
            std::process::id(),
            next_nonce()
        ));
        write_new_file_synced(&head_tmp, head_json.as_bytes(), "ledger_head.tmp")?;

        // 8. Pre-publication boundary hook.
        on_boundary(PublishBoundary::BeforePublish)?;

        // 9. Single atomic publication boundary (`head.json`).
        let head_path = store_dir.join("head.json");
        fs::rename(&head_tmp, &head_path).map_err(|e| {
            invalid_input(
                "ledger_head.publish",
                &format!(
                    "failed to atomically publish `{}` -> `{}`: {e}",
                    head_tmp.display(),
                    head_path.display()
                ),
            )
        })?;
        sync_dir_best_effort(&store_dir, "store_dir")?;

        // 10. Post-publication boundary hook (head.json is published; `<bank_path>` mirror not yet updated).
        on_boundary(PublishBoundary::AfterPublish)?;

        // 11. Atomically mirror canonical `bank.json` onto `<bank_path>` (never truncates in place).
        atomic_write_regular_no_symlink(bank_path, bank_json.as_bytes(), "anchor_bank.publish")?;

        Ok(PublishedGeneration(PromotionCommit {
            replayed: false,
            generation: next_generation,
            patch_id: promo.patch_id,
            parent_weight_id: promo.parent_weight_id,
            weight_id: promo.weight_id,
            prior_anchor_bank_digest: promo.prior_anchor_bank_digest,
            anchor_bank_digest: promo.anchor_bank_digest,
            lineage_merkle_root: promo.lineage_merkle_root,
            lineage_chain_root,
            eval_receipt_digest: promo.eval_receipt_digest,
            cert_bundle_json: promo.cert_bundle_json,
            cert_blake3,
            interim: promo.interim,
            stages_run: promo.stages.len(),
            batch_count: next_bank.batch_labels.len(),
            sample_count: next_bank.sample_count,
            manifest_path,
            manifest_blake3,
        }))
    }
}

/// Resolve an already-returned `.frobcert` bundle back to its exact immutable committed
/// generation in the co-located ledger, verifying every artifact digest and byte-for-byte
/// certificate identity.
pub fn resolve_certificate_generation(
    bank_path: &Path,
    cert_bytes: &[u8],
) -> Result<ResolvedGeneration, WeightsError> {
    let cert_blake3 = hash_blob(cert_bytes).to_hex();
    let (store_dir, _read_guard) = acquire_store_read_lock(bank_path)?;
    let head = load_ledger_head_if_present(&store_dir)?.ok_or_else(|| {
        digest_mismatch(
            "resolve_certificate_generation.head",
            "committed ledger head",
            "missing",
        )
    })?;
    let gref = head.cert_index.get(&cert_blake3).ok_or_else(|| {
        digest_mismatch(
            "resolve_certificate_generation.cert_index",
            &cert_blake3,
            "not-found",
        )
    })?;
    let art = load_and_verify_generation(
        &store_dir,
        &gref.generation_dir,
        &gref.manifest_blake3,
        true,
    )?;
    if art.manifest.generation != gref.generation {
        return Err(digest_mismatch(
            "resolve_certificate_generation.generation",
            gref.generation.to_string(),
            art.manifest.generation.to_string(),
        ));
    }
    if art.cert_bundle_json.as_bytes() != cert_bytes {
        return Err(digest_mismatch(
            "resolve_certificate_generation.cert_bytes",
            &cert_blake3,
            hash_blob(art.cert_bundle_json.as_bytes()).to_hex(),
        ));
    }
    Ok(ResolvedGeneration {
        generation: art.manifest.generation,
        manifest_path: art.manifest_path,
        manifest_blake3: art.manifest_blake3,
        bank: art.bank,
        prior_anchor_bank_digest: art.manifest.prior_anchor_bank_digest,
        anchor_bank_digest: art.manifest.anchor_bank_digest,
        lineage_merkle_root: art.manifest.lineage_merkle_root,
        lineage_chain_root: art.manifest.lineage_chain_root,
        patch_id: art.manifest.patch_id,
        parent_weight_id: art.manifest.parent_weight_id,
        weight_id: art.manifest.weight_id,
        eval_receipt_digest: art.manifest.eval_receipt_digest,
        cert_blake3: art.manifest.cert_blake3,
        cert_bundle_json: art.cert_bundle_json,
        idempotency_key: art.manifest.idempotency_key,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Barrier};
    use std::thread;

    use super::*;
    use crate::TensorDtype;
    use crate::gauntlet::{PairedOutcome, evaluate_gauntlet};
    use crate::linalg::Matrix;
    use crate::operators::{EditTargetScope, PatchContext, SurgicalOperator, apply_surgical_patch};
    use crate::safetensors::{SafeTensorsArchive, TensorData};
    use crate::xray::{Activation, DenseLayer};

    fn test_scratch_dir(label: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!(
            "frob_weights_store_{label}_{}_{:016x}",
            std::process::id(),
            next_nonce()
        ));
        fs::create_dir_all(&base).unwrap();
        base
    }

    fn archive_2x2(vals: &[f64]) -> SafeTensorsArchive {
        let mut tensors = BTreeMap::new();
        tensors.insert(
            "head.weight".to_owned(),
            TensorData::from_f64(vec![2, 2], vals, TensorDtype::F64).unwrap(),
        );
        tensors.insert(
            "head.bias".to_owned(),
            TensorData::from_f64(vec![2], &[0.0, 0.0], TensorDtype::F64).unwrap(),
        );
        SafeTensorsArchive {
            metadata: BTreeMap::new(),
            tensors,
        }
    }

    fn passing_request(
        parent: &SafeTensorsArchive,
        patched: &SafeTensorsArchive,
        patch_hex_byte: char,
        sealed_hex_byte: char,
        bank: Option<&AnchorBank>,
    ) -> GauntletRequest {
        let w = patched.tensors.get("head.weight").unwrap();
        let layer = DenseLayer {
            name: "head.weight".to_owned(),
            weight: Matrix::from_vec(2, 2, w.to_f64_vec().unwrap()).unwrap(),
            bias: vec![0.0, 0.0],
            activation: Activation::Linear,
        };
        let mut req = GauntletRequest {
            parent_weight_id: parent.compute_weight_id(),
            patched_weight_id: patched.compute_weight_id(),
            patch_id: PatchId::from_hex_str(&patch_hex_byte.to_string().repeat(64)).unwrap(),
            suite: "unit-durable-store".to_owned(),
            params_total: 256,
            params_modified: 1,
            edit_dof: 1,
            params_appended: 0,
            max_edit_dof_ratio: 0.25,
            max_params_appended: 64,
            ulp_fidelity_ratio: 0.99,
            anchor_leakage: 0.0,
            measured_anchors: None,
            paired_replay: None,
            eps_leak: 0.5,
            symmetry_defect: 0.0,
            eps_sym: 0.05,
            alpha_den: 20,
            max_regression: 0.05,
            paired_outcomes: (0..12)
                .map(|_| PairedOutcome {
                    baseline_error: 0.85,
                    patched_error: 0.10,
                })
                .collect(),
            held_out_outcomes: (0..10)
                .map(|_| PairedOutcome {
                    baseline_error: 0.50,
                    patched_error: 0.15,
                })
                .collect(),
            cosmetic_twin_margins: vec![0.9, 0.85],
            physical_safe_margins: vec![-0.4, -0.5],
            trigger_threshold: 0.5,
            replay_layer: Some(layer),
            replay_probe: vec![0.25, -0.5],
            sealed_held_out_digest: sealed_hex_byte.to_string().repeat(64),
        };
        if let Some(b) = bank {
            req.measure_anchors(parent, patched, b).unwrap();
        }
        req
    }

    #[test]
    fn pipeline_rejects_bad_inputs_before_creating_a_store() {
        let dir = test_scratch_dir("pipeline_inputs");
        let path = dir.join("bank.json");
        fs::write(&path, r#"{"dim":2,"samples":[[1.0,0.0]]}"#).unwrap();
        let parent = archive_2x2(&[1.0, 0.0, 0.0, 1.0]);
        let patched = archive_2x2(&[1.0, 0.0, 0.0, 1.25]);
        let bank = open_authoritative_bank(&path, false).unwrap().bank;
        let req = passing_request(&parent, &patched, 'a', '1', Some(&bank));
        let eval = evaluate_gauntlet(&req).unwrap();
        let digest = compute_promotion_request_digest(
            &req.patch_id,
            &req.parent_weight_id,
            &req.patched_weight_id,
            &eval.eval_receipt_digest,
            None,
            None,
            &[],
        );
        let input = PromotionCommitRequest {
            idempotency_key: None,
            request_digest: &digest,
            expected_parent: None,
            pinned_anchor_bank_digest: None,
            repaired_mcw_activations: &[],
        };
        let ledger = store_dir_for_bank(&path).unwrap();
        let reject =
            |file: &Path, report: &GauntletEvalReport, request: PromotionCommitRequest<'_>| {
                let error = PromotionPipeline::new(file, report, request)
                    .verify_inputs()
                    .err()
                    .unwrap();
                assert_eq!(error.refusal_code(), "FROB-REF-802");
                assert!(!ledger.try_exists().unwrap());
                match error {
                    WeightsError::InvalidStoreInput { context, .. }
                    | WeightsError::NonFinite { context } => context,
                    other => panic!("unexpected input error: {other:?}"),
                }
            };
        assert_eq!(
            reject(
                &path,
                &eval,
                PromotionCommitRequest {
                    request_digest: "BAD",
                    ..input
                }
            ),
            "request_digest"
        );
        let mut broken = eval.clone();
        broken.eval_receipt_digest.clear();
        assert_eq!(reject(&path, &broken, input), "eval_receipt_digest");
        broken = eval.clone();
        broken.held_out_regression = f64::NAN;
        assert_eq!(reject(&path, &broken, input), "held_out_regression");
        broken = eval.clone();
        broken.detectors.replay_max_abs_diff = Some(f64::INFINITY);
        assert_eq!(
            reject(&path, &broken, input),
            "detectors.replay_max_abs_diff"
        );
        broken = eval.clone();
        broken.measured_anchors.as_mut().unwrap().max_leakage = f64::NEG_INFINITY;
        assert_eq!(
            reject(&path, &broken, input),
            "measured_anchors.max_leakage"
        );
        assert_eq!(reject(&dir, &eval, input), "anchor_bank");
        let reserved = dir.join(".other.wsp-ledger");
        fs::create_dir(&reserved).unwrap();
        let nested = reserved.join("bank.json");
        fs::copy(&path, &nested).unwrap();
        assert_eq!(reject(&nested, &eval, input), "anchor_bank");
        #[cfg(unix)]
        {
            let alias = dir.join("link.json");
            std::os::unix::fs::symlink(&path, &alias).unwrap();
            assert_eq!(reject(&alias, &eval, input), "anchor_bank");
        }
        assert!(
            PromotionPipeline::new(&path, &eval, input)
                .verify_inputs()
                .is_ok()
        );
        assert!(!ledger.try_exists().unwrap());
    }

    #[test]
    fn pipeline_consumes_the_lock_replays_and_refuses_conflicts() {
        let path = test_scratch_dir("pipeline_publish").join("bank.json");
        fs::write(&path, r#"{"dim":2,"samples":[[1.0,0.0]]}"#).unwrap();
        let parent = archive_2x2(&[1.0, 0.0, 0.0, 1.0]);
        let patched = archive_2x2(&[1.0, 0.0, 0.0, 1.25]);
        let initial = open_authoritative_bank(&path, false).unwrap();
        let req = passing_request(&parent, &patched, 'a', '1', Some(&initial.bank));
        let eval = evaluate_gauntlet(&req).unwrap();
        let samples = [vec![0.0, 1.0]];
        let pin = initial.anchor_bank_digest.as_str();
        let digest_for = |expected, pinned| {
            compute_promotion_request_digest(
                &req.patch_id,
                &req.parent_weight_id,
                &req.patched_weight_id,
                &eval.eval_receipt_digest,
                expected,
                pinned,
                &samples,
            )
        };
        let digest = digest_for(Some(pin), Some(pin));
        let input = PromotionCommitRequest {
            idempotency_key: Some("first"),
            request_digest: &digest,
            expected_parent: Some(pin),
            pinned_anchor_bank_digest: Some(pin),
            repaired_mcw_activations: &samples,
        };
        let lock = |candidate| {
            PromotionPipeline::new(&path, &eval, candidate)
                .verify_inputs()
                .unwrap()
                .acquire_lock_and_check_predecessor()
        };
        let rw = get_process_rwlock(store_lock_key(&path).unwrap().1);
        let fresh = || match lock(input).unwrap() {
            LockOutcome::Ready(locked) => locked,
            LockOutcome::Replayed(_) => panic!("unexpected replay before publication"),
        };
        let abandoned = fresh();
        assert!(rw.try_read().is_err());
        drop(abandoned);
        assert!(rw.try_read().is_ok());
        let mut boundaries = Vec::new();
        let commit = fresh()
            .execute_and_publish(
                |bank| {
                    assert!(rw.try_read().is_err());
                    assert_eq!(bank, &initial.bank);
                    Ok(passing_request(&parent, &patched, 'a', '1', Some(bank)))
                },
                |boundary| {
                    assert!(rw.try_read().is_err());
                    boundaries.push(boundary);
                    Ok(())
                },
            )
            .unwrap()
            .into_commit();
        assert_eq!(
            boundaries,
            [
                PublishBoundary::BeforePublish,
                PublishBoundary::AfterPublish
            ]
        );
        assert!(rw.try_read().is_ok());
        assert_eq!(
            (commit.generation, commit.sample_count, commit.replayed),
            (1, 2, false)
        );

        let LockOutcome::Replayed(replay) = lock(input).unwrap() else {
            panic!("original request must replay before checking its now-stale parent");
        };
        assert_eq!(
            replay,
            PromotionCommit {
                replayed: true,
                ..commit
            }
        );
        let unpinned = digest_for(None, None);
        let changed = PromotionCommitRequest {
            request_digest: &unpinned,
            expected_parent: None,
            pinned_anchor_bank_digest: None,
            ..input
        };
        let refuse = |candidate, code: &str| {
            let error = lock(candidate).err().unwrap();
            assert_eq!(error.refusal_code(), code);
            assert!(rw.try_read().is_ok());
        };
        refuse(changed, "FROB-REF-803");
        refuse(
            PromotionCommitRequest {
                idempotency_key: Some("next"),
                ..input
            },
            "FROB-REF-804",
        );
        let pinned = digest_for(None, Some(pin));
        refuse(
            PromotionCommitRequest {
                idempotency_key: None,
                request_digest: &pinned,
                expected_parent: None,
                ..input
            },
            "FROB-REF-503",
        );
        // No explicit pin. The measured evaluation still names the initial bank.
        refuse(
            PromotionCommitRequest {
                idempotency_key: None,
                ..changed
            },
            "FROB-REF-503",
        );
        assert_eq!(open_authoritative_bank(&path, false).unwrap().generation, 1);
    }

    #[test]
    fn pipeline_interruption_releases_lock_and_recovers_once() {
        let parent = archive_2x2(&[1.0, 0.0, 0.0, 1.0]);
        let patched = archive_2x2(&[1.0, 0.0, 0.0, 1.25]);
        for stop in [
            PublishBoundary::BeforePublish,
            PublishBoundary::AfterPublish,
        ] {
            let path = test_scratch_dir("pipeline_interrupt").join("bank.json");
            fs::write(&path, r#"{"dim":2,"samples":[[1.0,0.0]]}"#).unwrap();
            let initial = open_authoritative_bank(&path, false).unwrap();
            let req = passing_request(&parent, &patched, 'e', '5', Some(&initial.bank));
            let eval = evaluate_gauntlet(&req).unwrap();
            let samples = [vec![0.0, 1.0]];
            let digest = compute_promotion_request_digest(
                &req.patch_id,
                &req.parent_weight_id,
                &req.patched_weight_id,
                &eval.eval_receipt_digest,
                Some("gen:0"),
                None,
                &samples,
            );
            let attempt = || {
                PromotionPipeline::new(
                    &path,
                    &eval,
                    PromotionCommitRequest {
                        idempotency_key: Some("resume"),
                        request_digest: &digest,
                        expected_parent: Some("gen:0"),
                        pinned_anchor_bank_digest: None,
                        repaired_mcw_activations: &samples,
                    },
                )
                .verify_inputs()
                .unwrap()
                .acquire_lock_and_check_predecessor()
                .unwrap()
            };
            let build =
                |bank: &AnchorBank| Ok(passing_request(&parent, &patched, 'e', '5', Some(bank)));
            let LockOutcome::Ready(locked) = attempt() else {
                panic!("no prior generation")
            };
            let result = locked.execute_and_publish(build, |here| {
                if here == stop {
                    return Err(invalid_input("interrupt", "boundary fault"));
                }
                Ok(())
            });
            assert!(
                matches!(result, Err(WeightsError::InvalidStoreInput {context, ..}) if context == "interrupt")
            );
            let published = stop == PublishBoundary::AfterPublish;
            let seen = open_authoritative_bank(&path, false).unwrap();
            assert_eq!(seen.generation, u64::from(published));
            assert_eq!(seen.bank_file_needs_heal, published);
            let recovered = match attempt() {
                LockOutcome::Ready(next) => next
                    .execute_and_publish(build, |_| Ok(()))
                    .unwrap()
                    .into_commit(),
                LockOutcome::Replayed(done) => done,
            };
            assert_eq!(recovered.replayed, published);
            let healed = open_authoritative_bank(&path, false).unwrap();
            assert_eq!(healed.generation, 1);
            assert_eq!(healed.bank.sample_count, 2);
            assert!(!healed.bank_file_needs_heal);
            assert_eq!(healed.anchor_bank_digest, recovered.anchor_bank_digest);
        }
    }

    #[test]
    fn roundtrip_preserves_all_batches_old_labels_empty_batches_and_exact_floats() {
        let mut bank = AnchorBank::new(2);
        bank.push_batch(
            "legacy-nominal",
            &[vec![1.0, -0.0], vec![f64::from_bits(1), 1e-200]],
        )
        .unwrap();
        bank.push_batch("empty-boundary", &[]).unwrap();
        bank.push_batch(
            "legacy-nominal",
            &[vec![1.0 / 3.0, 1.797_693_134_862_315_7e308]],
        )
        .unwrap();
        bank.push_batch("wp:patch-a", &[vec![0.0, 1.0]]).unwrap();

        let expected_digest = bank.digest_hex();
        let json = serialize_anchor_bank_json(&bank).unwrap();
        let rebuilt = parse_anchor_bank_bytes(json.as_bytes(), false).unwrap();

        assert_eq!(rebuilt.dim, 2);
        assert_eq!(rebuilt.batch_labels, bank.batch_labels);
        assert_eq!(rebuilt.batch_lengths(), bank.batch_lengths());
        assert_eq!(rebuilt.samples().len(), bank.samples().len());
        for (got, want) in rebuilt.samples().iter().zip(bank.samples().iter()) {
            for (&g, &w) in got.iter().zip(want.iter()) {
                let clean_w = if w == 0.0 { 0.0 } else { w };
                assert_eq!(g.to_bits(), clean_w.to_bits());
            }
        }
        rebuilt.verify_digest(&expected_digest).unwrap();
    }

    #[test]
    fn bad_vector_mid_batch_is_rejected_without_mutating_persisted_bank() {
        let dir = test_scratch_dir("bad_mid_batch");
        let bank_path = dir.join("anchor_bank.json");
        fs::write(&bank_path, r#"{"dim":2,"samples":[[1.0,0.0]]}"#).unwrap();

        let parent = archive_2x2(&[1.0, 0.0, 0.0, 1.0]);
        let patched = archive_2x2(&[1.0, 0.0, 0.0, 1.25]);
        let opened0 = open_authoritative_bank(&bank_path, false).unwrap();
        let req0 = passing_request(&parent, &patched, 'a', '1', Some(&opened0.bank));
        let eval0 = evaluate_gauntlet(&req0).unwrap();

        // Mid-batch non-finite value AND mid-batch wrong dimension must both fail atomically.
        for (label, bad_batch) in [
            ("non_finite", vec![vec![0.0, 1.0], vec![f64::NAN, 0.5]]),
            ("wrong_dim", vec![vec![0.0, 1.0], vec![0.5, 0.5, 0.5]]),
        ] {
            let rdig = compute_promotion_request_digest(
                &req0.patch_id,
                &req0.parent_weight_id,
                &req0.patched_weight_id,
                &eval0.eval_receipt_digest,
                Some(&opened0.anchor_bank_digest),
                Some(&opened0.anchor_bank_digest),
                &bad_batch,
            );
            let err = commit_promotion(
                &bank_path,
                &eval0,
                &PromotionCommitRequest {
                    idempotency_key: Some(label),
                    request_digest: &rdig,
                    expected_parent: Some(&opened0.anchor_bank_digest),
                    pinned_anchor_bank_digest: Some(&opened0.anchor_bank_digest),
                    repaired_mcw_activations: &bad_batch,
                },
                |b| Ok(passing_request(&parent, &patched, 'a', '1', Some(b))),
            )
            .unwrap_err();
            assert_eq!(err.refusal_code(), "FROB-REF-802", "{label}: {err}");
            let after = open_authoritative_bank(&bank_path, false).unwrap();
            assert_eq!(after.generation, 0);
            assert_eq!(after.anchor_bank_digest, opened0.anchor_bank_digest);
            assert_eq!(after.bank.sample_count, 1);
            assert_eq!(after.bank.batch_labels, vec!["initial".to_owned()]);
        }
    }

    #[test]
    fn minimal_exact_unit_case_persists_and_blocks_undoing_edit_after_reopen() {
        // Minimal exact unit case from frob-hcz7d:
        // Initial bank: [(1, 0)]. Promote A adding [(0, 1)].
        // Eventual projected row delta (0, 1) has exact 0.0 leakage on bank 0 and exact 1.0
        // leakage on cumulative bank 1, cleanly separated by tolerance 1/2 (0.5).
        let dir = test_scratch_dir("minimal_exact");
        let bank_path = dir.join("anchor_bank.json");
        fs::write(&bank_path, r#"{"dim":2,"samples":[[1.0,0.0]]}"#).unwrap();

        let base = archive_2x2(&[1.0, 0.0, 0.0, 1.0]);
        let patched_a = archive_2x2(&[1.0, 0.0, 0.0, 1.25]);

        // Candidate edit with raw delta (0, 2) and tikhonov_lambda = 0.5:
        // - On bank 0: C_0 = diag(1, 0), P_0.5 = diag(1/3, 1) -> eventual delta (0, 2),
        //   leakage on (1, 0) = exact 0.0 <= 0.5 (passes!).
        // - On cumulative bank 1: C_1 = diag(1/2, 1/2), P_0.5 = diag(1/2, 1/2) ->
        //   eventual delta after all projections = exact (0, 1),
        //   leakage on (0, 1) = exact 1.0 > 0.5 (FROB-REF-505!).
        let undoing_op = SurgicalOperator::RankKCausalEdit {
            tensor: "head.weight".to_owned(),
            u: Matrix::from_vec(2, 1, vec![1.0, 0.0]).unwrap(),
            sigma: vec![2.0],
            v: Matrix::from_vec(2, 1, vec![0.0, 1.0]).unwrap(),
        };

        let bank0 = open_authoritative_bank(&bank_path, false).unwrap();
        let ctx0 = PatchContext {
            target_scope: EditTargetScope::ActionHead,
            kill_wsp_brick_active: false,
            anchor_bank: Some(&bank0.bank),
            tikhonov_lambda: 0.5,
            max_anchor_leakage: 0.5,
            symmetry: None,
            dormancy_receipt: None,
            cosmetic_failure_twins: None,
            physical_safe_twins: None,
            min_cosmetic_margin: 0.05,
        };
        let (_, wp0) = apply_surgical_patch(&base, &undoing_op, &ctx0).unwrap();
        assert_eq!(wp0.max_anchor_leakage, 0.0);

        // Promote A adding [(0, 1)].
        let mcw_a = vec![vec![0.0, 1.0]];
        let req_a = passing_request(&base, &patched_a, 'a', '1', Some(&bank0.bank));
        let eval_a = evaluate_gauntlet(&req_a).unwrap();
        let rdig_a = compute_promotion_request_digest(
            &req_a.patch_id,
            &req_a.parent_weight_id,
            &req_a.patched_weight_id,
            &eval_a.eval_receipt_digest,
            Some(&bank0.anchor_bank_digest),
            Some(&bank0.anchor_bank_digest),
            &mcw_a,
        );
        let commit_a = commit_promotion(
            &bank_path,
            &eval_a,
            &PromotionCommitRequest {
                idempotency_key: Some("promo-a"),
                request_digest: &rdig_a,
                expected_parent: Some(&bank0.anchor_bank_digest),
                pinned_anchor_bank_digest: Some(&bank0.anchor_bank_digest),
                repaired_mcw_activations: &mcw_a,
            },
            |b| Ok(passing_request(&base, &patched_a, 'a', '1', Some(b))),
        )
        .unwrap();
        assert!(!commit_a.replayed);
        assert_eq!(commit_a.generation, 1);
        assert_eq!(commit_a.prior_anchor_bank_digest, bank0.anchor_bank_digest);
        assert_eq!(commit_a.batch_count, 2);
        assert_eq!(commit_a.sample_count, 2);

        // Fresh reopen from disk sees cumulative bank with both batches and exact digests.
        let bank1 = open_authoritative_bank(&bank_path, false).unwrap();
        assert_eq!(bank1.generation, 1);
        assert_eq!(bank1.anchor_bank_digest, commit_a.anchor_bank_digest);
        assert_eq!(
            bank1.bank.batch_labels,
            vec!["initial".to_owned(), req_a.patch_id.as_str().to_owned()]
        );
        assert_eq!(bank1.bank.batch_lengths(), &[1, 1]);
        assert_eq!(bank1.bank.samples(), &[vec![1.0, 0.0], vec![0.0, 1.0]]);

        // Reapplying the exact same undoing candidate against the reopened bank now has exact
        // eventual delta (0, 1) and exact unit leakage 1.0 > 0.5 -> FROB-REF-505!
        let ctx1 = PatchContext {
            anchor_bank: Some(&bank1.bank),
            ..ctx0
        };
        let err = apply_surgical_patch(&patched_a, &undoing_op, &ctx1).unwrap_err();
        assert_eq!(
            err,
            WeightsError::AnchorLeakageExceeded {
                observed: 1.0,
                required: 0.5,
            }
        );

        // Already-returned certificate resolves to the exact immutable generation 1.
        let resolved =
            resolve_certificate_generation(&bank_path, commit_a.cert_bundle_json.as_bytes())
                .unwrap();
        assert_eq!(resolved.generation, 1);
        assert_eq!(resolved.manifest_blake3, commit_a.manifest_blake3);
        assert_eq!(resolved.anchor_bank_digest, commit_a.anchor_bank_digest);
        assert_eq!(resolved.cert_blake3, commit_a.cert_blake3);
        assert_eq!(resolved.bank, bank1.bank);
    }

    #[test]
    fn publication_respects_the_reopen_limit_including_the_head() {
        assert_eq!(MAX_STORE_JSON_BYTES, Limits::default().max_bytes);
        check_publication_size("ledger_head", MAX_STORE_JSON_BYTES).unwrap();
        let err = check_publication_size("ledger_head", MAX_STORE_JSON_BYTES + 1).unwrap_err();
        assert!(matches!(err, WeightsError::InvalidStoreInput {context, ..}
            if context == "ledger_head"));
    }

    #[test]
    fn unchanged_bank_cannot_redirect_an_issued_certificate() {
        let dir = test_scratch_dir("certificate_binding");
        let bank_path = dir.join("anchor_bank.json");
        fs::write(&bank_path, r#"{"dim":2,"samples":[[1.0,0.0]]}"#).unwrap();
        let base = archive_2x2(&[1.0, 0.0, 0.0, 1.0]);
        let patched = archive_2x2(&[1.0, 0.0, 0.0, 1.25]);
        let initial = open_authoritative_bank(&bank_path, false).unwrap();
        let req = passing_request(&base, &patched, 'a', '1', Some(&initial.bank));
        let eval = evaluate_gauntlet(&req).unwrap();
        let digest = compute_promotion_request_digest(
            &req.patch_id,
            &req.parent_weight_id,
            &req.patched_weight_id,
            &eval.eval_receipt_digest,
            None,
            None,
            &[],
        );
        let promote = |key: &str| {
            commit_promotion(
                &bank_path,
                &eval,
                &PromotionCommitRequest {
                    idempotency_key: Some(key),
                    request_digest: &digest,
                    expected_parent: None,
                    pinned_anchor_bank_digest: None,
                    repaired_mcw_activations: &[],
                },
                |bank| Ok(passing_request(&base, &patched, 'a', '1', Some(bank))),
            )
        };
        let first = promote("original").unwrap();
        assert_eq!(first.generation, 1);
        assert_eq!(first.anchor_bank_digest, initial.anchor_bank_digest);
        let store = store_dir_for_bank(&bank_path).unwrap();
        let head_path = store.join("head.json");
        let head = fs::read(&head_path).unwrap();
        let mirror = fs::read(&bank_path).unwrap();
        let err = promote("second").unwrap_err();
        assert!(matches!(err, WeightsError::InvalidStoreInput {context, ..}
            if context == "idempotency_key"));
        let retry = promote("original").unwrap();
        assert!(retry.replayed);
        assert_eq!(retry.manifest_path, first.manifest_path);
        let resolved =
            resolve_certificate_generation(&bank_path, first.cert_bundle_json.as_bytes()).unwrap();
        assert_eq!(resolved.generation, 1);
        assert_eq!(resolved.manifest_path, first.manifest_path);
        assert_eq!(resolved.manifest_blake3, first.manifest_blake3);
        assert_eq!(fs::read(&head_path).unwrap(), head);
        assert_eq!(fs::read(&bank_path).unwrap(), mirror);
        assert_eq!(fs::read_dir(store.join("gens")).unwrap().count(), 1);

        // A lost mapping must fail closed even on an otherwise valid key replay.
        let mut broken = parse_head_bytes(&head).unwrap();
        broken.cert_index.clear();
        fs::write(&head_path, serialize_head_json(&broken)).unwrap();
        assert!(
            matches!(promote("original"), Err(WeightsError::DigestMismatch { context, .. })
            if context == "ledger_head.cert_index")
        );
    }

    #[test]
    fn stale_predecessor_duplicate_key_replay_conflict_and_cert_resolution() {
        let dir = test_scratch_dir("stale_and_idem");
        let bank_path = dir.join("anchor_bank.json");
        fs::write(&bank_path, r#"{"dim":2,"samples":[[1.0,0.0]]}"#).unwrap();

        let base = archive_2x2(&[1.0, 0.0, 0.0, 1.0]);
        let patched_a = archive_2x2(&[1.0, 0.0, 0.0, 1.25]);
        let patched_b = archive_2x2(&[1.0, 0.0, 0.0, 1.375]);

        let bank0 = open_authoritative_bank(&bank_path, false).unwrap();
        let mcw_a = vec![vec![0.0, 1.0]];
        let req_a = passing_request(&base, &patched_a, 'a', '1', Some(&bank0.bank));
        let eval_a = evaluate_gauntlet(&req_a).unwrap();
        let rdig_a = compute_promotion_request_digest(
            &req_a.patch_id,
            &req_a.parent_weight_id,
            &req_a.patched_weight_id,
            &eval_a.eval_receipt_digest,
            Some(&bank0.anchor_bank_digest),
            Some(&bank0.anchor_bank_digest),
            &mcw_a,
        );
        let commit_a = commit_promotion(
            &bank_path,
            &eval_a,
            &PromotionCommitRequest {
                idempotency_key: Some("key-a"),
                request_digest: &rdig_a,
                expected_parent: Some(&bank0.anchor_bank_digest),
                pinned_anchor_bank_digest: Some(&bank0.anchor_bank_digest),
                repaired_mcw_activations: &mcw_a,
            },
            |b| Ok(passing_request(&base, &patched_a, 'a', '1', Some(b))),
        )
        .unwrap();

        // Stale predecessor with a new key -> FROB-REF-804!
        let bank1 = open_authoritative_bank(&bank_path, false).unwrap();
        let mirror_a = fs::read(&bank_path).unwrap();
        let mcw_b = vec![vec![0.5, 0.5]];
        let req_b = passing_request(&patched_a, &patched_b, 'b', '2', Some(&bank1.bank));
        let eval_b = evaluate_gauntlet(&req_b).unwrap();
        let rdig_b_stale = compute_promotion_request_digest(
            &req_b.patch_id,
            &req_b.parent_weight_id,
            &req_b.patched_weight_id,
            &eval_b.eval_receipt_digest,
            Some(&bank0.anchor_bank_digest),
            None,
            &mcw_b,
        );
        let err_stale = commit_promotion(
            &bank_path,
            &eval_b,
            &PromotionCommitRequest {
                idempotency_key: Some("key-b-stale"),
                request_digest: &rdig_b_stale,
                expected_parent: Some(&bank0.anchor_bank_digest),
                pinned_anchor_bank_digest: None,
                repaired_mcw_activations: &mcw_b,
            },
            |b| Ok(passing_request(&patched_a, &patched_b, 'b', '2', Some(b))),
        )
        .unwrap_err();
        assert_eq!(err_stale.refusal_code(), "FROB-REF-804");

        // Promote compatible B cleanly on top of A.
        let rdig_b = compute_promotion_request_digest(
            &req_b.patch_id,
            &req_b.parent_weight_id,
            &req_b.patched_weight_id,
            &eval_b.eval_receipt_digest,
            Some(&bank1.anchor_bank_digest),
            Some(&bank1.anchor_bank_digest),
            &mcw_b,
        );
        let commit_b = commit_promotion(
            &bank_path,
            &eval_b,
            &PromotionCommitRequest {
                idempotency_key: Some("key-b"),
                request_digest: &rdig_b,
                expected_parent: Some(&bank1.anchor_bank_digest),
                pinned_anchor_bank_digest: Some(&bank1.anchor_bank_digest),
                repaired_mcw_activations: &mcw_b,
            },
            |b| Ok(passing_request(&patched_a, &patched_b, 'b', '2', Some(b))),
        )
        .unwrap();
        assert_eq!(commit_b.generation, 2);
        assert_eq!(commit_b.batch_count, 3);
        assert_eq!(commit_b.sample_count, 3);

        // Recreate the after-publication boundary for B. A retry for A must
        // return A's certificate while repairing the mirror with B's rows.
        let mirror_b = fs::read(&bank_path).unwrap();
        fs::write(&bank_path, &mirror_a).unwrap();
        assert!(
            open_authoritative_bank(&bank_path, false)
                .unwrap()
                .bank_file_needs_heal
        );

        // Duplicate request key for A AFTER B has landed: replays A's exact generation without
        // appending again and without overwriting B!
        let replay_a = commit_promotion(
            &bank_path,
            &eval_a,
            &PromotionCommitRequest {
                idempotency_key: Some("key-a"),
                request_digest: &rdig_a,
                expected_parent: Some(&bank0.anchor_bank_digest),
                pinned_anchor_bank_digest: Some(&bank0.anchor_bank_digest),
                repaired_mcw_activations: &mcw_a,
            },
            |b| Ok(passing_request(&base, &patched_a, 'a', '1', Some(b))),
        )
        .unwrap();
        assert!(replay_a.replayed);
        assert_eq!(replay_a.generation, 1);
        assert_eq!(replay_a.anchor_bank_digest, commit_a.anchor_bank_digest);
        assert_eq!(replay_a.cert_bundle_json, commit_a.cert_bundle_json);
        assert_eq!(replay_a.manifest_blake3, commit_a.manifest_blake3);
        assert_eq!(fs::read(&bank_path).unwrap(), mirror_b);

        // Bank HEAD is STILL Gen 2 (both A and B intact, no second append).
        let bank2 = open_authoritative_bank(&bank_path, false).unwrap();
        assert_eq!(bank2.generation, 2);
        assert_eq!(bank2.anchor_bank_digest, commit_b.anchor_bank_digest);
        assert_eq!(bank2.bank.sample_count, 3);

        // Same key (`key-a`) with changed input -> FROB-REF-803, zero mutation!
        let changed_mcw = vec![vec![0.0, 2.0]];
        let rdig_a_changed = compute_promotion_request_digest(
            &req_a.patch_id,
            &req_a.parent_weight_id,
            &req_a.patched_weight_id,
            &eval_a.eval_receipt_digest,
            Some(&bank0.anchor_bank_digest),
            Some(&bank0.anchor_bank_digest),
            &changed_mcw,
        );
        let err_conflict = commit_promotion(
            &bank_path,
            &eval_a,
            &PromotionCommitRequest {
                idempotency_key: Some("key-a"),
                request_digest: &rdig_a_changed,
                expected_parent: Some(&bank0.anchor_bank_digest),
                pinned_anchor_bank_digest: Some(&bank0.anchor_bank_digest),
                repaired_mcw_activations: &changed_mcw,
            },
            |b| Ok(passing_request(&base, &patched_a, 'a', '1', Some(b))),
        )
        .unwrap_err();
        assert_eq!(err_conflict.refusal_code(), "FROB-REF-803");

        // Both historical certificates resolve to their exact immutable generations!
        let res_a =
            resolve_certificate_generation(&bank_path, commit_a.cert_bundle_json.as_bytes())
                .unwrap();
        let res_b =
            resolve_certificate_generation(&bank_path, commit_b.cert_bundle_json.as_bytes())
                .unwrap();
        assert_eq!(res_a.generation, 1);
        assert_eq!(res_a.bank.sample_count, 2);
        assert_eq!(res_b.generation, 2);
        assert_eq!(res_b.bank.sample_count, 3);

        // The index can point at a different, entirely valid generation.
        // Retain A's request digest so merely checking the index would pass.
        let store = store_dir_for_bank(&bank_path).unwrap();
        let mut head = load_ledger_head_if_present(&store).unwrap().unwrap();
        let mut redirected = head.idempotency_index["key-b"].clone();
        redirected.request_digest.clone_from(&rdig_a);
        head.idempotency_index.insert("key-a".into(), redirected);
        let changed_head = serialize_head_json(&head);
        fs::write(store.join("head.json"), &changed_head).unwrap();
        fs::write(&bank_path, &mirror_a).unwrap();
        let err = commit_promotion(
            &bank_path,
            &eval_a,
            &PromotionCommitRequest {
                idempotency_key: Some("key-a"),
                request_digest: &rdig_a,
                expected_parent: Some(&bank0.anchor_bank_digest),
                pinned_anchor_bank_digest: Some(&bank0.anchor_bank_digest),
                repaired_mcw_activations: &mcw_a,
            },
            |_| panic!("replay must never reapply a patch"),
        )
        .unwrap_err();
        assert!(matches!(err, WeightsError::DigestMismatch {context, ..}
            if context == "idempotency_replay.request_binding"));
        assert_eq!(fs::read(&bank_path).unwrap(), mirror_a);
        assert_eq!(
            fs::read_to_string(store.join("head.json")).unwrap(),
            changed_head
        );
    }

    #[cfg(unix)]
    #[test]
    fn ledger_artifacts_reject_output_through_parent_aliases() {
        let dir = test_scratch_dir("artifact_dest");
        let bank = dir.join("bank.json");
        fs::write(&bank, r#"{"samples":[[4],[7]]}"#).unwrap();
        let alias = dir.join("link");
        std::os::unix::fs::symlink(&dir, &alias).unwrap();
        let input = bank.to_str().unwrap();
        assert!(check_artifact_destination(&alias.join("bank.json"), "out", [input]).is_err());
        let ledger = store_dir_for_bank(&bank).unwrap();
        fs::create_dir(&ledger).unwrap();
        let via = dir.join("store-link");
        std::os::unix::fs::symlink(&ledger, &via).unwrap();
        assert!(check_artifact_destination(&via.join("head.json"), "out_cert", []).is_err());
        assert!(check_artifact_destination(&bank, "out_receipt", []).is_err());
        check_artifact_destination(&alias.join("copy.json"), "out_receipt", [input]).unwrap();
        let dest = dir.join("bound.fwpatch");
        let other = alias.join("bound.fwpatch");
        assert!(create_patch_artifact(&dest, b"edit", Some(&other)).is_err());
        assert!(!dest.exists());
        assert!(create_patch_artifact(&via.join("head.json"), b"edit", None).is_err());
        std::os::unix::fs::symlink(&bank, &dest).unwrap();
        assert!(create_patch_artifact(&dest, b"edit", None).is_err());
        let new = dir.join("new.fwpatch");
        create_patch_artifact(&new, b"first", None).unwrap();
        assert!(create_patch_artifact(&new, b"second", None).is_err());
        assert_eq!(fs::read(&new).unwrap(), b"first");
        assert_eq!(
            fs::read_to_string(&bank).unwrap(),
            r#"{"samples":[[4],[7]]}"#
        );
        assert!(!ledger.join("head.json").exists());
    }

    #[test]
    fn concurrent_writers_serialize_predecessor_and_preserve_both_unpinned_batches() {
        // Part 1: Two concurrent writers both pinned to Gen 0 race under the commit lock.
        // Exactly ONE wins (Gen 1) and the second MUST fail with FROB-REF-804 without
        // clobbering the winner.
        let dir1 = test_scratch_dir("race_pinned");
        let bank1 = dir1.join("anchor_bank.json");
        fs::write(&bank1, r#"{"dim":2,"samples":[[1.0,0.0]]}"#).unwrap();
        let d0 = open_authoritative_bank(&bank1, false)
            .unwrap()
            .anchor_bank_digest;

        let barrier1 = Arc::new(Barrier::new(2));
        let mut handles1 = Vec::new();
        for (idx, (pchar, schar, sample)) in
            [('a', '1', vec![0.0, 1.0]), ('b', '2', vec![0.5, 0.5])]
                .into_iter()
                .enumerate()
        {
            let bp = bank1.clone();
            let d0_c = d0.clone();
            let bar = Arc::clone(&barrier1);
            handles1.push(thread::spawn(move || {
                let parent = archive_2x2(&[1.0, 0.0, 0.0, 1.0]);
                let patched = archive_2x2(&[1.0, 0.0, 0.0, 1.2 + 0.1 * (idx as f64)]);
                let initial_bank = open_authoritative_bank(&bp, false).unwrap().bank;
                let req = passing_request(&parent, &patched, pchar, schar, Some(&initial_bank));
                let eval = evaluate_gauntlet(&req).unwrap();
                let mcw = vec![sample];
                let key = format!("race-pin-{idx}");
                let rdig = compute_promotion_request_digest(
                    &req.patch_id,
                    &req.parent_weight_id,
                    &req.patched_weight_id,
                    &eval.eval_receipt_digest,
                    Some(&d0_c),
                    Some(&d0_c),
                    &mcw,
                );
                bar.wait();
                commit_promotion(
                    &bp,
                    &eval,
                    &PromotionCommitRequest {
                        idempotency_key: Some(&key),
                        request_digest: &rdig,
                        expected_parent: Some(&d0_c),
                        pinned_anchor_bank_digest: Some(&d0_c),
                        repaired_mcw_activations: &mcw,
                    },
                    |b| Ok(passing_request(&parent, &patched, pchar, schar, Some(b))),
                )
            }));
        }
        let results1: Vec<_> = handles1.into_iter().map(|h| h.join().unwrap()).collect();
        let wins: Vec<_> = results1.iter().filter(|r| r.is_ok()).collect();
        let losses: Vec<_> = results1.iter().filter_map(|r| r.as_ref().err()).collect();
        assert_eq!(wins.len(), 1, "exactly one pinned racer must win");
        assert_eq!(losses.len(), 1, "second pinned racer must lose");
        assert_eq!(losses[0].refusal_code(), "FROB-REF-804");
        let winner = wins[0].as_ref().unwrap();
        let after1 = open_authoritative_bank(&bank1, false).unwrap();
        assert_eq!(after1.generation, 1);
        assert_eq!(after1.anchor_bank_digest, winner.anchor_bank_digest);
        assert_eq!(after1.bank.sample_count, 2);

        // Part 2: Two concurrent unpinned writers race under the commit lock.
        // Both evaluate Gen 0. The loser must measure Gen 1 before appending
        // its batch, even without an explicit expected_parent or bank pin.
        let dir2 = test_scratch_dir("race_unpinned");
        let bank2 = dir2.join("anchor_bank.json");
        fs::write(&bank2, r#"{"dim":2,"samples":[[1.0,0.0]]}"#).unwrap();

        let barrier2 = Arc::new(Barrier::new(2));
        let mut handles2 = Vec::new();
        for (idx, (pchar, schar, sample)) in
            [('c', '3', vec![0.0, 1.0]), ('d', '4', vec![0.25, 0.75])]
                .into_iter()
                .enumerate()
        {
            let bp = bank2.clone();
            let bar = Arc::clone(&barrier2);
            handles2.push(thread::spawn(move || {
                let parent = archive_2x2(&[1.0, 0.0, 0.0, 1.0]);
                let patched = archive_2x2(&[1.0, 0.0, 0.0, 1.3 + 0.1 * (idx as f64)]);
                let mcw = vec![sample];
                let key = format!("race-unpin-{idx}");
                let attempt = |snapshot: &OpenedBank| {
                    let measured = |bank: &AnchorBank| {
                        passing_request(&parent, &patched, pchar, schar, Some(bank))
                    };
                    let req = measured(&snapshot.bank);
                    let eval = evaluate_gauntlet(&req).unwrap();
                    assert!(eval.passed);
                    let rdig = compute_promotion_request_digest(
                        &req.patch_id,
                        &req.parent_weight_id,
                        &req.patched_weight_id,
                        &eval.eval_receipt_digest,
                        None,
                        None,
                        &mcw,
                    );
                    if snapshot.generation == 0 {
                        bar.wait();
                    }
                    commit_promotion(
                        &bp,
                        &eval,
                        &PromotionCommitRequest {
                            idempotency_key: Some(&key),
                            request_digest: &rdig,
                            expected_parent: None,
                            pinned_anchor_bank_digest: None,
                            repaired_mcw_activations: &mcw,
                        },
                        |bank| Ok(measured(bank)),
                    )
                };
                let snapshot = open_authoritative_bank(&bp, false).unwrap();
                assert_eq!(snapshot.generation, 0);
                match attempt(&snapshot) {
                    Ok(first) => (first, false),
                    Err(WeightsError::DigestMismatch { context, .. })
                        if context == "frob.anchor_bank/2" =>
                    {
                        let current = open_authoritative_bank(&bp, false).unwrap();
                        assert_eq!(current.generation, 1);
                        let second = attempt(&current).unwrap();
                        assert_eq!(second.prior_anchor_bank_digest, current.anchor_bank_digest);
                        (second, true)
                    }
                    Err(err) => panic!("unexpected unpinned promotion failure: {err}"),
                }
            }));
        }
        let mut gens = Vec::new();
        let mut remeasured = 0;
        for h in handles2 {
            let (c, retried) = h.join().unwrap();
            remeasured += usize::from(retried);
            gens.push(c.generation);
            let resolved =
                resolve_certificate_generation(&bank2, c.cert_bundle_json.as_bytes()).unwrap();
            assert_eq!(resolved.generation, c.generation);
        }
        gens.sort_unstable();
        assert_eq!(remeasured, 1);
        assert_eq!(gens, vec![1, 2]);
        let after2 = open_authoritative_bank(&bank2, false).unwrap();
        assert_eq!(after2.generation, 2);
        assert_eq!(after2.bank.batch_labels.len(), 3);
        assert_eq!(after2.bank.sample_count, 3);
        assert!(after2.bank.samples().contains(&vec![0.0, 1.0]));
        assert!(after2.bank.samples().contains(&vec![0.25, 0.75]));
    }

    #[test]
    fn interrupt_before_and_after_publication_boundary_recovers_cleanly() {
        let parent = archive_2x2(&[1.0, 0.0, 0.0, 1.0]);
        let patched = archive_2x2(&[1.0, 0.0, 0.0, 1.25]);
        let mcw = vec![vec![0.0, 1.0]];

        // Case 1: Interrupt immediately BEFORE publication -> only old Gen 0 is readable; retry commits Gen 1.
        let dir_before = test_scratch_dir("crash_before");
        let bank_before = dir_before.join("anchor_bank.json");
        fs::write(&bank_before, r#"{"dim":2,"samples":[[1.0,0.0]]}"#).unwrap();
        let b0 = open_authoritative_bank(&bank_before, false).unwrap();
        let req = passing_request(&parent, &patched, 'e', '5', Some(&b0.bank));
        let eval = evaluate_gauntlet(&req).unwrap();
        let rdig = compute_promotion_request_digest(
            &req.patch_id,
            &req.parent_weight_id,
            &req.patched_weight_id,
            &eval.eval_receipt_digest,
            Some(&b0.anchor_bank_digest),
            Some(&b0.anchor_bank_digest),
            &mcw,
        );
        let interrupted = commit_promotion_with_hook(
            &bank_before,
            &eval,
            &PromotionCommitRequest {
                idempotency_key: Some("crash-before-key"),
                request_digest: &rdig,
                expected_parent: Some(&b0.anchor_bank_digest),
                pinned_anchor_bank_digest: Some(&b0.anchor_bank_digest),
                repaired_mcw_activations: &mcw,
            },
            |b| Ok(passing_request(&parent, &patched, 'e', '5', Some(b))),
            |boundary| {
                if boundary == PublishBoundary::BeforePublish {
                    Err(invalid_input("fault", "simulated crash before publish"))
                } else {
                    Ok(())
                }
            },
        );
        assert!(interrupted.is_err());
        let after_crash_before = open_authoritative_bank(&bank_before, false).unwrap();
        assert_eq!(after_crash_before.generation, 0);
        assert_eq!(after_crash_before.anchor_bank_digest, b0.anchor_bank_digest);
        assert_eq!(after_crash_before.bank.sample_count, 1);

        let retry_before = commit_promotion(
            &bank_before,
            &eval,
            &PromotionCommitRequest {
                idempotency_key: Some("crash-before-key"),
                request_digest: &rdig,
                expected_parent: Some(&b0.anchor_bank_digest),
                pinned_anchor_bank_digest: Some(&b0.anchor_bank_digest),
                repaired_mcw_activations: &mcw,
            },
            |b| Ok(passing_request(&parent, &patched, 'e', '5', Some(b))),
        )
        .unwrap();
        assert!(!retry_before.replayed);
        assert_eq!(retry_before.generation, 1);

        // Case 2: Interrupt immediately AFTER publication -> complete new Gen 1 is ALREADY
        // readable; retry with same key replays cleanly and heals `<bank_path>` without a second append!
        let dir_after = test_scratch_dir("crash_after");
        let bank_after = dir_after.join("anchor_bank.json");
        fs::write(&bank_after, r#"{"dim":2,"samples":[[1.0,0.0]]}"#).unwrap();
        let a0 = open_authoritative_bank(&bank_after, false).unwrap();
        let interrupted_after = commit_promotion_with_hook(
            &bank_after,
            &eval,
            &PromotionCommitRequest {
                idempotency_key: Some("crash-after-key"),
                request_digest: &rdig,
                expected_parent: Some(&a0.anchor_bank_digest),
                pinned_anchor_bank_digest: Some(&a0.anchor_bank_digest),
                repaired_mcw_activations: &mcw,
            },
            |b| Ok(passing_request(&parent, &patched, 'e', '5', Some(b))),
            |boundary| {
                if boundary == PublishBoundary::AfterPublish {
                    Err(invalid_input("fault", "simulated crash after publish"))
                } else {
                    Ok(())
                }
            },
        );
        assert!(interrupted_after.is_err());

        // Reader sees complete new Gen 1 immediately even before `<bank_path>` mirror is healed!
        let seen_after_crash = open_authoritative_bank(&bank_after, false).unwrap();
        assert_eq!(seen_after_crash.generation, 1);
        assert!(seen_after_crash.bank_file_needs_heal);
        assert_eq!(seen_after_crash.bank.sample_count, 2);
        assert_eq!(
            seen_after_crash.anchor_bank_digest,
            retry_before.anchor_bank_digest
        );

        // Retry with the exact same key replays Gen 1, heals `<bank_path>`, and does NOT append twice!
        let retry_after = commit_promotion(
            &bank_after,
            &eval,
            &PromotionCommitRequest {
                idempotency_key: Some("crash-after-key"),
                request_digest: &rdig,
                expected_parent: Some(&a0.anchor_bank_digest),
                pinned_anchor_bank_digest: Some(&a0.anchor_bank_digest),
                repaired_mcw_activations: &mcw,
            },
            |b| Ok(passing_request(&parent, &patched, 'e', '5', Some(b))),
        )
        .unwrap();
        assert!(retry_after.replayed);
        assert_eq!(retry_after.generation, 1);
        assert_eq!(
            retry_after.anchor_bank_digest,
            seen_after_crash.anchor_bank_digest
        );

        let healed = open_authoritative_bank(&bank_after, false).unwrap();
        assert_eq!(healed.generation, 1);
        assert!(!healed.bank_file_needs_heal);
        assert_eq!(healed.bank.sample_count, 2);
    }
}
