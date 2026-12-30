//! A request for many cells: what it may spend, how it is carried out, and the answer of `frob eval run --cells`.

use super::{Lab, bad_input, mission, scene, study, tested, unmapped};
use crate::{
    dispatch::{DispatchCx, HandlerContext, Preflight, ResolvedRequest},
    envelope::{Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, RefusalFields, Tree},
    envelope_meter::{local::checked_batch_workers, stepped},
    handlers::sim_run::{
        batch::host_load_one_minute,
        stack_guard::{
            conflict_803, enforce_same_stack, num, object, parse_stored_stack, stack_identity_tree,
            text,
        },
    },
    operator::argument_fields,
};
use frob_arena::cells::{
    self, Cell, CellId, CellStore, Counts, Fault, Limits, Progress, Record, Status,
};
use frob_chronicle::{
    cells::{ChronicleCells, StoreError},
    m0::{self, FsqliteLedger, TableId},
};
use frob_core::{
    evidence::{ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, Scope, TierMeet},
    graph_id::TraceId,
    id::{Blake3, hash_blob},
    refusal::{Repair, RetryPolicy},
    stack::BUILT_UNDER,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::ControlFlow,
    path::Path,
    time::{Duration, Instant},
};

/// The run meter replaces the answer of a run that reaches its hour. A plan therefore stops earlier and says how to go on.
pub(in crate::handlers) const LONGEST_S: u64 = 55 * 60;
/// Time to write the answer before an admitted run ends.
pub(super) const TO_FINISH: Duration = Duration::from_secs(20);

/// How much a request may spend.
struct Spend {
    workers: usize,
    cells: Option<usize>,
    wall: Option<Duration>,
}

impl Spend {
    /// `--workers`, and the units `cells` and `wall_s` of `--budget`.
    pub fn read(req: &ResolvedRequest) -> Result<Self, HandlerFault> {
        let workers =
            checked_batch_workers(&req.args, false).map_err(|r| HandlerFault::Refused {
                code: r.code.as_str().into(),
                fields: RefusalFields::of(&r),
            })?;
        let mut spend = Self {
            workers,
            cells: None,
            wall: None,
        };
        let budget = req.common.budget.as_ref().and_then(Tree::as_object);
        for (unit, amount) in budget.into_iter().flatten() {
            let given = || {
                amount
                    .to_canonical()
                    .map_or_else(|e| e.to_string(), |c| c.as_str().to_owned())
            };
            match unit.as_str() {
                "cells" => {
                    let whole = amount.as_int53().and_then(|n| usize::try_from(n).ok());
                    let required = "a whole number of cells";
                    spend.cells =
                        Some(whole.ok_or_else(|| bad_input("budget", &given(), required))?);
                }
                "wall_s" => {
                    let seconds = amount
                        .as_f64()
                        .filter(|s| *s > 0. && *s <= LONGEST_S as f64);
                    let required = format!("more than 0 and at most {LONGEST_S} seconds");
                    let seconds =
                        seconds.ok_or_else(|| bad_input("budget", &given(), &required))?;
                    spend.wall = Some(Duration::from_secs_f64(seconds));
                }
                other => return Err(bad_input("budget", other, "the units cells and wall_s")),
            }
        }
        Ok(spend)
    }
}

/// A plan that was carried out, or as much of it as the request could pay for.
pub(in crate::handlers) struct Ran {
    pub lab: Lab,
    pub cells: Vec<Cell>,
    pub progress: Progress,
    pub counts: Counts,
    pub(super) store: ChronicleCells,
    pub(super) limits: Limits,
    /// The request has to be done by then.
    pub(super) last: Option<Instant>,
    trace: TraceId,
    speed: Tree,
}

/// Opens the ledger only if there is one: a request that is refused leaves none behind.
pub(super) fn existing(ledger: &Path) -> Result<Option<ChronicleCells>, HandlerFault> {
    let there = ledger
        .exists()
        .then(|| ChronicleCells::open_existing(ledger));
    there.transpose().map_err(unmapped)
}

