//! M0 session lifecycle verbs (`VERBS-session`): `session.open`, `session.focus`,
//! `session.show`, and `session.close`.
//!
//! Persists canonical JSON session state when `ctx.store_path`, `FROB_SESSION_STATE`,
//! `FROB_STATE`, or `FROB_STORE` is configured. Otherwise keeps state in memory so single-process
//! MCP sessions stay coherent without writing stray files into the working directory.
//!
//! Determinism class `D0`; zero `unsafe`; zero stdout/stderr output (rule L-7); zero `serde`.

#![allow(clippy::result_large_err)]

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
};
use frob_core::id::{Blake3, hash_blob};
use frob_core::refusal::{Repair, RetryPolicy};

use crate::dispatch::in_process::FnHandler;
use crate::dispatch::{DispatchCx, HandlerContext, HandlerTable, ProgressEmit, ResolvedRequest};
use crate::envelope::{
    Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, RefusalFields, Tree, Warning, escape_ptr,
};
use crate::operator::{argument_fields, task_tools};
use crate::registry::{REGISTRY_DIGEST_HEX, tool_name};

const DEFAULT_FOCUS: &str = "orient";
const DEFAULT_NAMESPACE: &str = "default";
const STATE_SCHEMA: &str = "frob.session.state/1";

pub(super) fn register(table: &mut HandlerTable) {
    table.register("session.open", Arc::new(FnHandler(session_open)));
    table.register("session.focus", Arc::new(FnHandler(session_focus)));
    table.register("session.show", Arc::new(FnHandler(session_show)));
    table.register("session.close", Arc::new(FnHandler(session_close)));
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SessionRecord {
    id: String,
    namespace: String,
    scopes: BTreeSet<String>,
    budgets_left: BTreeMap<String, u64>,
    spend: BTreeMap<String, u64>,
    focus: String,
    open: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CloseReceipt {
    request_digest: String,
    released: Vec<String>,
    spend: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SessionState {
    active_session: Option<String>,
    implicit_focus: String,
    sessions: BTreeMap<String, SessionRecord>,
    /// `idempotency_key -> (request_digest, session_id)`
    open_receipts: BTreeMap<String, (String, String)>,
    /// `idempotency_key -> CloseReceipt`
    close_receipts: BTreeMap<String, CloseReceipt>,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            active_session: None,
            implicit_focus: DEFAULT_FOCUS.to_owned(),
            sessions: BTreeMap::new(),
            open_receipts: BTreeMap::new(),
            close_receipts: BTreeMap::new(),
        }
    }
}

static PROCESS_STATE: OnceLock<Mutex<SessionState>> = OnceLock::new();
static FILE_IO_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn state_file_path(ctx: &HandlerContext<'_>) -> Option<PathBuf> {
    session_path(ctx.store_path, |key| env::var_os(key))
}

fn session_path(
    store: Option<&Path>,
    lookup: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    let configured = |key| lookup(key).filter(|v| !v.is_empty()).map(PathBuf::from);
    // The launcher also sets FROB_STORE for metering. Keep existing session
    // locations authoritative and use the ledger sidecar only as a fallback.
    store
        .map(|path| path.with_extension("sessions.json"))
        .or_else(|| configured("FROB_SESSION_STATE"))
        .or_else(|| configured("FROB_STATE").map(|dir| dir.join("sessions.json")))
        .or_else(|| configured("FROB_STORE").map(|path| path.with_extension("sessions.json")))
}

fn unmapped(error: impl ToString) -> HandlerFault {
    HandlerFault::Unmapped(error.to_string())
}

fn bad_input(parameter: &str, observed: &str, required: &str) -> HandlerFault {
    let mut fields = argument_fields(parameter, required);
    fields.observed = observed.to_owned();
    fields.required = required.to_owned();
    HandlerFault::Refused {
        code: "FROB-REF-802".to_owned(),
        fields,
    }
}

fn unknown_session() -> HandlerFault {
    // The wire field can also carry a token. Never echo it in a refusal.
    bad_input(
        "session",
        "unknown or closed session",
        "an open local session identifier returned by session.open",
    )
}

// The input schema leaves the key out of `required` so admission can
// distinguish a missing key (805) from malformed arguments (802).
fn mutation_key(req: &ResolvedRequest) -> Result<&str, HandlerFault> {
    req.common
        .idempotency_key
        .as_deref()
        .filter(|key| !key.trim().is_empty())
        .ok_or_else(|| {
            let mut fields = argument_fields(
                "idempotency_key",
                &format!("{} requires an idempotency key.", req.verb),
            );
            fields.observed = "missing or blank".to_owned();
            fields.required = "a non-empty idempotency key".to_owned();
            fields.repairs = vec![Repair::new("Supply --key <string>")];
            HandlerFault::Refused {
                code: "FROB-REF-805".to_owned(),
                fields,
            }
        })
}

fn key_conflict(key: &str) -> HandlerFault {
    HandlerFault::Refused {
        code: "FROB-REF-803".to_owned(),
        fields: RefusalFields {
            message: format!("idempotency key `{key}` was already used with a different request"),
            pointer: "/idempotency_key".to_owned(),
            observed: key.to_owned(),
            required: "a fresh idempotency key or identical request arguments".to_owned(),
            unit: String::new(),
            detail: None,
            affected_claims: Vec::new(),
            retry: RetryPolicy::AfterChange,
            repairs: vec![Repair::new(
                "Re-submit with a new --key for a different session mutation.",
            )],
        },
    }
}

fn bad_cursor(cursor: &str) -> HandlerFault {
    HandlerFault::Refused {
        code: "FROB-REF-807".to_owned(),
        fields: RefusalFields {
            message: format!("invalid pagination cursor `{cursor}`"),
            pointer: "/cursor".to_owned(),
            observed: cursor.to_owned(),
            required: "non-negative integer offset cursor".to_owned(),
            unit: String::new(),
            detail: None,
            affected_claims: Vec::new(),
            retry: RetryPolicy::AfterChange,
            repairs: vec![Repair::new("Omit --cursor to read from the start.")],
        },
    }
}

fn text(s: impl ToString) -> Tree {
    Tree::Str(s.to_string())
}

fn num_u64(n: u64) -> Tree {
    Tree::Num(n.to_string())
}

fn u64_map_to_tree(map: &BTreeMap<String, u64>) -> Tree {
    Tree::Obj(map.iter().map(|(k, &v)| (k.clone(), num_u64(v))).collect())
}

fn damaged_state(path: &Path, pointer: &str, code: &str, required: &str) -> HandlerFault {
    let pointer = if pointer.is_empty() { "/" } else { pointer };
    let mut fields = argument_fields(
        "session",
        &format!(
            "Invalid session state in {} at {pointer}. Expected {required}.",
            path.display()
        ),
    );
    fields.pointer = pointer.to_owned();
    fields.observed = path.display().to_string();
    fields.required = required.to_owned();
    fields.repairs = vec![Repair::new(
        "Restore the saved state from a valid copy or select a compatible session state file.",
    )];
    HandlerFault::Refused {
        code: code.to_owned(),
        fields,
    }
}

/// A damaged record must never be silently dropped or rewritten with defaults.
/// Carry the file and JSON pointer through every conversion, including map keys.
struct Stored<'a> {
    path: &'a Path,
    pointer: String,
    value: &'a Tree,
}

