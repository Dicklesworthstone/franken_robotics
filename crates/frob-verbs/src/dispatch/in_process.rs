//! In-process dispatch back end (`ADR-TETHER-03` back end 1, default under `feature = "handlers"`)
//! (bead N32a-04, §32.3).
//!
//! Executes pipeline steps 1–5 via [`Pipeline`], checks step 6 (`FROB-REF-724` when no handler
//! or resource estimator is linked for the requested operation), and routes step 7:
//! - `read`, `mutate`, and `admin` run in the calling process through [`HandlerTable`].
//! - `run` verbs forward to `frobd` via [`DaemonClient`] whenever a daemon answers.
//! - With no daemon answering: CPU-tier `run` runs in process with `executor: in-process`
//!   (plus `no-job-record` at M0 before a local ledger is attached); Device-tier `run` is
//!   refused with `FROB-REF-601`, `pointer: "daemon"`, exit 6, `retry: backoff`, first
//!   repair naming `frobd`.
//!
//! Determinism D0 apart from `cost.wall_ms` and the `executor` warning; prints nothing
//! (L-7); zero `unsafe`.

// Dispatch returns frob-core's public `Refusal` envelope (248 bytes) unboxed, as frob-core does.
#![allow(clippy::result_large_err)]

use std::collections::BTreeMap;
use std::fmt;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;

use frob_core::refusal::{RefusalFingerprint, Repair, RetryPolicy};
use frob_core::registry::refusals::RefusalRegistry;

use crate::envelope::{Bound, Cost, Envelope, FaultContext, HandlerFault, RefusalFields, Warning};
use crate::registry::{Kind, LintError, lookup_in};

use super::pipeline::Pipeline;
use super::socket::{DaemonClient, SocketError};
use super::{
    Dispatch, DispatchCx, DispatchError, Frame, JobRef, JobStream, ProgressFrame, Request,
    ResolvedRequest, RunTier, WireEnvelope,
};

/// Sink through which a [`VerbHandler`] emits progress frames ahead of its terminal envelope.
pub trait ProgressEmit {
    fn emit(&mut self, frame: ProgressFrame);
}

struct VecProgressSink(Vec<Frame>);

impl ProgressEmit for VecProgressSink {
    fn emit(&mut self, frame: ProgressFrame) {
        self.0.push(Frame::Progress(frame));
    }
}

/// Read-only context handed to a [`VerbHandler`] invocation.
#[derive(Debug, Clone, Copy)]
pub struct HandlerContext<'a> {
    pub refusals: &'a RefusalRegistry,
    pub diagnostic_path: &'a str,
    pub store_path: Option<&'a std::path::Path>,
}

impl<'a> HandlerContext<'a> {
    /// Build a refusal envelope resolved against this dispatch instance's refusal registry.
    pub fn refuse(
        &self,
        verb: &str,
        code: &str,
        fields: RefusalFields,
        cost: Cost,
    ) -> Result<Envelope, crate::envelope::EnvelopeError> {
        Envelope::from_code_in(self.refusals, verb, code, fields, cost)
    }

    /// Resolve the envelope meter / chronicle ledger for this dispatch call.
    #[cfg(feature = "meter")]
    #[must_use]
    pub fn meter(&self) -> crate::envelope_meter::Meter {
        match self.store_path {
            Some(path) => crate::envelope_meter::Meter::at(path),
            None => crate::envelope_meter::Meter::for_process(),
        }
    }
}

/// Checked handler work ready to run after admission reserves its compute envelope.
pub type PreparedRun = Box<
    dyn FnOnce(
        &DispatchCx,
        &ResolvedRequest,
        &HandlerContext<'_>,
        &mut dyn ProgressEmit,
    ) -> Result<Envelope, HandlerFault>,
>;

/// Outcome of validating a request before the envelope meter opens or reserves a ledger.
pub enum Preflight {
    /// Request is valid; proceed to admission and call [`VerbHandler::run`].
    Proceed,
    /// Request is valid; proceed to admission and run the prepared closure with checked values.
    Prepared(PreparedRun),
    /// Request matched an already-committed idempotency receipt; return it without charging or
    /// opening a new meter reservation.
    Replay(Box<Envelope>),
}

/// Thin per-verb handler binding living in `frob-verbs::handlers` (or a synthetic test table).
pub trait VerbHandler: Send + Sync {
    /// Validate arguments and inspect any existing idempotency receipt before admission.
    ///
    /// Must do no physical work and create no files or ledger rows. Run verbs override this
    /// (typically via [`CheckedHandler`]) so refused requests and idempotent replays leave the
    /// meter and store untouched.
    fn preflight(
        &self,
        _req: &ResolvedRequest,
        _ctx: &HandlerContext<'_>,
    ) -> Result<Preflight, HandlerFault> {
        Ok(Preflight::Proceed)
    }