/// Runs what the ledger at `ledger` does not have.
fn carry_out(
    cx: &DispatchCx,
    ledger: &Path,
    mut lab: Lab,
    mut cells: Vec<Cell>,
    spend: &Spend,
) -> Result<Ran, HandlerFault> {
    let clock = Instant::now();
    let until = spend.wall.and_then(|wall| clock.checked_add(wall));
    let ours = clock.checked_add(Duration::from_secs(LONGEST_S));
    let admitted = cx.ends_at().and_then(|end| end.checked_sub(TO_FINISH));
    let last = ours.into_iter().chain(admitted).min();
    let load = host_load_one_minute();
    let trace = m0::new_trace(m0::unix_ms()).map_err(unmapped)?;

    let mut store = ChronicleCells::open(ledger).map_err(unmapped)?;
    lab.settle(&mut cells, Some(&store), true)?;
    lab.keep(&mut store, &cells)?;
    let known = cells::look_up::<_, HandlerFault>(&cells, &store);
    let known = known.map_err(|fault| given_up(&cells, fault))?;
    let limits = Limits {
        workers: spend.workers,
        cells: spend.cells,
        until,
    };
    let progress = run_missing(cx, &mut store, &mut lab, &cells, known, &limits, last)?;

    let wall_s = clock.elapsed().as_secs_f64();
    let steps = lab.steps();
    let speed = object([
        ("workers", num(spend.workers.min(progress.ran))),
        ("steps", num(steps)),
        ("wall_s", num(wall_s)),
        (
            "steps_per_s",
            num(steps as f64 / wall_s.max(f64::MIN_POSITIVE)),
        ),
        ("load_one_minute", load.map_or(Tree::Null, num)),
    ]);
    Ok(Ran {
        counts: progress
            .distinct()
            .map(|i| progress.records[i].as_ref())
            .collect(),
        lab,
        cells,
        progress,
        store,
        limits,
        last,
        trace,
        speed,
    })
}

/// Runs the cells at the places that `known` has no record for, as far as the limits and the end of the request allow.
pub(super) fn run_missing(
    cx: &DispatchCx,
    store: &mut ChronicleCells,
    lab: &mut Lab,
    cells: &[Cell],
    known: (Vec<CellId>, Vec<Option<Record>>, Vec<usize>),
    limits: &Limits,
    last: Option<Instant>,
) -> Result<Progress, HandlerFault> {
    let stopped = || cx.is_cancelled() || last.is_some_and(|end| Instant::now() >= end);
    let spent = || stopped() || limits.until.is_some_and(|end| Instant::now() >= end);
    let missing = known.2.iter().take(limits.cells.unwrap_or(usize::MAX));
    let missing: Vec<&Cell> = missing.map(|&i| &cells[i]).collect();
    let ready = lab.make_pilots(missing.iter().copied());
    let ready = ready.and_then(|()| lab.warm_up(missing.iter().copied(), &spent));
    ready.map_err(|fault| paid_for(store, lab, fault))?;
    // The very cells that were prepared, whatever another process has stored in the meantime.
    let progress = cells::carry_on(
        cells,
        known,
        |i| cells[i].ticks,
        store,
        limits,
        |i, stop| lab.execute(&cells[i], stop, &mut |_, _| ControlFlow::Continue(())),
        stopped,
    );
    progress.map_err(|fault| paid_for(store, lab, given_up(cells, fault)))
}

/// Books the steps of a request that ends with this fault. They were computed all the same.
pub(super) fn paid_for(store: &mut ChronicleCells, lab: &Lab, fault: HandlerFault) -> HandlerFault {
    let steps = lab.steps();
    if steps == 0 {
        return fault;
    }
    let booked = store.begin().map_err(unmapped).and_then(|mut txn| {
        stepped(&mut txn, steps).map_err(unmapped)?;
        txn.commit().map_err(unmapped)
    });
    booked.err().unwrap_or(fault)
}