impl<'a> Stored<'a> {
    fn invalid(&self, required: &str) -> HandlerFault {
        damaged_state(self.path, &self.pointer, "FROB-REF-802", required)
    }

    fn child(&self, key: &str, value: &'a Tree) -> Self {
        Self {
            path: self.path,
            pointer: format!("{}/{}", self.pointer, escape_ptr(key)),
            value,
        }
    }

    fn entries(&self) -> Result<&'a [(String, Tree)], HandlerFault> {
        self.value
            .as_object()
            .ok_or_else(|| self.invalid("an object"))
    }

    fn only(&self, allowed: &[&str]) -> Result<(), HandlerFault> {
        for (key, value) in self.entries()? {
            if !allowed.contains(&key.as_str()) {
                return Err(damaged_state(
                    self.path,
                    &self.child(key, value).pointer,
                    "FROB-REF-891",
                    &format!("a field defined by {STATE_SCHEMA}"),
                ));
            }
        }
        Ok(())
    }

    fn field(&self, name: &str) -> Result<Self, HandlerFault> {
        self.value
            .get(name)
            .map(|v| self.child(name, v))
            .ok_or_else(|| {
                damaged_state(
                    self.path,
                    &format!("{}/{}", self.pointer, escape_ptr(name)),
                    "FROB-REF-802",
                    "a required field",
                )
            })
    }

    fn string(&self) -> Result<&'a str, HandlerFault> {
        self.value
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| self.invalid("a non-empty string"))
    }

    fn strings(&self) -> Result<Vec<String>, HandlerFault> {
        self.value
            .as_array()
            .ok_or_else(|| self.invalid("an array of strings"))?
            .iter()
            .enumerate()
            .map(|(i, value)| {
                self.child(&i.to_string(), value)
                    .string()
                    .map(str::to_owned)
            })
            .collect()
    }

    fn amounts(&self) -> Result<BTreeMap<String, u64>, HandlerFault> {
        self.entries()?
            .iter()
            .map(|(key, value)| {
                let n = value
                    .as_int53()
                    .and_then(|v| u64::try_from(v).ok())
                    .ok_or_else(|| {
                        self.child(key, value)
                            .invalid("a non-negative int53 amount")
                    })?;
                Ok((key.clone(), n))
            })
            .collect()
    }

    fn receipt_digest(&self) -> Result<String, HandlerFault> {
        let digest = self.field("digest")?;
        let hex = digest.string()?;
        Blake3::from_hex(hex).map_err(|_| digest.invalid("a canonical request digest"))?;
        Ok(hex.to_owned())
    }
}

impl SessionState {
    fn to_tree(&self) -> Tree {
        let sessions = Tree::Obj(
            self.sessions
                .iter()
                .map(|(id, rec)| {
                    (
                        id.clone(),
                        Tree::Obj(vec![
                            ("id".to_owned(), text(&rec.id)),
                            ("namespace".to_owned(), text(&rec.namespace)),
                            (
                                "scopes".to_owned(),
                                Tree::Arr(rec.scopes.iter().map(text).collect()),
                            ),
                            (
                                "budgets_left".to_owned(),
                                u64_map_to_tree(&rec.budgets_left),
                            ),
                            ("spend".to_owned(), u64_map_to_tree(&rec.spend)),
                            ("focus".to_owned(), text(&rec.focus)),
                            ("open".to_owned(), Tree::Bool(rec.open)),
                        ]),
                    )
                })
                .collect(),
        );
        let open_receipts = Tree::Obj(
            self.open_receipts
                .iter()
                .map(|(k, (digest, sid))| {
                    (
                        k.clone(),
                        Tree::Obj(vec![
                            ("digest".to_owned(), text(digest)),
                            ("session".to_owned(), text(sid)),
                        ]),
                    )
                })
                .collect(),
        );
        let close_receipts = Tree::Obj(
            self.close_receipts
                .iter()
                .map(|(k, rec)| {
                    (
                        k.clone(),
                        Tree::Obj(vec![
                            ("digest".to_owned(), text(&rec.request_digest)),
                            (
                                "released".to_owned(),
                                Tree::Arr(rec.released.iter().map(text).collect()),
                            ),
                            ("spend".to_owned(), u64_map_to_tree(&rec.spend)),
                        ]),
                    )
                })
                .collect(),
        );
        Tree::Obj(vec![
            ("schema".to_owned(), text(STATE_SCHEMA)),
            (
                "active_session".to_owned(),
                self.active_session.as_deref().map_or(Tree::Null, text),
            ),
            ("implicit_focus".to_owned(), text(&self.implicit_focus)),
            ("sessions".to_owned(), sessions),
            ("open_receipts".to_owned(), open_receipts),
            ("close_receipts".to_owned(), close_receipts),
        ])
    }

    fn from_tree(tree: &Tree, path: &Path) -> Result<Self, HandlerFault> {
        let root = Stored {
            path,
            pointer: String::new(),
            value: tree,
        };
        root.only(&[
            "schema",
            "active_session",
            "implicit_focus",
            "sessions",
            "open_receipts",
            "close_receipts",
        ])?;
        if tree.get("schema").and_then(Tree::as_str) != Some(STATE_SCHEMA) {
            return Err(damaged_state(path, "/schema", "FROB-REF-891", STATE_SCHEMA));
        }
        let implicit_focus = root.field("implicit_focus")?.string()?.to_owned();
        let records = root.field("sessions")?;
        let mut sessions = BTreeMap::new();
        for (id, node) in records.entries()? {
            let record = records.child(id, node);
            record.only(&[
                "id",
                "namespace",
                "scopes",
                "budgets_left",
                "spend",
                "focus",
                "open",
            ])?;
            let saved_id = record.field("id")?;
            if saved_id.string()? != id {
                return Err(saved_id.invalid("the matching session identifier"));
            }
            let open = record.field("open")?;
            let rec = SessionRecord {
                id: id.clone(),
                namespace: record.field("namespace")?.string()?.to_owned(),
                scopes: record.field("scopes")?.strings()?.into_iter().collect(),
                budgets_left: record.field("budgets_left")?.amounts()?,
                spend: record.field("spend")?.amounts()?,
                focus: record.field("focus")?.string()?.to_owned(),
                open: open
                    .value
                    .as_bool()
                    .ok_or_else(|| open.invalid("a boolean"))?,
            };
            sessions.insert(id.clone(), rec);
        }
        let active = root.field("active_session")?;
        let active_session = match active.value {
            Tree::Null => None,
            Tree::Str(sid) if sessions.get(sid).is_some_and(|r| r.open) => Some(sid.clone()),
            _ => return Err(active.invalid("an open session identifier or null")),
        };

        let opens = root.field("open_receipts")?;
        let mut open_receipts = BTreeMap::new();
        for (key, node) in opens.entries()? {
            let receipt = opens.child(key, node);
            receipt.only(&["digest", "session"])?;
            let digest = receipt.receipt_digest()?;
            let target = receipt.field("session")?;
            let sid = target.string()?;
            if !sessions.contains_key(sid) || sid != session_id(key, &digest) {
                return Err(target.invalid("the session created by this receipt"));
            }
            open_receipts.insert(key.clone(), (digest, sid.to_owned()));
        }
        let closes = root.field("close_receipts")?;
        let mut close_receipts = BTreeMap::new();
        for (key, node) in closes.entries()? {
            let receipt = closes.child(key, node);
            receipt.only(&["digest", "released", "spend"])?;
            let released = receipt.field("released")?;
            let ids = released.strings()?;
            if ids.len() > 1
                || ids
                    .iter()
                    .any(|sid| sessions.get(sid).is_none_or(|r| r.open))
            {
                return Err(released.invalid("an empty list or the closed session identifier"));
            }
            close_receipts.insert(
                key.clone(),
                CloseReceipt {
                    request_digest: receipt.receipt_digest()?,
                    released: ids,
                    spend: receipt.field("spend")?.amounts()?,
                },
            );
        }
        Ok(Self {
            active_session,
            implicit_focus,
            sessions,
            open_receipts,
            close_receipts,
        })
    }

