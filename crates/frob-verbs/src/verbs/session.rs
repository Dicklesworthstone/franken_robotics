//! M0 session lifecycle verbs (`VERBS-session`): `session.open`, `session.focus`,
//! `session.show`, and `session.close`.
//!
//! Persists canonical JSON session state when `ctx.store_path`, `FROB_SESSION_STATE`, or
//! `FROB_STATE` is configured; otherwise holds process-local state in memory so single-process
//! MCP sessions stay coherent without writing stray files into the working directory.
//!
//! Determinism class `D0`; zero `unsafe`; zero stdout/stderr output (rule L-7); zero `serde`.

#![allow(clippy::result_large_err)]

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
};
use frob_core::id::hash_blob;
use frob_core::refusal::{Repair, RetryPolicy};

use crate::dispatch::in_process::FnHandler;
use crate::dispatch::{DispatchCx, HandlerContext, HandlerTable, ProgressEmit, ResolvedRequest};
use crate::envelope::{Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, RefusalFields, Tree};
use crate::operator::argument_fields;
use crate::registry::{REGISTRY_DIGEST_HEX, VERBS, VerbEntry, tool_name};

const DEFAULT_FOCUS: &str = "orient";
const DEFAULT_NAMESPACE: &str = "default";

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
    scopes: Vec<String>,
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
    if let Some(store) = ctx.store_path {
        return Some(store.with_extension("sessions.json"));
    }
    if let Some(explicit) = env::var_os("FROB_SESSION_STATE")
        && !explicit.is_empty()
    {
        return Some(PathBuf::from(explicit));
    }
    if let Some(state_dir) = env::var_os("FROB_STATE")
        && !state_dir.is_empty()
    {
        return Some(PathBuf::from(state_dir).join("sessions.json"));
    }
    None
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

fn parse_u64_map(node: Option<&Tree>) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    if let Some(entries) = node.and_then(Tree::as_object) {
        for (k, v) in entries {
            if let Some(n) = v.as_int53()
                && let Ok(u) = u64::try_from(n)
            {
                out.insert(k.clone(), u);
            }
        }
    }
    out
}

fn parse_string_vec(node: Option<&Tree>) -> Vec<String> {
    node.and_then(Tree::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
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
            ("schema".to_owned(), text("frob.session.state/1")),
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

    fn from_tree(tree: &Tree) -> Self {
        let active_session = tree
            .get("active_session")
            .and_then(Tree::as_str)
            .map(str::to_owned);
        let implicit_focus = tree
            .get("implicit_focus")
            .and_then(Tree::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_FOCUS)
            .to_owned();
        let mut sessions = BTreeMap::new();
        if let Some(entries) = tree.get("sessions").and_then(Tree::as_object) {
            for (id, node) in entries {
                let rec = SessionRecord {
                    id: node
                        .get("id")
                        .and_then(Tree::as_str)
                        .unwrap_or(id)
                        .to_owned(),
                    namespace: node
                        .get("namespace")
                        .and_then(Tree::as_str)
                        .unwrap_or(DEFAULT_NAMESPACE)
                        .to_owned(),
                    scopes: parse_string_vec(node.get("scopes")),
                    budgets_left: parse_u64_map(node.get("budgets_left")),
                    spend: parse_u64_map(node.get("spend")),
                    focus: node
                        .get("focus")
                        .and_then(Tree::as_str)
                        .unwrap_or(DEFAULT_FOCUS)
                        .to_owned(),
                    open: node.get("open").and_then(Tree::as_bool).unwrap_or(false),
                };
                sessions.insert(id.clone(), rec);
            }
        }
        let mut open_receipts = BTreeMap::new();
        if let Some(entries) = tree.get("open_receipts").and_then(Tree::as_object) {
            for (k, node) in entries {
                if let (Some(d), Some(s)) = (
                    node.get("digest").and_then(Tree::as_str),
                    node.get("session").and_then(Tree::as_str),
                ) {
                    open_receipts.insert(k.clone(), (d.to_owned(), s.to_owned()));
                }
            }
        }
        let mut close_receipts = BTreeMap::new();
        if let Some(entries) = tree.get("close_receipts").and_then(Tree::as_object) {
            for (k, node) in entries {
                if let Some(d) = node.get("digest").and_then(Tree::as_str) {
                    close_receipts.insert(
                        k.clone(),
                        CloseReceipt {
                            request_digest: d.to_owned(),
                            released: parse_string_vec(node.get("released")),
                            spend: parse_u64_map(node.get("spend")),
                        },
                    );
                }
            }
        }
        Self {
            active_session,
            implicit_focus,
            sessions,
            open_receipts,
            close_receipts,
        }
    }

    fn target_open_id(&self, req_session: Option<&str>) -> Option<String> {
        if let Some(sid) = req_session
            && self.sessions.get(sid).is_some_and(|r| r.open)
        {
            return Some(sid.to_owned());
        }
        self.active_session
            .as_ref()
            .filter(|sid| self.sessions.get(*sid).is_some_and(|r| r.open))
            .cloned()
    }
}

fn load_state_from_file(path: &Path) -> Result<SessionState, HandlerFault> {
    if !path.exists() {
        return Ok(SessionState::default());
    }
    let raw = fs::read(path).map_err(|e| unmapped(format!("read session state: {e}")))?;
    let tree =
        Tree::parse(&raw).map_err(|e| unmapped(format!("parse session state: {}", e.message)))?;
    Ok(SessionState::from_tree(&tree))
}

fn save_state_to_file(path: &Path, state: &SessionState) -> Result<(), HandlerFault> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| unmapped(format!("create session state dir: {e}")))?;
    }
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
    ctx: &HandlerContext<'_>,
    f: impl FnOnce(&mut SessionState) -> Result<T, HandlerFault>,
) -> Result<T, HandlerFault> {
    if let Some(path) = state_file_path(ctx) {
        let _guard = FILE_IO_LOCK
            .get_or_init(|| Mutex::new(()))
            .lock()
            .map_err(|_| unmapped("session file lock poisoned"))?;
        let mut state = load_state_from_file(&path)?;
        let out = f(&mut state)?;
        save_state_to_file(&path, &state)?;
        return Ok(out);
    }
    let mut guard = PROCESS_STATE
        .get_or_init(|| Mutex::new(SessionState::default()))
        .lock()
        .map_err(|_| unmapped("session state lock poisoned"))?;
    f(&mut guard)
}