/// Why nothing more ran. What had ended by then is in the ledger.
fn given_up(cells: &[Cell], fault: Fault<StoreError, HandlerFault>) -> HandlerFault {
    match fault {
        Fault::Address(e) => {
            bad_input("cells", &format!("{} {}", e.field, e.observed), &e.required)
        }
        Fault::Store(e) => unmapped(e),
        Fault::Worker(e) => unmapped(e),
        Fault::Run(i, HandlerFault::Unmapped(e)) => {
            unmapped(format!("cell {} of the plan: {e}", i + 1))
        }
        Fault::Run(i, HandlerFault::Refused { code, mut fields }) => {
            let design = &cells[i].design;
            fields.message = format!("{} (cell {} of the plan, {design})", fields.message, i + 1);
            HandlerFault::Refused { code, fields }
        }
        Fault::TwoResults(id) => two_results(&id),
    }
}

/// The same address gave two results on this computer, which its address says cannot happen.
pub(super) fn two_results(id: &CellId) -> HandlerFault {
    let mut fields = argument_fields("cells", "a cell gave another result than before");
    fields.observed = id.to_string();
    fields.required = "the same bits for the same address".into();
    fields.retry = RetryPolicy::Never;
    fields.repairs = vec![Repair::with_detail(
        format!("frob run show {id} --json"),
        "The ledger holds both results. Their digests say from which step on they differ if both are run again with \
         frob sim replay and --digest-every.",
    )];
    HandlerFault::Refused {
        code: "FROB-REF-902".into(),
        fields,
    }
}

/// What a set of results is called: a digest over the cells in their order, what each gave, and what was asked of them.
fn result_id(question: &Tree, progress: &Progress) -> Result<Blake3, HandlerFault> {
    let mut rows = Vec::with_capacity(progress.ids.len());
    for (id, record) in progress.ids.iter().zip(&progress.records) {
        let digest = record
            .as_ref()
            .map(Record::digest)
            .transpose()
            .map_err(unmapped)?;
        rows.push(Tree::Arr(vec![text(id), digest.map_or(Tree::Null, text)]));
    }
    let named = object([
        ("schema", text("frob.eval.result/1")),
        ("question", question.clone()),
        ("cells", Tree::Arr(rows)),
    ]);
    Ok(hash_blob(
        named.to_canonical().map_err(unmapped)?.as_bytes(),
    ))
}

/// Every status with its own number, so that no failure is left out of sight.
pub(super) fn counts_tree(counts: &Counts) -> Tree {
    let of = Status::ALL
        .iter()
        .map(|s| (s.name().to_owned(), num(counts.of(*s))));
    Tree::Obj(
        of.chain([("not-run".to_owned(), num(counts.not_run))])
            .collect(),
    )
}

/// The request once more, without what limited it and under a new key.
fn again(req: &ResolvedRequest) -> String {
    let word = |value: &Tree| {
        let plain = match value {
            Tree::Str(s) => s.clone(),
            other => other
                .to_canonical()
                .map_or_else(|e| e.to_string(), |c| c.as_str().to_owned()),
        };
        let safe = |c: char| c.is_ascii_alphanumeric() || "-_./:=+@%".contains(c);
        if !plain.is_empty() && plain.chars().all(safe) {
            plain
        } else {
            format!("'{}'", plain.replace('\'', r"'\''"))
        }
    };
    let mut line = format!("frob {}", req.verb.replace('.', " "));
    for (name, value) in req.args.as_object().unwrap_or_default() {
        let flag = name.replace('_', "-");
        for value in value.as_array().unwrap_or(std::slice::from_ref(value)) {
            match value {
                Tree::Bool(true) => line += &format!(" --{flag}"),
                Tree::Bool(false) | Tree::Null => {}
                value => line += &format!(" --{flag} {}", word(value)),
            }
        }
    }
    let key = req.common.idempotency_key.as_deref().unwrap_or("cells");
    line + &format!(" --key {} --json", word(&text(format!("{key}-on"))))
}

