//! `frob telemetry energy <run-or-cell>`: where the energy of the motors went in a run that a ledger holds (RC2-16).

use std::path::Path;

use frob_chronicle::m0::{self, FsqliteLedger, TableId};
use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
};
use frob_core::id::Blake3;
use frob_core::stack::BUILT_UNDER;

use super::super::cells::stored;
use super::super::sim_run::referee::bad_input;
use super::super::sim_run::scene::{access, motors};
use super::super::sim_run::stack_guard::{
    enforce_same_stack, num, object, parse_stored_stack, text, unmapped,
};
use crate::dispatch::{DispatchCx, HandlerContext, ProgressEmit, ResolvedRequest};
use crate::envelope::{Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, Tree};

const VERB: &str = "telemetry.energy";
const IDEAL: &str = "every joint has an ideal drive, which takes no energy from anywhere; name motor cards in the design (motor_card, gear, battery)";
const SCHEMES: &str = "r: or cell: and 64 lowercase hexadecimal digits";

/// What is known of a run.
struct Found {
    kind: &'static str,
    model_id: String,
    account: Option<Tree>,
}

pub(super) fn energy(
    _: &DispatchCx,
    req: &ResolvedRequest,
    ctx: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    energy_at(&req.args, ctx.meter().path())
}

pub(in crate::handlers) fn energy_at(args: &Tree, ledger: &Path) -> Result<Envelope, HandlerFault> {
    let string = |name: &str| args.get(name).and_then(Tree::as_str);
    let run = string("run").unwrap_or_default();
    let design = string("design");
    let world = args.get("world").and_then(Tree::as_int53);
    let Found {
        kind,
        model_id,
        account,
    } = if stored::is_cell(run) {
        alone(
            design,
            world,
            "none beside a cell, whose id names all of it",
        )?;
        let (_, _, record) = stored::find("run", run, ledger)?;
        let account = motors::account_of(&record.measures);
        Found {
            kind: "cell",
            model_id: run.replacen("cell:", "m:", 1),
            account: account.map(|a| motors::tree(&a, false)),
        }
    } else {
        of_run(run, design, world, ledger)?
    };
    // An account from which nothing should be concluded says so itself: it has a hole, or some joint has no motor.
    let doubt = account.as_ref().and_then(|a| a.get("doubt")?.as_str());
    let finding =
        doubt.map(|why| object([("code", text("energy-not-known")), ("message", text(why))]));
    let doubtful = finding.is_some();
    let note = account.is_none().then_some(IDEAL);
    let result = object([
        ("run", text(run)),
        ("kind", text(kind)),
        ("design", design.map_or(Tree::Null, text)),
        ("world", world.map_or(Tree::Null, num)),
        ("account", account.unwrap_or(Tree::Null)),
        ("note", note.map_or(Tree::Null, text)),
        ("findings", Tree::Arr(finding.into_iter().collect())),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    // The numbers are those of the run, and reading them again adds nothing to what they prove.
    let id = run
        .split_once(':')
        .and_then(|(_, id)| Blake3::from_hex(id).ok());
    let id = id.ok_or_else(|| bad_input("run", run, SCHEMES))?;
    let product = ClaimProduct::estimated(
        ClaimKind::KnownAnswer,
        InputRef::new(id, "/result"),
        Scope::default(),
        TierMeet::Referee,
        DetClass::D2PerBackend,
        RealityScope::NoClaim,
        FlagSet::new(),
    );
    let evidence = EvidenceBlock::from_claim_product(&product, &model_id).map_err(unmapped)?;
    let complete = if doubtful {
        Envelope::completed_with_findings
    } else {
        Envelope::completed
    };
    let body = JsonBody::from_term(&result).map_err(unmapped)?;
    complete(VERB, body, evidence, Cost::ZERO).map_err(unmapped)
}

/// Refuses to choose a robot or a world where there is only one.
fn alone(design: Option<&str>, world: Option<i64>, required: &str) -> Result<(), HandlerFault> {
    let given = design.map(|d| ("design", d.to_owned()));
    match given.or(world.map(|w| ("world", w.to_string()))) {
        Some((argument, observed)) => Err(bad_input(argument, &observed, required)),
        None => Ok(()),
    }
}

/// The account of a run with one robot, or of one world of a batch.
fn of_run(
    run: &str,
    design: Option<&str>,
    world: Option<i64>,
    ledger: &Path,
) -> Result<Found, HandlerFault> {
    let id = run.strip_prefix("r:");
    if id.is_none_or(|id| Blake3::from_hex(id).is_err()) {
        return Err(bad_input("run", run, SCHEMES));
    }
    let absent = || bad_input("run", run, "a run that this ledger holds");
    let ledger = m0::open_existing(ledger).map_err(|_| absent())?;
    let record = row(&ledger, TableId::Run, run)?.ok_or_else(absent)?;
    let manifest = record.get("manifest");
    let model_id = manifest.and_then(|m| m.get("model_id")?.as_str());
    let model_id = model_id.ok_or_else(absent)?.to_owned();
    let Some(designs) = manifest.and_then(|m| m.get("designs")?.as_array()) else {
        alone(design, world, "none: this run has one robot in one world")?;
        let episode = row(&ledger, TableId::Episode, &m0::episode_key(run))?.ok_or_else(absent)?;
        let motors = episode.get("t0").and_then(|scene| scene.get("motors"));
        return Ok(Found {
            kind: "run",
            model_id,
            account: motors.and_then(|m| m.get("account")).cloned(),
        });
    };
    let ids: Vec<_> = designs
        .iter()
        .filter_map(|d| d.get("design_id")?.as_str())
        .collect();
    let of = match (design, &ids[..]) {
        (None, [only]) => *only,
        (Some(design), _) if ids.contains(&design) => design,
        _ => {
            let observed = design.unwrap_or("none given");
            let required = format!("a design of this batch: {}", ids.join(", "));
            return Err(bad_input("design", observed, &required));
        }
    };
    let world = world.ok_or_else(|| {
        let required = "the number of a world of this batch, because each has its own account";
        bad_input("world", "none given", required)
    })?;
    let key = format!("{run}/{of}/{world}/0");
    let episode = row(&ledger, TableId::Episode, &key)?
        .ok_or_else(|| bad_input("world", &world.to_string(), "a world that this batch ran"))?;
    Ok(Found {
        kind: "world",
        model_id,
        account: episode.get("motors").cloned(),
    })
}

/// A record that this build made and that may be shown.
fn row(ledger: &FsqliteLedger, table: TableId, key: &str) -> Result<Option<Tree>, HandlerFault> {
    let bytes = ledger
        .get_committed(table, key.as_bytes())
        .map_err(unmapped)?;
    let Some(bytes) = bytes else {
        return Ok(None);
    };
    let tree = Tree::parse(&bytes).map_err(|e| unmapped(e.message))?;
    access(&tree)?;
    let stack = parse_stored_stack(&tree, &BUILT_UNDER, VERB)?;
    enforce_same_stack(&stack, &BUILT_UNDER, VERB)?;
    Ok(Some(tree))
}