fn resolve_cluster_tools(cluster: &str) -> Option<Vec<&'static VerbEntry>> {
    let by_task_cluster: Vec<&'static VerbEntry> = VERBS
        .iter()
        .filter(|entry| entry.task_clusters.contains(&cluster))
        .collect();
    if !by_task_cluster.is_empty() {
        return Some(by_task_cluster);
    }
    let by_verb_cluster: Vec<&'static VerbEntry> = VERBS
        .iter()
        .filter(|entry| entry.cluster == cluster)
        .collect();
    if !by_verb_cluster.is_empty() {
        return Some(by_verb_cluster);
    }
    None
}

fn valid_cluster_names() -> Vec<&'static str> {
    let mut names = BTreeSet::new();
    for entry in &VERBS {
        names.insert(entry.cluster);
        for &tc in entry.task_clusters {
            names.insert(tc);
        }
    }
    names.into_iter().collect()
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

    let mut scopes = Vec::new();
    if let Some(arr) = req.args.get("scopes").and_then(Tree::as_array) {
        for item in arr {
            let Some(s) = item.as_str() else {
                return Err(bad_input("scopes", "non-string", "array of scope strings"));
            };
            if s.trim().is_empty() {
                return Err(bad_input("scopes", s, "non-empty scope string"));
            }
            if !scopes.iter().any(|existing| existing == s) {
                scopes.push(s.to_owned());
            }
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

    let key = req.common.idempotency_key.as_deref().unwrap_or("");
    let digest_hex = req.digest.to_hex();

    let record = with_state_write(ctx, |state| {
        if !key.is_empty()
            && let Some((prev_digest, prev_id)) = state.open_receipts.get(key)
        {
            if prev_digest != &digest_hex {
                return Err(key_conflict(key));
            }
            if let Some(existing) = state.sessions.get(prev_id) {
                return Ok(existing.clone());
            }
        }

        let seed = format!("frob.session/1\0{key}\0{digest_hex}");
        let id = format!("s:{}", &hash_blob(seed.as_bytes()).to_hex()[..16]);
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
        if !key.is_empty() {
            state.open_receipts.insert(key.to_owned(), (digest_hex, id));
        }
        Ok(rec)
    })?;

    let body = Tree::Obj(vec![
        ("session".to_owned(), text(&record.id)),
        ("namespace".to_owned(), text(&record.namespace)),
        (
            "scopes".to_owned(),
            Tree::Arr(record.scopes.iter().map(text).collect()),
        ),
        ("focus".to_owned(), text(&record.focus)),
    ]);
    completed(&req.verb, &body)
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
    let Some(entries) = resolve_cluster_tools(cluster) else {
        return Err(bad_input(
            "cluster",
            cluster,
            &format!("a registered cluster: {}", valid_cluster_names().join(", ")),
        ));
    };

    with_state_write(ctx, |state| {
        if let Some(sid) = state.target_open_id(req.session.as_deref())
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
        if let Some(sid) = state.target_open_id(req.session.as_deref())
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
                Vec::new(),
                BTreeMap::new(),
                DEFAULT_NAMESPACE.to_owned(),
                state.implicit_focus.clone(),
            ))
        }
    })?;

    let all_tools: Vec<String> = resolve_cluster_tools(&focus)
        .unwrap_or_default()
        .into_iter()
        .map(|entry| tool_name(entry.name))
        .collect();

    if offset > all_tools.len() && offset > 0 {
        return Err(bad_cursor(&offset.to_string()));
    }
    let slice = &all_tools[offset..];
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
        ("focus".to_owned(), text(&focus)),
        ("tools".to_owned(), Tree::Arr(visible)),
    ]);
    completed(&req.verb, &body)
}

fn session_close(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    ctx: &HandlerContext<'_>,
    _sink: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint().map_err(unmapped)?;

    let key = req.common.idempotency_key.as_deref().unwrap_or("");
    let digest_hex = req.digest.to_hex();

    let (released, spend) = with_state_write(ctx, |state| {
        if !key.is_empty()
            && let Some(prev) = state.close_receipts.get(key)
        {
            if prev.request_digest != digest_hex {
                return Err(key_conflict(key));
            }
            return Ok((prev.released.clone(), prev.spend.clone()));
        }

        let (released, spend) = if let Some(sid) = state.target_open_id(req.session.as_deref())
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

        if !key.is_empty() {
            state.close_receipts.insert(
                key.to_owned(),
                CloseReceipt {
                    request_digest: digest_hex,
                    released: released.clone(),
                    spend: spend.clone(),
                },
            );
        }
        Ok((released, spend))
    })?;

    let body = Tree::Obj(vec![
        (
            "released".to_owned(),
            Tree::Arr(released.iter().map(text).collect()),
        ),
        ("spend".to_owned(), u64_map_to_tree(&spend)),
    ]);
    completed(&req.verb, &body)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::dispatch::{
        CommonArgs, Dispatch, DispatchCx, InProcess, InputSchema, Pipeline, Request,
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