impl Ran {
    /// The members that every answer about cells has. One that is not finished says how to go on.
    pub fn members(
        &self,
        req: &ResolvedRequest,
        id: Blake3,
        finished: bool,
    ) -> Vec<(String, Tree)> {
        let complete = self.progress.complete();
        let mut members = vec![
            ("result_id".to_owned(), text(format!("result:{id}"))),
            ("complete".to_owned(), Tree::Bool(complete)),
            ("cells".to_owned(), num(self.progress.distinct().count())),
            ("found".to_owned(), num(self.progress.found)),
            ("ran".to_owned(), num(self.progress.ran)),
            ("counts".to_owned(), counts_tree(&self.counts)),
            ("speed".to_owned(), self.speed.clone()),
        ];
        if !finished {
            members.push(("finish".to_owned(), text(again(req))));
        }
        for flag in [
            "execution_authorized",
            "hardware_safety_signoff",
            "sim_to_real_certified",
        ] {
            members.push((flag.to_owned(), Tree::Bool(false)));
        }
        members
    }

    /// Ends the request with this result.
    pub fn answer(
        mut self,
        req: &ResolvedRequest,
        asked: Blake3,
        id: Blake3,
        result: Tree,
        findings: (bool, Option<ClaimProduct>),
    ) -> Result<Envelope, HandlerFault> {
        let names = (Some(asked), id);
        leave(
            &mut self.store,
            &self.lab,
            self.trace,
            req,
            names,
            result,
            findings,
        )
    }
}

/// Writes what a request leaves behind besides its cells, and answers it. The two digests are of what was asked and of
/// what came out. Without the first the answer is none that a key should give again. A claim belongs to this answer alone:
/// for one that the key gives again from the ledger, nothing has run.
pub(super) fn leave(
    store: &mut ChronicleCells,
    lab: &Lab,
    trace: TraceId,
    req: &ResolvedRequest,
    (asked, id): (Option<Blake3>, Blake3),
    result: Tree,
    (findings, claim): (bool, Option<ClaimProduct>),
) -> Result<Envelope, HandlerFault> {
    let envelope = claimed(req, id, &result, findings, claim)?;
    let end_ms = m0::unix_ms();
    let mut txn = store.begin().map_err(unmapped)?;
    stepped(&mut txn, lab.steps()).map_err(unmapped)?;
    for (name, speed) in lab.speeds() {
        txn.put(TableId::Meta, name.as_bytes(), speed.as_bytes())
            .map_err(unmapped)?;
    }
    let mut bound = Ok(());
    let key = asked.and(receipt_key(req)?);
    let earlier = key
        .as_ref()
        .map(|key| txn.get(TableId::Meta, key.as_bytes()));
    if let (Some(asked), Some(earlier)) = (asked, earlier.transpose().map_err(unmapped)?.flatten())
    {
        // Another process has answered this key while this one worked.
        let earlier = Tree::parse(&earlier).map_err(|e| unmapped(e.message))?;
        bound = same_question(&earlier, req, asked);
    } else if let (Some(asked), Some(key)) = (asked, key) {
        let receipt = object([
            ("asked", text(asked)),
            ("findings", Tree::Bool(findings)),
            ("request_digest", text(req.digest)),
            ("result", result),
            ("result_digest", text(id)),
            ("stack", stack_identity_tree(&BUILT_UNDER)),
        ]);
        let receipt = receipt.to_canonical().map_err(unmapped)?;
        txn.put(TableId::Meta, key.as_bytes(), receipt.as_bytes())
            .map_err(unmapped)?;
    }
    let row = m0::execution_row_with_stack(&format!("result:{id}"), trace, end_ms, BUILT_UNDER);
    let (trace, row) = (trace.to_string(), row.map_err(unmapped)?);
    txn.put(TableId::Execution, trace.as_bytes(), row.as_bytes())
        .map_err(unmapped)?;
    txn.commit().map_err(unmapped)?;
    bound.map(|()| envelope)
}

/// The answer without a claim of its own.
pub(super) fn envelope(
    req: &ResolvedRequest,
    id: Blake3,
    result: &Tree,
    findings: bool,
) -> Result<Envelope, HandlerFault> {
    claimed(req, id, result, findings, None)
}

