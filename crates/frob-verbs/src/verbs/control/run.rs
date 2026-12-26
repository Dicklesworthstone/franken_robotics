//! One immutable manifest per resolved controller, task and set of world
//! addresses. Invocation keys and trace IDs belong to separate ledger rows.

use std::path::{Path, PathBuf};

use frob_chronicle::m0::{self, TableId, Txn};
use frob_core::{
    id::{Blake3, hash_blob},
    stack::BUILT_UNDER,
};

use super::{
    DispatchCx, Envelope, Fixture, HandlerFault, JsonBody, Preflight, ResolvedRequest, Tree,
    answer, controller, episodes, invalid,
};
use crate::handlers::sim_run::{
    covers_fixture_horizon,
    referee::{BudgetStop, commit_budget_stop, finish_outcome, finish_replay},
    stack_guard::{
        conflict_803, enforce_same_stack, num, object, parse_stored_stack, stack_identity_tree,
        text, unmapped,
    },
};

pub(super) fn digest(t: &Tree) -> Result<Blake3, HandlerFault> {
    Ok(hash_blob(t.to_canonical().map_err(unmapped)?.as_bytes()))
}

struct Plan {
    f: Fixture,
    sim: bool,
    seed: u64,
    worlds: u32,
    steps: u32,
    manifest: Tree,
    id: String,
    digest: Blake3,
}

fn arg<'a>(req: &'a ResolvedRequest, key: &str) -> &'a str {
    req.args.get(key).and_then(Tree::as_str).unwrap_or_default()
}

impl Plan {
    fn new(req: &ResolvedRequest) -> Result<Self, HandlerFault> {
        let sim = req.verb == "sim.run";
        let f = controller(req)?;
        for (key, expected) in [
            ("design", f.design()),
            ("task", f.task()),
            ("tier", "referee"),
        ] {
            let supplied = arg(req, key);
            if supplied != expected {
                return Err(invalid(key, supplied, expected));
            }
        }
        if req.common.estimate_only || req.args.get("perturb_ulp").is_some() {
            return Err(invalid(
                "controller",
                arg(req, "controller"),
                "a fixture run without estimates or perturbations",
            ));
        }
        if sim && let Some(scene) = req.args.get("scene").and_then(Tree::as_str) {
            return Err(invalid(
                "scene",
                scene,
                "omit --scene because the controller fixture supplies its own world",
            ));
        }
        if sim && let Some(hold) = req.args.get("hold").and_then(Tree::as_str) {
            return Err(invalid(
                "hold",
                hold,
                "omit --hold because the controller fixture supplies its own initial pose",
            ));
        }
        if sim && !covers_fixture_horizon(arg(req, "seconds")) {
            return Err(invalid(
                "seconds",
                arg(req, "seconds"),
                "a cap of at least one second on the referee tick grid",
            ));
        }
        let count = req.args.get("worlds").and_then(Tree::as_int53).unwrap_or(0);
        let cap = if sim { 1 } else { 10_000 };
        if !(1..=cap).contains(&count) {
            return Err(invalid("worlds", &count.to_string(), &format!("1..={cap}")));
        }
        let worlds = count as u32;
        let key = if sim { "seed" } else { "run_seed" };
        let seed = arg(req, key)
            .parse::<u64>()
            .map_err(|_| invalid(key, arg(req, key), "a decimal u64"))?;
        let steps = if f.terrain().is_some() { 100 } else { 1 };
        let manifest = object([
            ("schema", text("frob.fixture.run/1")),
            ("verb", text(&req.verb)),
            ("design", text(f.design())),
            ("model_id", text(f.model_id())),
            ("task", text(f.task())),
            ("task_digest", text(f.task_digest())),
            ("controller_id", text(f.identity())),
            ("tier", text("referee")),
            ("standing", text("synthetic")),
            ("steps_per_episode", num(steps)),
            ("run_seed", text(seed)),
            ("worlds", num(worlds)),
            ("stack", stack_identity_tree(&BUILT_UNDER)),
        ]);
        let digest = digest(&manifest)?;
        Ok(Self {
            f,
            sim,
            seed,
            worlds,
            steps,
            manifest,
            id: format!("r:{digest}"),
            digest,
        })
    }

    fn answer(&self, req: &ResolvedRequest, result: &Tree) -> Result<Envelope, HandlerFault> {
        answer(
            &req.verb,
            &self.f,
            self.digest,
            Some(self.seed),
            JsonBody::from_term(result).map_err(unmapped)?,
        )
    }