    fn target_open_id(&self, req_session: Option<&str>) -> Result<Option<String>, HandlerFault> {
        if let Some(sid) = req_session {
            if !self.sessions.get(sid).is_some_and(|r| r.open) {
                return Err(unknown_session());
            }
            return Ok(Some(sid.to_owned()));
        }
        Ok(self
            .active_session
            .as_ref()
            .filter(|sid| self.sessions.get(*sid).is_some_and(|r| r.open))
            .cloned())
    }
}

fn load_state_from_file(path: &Path) -> Result<SessionState, HandlerFault> {
    let raw = match fs::read(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(SessionState::default()),
        Err(e) => return Err(unmapped(format!("read session state: {e}"))),
    };
    let tree = Tree::parse(&raw)
        .map_err(|e| damaged_state(path, &e.pointer, "FROB-REF-802", "valid JSON"))?;
    SessionState::from_tree(&tree, path)
}

/// The held writer lock. A child process that another thread starts shares the
/// open file until it runs its program, so closing it can release the lock late.
#[derive(Debug)]
pub(super) struct WriterLock(pub(super) fs::File);

impl Drop for WriterLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Hold one stable file across the read, mutation and rename. Locking the
/// state file itself would leave the replacement inode unlocked.
fn lock_writer(cx: &DispatchCx, path: &Path) -> Result<WriterLock, HandlerFault> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| unmapped(format!("create session state dir: {e}")))?;
    }
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(name)
        .map_err(|e| unmapped(format!("open session writer lock: {e}")))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        cx.checkpoint().map_err(unmapped)?;
        match file.try_lock() {
            Ok(()) => return Ok(WriterLock(file)),
            Err(fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(fs::TryLockError::WouldBlock) => {
                return Err(unmapped("session writer still busy after five seconds"));
            }
            Err(fs::TryLockError::Error(e)) => {
                return Err(unmapped(format!("lock session state: {e}")));
            }
        }
    }
}

fn save_state_to_file(path: &Path, state: &SessionState) -> Result<(), HandlerFault> {
    let bytes = state
        .to_tree()
        .to_canonical()
        .map_err(unmapped)?
        .into_bytes();
    let tmp = path.with_extension(format!("sessions.tmp.{}", std::process::id()));
    fs::write(&tmp, bytes).map_err(|e| unmapped(format!("write temp session state: {e}")))?;
    fs::rename(&tmp, path).map_err(|e| unmapped(format!("commit session state: {e}")))?;
    Ok(())
}

fn with_state_read<T>(
    ctx: &HandlerContext<'_>,
    f: impl FnOnce(&SessionState) -> Result<T, HandlerFault>,
) -> Result<T, HandlerFault> {
    if let Some(path) = state_file_path(ctx) {
        let _guard = FILE_IO_LOCK
            .get_or_init(|| Mutex::new(()))
            .lock()
            .map_err(|_| unmapped("session file lock poisoned"))?;
        let state = load_state_from_file(&path)?;
        return f(&state);
    }
    let guard = PROCESS_STATE
        .get_or_init(|| Mutex::new(SessionState::default()))
        .lock()
        .map_err(|_| unmapped("session state lock poisoned"))?;
    f(&guard)
}

fn with_state_write<T>(
    cx: &DispatchCx,
    ctx: &HandlerContext<'_>,
    target: Option<&str>,
    f: impl FnOnce(&mut SessionState) -> Result<T, HandlerFault>,
) -> Result<T, HandlerFault> {
    with_state_receipt(cx, ctx, target, |state| Ok((f(state)?, false))).map(|(value, _)| value)
}

/// Check receipts under the writer lock. A replay reads the original result and
/// must not replace the file, even if its legacy scope order differs in memory.
fn with_state_receipt<T>(
    cx: &DispatchCx,
    ctx: &HandlerContext<'_>,
    target: Option<&str>,
    f: impl FnOnce(&mut SessionState) -> Result<(T, bool), HandlerFault>,
) -> Result<(T, bool), HandlerFault> {
    if let Some(path) = state_file_path(ctx) {
        // A missing explicit target must not create a state directory or lock.
        if target.is_some() && !path.try_exists().map_err(unmapped)? {
            return Err(unknown_session());
        }
        let _writer = lock_writer(cx, &path)?;
        let _guard = FILE_IO_LOCK
            .get_or_init(|| Mutex::new(()))
            .lock()
            .map_err(|_| unmapped("session file lock poisoned"))?;
        let mut state = load_state_from_file(&path)?;
        let (out, replayed) = f(&mut state)?;
        if !replayed {
            save_state_to_file(&path, &state)?;
        }
        return Ok((out, replayed));
    }
    let mut guard = PROCESS_STATE
        .get_or_init(|| Mutex::new(SessionState::default()))
        .lock()
        .map_err(|_| unmapped("session state lock poisoned"))?;
    f(&mut guard)
}

fn completed(verb: &str, body: &Tree) -> Result<Envelope, HandlerFault> {
    let json_body = JsonBody::from_term(body).map_err(unmapped)?;
    let product = ClaimProduct::estimated(
        ClaimKind::KnownAnswer,
        InputRef::new(hash_blob(REGISTRY_DIGEST_HEX.as_bytes()), "/result"),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        RealityScope::NoClaim,
        FlagSet::new(),
    );
    let evidence = EvidenceBlock::from_claim_product(&product, &format!("m:{REGISTRY_DIGEST_HEX}"))
        .map_err(unmapped)?;
    Envelope::completed(verb, json_body, evidence, Cost::ZERO).map_err(unmapped)
}

fn session_id(key: &str, digest_hex: &str) -> String {
    let seed = format!("frob.session/1\0{key}\0{digest_hex}");
    format!("s:{}", &hash_blob(seed.as_bytes()).to_hex()[..16])
}