fn claimed(
    req: &ResolvedRequest,
    id: Blake3,
    result: &Tree,
    findings: bool,
    claim: Option<ClaimProduct>,
) -> Result<Envelope, HandlerFault> {
    let claims = claim.unwrap_or_else(|| {
        ClaimProduct::synthetic_leaf(
            ClaimKind::DesignComparison,
            InputRef::new(id, "/result"),
            Scope::default(),
            TierMeet::Referee,
            DetClass::D2PerBackend,
            FlagSet::new(),
        )
    });
    let evidence =
        EvidenceBlock::from_claim_product(&claims, &format!("m:{id}")).map_err(unmapped)?;
    let complete = if findings {
        Envelope::completed_with_findings
    } else {
        Envelope::completed
    };
    let body = JsonBody::from_term(result).map_err(unmapped)?;
    complete(&req.verb, body, evidence, Cost::ZERO).map_err(unmapped)
}

/// Where the answer to a key is kept, as `eval run` has always kept it.
fn receipt_key(req: &ResolvedRequest) -> Result<Option<String>, HandlerFault> {
    let key = req.common.idempotency_key.as_deref();
    key.map(|key| {
        let named = Tree::Arr(vec![text(&req.principal), text(&req.verb), text(key)]);
        let hash = hash_blob(named.to_canonical().map_err(unmapped)?.as_bytes());
        Ok(format!("{}/key/{hash}", req.verb))
    })
    .transpose()
}

/// What was asked for: the question, and the cells as they were named, before a controller was made for them. A request says
/// only the names of its files, and the files may have changed.
pub(super) fn asked(question: &Tree, cells: &[Cell]) -> Result<Blake3, HandlerFault> {
    let mut all = question
        .to_canonical()
        .map_err(unmapped)?
        .as_str()
        .to_owned();
    all.push('\n');
    for cell in cells {
        all += cell.canonical_bytes().map_err(unmapped)?.as_str();
        all.push('\n');
    }
    Ok(hash_blob(all.as_bytes()))
}

/// A key stands for one question.
fn same_question(receipt: &Tree, req: &ResolvedRequest, asked: Blake3) -> Result<(), HandlerFault> {
    for (name, now) in [("request_digest", req.digest), ("asked", asked)] {
        let then = receipt.get(name).and_then(Tree::as_str).unwrap_or("none");
        if then != now.to_hex() {
            let message = "key already binds a different request";
            return Err(conflict_803(message, now.to_hex(), then));
        }
    }
    Ok(())
}

/// The answer that this key got before.
pub(super) fn earlier(
    req: &ResolvedRequest,
    ledger: &FsqliteLedger,
    asked: Blake3,
) -> Result<Option<Envelope>, HandlerFault> {
    let Some(key) = receipt_key(req)? else {
        return Ok(None);
    };
    let Some(row) = ledger
        .get_committed(TableId::Meta, key.as_bytes())
        .map_err(unmapped)?
    else {
        return Ok(None);
    };
    let receipt = Tree::parse(&row).map_err(|e| unmapped(e.message))?;
    let string = |name: &str| receipt.get(name).and_then(Tree::as_str).unwrap_or("none");
    same_question(&receipt, req, asked)?;
    let what = format!("{} replay", req.verb);
    let stack = parse_stored_stack(&receipt, &BUILT_UNDER, &what)?;
    enforce_same_stack(&stack, &BUILT_UNDER, &what)?;
    let missing = || unmapped(format!("the stored answer of {} is incomplete", req.verb));
    let id = Blake3::from_hex(string("result_digest")).map_err(unmapped)?;
    let findings = receipt
        .get("findings")
        .and_then(Tree::as_bool)
        .ok_or_else(missing)?;
    let result = receipt.get("result").ok_or_else(missing)?;
    Ok(Some(envelope(req, id, result, findings)?.replayed()))
}