    fn replay(&self, req: &ResolvedRequest, stored: &[u8]) -> Result<Envelope, HandlerFault> {
        let receipt = Tree::parse(stored).map_err(|e| unmapped(e.message))?;
        let expected = receipt
            .get("request_digest")
            .and_then(Tree::as_str)
            .ok_or_else(|| unmapped("missing fixture request digest"))?;
        if expected != req.digest.to_hex() {
            return Err(conflict_803(
                "key already binds a different request",
                req.digest.to_hex(),
                expected,
            ));
        }
        check_stack(&receipt)?;
        let data = receipt
            .get("result")
            .ok_or_else(|| unmapped("missing fixture result"))?;
        if receipt.get("run_id") != Some(&text(&self.id))
            || data.get("run") != Some(&text(&self.id))
            || receipt.get("model_id") != Some(&text(self.f.model_id()))
            || receipt.get("seed") != Some(&text(self.seed))
            || data.get("controller_id") != Some(&text(self.f.identity()))
            || data.get("task") != Some(&text(self.f.task()))
        {
            return Err(unmapped("fixture replay identity mismatch"));
        }
        for flag in [
            "execution_authorized",
            "hardware_safety_signoff",
            "sim_to_real_certified",
        ] {
            if data.get(flag).and_then(Tree::as_bool) != Some(false) {
                return Err(unmapped(format!(
                    "invalid stored fixture authorization {flag}"
                )));
            }
        }
        if receipt.get("result_digest") != Some(&text(digest(data)?)) {
            return Err(unmapped("corrupt stored fixture result"));
        }
        Ok(self.answer(req, data)?.replayed())
    }

    fn eval_result(&self, e: &episodes::Evaluation, scorecard: Blake3) -> Tree {
        let passed = e.card.total_passed;
        let counts = object([
            ("satisfied", num(passed)),
            ("violated", num(e.card.total_episodes - passed)),
            ("invalid", num(0)),
            ("undetermined", num(0)),
            ("infeasible-for-candidate", num(0)),
            ("infeasible-for-class", num(0)),
            ("refused", num(0)),
        ]);
        object([
            ("run", text(&self.id)),
            ("run_digest", text(e.digest)),
            ("task", text(self.f.task())),
            ("controller_id", text(self.f.identity())),
            ("worlds", num(self.worlds)),
            ("run_seed", text(self.seed)),
            ("successes", num(passed)),
            ("counts", counts),
            (
                "verdicts",
                Tree::Arr(e.episodes.iter().map(|x| x.record.clone()).collect()),
            ),
            ("scorecard", text(format!("scorecard:{scorecard}"))),
            ("execution_authorized", Tree::Bool(false)),
            ("hardware_safety_signoff", Tree::Bool(false)),
            ("sim_to_real_certified", Tree::Bool(false)),
        ])
    }

    fn sim_result(
        &self,
        req: &ResolvedRequest,
        episode: &episodes::Episode,
        reproduced: bool,
        trace: &str,
    ) -> Tree {
        let argv = [
            "frob",
            "sim",
            "run",
            self.f.design(),
            "--task",
            self.f.task(),
            "--controller",
            arg(req, "controller"),
            "--tier",
            "referee",
            "--seconds",
            arg(req, "seconds"),
            "--seed",
            arg(req, "seed"),
            "--worlds",
            "1",
            "--json",
        ]
        .map(text);
        object([
            ("run", text(&self.id)),
            ("trace", text(trace)),
            ("task", text(self.f.task())),
            ("controller_id", text(self.f.identity())),
            ("verdict", episode.record.clone()),
            ("final_state_digest", text(episode.state)),
            (
                "chunks",
                Tree::Arr(vec![object([
                    ("index", num(0)),
                    ("tick_range", Tree::Arr(vec![num(0), num(self.steps)])),
                    ("state_digest", text(episode.state)),
                ])]),
            ),
            ("steps", num(self.steps)),
            ("sim_seconds", Tree::Arr(vec![num(1), num(1)])),
            ("oracle_match", text("no-fixture")),
            ("rollout_match", text("no-fixture")),
            ("reproduced", Tree::Bool(reproduced)),
            ("recorded_command", Tree::Arr(argv.into())),
            ("execution_authorized", Tree::Bool(false)),
            ("hardware_safety_signoff", Tree::Bool(false)),
            ("sim_to_real_certified", Tree::Bool(false)),
        ])
    }
}

fn check_stack(record: &Tree) -> Result<(), HandlerFault> {
    let stored = parse_stored_stack(record, &BUILT_UNDER, "fixture replay")?;
    enforce_same_stack(&stored, &BUILT_UNDER, "fixture replay")
}

fn key(req: &ResolvedRequest, key: &str) -> Result<String, HandlerFault> {
    if req.verb == "sim.run" {
        return m0::request_key(&req.principal, key).map_err(unmapped);
    }
    let hash = digest(&Tree::Arr(vec![
        text(&req.principal),
        text(&req.verb),
        text(key),
    ]))?;
    Ok(format!("{}/key/{hash}", req.verb))
}

