//! Cells that the ledger holds: `frob run show <cell-id>` prints one, `frob sim replay <cell-id>` runs it again alone.

use super::{
    Lab, bad_input,
    run::{asked, earlier, envelope, existing, leave},
    unmapped,
};
use crate::{
    dispatch::{DispatchCx, HandlerContext, Preflight, ProgressEmit, ResolvedRequest},
    envelope::{Envelope, HandlerFault, Tree},
    handlers::sim_run::stack_guard::{num, object, text},
};
use frob_arena::cells::{Cell, CellId, CellStore, Done, Record};
use frob_chronicle::{cells::ChronicleCells, m0};
use frob_core::id::hash_blob;
use std::{ops::ControlFlow, path::Path};

/// More digests than this make an answer that nobody reads. A larger `--digest-every` gives fewer.
const MOST_DIGESTS: u64 = 10_000;

/// Whether this names a cell, and not a run.
pub(in crate::handlers) fn is_cell(name: &str) -> bool {
    name.starts_with(CellId::PREFIX)
}

/// The store, the address and the first result of a cell.
pub(in crate::handlers) fn find(
    argument: &str,
    name: &str,
    ledger: &Path,
) -> Result<(ChronicleCells, Cell, Record), HandlerFault> {
    let id: CellId = name
        .parse()
        .map_err(|_| bad_input(argument, name, "cell: and 64 lowercase hexadecimal digits"))?;
    let absent = || bad_input(argument, name, "a cell that this ledger holds");
    let store = existing(ledger)?.ok_or_else(absent)?;
    let cell = store.cell(&id).map_err(unmapped)?.ok_or_else(absent)?;
    let record = store.record(&id).map_err(unmapped)?.ok_or_else(absent)?;
    Ok((store, cell, record))
}

fn tree(bytes: &[u8]) -> Result<Tree, HandlerFault> {
    Tree::parse(bytes).map_err(|e| unmapped(e.message))
}

fn record_tree(record: &Record) -> Result<Tree, HandlerFault> {
    let mut tree = tree(record.canonical_bytes().map_err(unmapped)?.as_bytes())?;
    if let Tree::Obj(members) = &mut tree {
        members.push(("digest".into(), text(record.digest().map_err(unmapped)?)));
    }
    Ok(tree)
}

/// `frob run show <cell-id>`: the address, and every result that it gave.
pub(in crate::handlers) fn show(
    _: &DispatchCx,
    req: &ResolvedRequest,
    ctx: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    show_at(req, ctx.meter().path())
}