fn session_open(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    ctx: &HandlerContext<'_>,
    _sink: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint().map_err(unmapped)?;

    let namespace = match req.args.get("namespace").and_then(Tree::as_str) {
        Some(ns) if ns.trim().is_empty() => {
            return Err(bad_input("namespace", ns, "non-empty namespace identifier"));
        }
        Some(ns) => ns.to_owned(),
        None => DEFAULT_NAMESPACE.to_owned(),
    };

    let mut scopes = BTreeSet::new();
    if let Some(arr) = req.args.get("scopes").and_then(Tree::as_array) {
        for item in arr {
            let Some(s) = item.as_str() else {
                return Err(bad_input("scopes", "non-string", "array of scope strings"));
            };
            if s.trim().is_empty() {
                return Err(bad_input("scopes", s, "non-empty scope string"));
            }
            scopes.insert(s.to_owned());
        }
    }

    let mut budgets_left = BTreeMap::new();
    if let Some(entries) = req.args.get("budget").and_then(Tree::as_object) {
        for (unit, val) in entries {
            let Some(amount) = val.as_int53().and_then(|v| u64::try_from(v).ok()) else {
                return Err(bad_input(
                    "budget",
                    unit,
                    "non-negative integer budget allocation",
                ));
            };
            budgets_left.insert(unit.clone(), amount);
        }
    }

    let key = mutation_key(req)?;
    let digest_hex = req.digest.to_hex();

    let (record, replay) = with_state_receipt(cx, ctx, None, |state| {
        if let Some((prev_digest, prev_id)) = state.open_receipts.get(key) {
            if prev_digest != &digest_hex {
                return Err(key_conflict(key));
            }
            let existing = state
                .sessions
                .get(prev_id)
                .ok_or_else(|| unmapped("session.open receipt has no session"))?;
            return Ok((existing.clone(), true));
        }

        let id = session_id(key, &digest_hex);
        let rec = SessionRecord {
            id: id.clone(),
            namespace,
            scopes,
            budgets_left,
            spend: BTreeMap::new(),
            focus: DEFAULT_FOCUS.to_owned(),
            open: true,
        };
        state.sessions.insert(id.clone(), rec.clone());
        state.active_session = Some(id.clone());
        state.open_receipts.insert(key.to_owned(), (digest_hex, id));
        Ok((rec, false))
    })?;

    let body = Tree::Obj(vec![
        ("session".to_owned(), text(&record.id)),
        ("namespace".to_owned(), text(&record.namespace)),
        (
            "scopes".to_owned(),
            Tree::Arr(record.scopes.iter().map(text).collect()),
        ),
        // A retry returns the opening focus even if the caller has changed it since.
        ("focus".to_owned(), text(DEFAULT_FOCUS)),
    ]);
    let answer = completed(&req.verb, &body)?;
    Ok(if replay { answer.replayed() } else { answer })
}

fn session_focus(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    ctx: &HandlerContext<'_>,
    _sink: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint().map_err(unmapped)?;

    let cluster = req
        .args
        .get("cluster")
        .and_then(Tree::as_str)
        .unwrap_or_default();
    let entries = task_tools(cluster)?;

    with_state_write(cx, ctx, req.session.as_deref(), |state| {
        if let Some(sid) = state.target_open_id(req.session.as_deref())?
            && let Some(rec) = state.sessions.get_mut(&sid)
        {
            rec.focus = cluster.to_owned();
        } else {
            state.implicit_focus = cluster.to_owned();
        }
        Ok(())
    })?;

    let tools = entries
        .into_iter()
        .map(|entry| {
            Tree::Obj(vec![
                ("name".to_owned(), text(tool_name(entry.name))),
                ("purpose".to_owned(), text(entry.purpose)),
            ])
        })
        .collect();
    let body = Tree::Obj(vec![
        ("focus".to_owned(), text(cluster)),
        ("tools".to_owned(), Tree::Arr(tools)),
    ]);
    completed(&req.verb, &body)
}

fn session_show(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    ctx: &HandlerContext<'_>,
    _sink: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint().map_err(unmapped)?;

    let offset = match req.args.get("cursor").and_then(Tree::as_str) {
        Some(raw) => raw.parse::<usize>().map_err(|_| bad_cursor(raw))?,
        None => 0,
    };
    let limit = match req.args.get("limit").and_then(Tree::as_int53) {
        Some(v) if v >= 1 => Some(usize::try_from(v).unwrap_or(usize::MAX)),
        Some(v) => return Err(bad_input("limit", &v.to_string(), "integer >= 1")),
        None => None,
    };

    let (scopes, budgets_left, namespace, focus) = with_state_read(ctx, |state| {
        if let Some(sid) = state.target_open_id(req.session.as_deref())?
            && let Some(rec) = state.sessions.get(&sid)
        {
            Ok((
                rec.scopes.clone(),
                rec.budgets_left.clone(),
                rec.namespace.clone(),
                rec.focus.clone(),
            ))
        } else {
            Ok((
                BTreeSet::new(),
                BTreeMap::new(),
                DEFAULT_NAMESPACE.to_owned(),
                state.implicit_focus.clone(),
            ))
        }
    })?;

    // Older stores can contain a verb family. Keep show read-only and make
    // the fallback explicit until the caller selects a current task.
    let (shown_focus, entries) = match task_tools(&focus) {
        Ok(entries) => (focus.as_str(), entries),
        Err(_) => (
            DEFAULT_FOCUS,
            task_tools(DEFAULT_FOCUS).map_err(|_| unmapped("missing default session task"))?,
        ),
    };
    let all_tools: Vec<String> = entries.iter().map(|entry| tool_name(entry.name)).collect();

    let slice = all_tools
        .get(offset..)
        .ok_or_else(|| bad_cursor(&offset.to_string()))?;
    let visible: Vec<Tree> = match limit {
        Some(lim) => slice.iter().take(lim).map(text).collect(),
        None => slice.iter().map(text).collect(),
    };

    let body = Tree::Obj(vec![
        (
            "scopes".to_owned(),
            Tree::Arr(scopes.iter().map(text).collect()),
        ),
        ("budgets_left".to_owned(), u64_map_to_tree(&budgets_left)),
        ("namespace".to_owned(), text(&namespace)),
        ("focus".to_owned(), text(shown_focus)),
        ("tools".to_owned(), Tree::Arr(visible)),
    ]);
    let answer = completed(&req.verb, &body)?;
    if shown_focus == focus {
        return Ok(answer);
    }
    let warning = Warning::new(
        "unavailable-focus",
        "The saved task is unavailable. Showing orient. Use session.focus to select a task.",
    )
    .map_err(unmapped)?;
    Ok(answer.with_warning(warning))
}

