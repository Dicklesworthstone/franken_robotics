//! One shared CLI/MCP read handler for an offline, digest-checked replay.
//! The only write is exclusive publication of the requested export.

#![allow(clippy::result_large_err)]

use std::path::Path;
use std::sync::Arc;

use frob_chronicle::{m0, replay};
use frob_core::auth::NoAuthorization;
use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
};
use frob_core::id::hash_blob;
use frob_core::refusal::{Repair, RetryPolicy};

use super::sim_run::replay_for_export;
use super::sim_run::stack_guard::{num, object, text, unmapped};
use crate::dispatch::{
    DispatchCx, HandlerContext, HandlerTable, ProgressEmit, ResolvedRequest, in_process::FnHandler,
};
use crate::envelope::{Authorization, Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, Tree};
use crate::handlers::documents::Export;
use crate::operator::argument_fields;

const EXAMPLE: &str =
    "frob sim run quadruped-12 --tier referee --hold home --seconds 2 --key replay-short --json";

#[path = "telemetry/energy.rs"]
pub(super) mod energy;

pub(super) fn register(table: &mut HandlerTable) {
    table.register("telemetry.energy", Arc::new(FnHandler(energy::energy)));
    table.register("telemetry.export-html", Arc::new(FnHandler(export_html)));
}

fn invalid(field: &str, observed: &str, required: &str) -> HandlerFault {
    let mut fields = argument_fields(field, required);
    fields.observed = observed.into();
    fields.required = required.into();
    fields.repairs = vec![Repair::new(EXAMPLE)];
    HandlerFault::Refused {
        code: "FROB-REF-802".into(),
        fields,
    }
}

fn budget(observed: usize) -> HandlerFault {
    // N35x-01 still reserves the packet-specific numbers. Refuse a size
    // outside this build's supported subset without inventing a new code.
    let mut fields = argument_fields("run", "packet size not supported in this build");
    fields.observed = observed.to_string();
    fields.required = format!("at most {}", replay::EXPORT_BUDGET);
    fields.unit = "bytes".into();
    fields.repairs = vec![
        Repair::new(EXAMPLE),
        Repair::new("Export one run without --compare."),
    ];
    fields.retry = RetryPolicy::Never;
    HandlerFault::Refused {
        code: "FROB-REF-724".into(),
        fields,
    }
}

fn export_html(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    ctx: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    export_at(cx, &req.args, ctx.meter().path(), Path::new("."))
}