    /// Execute one resolved request, emitting zero or more progress frames to `sink` and
    /// returning the terminal [`Envelope`] (or a [`HandlerFault`]).
    fn run(
        &self,
        cx: &DispatchCx,
        req: &ResolvedRequest,
        ctx: &HandlerContext<'_>,
        sink: &mut dyn ProgressEmit,
    ) -> Result<Envelope, HandlerFault>;
}

/// Handler adapter whose single validation/preparation closure runs in [`VerbHandler::preflight`]
/// before admission and produces the checked execution closure (or idempotent replay) once.
pub struct CheckedHandler<P>(pub P);

impl<P> VerbHandler for CheckedHandler<P>
where
    P: Fn(&ResolvedRequest, &HandlerContext<'_>) -> Result<Preflight, HandlerFault> + Send + Sync,
{
    fn preflight(
        &self,
        req: &ResolvedRequest,
        ctx: &HandlerContext<'_>,
    ) -> Result<Preflight, HandlerFault> {
        (self.0)(req, ctx)
    }

    fn run(
        &self,
        cx: &DispatchCx,
        req: &ResolvedRequest,
        ctx: &HandlerContext<'_>,
        sink: &mut dyn ProgressEmit,
    ) -> Result<Envelope, HandlerFault> {
        match (self.0)(req, ctx)? {
            Preflight::Proceed => Err(HandlerFault::Unmapped(
                "CheckedHandler preflight returned Proceed without an executor".to_owned(),
            )),
            Preflight::Prepared(work) => work(cx, req, ctx, sink),
            Preflight::Replay(env) => Ok(*env),
        }
    }
}

/// Closure adapter implementing [`VerbHandler`].
pub struct FnHandler<F>(pub F);

impl<F> VerbHandler for FnHandler<F>
where
    F: Fn(
            &DispatchCx,
            &ResolvedRequest,
            &HandlerContext<'_>,
            &mut dyn ProgressEmit,
        ) -> Result<Envelope, HandlerFault>
        + Send
        + Sync,
{
    fn run(
        &self,
        cx: &DispatchCx,
        req: &ResolvedRequest,
        ctx: &HandlerContext<'_>,
        sink: &mut dyn ProgressEmit,
    ) -> Result<Envelope, HandlerFault> {
        (self.0)(cx, req, ctx, sink)
    }
}

/// Static/runtime map from registered verb name -> [`VerbHandler`].
#[derive(Default)]
pub struct HandlerTable {
    handlers: BTreeMap<String, Arc<dyn VerbHandler>>,
}

impl fmt::Debug for HandlerTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HandlerTable")
            .field("count", &self.handlers.len())
            .finish()
    }
}