fn persist(
    txn: &mut Txn<'_>,
    plan: &Plan,
    e: &episodes::Evaluation,
    card: &Tree,
) -> Result<bool, HandlerFault> {
    let run = object([
        ("run_id", text(&plan.id)),
        ("manifest", plan.manifest.clone()),
        ("state", text("completed")),
        ("run_digest", text(e.digest)),
        ("scorecard", card.clone()),
        ("stack", stack_identity_tree(&BUILT_UNDER)),
    ]);
    let previous = txn
        .get(TableId::Run, plan.id.as_bytes())
        .map_err(unmapped)?;
    let bytes = run.to_canonical().map_err(unmapped)?;
    if let Some(stored) = &previous {
        check_stack(&Tree::parse(stored).map_err(|e| unmapped(e.message))?)?;
        if stored.as_slice() != bytes.as_bytes() {
            return Err(unmapped("fixture run differs from stored trace"));
        }
    } else {
        txn.put(TableId::Run, plan.id.as_bytes(), bytes.as_bytes())
            .map_err(unmapped)?;
    }
    for ep in &e.episodes {
        let k = format!("{}/{}/0", plan.id, ep.world);
        let row = object([
            ("run_id", text(&plan.id)),
            ("model_id", text(plan.f.model_id())),
            ("controller_id", text(plan.f.identity())),
            ("trace", ep.trace.clone()),
            ("verdict", ep.record.clone()),
            ("stack", stack_identity_tree(&BUILT_UNDER)),
        ])
        .to_canonical()
        .map_err(unmapped)?;
        match txn.get(TableId::Episode, k.as_bytes()).map_err(unmapped)? {
            Some(prior) if previous.is_some() && prior.as_slice() == row.as_bytes() => {}
            None if previous.is_none() => txn
                .put(TableId::Episode, k.as_bytes(), row.as_bytes())
                .map_err(unmapped)?,
            _ => {
                return Err(unmapped(format!(
                    "fixture replay differs at world {}",
                    ep.world
                )));
            }
        }
    }
    Ok(previous.is_some())
}

struct PreparedFixtureRun {
    plan: Plan,
    key: Option<String>,
    path: PathBuf,
}

enum FixtureOrReplay {
    Prepared(Box<PreparedFixtureRun>),
    Replay(Box<Envelope>),
}

fn prepare_parts(req: &ResolvedRequest, path: &Path) -> Result<FixtureOrReplay, HandlerFault> {
    let plan = Plan::new(req)?;
    let key = req
        .common
        .idempotency_key
        .as_deref()
        .map(|k| key(req, k))
        .transpose()?;
    if path.exists() {
        let ledger = m0::open(path).map_err(unmapped)?;
        if let Some(k) = &key
            && let Some(stored) = ledger
                .get_committed(TableId::Meta, k.as_bytes())
                .map_err(unmapped)?
        {
            return plan
                .replay(req, &stored)
                .map(Box::new)
                .map(FixtureOrReplay::Replay);
        }
        if let Some(stored) = ledger
            .get_committed(TableId::Run, plan.id.as_bytes())
            .map_err(unmapped)?
        {
            check_stack(&Tree::parse(&stored).map_err(|e| unmapped(e.message))?)?;
        }
    }
    Ok(FixtureOrReplay::Prepared(Box::new(PreparedFixtureRun {
        plan,
        key,
        path: path.to_path_buf(),
    })))
}

pub(super) fn prepare_at(req: &ResolvedRequest, path: &Path) -> Result<Preflight, HandlerFault> {
    match prepare_parts(req, path)? {
        FixtureOrReplay::Replay(env) => Ok(Preflight::Replay(env)),
        FixtureOrReplay::Prepared(prepared) => {
            Ok(Preflight::Prepared(Box::new(move |cx, req, _, _| {
                finish_prepared(cx, req, *prepared)
            })))
        }
    }
}

#[cfg(test)]
pub(super) fn execute_at(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    path: &Path,
) -> Result<Envelope, HandlerFault> {
    match prepare_parts(req, path)? {
        FixtureOrReplay::Replay(env) => Ok(*env),
        FixtureOrReplay::Prepared(prepared) => finish_prepared(cx, req, *prepared),
    }
}

fn finish_prepared(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    prepared: PreparedFixtureRun,
) -> Result<Envelope, HandlerFault> {
    finish_outcome(cx, finish_prepared_inner(cx, req, prepared))
}