pub(super) fn show_at(req: &ResolvedRequest, ledger: &Path) -> Result<Envelope, HandlerFault> {
    let name = req
        .args
        .get("run")
        .and_then(Tree::as_str)
        .unwrap_or_default();
    if !is_cell(name) {
        return Err(bad_input(
            "run",
            name,
            "a cell (cell:…); runs (r:…) come with VERBS-run",
        ));
    }
    let (store, cell, _) = find("run", name, ledger)?;
    let id = cell.id().map_err(unmapped)?;
    let results = store.results(&id).map_err(unmapped)?;
    let several = results.len() > 1;
    let results = results.iter().map(record_tree).collect::<Result<_, _>>()?;
    let result = object([
        ("cell", text(id)),
        (
            "address",
            tree(cell.canonical_bytes().map_err(unmapped)?.as_bytes())?,
        ),
        ("results", Tree::Arr(results)),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    // Two results for one address are a fault of the engine or of this computer, so they are a finding.
    envelope(req, *id.digest(), &result, several)
}

/// The first member in which two results of one address differ.
fn difference(before: &Record, now: &Record) -> Option<(&'static str, String, String)> {
    let digest = |digest: &Option<String>| digest.clone().unwrap_or_else(|| "none".into());
    let pairs = [
        (
            "start_digest",
            before.start_digest.clone(),
            now.start_digest.clone(),
        ),
        (
            "trace_digest",
            digest(&before.trace_digest),
            digest(&now.trace_digest),
        ),
        (
            "final_digest",
            before.final_digest.clone(),
            now.final_digest.clone(),
        ),
        ("steps", before.ticks.to_string(), now.ticks.to_string()),
        (
            "status",
            before.status.name().to_owned(),
            now.status.name().to_owned(),
        ),
        (
            "failure",
            format!("{:?}", before.failure),
            format!("{:?}", now.failure),
        ),
        (
            "measures",
            format!("{:?}", before.measures),
            format!("{:?}", now.measures),
        ),
        (
            "margins",
            format!("{:?}", before.margins),
            format!("{:?}", now.margins),
        ),
    ];
    pairs.into_iter().find(|(_, before, now)| before != now)
}

/// How many of its members a replay compares.
const COMPARED: u64 = 8;

/// `frob sim replay <cell-id>`: the cell alone, from its address and the inputs that the ledger kept.
pub(in crate::handlers) fn replay(
    req: &ResolvedRequest,
    ledger: &Path,
) -> Result<Preflight, HandlerFault> {
    let name = req
        .args
        .get("episode")
        .and_then(Tree::as_str)
        .unwrap_or_default();
    for other in ["run", "world"] {
        if req.args.get(other).is_some() {
            return Err(bad_input(
                other,
                "given",
                "none beside a cell, whose id names all of it",
            ));
        }
    }
    let (store, cell, before) = find("episode", name, ledger)?;
    let step = |name: &str, most: u64| {
        let Some(given) = req.args.get(name) else {
            return Ok(None);
        };
        let n = given.as_int53().and_then(|n| u64::try_from(n).ok());
        let fits = n.filter(|n| (1..=most).contains(n));
        let observed = n.map_or_else(|| "no whole number".to_owned(), |n| n.to_string());
        fits.map(Some)
            .ok_or_else(|| bad_input(name, &observed, &format!("1 to {most}")))
    };
    let every = step("digest_every", cell.ticks)?;
    let dump = step("dump_step", before.ticks.max(1))?;
    if let Some(n) = every.filter(|n| before.ticks / n > MOST_DIGESTS) {
        let required = format!("at least {}", before.ticks.div_ceil(MOST_DIGESTS));
        return Err(bad_input("digest_every", &n.to_string(), &required));
    }
    let mut lab = Lab::new(Path::new("."));
    lab.recall(Some(&store), &cell)?;
    let asked = asked(&text("replay"), std::slice::from_ref(&cell))?;
    if let Some(answer) = earlier(req, store.ledger(), asked)? {
        return Ok(Preflight::Replay(Box::new(answer)));
    }
    drop(store);
    let ledger = ledger.to_owned();
    Ok(Preflight::Prepared(Box::new(move |cx, req, _, _| {
        let trace = m0::new_trace(m0::unix_ms()).map_err(unmapped)?;
        lab.make_pilots([&cell])?;
        lab.warm_up([&cell], &|| cx.is_cancelled())?;
        let (mut digests, mut state) = (Vec::new(), None);
        let now = lab.execute(&cell, &|| cx.is_cancelled(), &mut |tick, scene| {
            if every.is_some_and(|n| tick.is_multiple_of(n)) {
                digests.push(object([
                    ("tick", num(tick)),
                    ("digest", text(scene.state_digest())),
                ]));
            }
            if dump == Some(tick) {
                let numbers = |all: Vec<f64>| Tree::Arr(all.into_iter().map(num).collect());
                let at = scene.state();
                state = Some(object([
                    ("tick", num(tick)),
                    ("digest", text(scene.state_digest())),
                    ("q", numbers(at.q)),
                    ("v", numbers(at.v)),
                ]));
            }
            ControlFlow::Continue(())
        })?;
        // A replay that was stopped has compared nothing. The same request then starts it again.
        let asked = now.is_some().then_some(asked);
        let id = cell.id().map_err(unmapped)?;
        let mut store = ChronicleCells::open(&ledger).map_err(unmapped)?;
        let (outcome, to, findings) = match now {
            None => (object([("status", text("Cancelled"))]), 0, true),
            Some(now) => {
                let to = now.ticks;
                if let Some((member, expected, observed)) = difference(&before, &now) {
                    let outcome = object([
                        ("status", text("Mismatch")),
                        ("mismatch_field", text(member)),
                        ("expected", text(expected)),
                        ("observed", text(observed)),
                    ]);
                    // The second result stands beside the first, so that `run show` tells of both.
                    let cell = cell.clone();
                    store
                        .insert(&[Done {
                            id,
                            cell,
                            record: now,
                        }])
                        .map_err(unmapped)?;
                    (outcome, to, true)
                } else {
                    (text("Bitwise"), to, false)
                }
            }
        };
        let mut result = vec![
            ("cell".to_owned(), text(id)),
            ("class".to_owned(), text("D2")),
            ("from".to_owned(), num(0)),
            ("to".to_owned(), num(to)),
            ("start".to_owned(), text("tick-zero")),
            (
                "compared_points".to_owned(),
                num(if to == 0 { 0 } else { COMPARED }),
            ),
            ("result".to_owned(), outcome),
            ("captured".to_owned(), Tree::Arr(Vec::new())),
        ];
        if every.is_some() {
            result.push(("digests".to_owned(), Tree::Arr(digests)));
        }
        result.extend(state.map(|state| ("state".to_owned(), state)));
        let result = Tree::Obj(result);
        let of = hash_blob(result.to_canonical().map_err(unmapped)?.as_bytes());
        leave(
            &mut store,
            &lab,
            trace,
            req,
            (asked, of),
            result,
            (findings, None),
        )
    })))
}