fn session_close(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    ctx: &HandlerContext<'_>,
    _sink: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint().map_err(unmapped)?;

    let key = mutation_key(req)?;
    let digest_hex = req.digest.to_hex();

    let target = req.session.as_deref();
    let ((released, spend), replay) = with_state_receipt(cx, ctx, target, |state| {
        if let Some(prev) = state.close_receipts.get(key) {
            // The process selector is outside the argument digest. A local close
            // releases just its target, which is already recorded in the receipt.
            let wrong_target = req
                .session
                .as_ref()
                .is_some_and(|id| prev.released.first() != Some(id));
            if prev.request_digest != digest_hex || wrong_target {
                return Err(key_conflict(key));
            }
            return Ok(((prev.released.clone(), prev.spend.clone()), true));
        }

        let (released, spend) = if let Some(sid) = state.target_open_id(target)?
            && let Some(rec) = state.sessions.get_mut(&sid)
        {
            rec.open = false;
            let spend = rec.spend.clone();
            if state.active_session.as_deref() == Some(sid.as_str()) {
                state.active_session = None;
            }
            (vec![sid], spend)
        } else {
            (Vec::new(), BTreeMap::new())
        };

        state.close_receipts.insert(
            key.to_owned(),
            CloseReceipt {
                request_digest: digest_hex,
                released: released.clone(),
                spend: spend.clone(),
            },
        );
        Ok(((released, spend), false))
    })?;

    let body = Tree::Obj(vec![
        (
            "released".to_owned(),
            Tree::Arr(released.iter().map(text).collect()),
        ),
        ("spend".to_owned(), u64_map_to_tree(&spend)),
    ]);
    let answer = completed(&req.verb, &body)?;
    Ok(if replay { answer.replayed() } else { answer })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::dispatch::{
        CommonArgs, Dispatch, DispatchCx, InProcess, InputSchema, Pipeline, Request, WireEnvelope,
    };
    use crate::envelope::{Schema, Tree, embedded_registry};
    use crate::handlers::handler_table;
    use crate::registry::{VERBS, lookup_input_schema, lookup_schema};

    fn scratch_store(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir()
            .join(format!(
                "frob_session_test_{tag}_{}_{nanos}_{n}",
                std::process::id()
            ))
            .join("ledger.db")
    }

    #[test]
    fn session_path_preserves_overrides_and_uses_a_configured_store_before_memory() {
        let store = scratch_store("store-path");
        let injected = scratch_store("injected");
        let configured = |key: &str| match key {
            "FROB_SESSION_STATE" => Some("custom.json".into()),
            "FROB_STATE" => Some("state".into()),
            "FROB_STORE" => Some(store.clone().into_os_string()),
            _ => None,
        };
        assert_eq!(
            super::session_path(Some(&injected), configured),
            Some(injected.with_extension("sessions.json"))
        );
        assert_eq!(
            super::session_path(None, configured),
            Some(PathBuf::from("custom.json"))
        );
        assert_eq!(
            super::session_path(None, |key| match key {
                "FROB_SESSION_STATE" => Some("".into()),
                _ => configured(key),
            }),
            Some(PathBuf::from("state").join("sessions.json"))
        );
        let store_only = super::session_path(None, |key| {
            (key == "FROB_STORE").then(|| store.clone().into_os_string())
        });
        assert_eq!(store_only, Some(store.with_extension("sessions.json")));
        assert_eq!(store_only, super::session_path(Some(&store), |_| None));
        assert_eq!(super::session_path(None, |_| Some("".into())), None);
        assert_eq!(super::session_path(None, |_| None), None);
    }

    fn session_runner(store: &std::path::Path) -> InProcess {
        let reg = embedded_registry().expect("embedded refusals");
        let mut schemas = BTreeMap::new();
        for entry in VERBS.iter().filter(|e| e.cluster == "session") {
            let raw = lookup_input_schema(entry.name).expect("input schema");
            let merged = entry
                .input_schema_with_common_fields_json(raw)
                .expect("merge common");
            schemas.insert(
                entry.name.to_owned(),
                InputSchema::compile_for(entry, &merged, reg).expect("compile"),
            );
        }
        let pipeline = Pipeline::new(VERBS.to_vec(), schemas, reg.clone());
        InProcess::new(pipeline, handler_table()).with_store_path(store)
    }

    fn validate_out(schema_id: &str, result: &Tree) {
        let raw = lookup_schema(schema_id).expect("output schema");
        Schema::compile(Tree::parse(raw.as_bytes()).expect("parse"))
            .expect("compile")
            .validate(result)
            .unwrap_or_else(|e| panic!("{schema_id} validation failed: {e:?}"));
    }

    #[track_caller]
    fn local_call(
        runner: &InProcess,
        verb: &str,
        args: &str,
        selector: Option<&str>,
        key: Option<&str>,
    ) -> WireEnvelope {
        let req = Request::new(verb, Tree::parse(args.as_bytes()).unwrap())
            .with_session(selector.map(str::to_owned))
            .with_common(CommonArgs {
                idempotency_key: key.map(str::to_owned),
                ..Default::default()
            });
        let (_, response) = runner
            .submit(&DispatchCx::new(), &req)
            .unwrap()
            .into_parts()
            .unwrap();
        response
    }

    #[track_caller]
    fn assert_invalid_selector(runner: &InProcess, selector: &str, close_key: &str) {
        for (verb, args, key) in [
            ("session.show", "{}", None),
            ("session.focus", r#"{"cluster":"mission"}"#, None),
            ("session.close", "{}", Some(close_key)),
        ] {
            let reply = local_call(runner, verb, args, Some(selector), key);
            assert_eq!(reply.exit().code(), 3, "{}", reply.as_str());
            assert_eq!(reply.refusal_code(), Some("FROB-REF-802"));
            let refusal = reply.tree().get("refusal").unwrap();
            let pointer = refusal.get("pointer").and_then(Tree::as_str);
            assert_eq!(pointer, Some("/session"));
            assert!(!reply.as_str().contains(selector));
        }
    }

    #[test]
    fn scope_order_survives_reopen_and_replay_preserves_the_legacy_file() {
        let store = scratch_store("scope-order");
        let path = store.with_extension("sessions.json");
        let args = r#"{"scopes":["sim:run","design:write","sim:run"],"namespace":"alpha","budget":{"gpu_s":2,"episodes":3}}"#;
        let sorted = Tree::parse(br#"["design:write","sim:run"]"#).unwrap();
        let call = |verb: &str, body: &str, session: Option<&str>, key: Option<&str>| {
            let reply = local_call(&session_runner(&store), verb, body, session, key);
            assert_eq!(reply.exit().code(), 0, "{}", reply.as_str());
            reply
        };
        let opened = call("session.open", args, None, Some("scope-open"));
        let result = opened.tree().get("result").unwrap();
        let id = result.get("session").and_then(Tree::as_str).unwrap();
        assert_eq!(result.get("scopes"), Some(&sorted));
        let empty = call("session.open", "{}", None, Some("empty-open"));
        assert_eq!(
            empty.tree().get("result").unwrap().get("scopes"),
            Some(&Tree::Arr(vec![]))
        );

        // Read the actual on-disk representation. Reorder the first session as
        // an older writer would, keeping the request digest and key intact.
        let canonical = std::fs::read_to_string(&path).unwrap();
        let legacy = canonical.replacen(
            r#""scopes":["design:write","sim:run"]"#,
            r#""scopes":["sim:run","design:write"]"#,
            1,
        );
        assert_ne!(legacy, canonical);
        std::fs::write(&path, &legacy).unwrap();
        let show = call("session.show", "{}", Some(id), None);
        let shown = show.tree().get("result").unwrap();
        assert_eq!(shown.get("scopes"), Some(&sorted));
        assert_eq!(shown.get("namespace").and_then(Tree::as_str), Some("alpha"));
        let budget = shown.get("budgets_left").unwrap();
        assert_eq!(budget.get("gpu_s").and_then(Tree::as_int53), Some(2));
        assert_eq!(budget.get("episodes").and_then(Tree::as_int53), Some(3));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), legacy);

        let replay = call("session.open", args, None, Some("scope-open"));
        assert_eq!(
            replay.tree().get("idempotent_replay"),
            Some(&Tree::Bool(true))
        );
        assert_eq!(replay.tree().get("result"), Some(result));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), legacy);
        let active = call("session.show", "{}", None, None);
        assert_eq!(
            active.tree().get("result").unwrap().get("scopes"),
            Some(&Tree::Arr(vec![]))
        );

        let close = || call("session.close", "{}", Some(id), Some("scope-close"));
        let closed = close();
        let saved = format!("{}\n", std::fs::read_to_string(&path).unwrap());
        std::fs::write(&path, &saved).unwrap();
        let retry = close();
        assert_eq!(retry.tree().get("result"), closed.tree().get("result"));
        assert_eq!(
            retry.tree().get("idempotent_replay"),
            Some(&Tree::Bool(true))
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
    }

    #[test]
    fn missing_mutation_keys_neither_create_nor_reset_nor_close_a_session() {
        let store = scratch_store("mutation-keys");
        let runner = session_runner(&store);
        let path = store.with_extension("sessions.json");
        let args = r#"{"namespace":"alpha"}"#;
        let refuse = || {
            for (verb, input) in [("session.open", args), ("session.close", "{}")] {
                for key in [None, Some("   ")] {
                    let reply = local_call(&runner, verb, input, None, key);
                    assert_eq!(reply.exit().code(), 3, "{}", reply.as_str());
                    assert_eq!(reply.refusal_code(), Some("FROB-REF-805"));
                    let refusal = reply.tree().get("refusal").unwrap();
                    assert_eq!(
                        refusal.get("pointer").and_then(Tree::as_str),
                        Some("/idempotency_key")
                    );
                    assert!(reply.as_str().contains("--key"));
                }
            }
        };
        refuse();
        assert!(!path.exists());
        assert!(!path.with_extension("json.lock").exists());
        let malformed = local_call(&runner, "session.open", r#"{"namespace":42}"#, None, None);
        assert_eq!(malformed.refusal_code(), Some("FROB-REF-802"));

        let opened = local_call(&runner, "session.open", args, None, Some("create"));
        assert_eq!(opened.exit().code(), 0);
        let focus = local_call(
            &runner,
            "session.focus",
            r#"{"cluster":"mission"}"#,
            None,
            None,
        );
        assert_eq!(focus.exit().code(), 0);
        let before = std::fs::read(&path).unwrap();
        refuse();
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let shown = local_call(&runner, "session.show", "{}", None, None);
        let state = shown.tree().get("result").unwrap();
        assert_eq!(state.get("focus").and_then(Tree::as_str), Some("mission"));
        assert_eq!(state.get("namespace").and_then(Tree::as_str), Some("alpha"));
        let close = || local_call(&runner, "session.close", "{}", None, Some("release"));
        let first = close();
        assert_eq!(first.exit().code(), 0);
        let replay = close();
        assert_eq!(replay.tree().get("result"), first.tree().get("result"));
        assert_eq!(
            replay.tree().get("idempotent_replay"),
            Some(&Tree::Bool(true))
        );
    }

    #[test]
    fn a_session_write_excludes_other_writers_and_releases_the_lock_after_commit() {
        let store = scratch_store("writer");
        let path = store.with_extension("sessions.json");
        let ctx = super::HandlerContext {
            refusals: embedded_registry().unwrap(),
            store_path: Some(&store),
        };
        let (peer, attempt) = super::with_state_write(&DispatchCx::new(), &ctx, None, |state| {
            let peer = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path.with_extension("json.lock"))
                .unwrap();
            let attempt = peer.try_lock();
            state.implicit_focus = "mission".to_owned();
            Ok((peer, attempt))
        })
        .unwrap();
        assert!(matches!(attempt, Err(std::fs::TryLockError::WouldBlock)));
        peer.try_lock().unwrap();
        let before = std::fs::read(&path).unwrap();
        let cancelled = DispatchCx::new();
        cancelled.cancel();
        let aborted = super::with_state_write(&cancelled, &ctx, None, |state| {
            state.implicit_focus = "simulate".to_owned();
            Ok(())
        });
        assert!(aborted.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let state = super::load_state_from_file(&path).unwrap();
        assert_eq!(state.implicit_focus, "mission");
    }

    #[test]
    fn a_released_writer_lock_is_free_while_a_child_still_shares_the_file() {
        let store = scratch_store("inherited");
        let path = store.with_extension("sessions.json");
        let held = super::lock_writer(&DispatchCx::new(), &path).unwrap();
        // A cloned handle shares the lock, as the copy in a new child process does.
        let inherited = held.0.try_clone().unwrap();
        let peer = std::fs::File::open(path.with_extension("json.lock")).unwrap();
        assert!(matches!(
            peer.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        drop(held);
        peer.try_lock().unwrap();
        drop(inherited);
    }

    #[test]
    fn an_unknown_session_neither_creates_state_nor_changes_implicit_focus() {
        let store = scratch_store("missing");
        let runner = session_runner(&store);
        let path = store.with_extension("sessions.json");
        assert_invalid_selector(&runner, "unrecognized-private-selector", "absent");
        assert!(!path.exists());
        assert!(!path.with_extension("json.lock").exists());
        let args = r#"{"cluster":"simulate"}"#;
        let focus = local_call(&runner, "session.focus", args, None, None);
        assert_eq!(focus.exit().code(), 0);
        let before = std::fs::read(&path).unwrap();
        assert_invalid_selector(&runner, "s:ffffffffffffffff", "missing");
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let show = local_call(&runner, "session.show", "{}", None, None);
        let result = show.tree().get("result").unwrap();
        assert_eq!(result.get("focus").and_then(Tree::as_str), Some("simulate"));
    }

    #[test]
    fn explicit_sessions_and_close_replays_cannot_target_the_active_neighbor() {
        let store = scratch_store("neighbors");
        let runner = session_runner(&store);
        let path = store.with_extension("sessions.json");
        let open = |namespace: &str| {
            let args = format!(r#"{{"namespace":"{namespace}"}}"#);
            let reply = local_call(&runner, "session.open", &args, None, Some(namespace));
            let result = reply.tree().get("result").unwrap();
            result.get("session").unwrap().as_str().unwrap().to_owned()
        };
        let alpha = open("alpha");
        let beta = open("beta");
        assert_ne!(alpha, beta);
        let before = std::fs::read(&path).unwrap();
        assert_invalid_selector(&runner, "s:ffffffffffffffff", "correctable");
        assert_eq!(std::fs::read(&path).unwrap(), before);

        let focus = local_call(
            &runner,
            "session.focus",
            r#"{"cluster":"mission"}"#,
            Some(&alpha),
            None,
        );
        assert_eq!(focus.exit().code(), 0);
        let check = |selector: Option<&str>, namespace: &str, focus: &str| {
            let reply = local_call(&runner, "session.show", "{}", selector, None);
            let result = reply.tree().get("result").unwrap();
            assert_eq!(
                result.get("namespace").and_then(Tree::as_str),
                Some(namespace)
            );
            assert_eq!(result.get("focus").and_then(Tree::as_str), Some(focus));
        };
        check(Some(&alpha), "alpha", "mission");
        check(None, "beta", "orient");

        let key = Some("correctable");
        let close = |sid: &str| local_call(&runner, "session.close", "{}", Some(sid), key);
        let first = close(&alpha);
        let result = first.tree().get("result").unwrap();
        let released = Tree::Arr(vec![Tree::Str(alpha.clone())]);
        assert_eq!(result.get("released"), Some(&released));
        let replay = close(&alpha);
        let replayed = replay.tree().get("idempotent_replay");
        assert_eq!(replayed, Some(&Tree::Bool(true)));
        assert_eq!(replay.tree().get("result"), Some(result));
        assert_eq!(close(&beta).refusal_code(), Some("FROB-REF-803"));

        let after = std::fs::read(&path).unwrap();
        assert_invalid_selector(&runner, &alpha, "stale");
        assert_eq!(std::fs::read(&path).unwrap(), after);
        check(None, "beta", "orient");
    }

    #[test]
    fn full_session_lifecycle_open_focus_show_close_and_idempotency() {
        let store = scratch_store("lifecycle");
        let runner = session_runner(&store);
        let cx = DispatchCx::new();

        // 1. session.open
        let open_req = Request::new(
            "session.open",
            Tree::parse(
                br#"{"scopes":["design:write","sim:run"],"budget":{"gpu_s":600,"cpu_core_s":7200},"namespace":"alpha"}"#,
            )
            .unwrap(),
        )
        .with_common(CommonArgs {
            idempotency_key: Some("open-1".to_owned()),
            ..Default::default()
        });
        let (_, open_env) = runner.submit(&cx, &open_req).unwrap().into_parts().unwrap();
        assert_eq!(open_env.exit().code(), 0, "{}", open_env.as_str());
        let open_res = open_env.tree().get("result").unwrap();
        validate_out("frob.session.open.out/1", open_res);
        let sid = open_res
            .get("session")
            .and_then(Tree::as_str)
            .unwrap()
            .to_owned();
        assert!(sid.starts_with("s:"));
        assert_eq!(
            open_res.get("namespace").and_then(Tree::as_str),
            Some("alpha")
        );
        assert_eq!(open_res.get("focus").and_then(Tree::as_str), Some("orient"));

        // Replay open with same key + same args returns identical session id.
        let (_, open_replay) = runner.submit(&cx, &open_req).unwrap().into_parts().unwrap();
        assert_eq!(
            open_replay
                .tree()
                .get("result")
                .and_then(|r| r.get("session"))
                .and_then(Tree::as_str),
            Some(sid.as_str())
        );

        // Reuse same key with different namespace refuses FROB-REF-803.
        let conflict_req = Request::new(
            "session.open",
            Tree::parse(br#"{"namespace":"beta"}"#).unwrap(),
        )
        .with_common(CommonArgs {
            idempotency_key: Some("open-1".to_owned()),
            ..Default::default()
        });
        let (_, conflict_env) = runner
            .submit(&cx, &conflict_req)
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(conflict_env.refusal_code(), Some("FROB-REF-803"));

        // 2. session.focus (key_optional -> succeeds without key)
        let focus_req = Request::new(
            "session.focus",
            Tree::parse(br#"{"cluster":"mission"}"#).unwrap(),
        );
        let (_, focus_env) = runner
            .submit(&cx, &focus_req)
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(focus_env.exit().code(), 0, "{}", focus_env.as_str());
        let focus_res = focus_env.tree().get("result").unwrap();
        validate_out("frob.session.focus.out/1", focus_res);
        assert_eq!(
            focus_res.get("focus").and_then(Tree::as_str),
            Some("mission")
        );
        let tools = focus_res.get("tools").and_then(Tree::as_array).unwrap();
        assert!(!tools.is_empty());

        // Opening again replays the original result without resetting the current focus.
        let (_, retry) = runner.submit(&cx, &open_req).unwrap().into_parts().unwrap();
        let replayed = retry.tree().get("idempotent_replay");
        assert_eq!(replayed, Some(&Tree::Bool(true)));
        assert_eq!(retry.tree().get("result"), Some(open_res));

        // 3. session.show reflects opened scopes, budgets, namespace, updated focus, and pagination
        let show_req = Request::new("session.show", Tree::parse(br#"{"limit":2}"#).unwrap());
        let (_, show_env) = runner.submit(&cx, &show_req).unwrap().into_parts().unwrap();
        assert_eq!(show_env.exit().code(), 0, "{}", show_env.as_str());
        let show_res = show_env.tree().get("result").unwrap();
        validate_out("frob.session.show.out/1", show_res);
        assert_eq!(
            show_res.get("namespace").and_then(Tree::as_str),
            Some("alpha")
        );
        assert_eq!(
            show_res.get("focus").and_then(Tree::as_str),
            Some("mission")
        );
        assert_eq!(
            show_res
                .get("budgets_left")
                .and_then(|b| b.get("gpu_s"))
                .and_then(Tree::as_int53),
            Some(600)
        );
        assert!(
            show_res
                .get("tools")
                .and_then(Tree::as_array)
                .unwrap()
                .len()
                <= 2
        );

        // 4. session.close releases the opened session
        let close_req = Request::new("session.close", Tree::Obj(vec![])).with_common(CommonArgs {
            idempotency_key: Some("close-1".to_owned()),
            ..Default::default()
        });
        let (_, close_env) = runner
            .submit(&cx, &close_req)
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(close_env.exit().code(), 0, "{}", close_env.as_str());
        let close_res = close_env.tree().get("result").unwrap();
        validate_out("frob.session.close.out/1", close_res);
        assert_eq!(
            close_res.get("released").and_then(Tree::as_array).unwrap(),
            &[Tree::Str(sid)]
        );
    }

    #[test]
    fn damaged_state_file_is_refused_with_path_and_field_and_left_unchanged() {
        let store = scratch_store("damaged");
        let runner = session_runner(&store);
        let path = store.with_extension("sessions.json");
        let args = r#"{"namespace":"lab","scopes":["sim:run"],"budget":{"gpu_s":500}}"#;
        let open = local_call(&runner, "session.open", args, None, Some("initial"));
        assert_eq!(open.exit().code(), 0);
        let close = local_call(&runner, "session.close", "{}", None, Some("release"));
        assert_eq!(close.exit().code(), 0);
        let valid = std::fs::read_to_string(&path).unwrap();
        let state = super::load_state_from_file(&path).unwrap();
        let (open_digest, sid) = &state.open_receipts["initial"];
        let close_digest = &state.close_receipts["release"].request_digest;
        let mutate = |before: &str, after: &str| {
            let changed = valid.replacen(before, after, 1);
            assert_ne!(changed, valid, "must change {before}");
            changed
        };
        let check = |damaged: String, code: &str, pointer: &str| {
            std::fs::write(&path, &damaged).unwrap();
            for (verb, input, key) in [
                ("session.show", "{}", None),
                ("session.open", args, Some("initial")),
                ("session.close", "{}", Some("release")),
                ("session.focus", r#"{"cluster":"mission"}"#, None),
            ] {
                let reply = local_call(&runner, verb, input, None, key);
                assert_eq!(
                    reply.refusal_code(),
                    Some(code),
                    "{verb}: {}",
                    reply.as_str()
                );
                assert_eq!(reply.exit().code(), 3);
                let error = reply.tree().get("refusal").unwrap();
                assert_eq!(error.get("pointer").and_then(Tree::as_str), Some(pointer));
                let message = error.get("message").unwrap().as_str().unwrap();
                assert!(message.contains(path.to_str().unwrap()));
                assert_eq!(std::fs::read(&path).unwrap(), damaged.as_bytes());
            }
        };

        check("{".into(), "FROB-REF-802", "/");
        check(
            mutate(super::STATE_SCHEMA, "frob.session.state/99"),
            "FROB-REF-891",
            "/schema",
        );
        check(
            mutate("{", r#"{"future/field~":1,"#),
            "FROB-REF-891",
            "/future~1field~0",
        );
        check(
            mutate(r#","open":false"#, ""),
            "FROB-REF-802",
            &format!("/sessions/{sid}/open"),
        );
        check(
            mutate(r#""sim:run""#, "42"),
            "FROB-REF-802",
            &format!("/sessions/{sid}/scopes/0"),
        );
        for value in [r#""invalid""#, "-5", "1.5", "9007199254740992"] {
            check(
                mutate(":500", &format!(":{value}")),
                "FROB-REF-802",
                &format!("/sessions/{sid}/budgets_left/gpu_s"),
            );
        }
        check(
            mutate("null", &format!(r#""{sid}""#)),
            "FROB-REF-802",
            "/active_session",
        );
        check(
            mutate(&format!(r#""digest":"{open_digest}","#), ""),
            "FROB-REF-802",
            "/open_receipts/initial/digest",
        );
        check(
            mutate(close_digest, "damaged"),
            "FROB-REF-802",
            "/close_receipts/release/digest",
        );
        check(
            mutate(r#""session":"s:"#, r#""session":"unknown:"#),
            "FROB-REF-802",
            "/open_receipts/initial/session",
        );
        check(
            mutate(r#""released":["s:"#, r#""released":["unknown:"#),
            "FROB-REF-802",
            "/close_receipts/release/released",
        );

        std::fs::write(&path, valid).unwrap();
        let replay = local_call(&runner, "session.close", "{}", None, Some("release"));
        assert_eq!(replay.tree().get("result"), close.tree().get("result"));
        assert_eq!(
            replay.tree().get("idempotent_replay"),
            Some(&Tree::Bool(true))
        );
    }

    #[test]
    fn every_task_lists_its_registered_tools_and_the_base_tools_once() {
        use crate::registry::{MAX_TOOLS_PER_TASK_CLUSTER, names::is_base_verb};
        use std::collections::BTreeSet;

        let store = scratch_store("tasks");
        let runner = session_runner(&store);
        let args = r#"{"namespace":"lab","scopes":["sim:run"],"budget":{"cpu_core_s":42}}"#;
        let open = local_call(&runner, "session.open", args, None, Some("tools"));
        assert_eq!(open.exit().code(), 0);
        let tasks: BTreeSet<_> = VERBS
            .iter()
            .filter(|v| !is_base_verb(v.name))
            .flat_map(|v| v.task_clusters.iter().copied())
            .chain(crate::registry::TASK_CLUSTERS.iter().map(|task| task.name))
            .collect();
        assert!(tasks.contains("author"));
        assert!(tasks.contains("orient") && tasks.contains("mission"));
        let base_count = VERBS.iter().filter(|v| is_base_verb(v.name)).count();
        assert!(base_count > 0);
        for task in tasks {
            let args = format!(r#"{{"cluster":"{task}"}}"#);
            let focus = local_call(&runner, "session.focus", &args, None, None);
            let result = focus.tree().get("result").expect("registered task");
            let entries = result.get("tools").unwrap().as_array().unwrap();
            let expected: Vec<_> = VERBS
                .iter()
                .filter(|v| is_base_verb(v.name) || v.task_clusters.contains(&task))
                .collect();
            assert_eq!(entries.len(), expected.len(), "{task}");
            assert!(entries.len() <= MAX_TOOLS_PER_TASK_CLUSTER + base_count);
            let mut names = Vec::new();
            for (entry, verb) in entries.iter().zip(expected) {
                let name = Tree::Str(verb.tool_name());
                assert_eq!(entry.get("name"), Some(&name), "{task}");
                let purpose = entry.get("purpose").and_then(Tree::as_str);
                assert_eq!(purpose, Some(verb.purpose));
                names.push(name);
            }

            let show = local_call(&runner, "session.show", "{}", None, None);
            let body = show.tree().get("result").unwrap();
            assert_eq!(body.get("tools"), Some(&Tree::Arr(names)), "{task}");
            assert_eq!(body.get("focus").and_then(Tree::as_str), Some(task));
            assert_eq!(body.get("namespace").and_then(Tree::as_str), Some("lab"));
            let budget = body.get("budgets_left").unwrap();
            assert_eq!(budget.get("cpu_core_s").and_then(Tree::as_int53), Some(42));
            let scopes = Tree::Arr(vec![Tree::Str("sim:run".into())]);
            assert_eq!(body.get("scopes"), Some(&scopes));
        }
    }

    #[test]
    fn a_legacy_family_focus_falls_back_to_orient_without_mutating_the_store() {
        let store = scratch_store("legacy-focus");
        let runner = session_runner(&store);
        let path = store.with_extension("sessions.json");
        let ctx = super::HandlerContext {
            refusals: embedded_registry().unwrap(),
            store_path: Some(&store),
        };
        let normal = local_call(&runner, "session.show", "{}", None, None);
        super::with_state_write(&DispatchCx::new(), &ctx, None, |state| {
            state.implicit_focus = "wm".to_owned();
            Ok(())
        })
        .unwrap();
        let stored = std::fs::read(&path).unwrap();
        for invalid in ["wm", "weights", "base", "unknown-task"] {
            let args = format!(r#"{{"cluster":"{invalid}"}}"#);
            let reply = local_call(&runner, "session.focus", &args, None, None);
            assert_eq!(reply.refusal_code(), Some("FROB-REF-802"));
            let refusal = reply.tree().get("refusal").unwrap();
            let pointer = refusal.get("pointer").and_then(Tree::as_str);
            assert_eq!(pointer, Some("/cluster"));
            let choices = refusal.get("required").unwrap().as_str().unwrap();
            assert!(choices.split(", ").any(|c| c == "wm-audit"));
            assert!(!choices.split(", ").any(|c| c == invalid));
        }
        let legacy = local_call(&runner, "session.show", "{}", None, None);
        assert_eq!(legacy.tree().get("result"), normal.tree().get("result"));
        let warnings = legacy.tree().get("warnings").unwrap().as_array().unwrap();
        assert!(warnings.iter().any(|warning| {
            warning.get("code").and_then(Tree::as_str) == Some("unavailable-focus")
        }));
        assert_eq!(std::fs::read(&path).unwrap(), stored);
    }

    #[test]
    fn negative_controls_refuse_unknown_cluster_and_malformed_cursor() {
        let store = scratch_store("neg");
        let runner = session_runner(&store);
        let cx = DispatchCx::new();

        let bad_cluster = Request::new(
            "session.focus",
            Tree::parse(br#"{"cluster":"nonexistent-cluster-xyz"}"#).unwrap(),
        );
        let (_, env) = runner
            .submit(&cx, &bad_cluster)
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(env.refusal_code(), Some("FROB-REF-802"));

        let bad_cursor = Request::new(
            "session.show",
            Tree::parse(br#"{"cursor":"not-a-number"}"#).unwrap(),
        );
        let (_, cenv) = runner
            .submit(&cx, &bad_cursor)
            .unwrap()
            .into_parts()
            .unwrap();
        assert_eq!(cenv.refusal_code(), Some("FROB-REF-807"));
    }
}