impl HandlerTable {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            handlers: BTreeMap::new(),
        }
    }

    /// Register `handler` for `verb` (replaces any prior handler for the same name).
    pub fn register(
        &mut self,
        verb: impl Into<String>,
        handler: Arc<dyn VerbHandler>,
    ) -> &mut Self {
        self.handlers.insert(verb.into(), handler);
        self
    }

    #[must_use]
    pub fn get(&self, verb: &str) -> Option<&Arc<dyn VerbHandler>> {
        self.handlers.get(verb)
    }

    #[must_use]
    pub fn contains(&self, verb: &str) -> bool {
        self.handlers.contains_key(verb)
    }

    /// Reject two registry names bound to the same handler object.
    pub fn check_one_name_per_handler(&self) -> Result<(), LintError> {
        let mut names = BTreeMap::new();
        for (name, handler) in &self.handlers {
            if let Some(prior) = names.insert(Arc::as_ptr(handler).cast::<()>(), name) {
                return Err(LintError::new(
                    name,
                    "NJL-04",
                    "same-handler",
                    name,
                    format!("shares the handler bound to `{prior}`"),
                ));
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.handlers.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.handlers.is_empty()
    }
}

/// In-process dispatch back end (`ADR-TETHER-03` back end 1).
#[derive(Debug)]
pub struct InProcess {
    pipeline: Pipeline,
    table: HandlerTable,
    daemon: Option<DaemonClient>,
    has_local_ledger: bool,
    diagnostic_path: String,
    registries_root: Option<std::path::PathBuf>,
    store_path: Option<std::path::PathBuf>,
    #[cfg(feature = "meter")]
    synthetic_fixture: bool,
    #[cfg(feature = "meter")]
    reserve_before_check: bool,
}

impl InProcess {
    /// Construct an in-process back end over `pipeline` and `table` with no daemon attached.
    #[must_use]
    pub fn new(pipeline: Pipeline, table: HandlerTable) -> Self {
        Self {
            pipeline,
            table,
            daemon: None,
            has_local_ledger: false,
            diagnostic_path: ".frob/diag/dispatch-fault.txt".to_owned(),
            registries_root: std::env::var_os("FROB_REGISTRIES_ROOT").map(Into::into),
            store_path: None,
            #[cfg(feature = "meter")]
            synthetic_fixture: false,
            #[cfg(feature = "meter")]
            reserve_before_check: false,
        }
    }

    /// N32a-04 compares two deterministic, synthetic evaluators. Neither
    /// executes a world or owns an occupancy interval. Bind both parts of
    /// this fixture here so no supplied handler can opt out of admission.
    pub(super) fn synthetic_fixture() -> Self {
        Self {
            #[cfg(feature = "meter")]
            synthetic_fixture: true,
            ..Self::new(
                super::fixture::synthetic_pipeline(),
                super::fixture::synthetic_handler_table(),
            )
        }
    }

    /// Attach a [`DaemonClient`] for step-7 `run`-verb routing and `attach` forwarding.
    #[must_use]
    pub fn with_daemon(mut self, daemon: DaemonClient) -> Self {
        self.daemon = Some(daemon);
        self
    }

    /// Mark whether a local single-writer ledger is attached (false at M0 -> `no-job-record`
    /// warning on in-process CPU-tier `run` calls).
    #[must_use]
    pub const fn with_local_ledger(mut self, has_local_ledger: bool) -> Self {
        self.has_local_ledger = has_local_ledger;
        self
    }

    #[must_use]
    pub fn with_registries_root(mut self, root: Option<std::path::PathBuf>) -> Self {
        self.registries_root = root;
        self
    }

    /// Override the ledger / envelope meter store path for this dispatch instance instead of
    /// reading `FROB_STORE` / `FROB_STATE` / `chronicle/ledger.db`.
    #[must_use]
    pub fn with_store_path(mut self, path: impl Into<std::path::PathBuf>) -> Self {
        self.store_path = Some(path.into());
        self
    }

    /// Negative control (RC2-47): reverse admission order so the envelope meter reserves before
    /// `VerbHandler::preflight` checks arguments.
    #[cfg(feature = "meter")]
    #[must_use]
    pub const fn with_reserve_before_check(mut self, reserve_before_check: bool) -> Self {
        self.reserve_before_check = reserve_before_check;
        self
    }

    #[must_use]
    pub const fn pipeline(&self) -> &Pipeline {
        &self.pipeline
    }

    #[must_use]
    pub const fn table(&self) -> &HandlerTable {
        &self.table
    }

    fn execute_local(
        &self,
        cx: &DispatchCx,
        resolved: &ResolvedRequest,
        handler: &dyn VerbHandler,
        local_run: bool,
        _launcher_token: Option<&str>,
    ) -> Result<JobStream, DispatchError> {
        cx.checkpoint()?;
        let refusals = self.pipeline.refusals();
        let ctx = HandlerContext {
            refusals,
            diagnostic_path: &self.diagnostic_path,
            store_path: self.store_path.as_deref(),
        };
        let mut sink = VecProgressSink(Vec::new());

        let fault = || {
            Envelope::internal_fault(
                &FaultContext {
                    verb: resolved.verb.clone(),
                    idempotency_key: resolved.common.idempotency_key.clone(),
                    diagnostic_path: self.diagnostic_path.clone(),
                },
                Cost::ZERO,
            )
        };
        let map_handler_fault = |err: HandlerFault| match err {
            HandlerFault::Unmapped(_) => fault(),
            HandlerFault::Refused { code, fields } => {
                Envelope::from_code_in(refusals, &resolved.verb, &code, fields, Cost::ZERO)
                    .unwrap_or_else(|_| fault())
            }
        };
        let finalize_env = |mut env: Envelope, mut sink: VecProgressSink| {
            if resolved.bound != Bound::new() {
                env = env.with_bound(resolved.bound.clone());
            }
            if local_run {
                env = env.with_warning(Warning::executor_in_process());
                if !self.has_local_ledger
                    && let Ok(w) = Warning::new(
                        "no-job-record",
                        "no local job ledger attached at M0; run has no persisted job record",
                    )
                {
                    env = env.with_warning(w);
                }
            }
            let wire = WireEnvelope::from_envelope(&env, refusals)?;
            sink.0.push(Frame::Envelope(wire));
            JobStream::from_frames(sink.0, None)
        };

        #[cfg(feature = "meter")]
        let reserve_first = self.reserve_before_check;
        #[cfg(not(feature = "meter"))]
        let reserve_first = false;

        let preflight = if !reserve_first {
            match panic::catch_unwind(AssertUnwindSafe(|| handler.preflight(resolved, &ctx))) {
                Ok(Ok(Preflight::Replay(env))) => {
                    let env = if env.verb() == resolved.verb {
                        *env
                    } else {
                        fault()
                    };
                    return finalize_env(env, sink);
                }
                Ok(Ok(other)) => Some(other),
                Ok(Err(err)) => return finalize_env(map_handler_fault(err), sink),
                Err(_) => return finalize_env(fault(), sink),
            }
        } else {
            None
        };

        #[cfg(feature = "meter")]
        let event_read =
            resolved.verb == "control.symmetry" && resolved.args.get("events").is_some();
        #[cfg(feature = "meter")]
        let run = if (local_run || event_read) && !self.synthetic_fixture {
            use crate::envelope_meter::{Error, local};
            match local::start(
                resolved,
                _launcher_token,
                self.registries_root.as_deref(),
                self.pipeline.budget().map(Arc::as_ref),
                self.store_path.as_deref(),
            ) {
                Ok(run) => Some(run),
                Err(Error::Refused(r)) => {
                    let env = local::refusal(&resolved.verb, &r)?;
                    return Ok(JobStream::single_envelope(WireEnvelope::from_envelope(
                        &env, refusals,
                    )?));
                }
                Err(Error::State(e)) => return Err(DispatchError::Protocol(e)),
            }
        } else {
            None
        };
        #[cfg(feature = "meter")]
        let limited = run.as_ref().map(|r| cx.bounded_by(r.admission.deadline));
        #[cfg(feature = "meter")]
        let cx = limited.as_ref().unwrap_or(cx);

        let outcome = panic::catch_unwind(AssertUnwindSafe(|| match preflight {
            Some(Preflight::Prepared(work)) => work(cx, resolved, &ctx, &mut sink),
            Some(Preflight::Proceed) | None => handler.run(cx, resolved, &ctx, &mut sink),
            Some(Preflight::Replay(_)) => unreachable!("replay returned before admission"),
        }));

        let env = match outcome {
            Ok(Ok(e)) if e.verb() == resolved.verb => e,
            Ok(Ok(_)) | Err(_) => fault(),
            Ok(Err(err)) => map_handler_fault(err),
        };
        #[cfg(feature = "meter")]
        let env = match run {
            Some(run) => run.finish(cx, env)?,
            None => env,
        };

        finalize_env(env, sink)
    }

    fn refuse_no_daemon_device(&self, verb: &str) -> Result<JobStream, DispatchError> {
        let refusals = self.pipeline.refusals();
        let fields = RefusalFields {
            message: "device-tier run requires frobd, but no daemon is answering".to_owned(),
            pointer: "daemon".to_owned(),
            observed: "no frobd answering".to_owned(),
            required: "running frobd owning the device".to_owned(),
            unit: String::new(),
            detail: None,
            affected_claims: Vec::new(),
            retry: RetryPolicy::Backoff,
            repairs: vec![
                Repair::with_detail(
                    "frobd --state-root ~/.frob",
                    "Start the local daemon frobd so it owns the device and job ledger.",
                ),
                Repair::with_detail(
                    "frob sim run --tier referee",
                    "Use a CPU-tier run that can execute in process without a daemon.",
                ),
            ],
        };
        let env = Envelope::from_code_in_with_fingerprint(
            refusals,
            verb,
            "FROB-REF-601",
            fields,
            Some(RefusalFingerprint::new("daemon", "daemon-unavailable")),
            Cost::ZERO,
        )
        .unwrap_or_else(|_| {
            Envelope::internal_fault(
                &FaultContext {
                    verb: verb.to_owned(),
                    idempotency_key: None,
                    diagnostic_path: self.diagnostic_path.clone(),
                },
                Cost::ZERO,
            )
        });
        Ok(JobStream::single_envelope(WireEnvelope::from_envelope(
            &env, refusals,
        )?))
    }
}

fn is_daemon_unreachable_err(err: &DispatchError) -> bool {
    match err {
        // Socket errors come from checking the path or establishing the connection.
        // Once connected, DaemonClient reports transport failures as DispatchError::Io.
        // A reset during that exchange cannot establish whether the daemon admitted the
        // request. Running it locally could duplicate its effects across two ledgers.
        DispatchError::Socket(SocketError::Io(io_err)) => matches!(
            io_err.kind(),
            std::io::ErrorKind::NotFound
                | std::io::ErrorKind::ConnectionRefused
                | std::io::ErrorKind::ConnectionReset
        ),
        _ => false,
    }
}

impl Dispatch for InProcess {
    fn submit(&self, cx: &DispatchCx, req: &Request) -> Result<JobStream, DispatchError> {
        cx.checkpoint()?;

        // Steps 1–5: Locate, Validate, Authorize, Resolve, Digest.
        let resolved = match self.pipeline.prepare(req)? {
            Ok(r) => r,
            Err(refusal_env) => return Ok(JobStream::single_envelope(refusal_env)),
        };

        // Step 6: Implemented? Missing handler in this build -> FROB-REF-724 (exit 5).
        let Some(handler) = self.table.get(&resolved.verb) else {
            let env = self.pipeline.refusal_envelope(
                &resolved.verb,
                "FROB-REF-724",
                RefusalFields {
                    message: format!(
                        "verb `{}` has no handler linked in this build",
                        resolved.verb
                    ),
                    pointer: "/verb".to_owned(),
                    observed: resolved.verb.clone(),
                    required: "a linked handler in this build".to_owned(),
                    unit: String::new(),
                    detail: None,
                    affected_claims: Vec::new(),
                    retry: RetryPolicy::Never,
                    repairs: vec![Repair::with_detail(
                        "frob capabilities --json",
                        "List the verbs and capabilities linked in this build.",
                    )],
                },
            )?;
            return Ok(JobStream::single_envelope(env));
        };

        // An estimate shares a digest with the run, but must never submit that job.
        // Until N32a-15 links estimators, refuse before either execution route.
        if resolved.common.estimate_only {
            let entry = lookup_in(self.pipeline.verbs(), &resolved.verb).ok_or_else(|| {
                DispatchError::Protocol("resolved verb missing from the dispatch registry".into())
            })?;
            let env = self.pipeline.refusal_envelope(
                entry.name,
                "FROB-REF-724",
                RefusalFields {
                    message: format!(
                        "Resource estimate unavailable for `{}` (reason=not-linked, mechanism=estimate, declared_tier={}). No work was submitted.",
                        entry.name, entry.tier
                    ),
                    pointer: "/mechanism".to_owned(),
                    observed: "estimate".to_owned(),
                    required: "a linked resource estimator".to_owned(),
                    unit: String::new(),
                    detail: None,
                    affected_claims: Vec::new(),
                    retry: RetryPolicy::Never,
                    repairs: vec![Repair::with_detail(
                        "frob capabilities --json",
                        "Check which capabilities are available in this build.",
                    )],
                },
            )?;
            return Ok(JobStream::single_envelope(env));
        }

        // Step 7: Route by (kind, run_tier, daemon reachability).
        match resolved.kind {
            Kind::Read | Kind::Mutate | Kind::Admin => {
                self.execute_local(cx, &resolved, handler.as_ref(), false, None)
            }
            Kind::Run => {
                if let Some(daemon) = &self.daemon {
                    match daemon.call_request(cx, req) {
                        Ok(stream) => return Ok(stream),
                        Err(err) if is_daemon_unreachable_err(&err) => {
                            // No connection was established and no request was sent.
                            // Fall through to the no-daemon branch below.
                        }
                        Err(err) => return Err(err),
                    }
                }
                match resolved.run_tier {
                    RunTier::Cpu => self.execute_local(
                        cx,
                        &resolved,
                        handler.as_ref(),
                        true,
                        req.envelope_token.as_deref(),
                    ),
                    RunTier::Device => self.refuse_no_daemon_device(&resolved.verb),
                }
            }
        }
    }

    fn attach(&self, cx: &DispatchCx, job: &JobRef) -> Result<JobStream, DispatchError> {
        cx.checkpoint()?;
        if let Some(daemon) = &self.daemon {
            match daemon.call_attach(cx, job, None) {
                Ok(stream) => return Ok(stream),
                Err(err) if is_daemon_unreachable_err(&err) => {}
                Err(err) => return Err(err),
            }
        }
        self.refuse_no_daemon_device("job.wait")
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::dispatch::fixture;
    use crate::dispatch::rpc::RpcServerHandle;
    use crate::dispatch::socket::test_socket_path;
    use crate::envelope::{ExitCode, Tree};

    use super::*;

    #[test]
    fn not_implemented_724() {
        let inproc = fixture::synthetic_in_process();
        let req = Request::new("unimpl.verb", Tree::parse(b"{}").unwrap());
        let (_progress, env) = inproc
            .submit(&DispatchCx::new(), &req)
            .expect("submit ok")
            .into_parts()
            .expect("envelope");
        assert_eq!(env.refusal_code(), Some("FROB-REF-724"));
        assert_eq!(env.exit(), ExitCode::Capability);
        assert_eq!(
            env.tree()
                .get("refusal")
                .and_then(|r| r.get("retry"))
                .and_then(Tree::as_str),
            Some("never")
        );
    }

    #[test]
    fn estimate_does_not_submit_cpu_or_device_jobs_to_a_daemon() {
        use crate::dispatch::{CommonArgs, InputSchema};

        let refusals = fixture::synthetic_refusals();
        let sock = test_socket_path("estimate");
        let server = RpcServerHandle::spawn_current_uid(
            &sock,
            fixture::synthetic_dispatch_service(),
            refusals.clone(),
        )
        .unwrap();
        let client = DaemonClient::new(&sock, refusals.clone()).unwrap();
        // Like the CLI, serve the schema with the registry's common controls.
        let entry = *lookup_in(fixture::SYNTHETIC_VERBS, "sim.run").unwrap();
        let raw = fixture::synthetic_schema_json(entry.name);
        let merged = entry.input_schema_with_common_fields_json(raw).unwrap();
        let schema = InputSchema::compile_for(&entry, &merged, &refusals).unwrap();
        let pipe = Pipeline::new(
            vec![entry],
            [(entry.name.to_owned(), schema)].into(),
            refusals,
        );
        let runner = InProcess::new(pipe, fixture::synthetic_handler_table()).with_daemon(client);
        let cx = DispatchCx::new();
        for tier in ["cpu", "device"] {
            let args = Tree::Obj(vec![
                ("design".into(), Tree::Str("quad-a".into())),
                ("duration_s".into(), Tree::Num("1".into())),
                ("tier".into(), Tree::Str(tier.into())),
            ]);
            let run = Request::new(entry.name, args);
            let request = run.clone().with_common(CommonArgs {
                estimate_only: true,
                ..Default::default()
            });
            let before = server.request_count();
            let (progress, env) = runner.submit(&cx, &request).unwrap().into_parts().unwrap();
            assert!(progress.is_empty());
            assert_eq!(env.refusal_code(), Some("FROB-REF-724"), "{}", env.as_str());
            assert_eq!(server.request_count(), before);
            let (_, env) = runner.submit(&cx, &run).unwrap().into_parts().unwrap();
            assert_eq!(env.exit(), ExitCode::Completed, "{}", env.as_str());
            assert_eq!(server.request_count(), before + 1);
        }
        server.shutdown().unwrap();
    }

    #[test]
    fn route_by_kind_and_daemon() {
        let refusals = fixture::synthetic_refusals();
        let sock = test_socket_path("route");
        let server_backend = fixture::synthetic_dispatch_service();
        let server = RpcServerHandle::spawn_current_uid(&sock, server_backend, refusals.clone())
            .expect("spawn server");

        // Build an InProcess client with an instrumented local `sim.run` counter so we can
        // prove the client handler table is NOT called while the server is up, and IS called
        // when the server is down.
        let local_calls = Arc::new(AtomicU64::new(0));
        let local_calls_c = Arc::clone(&local_calls);
        let mut table = fixture::synthetic_handler_table();
        let inner = table.get("sim.run").expect("sim.run handler").clone();
        table.register(
            "sim.run",
            Arc::new(FnHandler(
                move |cx: &DispatchCx,
                      req: &ResolvedRequest,
                      ctx: &HandlerContext<'_>,
                      sink: &mut dyn ProgressEmit| {
                    local_calls_c.fetch_add(1, Ordering::SeqCst);
                    inner.run(cx, req, ctx, sink)
                },
            )),
        );

        let daemon_client = DaemonClient::new(&sock, refusals.clone()).expect("client");
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let scratch_store = std::env::temp_dir()
            .join(format!("frob-inproc-route-{}-{nanos}", std::process::id()))
            .join("ledger.db");
        let inproc = InProcess::new(fixture::synthetic_pipeline(), table)
            .with_daemon(daemon_client)
            .with_store_path(scratch_store);

        let cpu_run = Request::new(
            "sim.run",
            Tree::parse(br#"{"design":"quad-a","duration_s":1.0,"tier":"cpu"}"#).unwrap(),
        );

        // 1. With server loop up: CPU-tier `run` routes to daemon; server counter rises by 1;
        //    client handler table is NOT called.
        assert_eq!(server.request_count(), 0);
        let (prog_daemon, env_daemon) = inproc
            .submit(&DispatchCx::new(), &cpu_run)
            .expect("submit via daemon")
            .into_parts()
            .expect("envelope");
        assert_eq!(env_daemon.exit(), ExitCode::Completed);
        assert!(!prog_daemon.is_empty(), "run verb emits progress frames");
        assert_eq!(
            server.request_count(),
            1,
            "daemon must have served the run call"
        );
        assert_eq!(
            local_calls.load(Ordering::SeqCst),
            0,
            "client handler table must not run while daemon answers"
        );

        // 2. Shut the server down: the same CPU-tier `run` now runs in process with the
        //    `executor-in-process` and `no-job-record` warnings.
        let _stats = server.shutdown().expect("shutdown server");
        let (_prog_local, env_local) = inproc
            .submit(&DispatchCx::new(), &cpu_run)
            .expect("submit no-daemon")
            .into_parts()
            .expect("envelope");
        assert_eq!(env_local.exit(), ExitCode::Completed);
        assert_eq!(
            local_calls.load(Ordering::SeqCst),
            1,
            "client handler table must run when daemon is down"
        );
        let warnings: Vec<&str> = env_local
            .tree()
            .get("warnings")
            .and_then(Tree::as_array)
            .expect("warnings")
            .iter()
            .filter_map(|w| w.get("code").and_then(Tree::as_str))
            .collect();
        assert!(
            warnings.contains(&"executor-in-process"),
            "missing executor-in-process warning: {warnings:?}"
        );
        assert!(
            warnings.contains(&"no-job-record"),
            "missing M0 no-job-record warning: {warnings:?}"
        );
    }

    #[test]
    fn daemon_fallback_distinguishes_connect_failure_from_exchange_failure() {
        use std::io::{Error, ErrorKind};

        for kind in [
            ErrorKind::NotFound,
            ErrorKind::ConnectionRefused,
            ErrorKind::ConnectionReset,
        ] {
            let before_send = DispatchError::Socket(SocketError::Io(Error::from(kind)));
            assert!(
                is_daemon_unreachable_err(&before_send),
                "a failed connection with {kind:?} can fall back"
            );
            let after_connect = DispatchError::Io(Error::from(kind));
            assert!(
                !is_daemon_unreachable_err(&after_connect),
                "an exchange failure with {kind:?} must not repeat a possibly admitted run"
            );
        }
        for kind in [ErrorKind::BrokenPipe, ErrorKind::TimedOut] {
            assert!(!is_daemon_unreachable_err(&DispatchError::Io(Error::from(
                kind
            ))));
        }
        let denied =
            DispatchError::Socket(SocketError::Io(Error::from(ErrorKind::PermissionDenied)));
        assert!(
            !is_daemon_unreachable_err(&denied),
            "socket access failures must not bypass the configured daemon"
        );
    }

    #[test]
    fn connected_daemon_disconnect_does_not_execute_local_handler() {
        use std::io::{BufRead, BufReader, ErrorKind};
        use std::thread;
        use std::time::{Duration, Instant};

        use crate::dispatch::socket::{SocketConfig, bind_socket_0600, current_uid};

        let refusals = fixture::synthetic_refusals();
        let sock = test_socket_path("disconnect");
        let uid = current_uid().expect("current uid");
        let listener = bind_socket_0600(&sock, uid).expect("bind test daemon");
        listener.set_nonblocking(true).expect("bounded accept");

        let local_calls = Arc::new(AtomicU64::new(0));
        let calls = Arc::clone(&local_calls);
        let mut table = fixture::synthetic_handler_table();
        let inner = Arc::clone(table.get("sim.run").expect("sim.run handler"));
        table.register(
            "sim.run",
            Arc::new(FnHandler(
                move |cx: &DispatchCx,
                      req: &ResolvedRequest,
                      ctx: &HandlerContext<'_>,
                      sink: &mut dyn ProgressEmit| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    inner.run(cx, req, ctx, sink)
                },
            )),
        );
        let config = SocketConfig::new(&sock)
            .expect("socket config")
            .with_timeout(Duration::from_secs(2));
        let inproc = InProcess::new(fixture::synthetic_pipeline(), table)
            .with_daemon(DaemonClient::with_config(config, refusals));

        let peer = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(2);
            let stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline, "client never connected");
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("accept client: {error}"),
                }
            };
            stream.set_nonblocking(false).expect("blocking connection");
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .expect("bounded request read");
            let mut request_line = String::new();
            BufReader::new(stream)
                .read_line(&mut request_line)
                .expect("receive complete request");
            assert!(
                request_line.ends_with('\n'),
                "request frame must be complete"
            );
            Tree::parse(request_line.as_bytes()).expect("valid request JSON");
            // A daemon can execute a complete request and lose its reply. Closing
            // without an envelope must never cause the client to rerun the handler.
        });

        let req = Request::new(
            "sim.run",
            Tree::parse(br#"{"design":"quad-a","duration_s":1.0,"tier":"cpu"}"#).unwrap(),
        );
        let result = inproc.submit(&DispatchCx::new(), &req);
        peer.join().expect("test daemon disconnected");
        assert!(
            result.is_err(),
            "an interrupted exchange must propagate its transport error"
        );
        assert_eq!(
            local_calls.load(Ordering::SeqCst),
            0,
            "the CPU handler must not run after contacting the daemon"
        );
    }

    #[test]
    fn refusal_601_no_daemon() {
        let inproc = fixture::synthetic_in_process();

        // Device-tier `run` with no daemon -> exit 6, FROB-REF-601, pointer `daemon`,
        // retry `backoff`, first repair naming `frobd`.
        let dev_run = Request::new(
            "sim.gpu",
            Tree::parse(br#"{"design":"quad-a","duration_s":1.0,"tier":"device"}"#).unwrap(),
        );
        let (_prog, env) = inproc
            .submit(&DispatchCx::new(), &dev_run)
            .expect("submit ok")
            .into_parts()
            .expect("envelope");
        assert_eq!(env.exit(), ExitCode::Unavailable);
        assert_eq!(env.exit().code(), 6);
        assert_eq!(env.refusal_code(), Some("FROB-REF-601"));
        let r = env.tree().get("refusal").expect("refusal block");
        assert_eq!(r.get("pointer").and_then(Tree::as_str), Some("daemon"));
        assert_eq!(r.get("retry").and_then(Tree::as_str), Some("backoff"));
        let fp = r.get("fingerprint").expect("6xx fingerprint block");
        assert_eq!(fp.get("device").and_then(Tree::as_str), Some("daemon"));
        assert_eq!(
            fp.get("digest").and_then(Tree::as_str),
            Some("daemon-unavailable")
        );
        assert_eq!(
            env.read().refusal_fingerprint(),
            Some(&RefusalFingerprint::new("daemon", "daemon-unavailable"))
        );
        let first_repair = r
            .get("repairs")
            .and_then(Tree::as_array)
            .and_then(|a| a.first())
            .and_then(|x| x.get("action"))
            .and_then(Tree::as_str)
            .unwrap_or("");
        assert!(
            first_repair.contains("frobd"),
            "first repair must name frobd, got `{first_repair}`"
        );

        // CPU-tier `run` in the exact same no-daemon state runs in process with `executor-in-process`.
        let cpu_run = Request::new(
            "sim.run",
            Tree::parse(br#"{"design":"quad-a","duration_s":1.0,"tier":"cpu"}"#).unwrap(),
        );
        let (_prog2, env2) = inproc
            .submit(&DispatchCx::new(), &cpu_run)
            .expect("submit ok")
            .into_parts()
            .expect("envelope");
        assert_eq!(env2.exit(), ExitCode::Completed);
        assert!(
            matches!(env2.tree().get("delta"), None | Some(Tree::Null)),
            "a synthetic fixture must never settle a real job"
        );
        let warnings: Vec<&str> = env2
            .tree()
            .get("warnings")
            .and_then(Tree::as_array)
            .expect("warnings")
            .iter()
            .filter_map(|w| w.get("code").and_then(Tree::as_str))
            .collect();
        assert!(warnings.contains(&"executor-in-process"));
    }

    #[test]
    fn refusal_6xx_envelope_fingerprint_contract() {
        use crate::envelope::{base_schema, read_envelope_with};
        use frob_core::refusal::{Refusal, RefusalCode};

        let refusals = fixture::synthetic_refusals();
        let schema = base_schema().expect("frob.envelope/1 schema compiles");

        let mk_fields = |msg: &str| RefusalFields {
            message: msg.to_owned(),
            pointer: "/device/cuda:0".to_owned(),
            observed: "obs".to_owned(),
            required: "req".to_owned(),
            unit: "device".to_owned(),
            detail: None,
            affected_claims: Vec::new(),
            retry: RetryPolicy::AfterChange,
            repairs: vec![Repair::new("frob spark check")],
        };

        // 1. 601 without fingerprint fails at Envelope construction.
        assert!(
            Envelope::from_code_in(
                &refusals,
                "sim.gpu",
                "FROB-REF-601",
                mk_fields("lost"),
                Cost::ZERO
            )
            .is_err()
        );
        // 2. 601 with null digest fails at Envelope construction.
        assert!(
            Envelope::from_code_in_with_fingerprint(
                &refusals,
                "sim.gpu",
                "FROB-REF-601",
                mk_fields("lost"),
                Some(RefusalFingerprint::missing("cuda:0")),
                Cost::ZERO,
            )
            .is_err()
        );
        // 3. 606 with null digest passes construction, canonical JSON, and schema reader.
        let r606 = Refusal::new(
            RefusalCode::FrobRef606,
            "fingerprint missing",
            "/device/cuda:0/fingerprint",
            "null",
            "current digest",
            "blake3-hex",
            RetryPolicy::AfterChange,
            vec![Repair::new("frob spark fingerprint")],
        )
        .with_fingerprint(RefusalFingerprint::missing("cuda:0"));
        let env606 = Envelope::from_refusal("sim.gpu", &r606, Cost::ZERO).expect("606 envelope");
        let wire606 = env606.to_canonical().expect("canonical 606");
        let parsed606 =
            read_envelope_with(wire606.as_bytes(), schema, &refusals).expect("read 606");
        assert_eq!(parsed606.exit().code(), 6);
        assert_eq!(
            parsed606.refusal_fingerprint(),
            Some(&RefusalFingerprint::missing("cuda:0"))
        );

        // 4. Negative schema control: rewriting code 606 -> 601 while keeping digest:null MUST fail schema validation.
        let mutated_null_601 = wire606.as_str().replace("FROB-REF-606", "FROB-REF-601");
        assert!(
            read_envelope_with(mutated_null_601.as_bytes(), schema, &refusals).is_err(),
            "schema must reject 601 with digest:null"
        );

        // 5. Negative schema control: non-6xx with fingerprint fails at construction.
        assert!(
            Envelope::from_code_in_with_fingerprint(
                &refusals,
                "design.check",
                "FROB-REF-802",
                mk_fields("bad arg"),
                Some(RefusalFingerprint::new("cuda:0", "deadbeef")),
                Cost::ZERO,
            )
            .is_err()
        );
    }
}