/// What a plan would cost, from what this computer did before. Nothing runs and nothing is written.
fn estimate(
    req: &ResolvedRequest,
    store: Option<&ChronicleCells>,
    lab: &mut Lab,
    mut cells: Vec<Cell>,
    spend: &Spend,
    verify: bool,
) -> Result<Envelope, HandlerFault> {
    lab.settle(&mut cells, store, false)?;
    let mut seen = BTreeSet::new();
    let mut again = Vec::new();
    let mut missing = Vec::new();
    for cell in &cells {
        let id = cell.id().map_err(unmapped)?;
        if !seen.insert(id.to_string()) {
            continue;
        }
        again.push(cell);
        match store {
            Some(store) if store.record(&id).map_err(unmapped)?.is_some() => {
                if store.contested(&id).map_err(unmapped)? {
                    return Err(two_results(&id));
                }
            }
            _ => missing.push(cell),
        }
    }
    let distinct = seen.len();
    let stored = distinct - missing.len();
    // The second round follows a whole first one, and a budget has to hold both.
    let both = missing.len() + distinct;
    if !verify || spend.cells.is_some_and(|most| most < both) {
        again.clear();
    }
    missing.truncate(spend.cells.unwrap_or(usize::MAX));
    // One worker's seconds for the cells of each robot, where this computer has run that robot before.
    let mut known: BTreeMap<_, Option<f64>> = BTreeMap::new();
    let (mut seconds, mut new) = (0., BTreeSet::new());
    let all = missing.iter().chain(&again);
    let mut runs: Vec<_> = all.map(|cell| (*cell, cell.ticks)).collect();
    // Each round measures how warm the motors start.
    runs.extend(lab.before(&missing)?);
    runs.extend(lab.before(&again)?);
    for (cell, ticks) in &runs {
        let speed = match known.get(&(&cell.design, cell.profile)) {
            Some(speed) => *speed,
            None => {
                let speed = store
                    .map(|s| Lab::speed(s.ledger(), cell))
                    .transpose()?
                    .flatten();
                known.insert((&cell.design, cell.profile), speed);
                speed
            }
        };
        match speed {
            Some(speed) => seconds += *ticks as f64 / speed,
            None => {
                new.insert(&cell.design);
            }
        }
    }
    let workers = spend.workers.min(missing.len().max(again.len())).max(1);
    let wall_s = if new.is_empty() {
        num(seconds / workers as f64)
    } else {
        Tree::Null
    };
    let mut numbers = object([
        ("cells", num(cells.len())),
        ("distinct", num(distinct)),
        ("stored", num(stored)),
        ("to_run", num(missing.len())),
        // A sill cell ends as soon as the cart is across, so this is the most it can be.
        (
            "steps_at_most",
            num(runs.iter().map(|(_, ticks)| ticks).sum::<u64>()),
        ),
        ("workers", num(workers)),
        ("wall_s", wall_s),
        (
            "never_run_here",
            Tree::Arr(new.into_iter().map(text).collect()),
        ),
    ]);
    if verify && let Tree::Obj(numbers) = &mut numbers {
        numbers.push(("to_run_again".to_owned(), num(again.len())));
    }
    let result = object([
        ("estimate", numbers),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    let id = hash_blob(result.to_canonical().map_err(unmapped)?.as_bytes());
    envelope(req, id, &result, false)
}

/// `frob eval run --cells plan.jsonl`.
pub(in crate::handlers) fn prepare(
    req: &ResolvedRequest,
    ctx: &HandlerContext<'_>,
) -> Result<Preflight, HandlerFault> {
    prepare_at(req, ctx.meter().path(), Path::new("."))
}

pub(super) fn prepare_at(
    req: &ResolvedRequest,
    ledger: &Path,
    root: &Path,
) -> Result<Preflight, HandlerFault> {
    for name in [
        "design",
        "controller",
        "task",
        "worlds",
        "run_seed",
        "mission",
        "contact_profile",
    ] {
        if req.args.get(name).is_some() {
            let required = "none beside --cells, because every line of the plan states its own";
            return Err(bad_input(name, "given", required));
        }
    }
    let path = req
        .args
        .get("cells")
        .and_then(Tree::as_str)
        .unwrap_or_default();
    let store = existing(ledger)?;
    let mut lab = Lab::new(root);
    let cells = lab.read(path, store.as_ref())?;
    let question = text("each cell");
    ready(req, ledger, (store, lab, cells), question, |ran| {
        let members = [("designs", designs(ran)), ("rows", rows(ran, false))];
        Ok(members.map(|(k, v)| (k.to_owned(), v)).into())
    })
}

/// What is left of a request once its cells are known: the estimate that it asks for, the answer that its key got before,
/// or the work. `more` adds to the answer what only this kind of request has.
pub(super) fn ready(
    req: &ResolvedRequest,
    ledger: &Path,
    (store, mut lab, cells): (Option<ChronicleCells>, Lab, Vec<Cell>),
    question: Tree,
    more: impl FnOnce(&Ran) -> Result<Vec<(String, Tree)>, HandlerFault> + 'static,
) -> Result<Preflight, HandlerFault> {
    let spend = Spend::read(req)?;
    let verify = tested::wanted(req, &cells)?;
    if req.common.estimate_only {
        let answer = estimate(req, store.as_ref(), &mut lab, cells, &spend, verify)?;
        return Ok(Preflight::Replay(Box::new(answer)));
    }
    let asked = asked(&question, &cells)?;
    if let Some(store) = store
        && let Some(answer) = earlier(req, store.ledger(), asked)?
    {
        return Ok(Preflight::Replay(Box::new(answer)));
    }
    let ledger = ledger.to_owned();
    Ok(Preflight::Prepared(Box::new(move |cx, req, _, _| {
        let mut ran = carry_out(cx, &ledger, lab, cells, &spend)?;
        let (claim, told) = if verify {
            let (claim, told) = tested::again(&mut ran, cx)?;
            (claim, Some(("verified".to_owned(), told)))
        } else {
            (None, None)
        };
        let finished = ran.progress.complete() && (claim.is_some() || !verify);
        let id = result_id(&question, &ran.progress)?;
        let mut members = ran.members(req, id, finished);
        members.extend(told);
        members.extend(more(&ran)?);
        let answer = ran.answer(req, asked, id, Tree::Obj(members), (!finished, claim))?;
        // It is in the ledger now, whatever the clock says afterwards.
        cx.record_published(cx.caller_cancelled());
        Ok(answer)
    })))
}

fn designs(ran: &Ran) -> Tree {
    let mut of: BTreeMap<&str, Counts> = BTreeMap::new();
    for i in ran.progress.distinct() {
        let counts = of.entry(&ran.cells[i].design).or_default();
        counts.add(ran.progress.records[i].as_ref());
    }
    let rows = of.into_iter().map(|(design, counts)| {
        object([
            ("design", text(design)),
            ("counts", counts_tree(&counts)),
            ("completed_share", counts.success().map_or(Tree::Null, num)),
        ])
    });
    Tree::Arr(rows.collect())
}

/// One row for each cell. A cell that is alone shows every requirement of its mission, and one among others the nearest.
pub(super) fn rows(ran: &Ran, alone: bool) -> Tree {
    let progress = &ran.progress;
    let all = progress
        .distinct()
        .map(|i| (&ran.cells[i], &progress.ids[i], &progress.records[i]));
    let rows = all.map(|(cell, id, record)| {
        let mut row = vec![
            ("cell".to_owned(), text(id)),
            ("design".to_owned(), text(&cell.design)),
            ("run_seed".to_owned(), text(cell.address.run_seed)),
            ("world".to_owned(), num(cell.address.world)),
            (
                "status".to_owned(),
                text(record.as_ref().map_or("not-run", |r| r.status.name())),
            ),
        ];
        if mission::is(&cell.mission) {
            row.push(("drawn".to_owned(), ran.lab.drawn(cell)));
        }
        if let Some(record) = record {
            if alone {
                let all = record.margins.iter().map(study::margin);
                row.push(("margins".to_owned(), Tree::Arr(all.collect())));
            } else if let Some(m) = study::decided(record) {
                row.push(("decided".to_owned(), study::margin(m)));
            }
            row.push(("steps".to_owned(), num(record.ticks)));
            row.push(("final_digest".to_owned(), text(&record.final_digest)));
            if let Some((tick, what)) = &record.failure {
                let failure = object([("tick", num(tick)), ("what", text(what))]);
                row.push(("failure".to_owned(), failure));
            }
            let account = scene::motors::account_of(&record.measures);
            row.extend(account.map(|a| ("motors".to_owned(), scene::motors::summary(&a))));
        }
        Tree::Obj(row)
    });
    Tree::Arr(rows.collect())
}