fn finish_prepared_inner(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    prepared: PreparedFixtureRun,
) -> Result<Envelope, HandlerFault> {
    let PreparedFixtureRun { plan, key, path } = prepared;
    let mut ledger = m0::open(&path).map_err(unmapped)?;
    if let Some(k) = &key
        && let Some(stored) = ledger
            .get_committed(TableId::Meta, k.as_bytes())
            .map_err(unmapped)?
    {
        return finish_replay(cx, plan.replay(req, &stored));
    }
    let trace = m0::new_trace(m0::unix_ms()).map_err(unmapped)?;
    // The patch also integrates one physical mirror for every world.
    let copies = if plan.f.terrain().is_some() { 2 } else { 1 };
    let budget_stop = |ledger: &mut m0::FsqliteLedger, steps: u64| {
        commit_budget_stop(
            ledger,
            cx,
            BudgetStop {
                request_key: key.as_deref(),
                run_id: &plan.id,
                trace,
                end_ms: m0::unix_ms(),
                stack: BUILT_UNDER,
                steps,
            },
            |stored| plan.replay(req, stored),
        )
    };
    if cx.admission_expired() {
        return budget_stop(&mut ledger, 0);
    }
    let evaluation = match episodes::evaluate(cx, &plan.f, plan.seed, plan.worlds, &plan.id)? {
        episodes::EvaluateOutcome::Completed(evaluation) => evaluation,
        episodes::EvaluateOutcome::Stopped { completed_worlds } => {
            let steps = u64::from(completed_worlds) * u64::from(plan.steps) * copies;
            if cx.admission_expired() {
                return budget_stop(&mut ledger, steps);
            }
            if steps > 0 {
                let mut txn = ledger.begin().map_err(unmapped)?;
                crate::envelope_meter::stepped(&mut txn, steps).map_err(unmapped)?;
                txn.commit().map_err(unmapped)?;
            }
            return Err(unmapped(format!(
                "cancelled before fixture world {completed_worlds}"
            )));
        }
    };
    let mut txn = ledger.begin().map_err(unmapped)?;
    if let Some(k) = &key
        && let Some(stored) = txn.get(TableId::Meta, k.as_bytes()).map_err(unmapped)?
    {
        return finish_replay(cx, plan.replay(req, &stored));
    }
    let card = object([
        ("run", text(&plan.id)),
        ("run_digest", text(evaluation.digest)),
        ("task", text(plan.f.task())),
        ("total", num(evaluation.card.total_episodes)),
        ("passed", num(evaluation.card.total_passed)),
        ("infeasible", num(evaluation.card.total_infeasible)),
    ]);
    let reproduced = persist(&mut txn, &plan, &evaluation, &card)?;
    let result = if plan.sim {
        let first = evaluation
            .episodes
            .first()
            .ok_or_else(|| unmapped("empty fixture run"))?;
        plan.sim_result(req, first, reproduced, &trace.to_string())
    } else {
        plan.eval_result(&evaluation, digest(&card)?)
    };
    let envelope = plan.answer(req, &result)?;
    let steps = u64::from(plan.worlds) * u64::from(plan.steps) * copies;
    if steps > 0 {
        crate::envelope_meter::stepped(&mut txn, steps).map_err(unmapped)?;
    }
    if let Some(k) = &key {
        let receipt = object([
            ("model_id", text(plan.f.model_id())),
            ("request_digest", text(req.digest)),
            ("result_digest", text(digest(&result)?)),
            ("result", result),
            ("run_id", text(&plan.id)),
            ("seed", text(plan.seed)),
            ("stack", stack_identity_tree(&BUILT_UNDER)),
        ])
        .to_canonical()
        .map_err(unmapped)?;
        txn.put(TableId::Meta, k.as_bytes(), receipt.as_bytes())
            .map_err(unmapped)?;
    }
    let execution = m0::execution_row_with_stack(&plan.id, trace, m0::unix_ms(), BUILT_UNDER)
        .map_err(unmapped)?;
    txn.put(
        TableId::Execution,
        trace.to_string().as_bytes(),
        execution.as_bytes(),
    )
    .map_err(unmapped)?;
    #[cfg(test)]
    if cx.run_before_commit_hook() {
        assert!(
            txn.get(TableId::Execution, trace.to_string().as_bytes())
                .map_err(unmapped)?
                .is_some()
        );
        if let Some(k) = &key {
            assert!(
                txn.get(TableId::Meta, k.as_bytes())
                    .map_err(unmapped)?
                    .is_some()
            );
        }
        assert!(
            txn.get(TableId::Run, plan.id.as_bytes())
                .map_err(unmapped)?
                .is_some()
        );
        for ep in &evaluation.episodes {
            let ep_key = format!("{}/{}/0", plan.id, ep.world);
            assert!(
                txn.get(TableId::Episode, ep_key.as_bytes())
                    .map_err(unmapped)?
                    .is_some()
            );
        }
    }
    if cx.admission_expired() {
        // Roll back every staged write before re-checking the key race and accounting once.
        drop(txn);
        return budget_stop(&mut ledger, steps);
    }
    txn.commit().map_err(unmapped)?;
    cx.record_published(false);
    Ok(envelope)
}