pub(in crate::handlers) fn export_at(
    cx: &DispatchCx,
    args: &Tree,
    ledger: &Path,
    root: &Path,
) -> Result<Envelope, HandlerFault> {
    let arg = |key| args.get(key).and_then(Tree::as_str);
    let run = arg("run").ok_or_else(|| invalid("run", "missing", "a run id"))?;
    let out = arg("out").ok_or_else(|| invalid("out", "missing", "a new HTML file"))?;
    let export = Export::new(root, out)?;
    let compare = arg("compare");
    if compare.is_none() && arg("compare_source").is_some() {
        return Err(invalid(
            "compare_source",
            "no comparison",
            "supply --compare as well",
        ));
    }
    let ledger = m0::open_existing(ledger)
        .map_err(|_| invalid("run", "ledger unavailable", "an existing referee ledger"))?;
    let primary = replay_for_export(cx, &ledger, &export, run, "source", arg("source"))?;
    let model_id = primary
        .header
        .get("model_id")
        .and_then(Tree::as_str)
        .ok_or_else(|| unmapped("missing replay model id"))?
        .to_owned();
    let mut inputs = vec![primary.inputs];
    let mut headers = vec![primary.header];
    let mut poses = vec![primary.samples];
    let mut runs = vec![primary.data];
    let mut blocks = Vec::from(primary.blocks);
    if let Some(other) = compare {
        let secondary = replay_for_export(
            cx,
            &ledger,
            &export,
            other,
            "compare_source",
            arg("compare_source"),
        )?;
        let world = headers[0].get("world_id");
        if world.is_none() || world != secondary.header.get("world_id") {
            return Err(invalid(
                "compare",
                "different worlds",
                "two runs of the same world",
            ));
        }
        inputs.push(secondary.inputs);
        headers.push(secondary.header);
        poses.push(secondary.samples);
        runs.push(secondary.data);
        blocks.extend(secondary.blocks);
    }
    let descriptors = Tree::Arr(
        blocks
            .iter()
            .enumerate()
            .map(|(i, block)| {
                object([
                    ("run_index", num(i / 2)),
                    (
                        "kind",
                        text(if i % 2 == 0 {
                            "affine-f32-le"
                        } else {
                            "contact-json"
                        }),
                    ),
                    ("blake3", text(hash_blob(block))),
                    ("bytes", num(block.len())),
                    ("encoded_bytes", num(replay::encoded_len(block.len()))),
                ])
            })
            .collect(),
    );
    let channels = Tree::Arr(
        [
            ("joint_limit_rad", "rad"),
            ("travel_limit_m", "m"),
            ("peak_torque_nm", "N·m"),
            ("peak_force_n", "N"),
            ("kinetic_j", "J"),
        ]
        .map(|(key, unit)| object([("name", text(key)), ("unit", text(unit))]))
        .into(),
    );
    let packet = object([
        ("schema", text("frob.replay-packet/1")),
        ("form", text("referee-contact")),
        (
            "exporter",
            text(concat!("frob-verbs/", env!("CARGO_PKG_VERSION"))),
        ),
        ("blocks", descriptors.clone()),
        ("channels", channels),
        (
            "authorization",
            Tree::parse(NoAuthorization::VALUE.to_json().as_bytes()).map_err(unmapped)?,
        ),
        ("runs", Tree::Arr(runs)),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ])
    .to_canonical()
    .map_err(unmapped)?;
    let page = replay::page(&packet, &blocks).map_err(budget)?;
    let html = page.html;
    let digest = hash_blob(html.as_bytes());
    let result = object([
        ("out", text(export.relative())),
        ("format", text("frob.replay-packet/1")),
        ("blake3", text(digest)),
        ("header_blake3", text(page.header_digest)),
        ("blocks", descriptors),
        ("bytes", num(html.len())),
        ("cap_bytes", num(replay::EXPORT_BUDGET)),
        (
            "sizes",
            object([
                ("page_bytes", num(replay::page_bytes())),
                ("header_bytes", num(page.header_bytes)),
                ("encoded_bytes", num(page.encoded_bytes)),
                ("data_bytes", num(html.len() - replay::page_bytes())),
            ]),
        ),
        ("runs", Tree::Arr(headers)),
        ("pose_checks", Tree::Arr(poses)),
        ("execution_authorized", Tree::Bool(false)),
        ("hardware_safety_signoff", Tree::Bool(false)),
        ("sim_to_real_certified", Tree::Bool(false)),
    ]);
    // Both admitted inputs are sim.run referee scenes, whose class is Estimated.
    // Matching their digests does not promote the class.
    let product = ClaimProduct::estimated(
        ClaimKind::KnownAnswer,
        InputRef::new(digest, "/result"),
        Scope::default(),
        TierMeet::Referee,
        DetClass::D2PerBackend,
        RealityScope::NoClaim,
        FlagSet::new(),
    );
    let evidence = EvidenceBlock::from_claim_product(&product, &model_id).map_err(unmapped)?;
    let envelope = Envelope::completed(
        "telemetry.export-html",
        JsonBody::from_term(&result).map_err(unmapped)?,
        evidence,
        Cost::ZERO,
    )
    .map_err(unmapped)?
    .with_authorization(Authorization::Artifact(NoAuthorization::VALUE));
    for run in inputs {
        run.verify(&ledger)?;
    }
    if cx.is_cancelled() {
        return Err(invalid("run", "cancelled", "an uninterrupted export"));
    }
    export.publish(html.as_bytes())?;
    Ok(envelope)
}
