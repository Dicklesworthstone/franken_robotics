#![deny(unsafe_code)]

//! Built-in M0 conformance entries, exact known-answer evaluators, negative
//! controls, and tier filter extensions for `G0`–`G5` (`N38a-02`).
//!
//! Includes:
//! - Exact rational level series $\sum_{i=1}^{m} \frac{\alpha}{i(i+1)} = \alpha \frac{m}{m+1}$
//!   for $\alpha = 1/20$ and $m = 1 \dots 500$ (G0).
//! - Exact rational docking-grid known answer (`KA-501`, Plan §20.19):
//!   344 admitted, 217 excluded, 9 exact boundary on the 561-cell grid (G1).
//! - Exact rational vs `f64` SE(3) Cayley parity anchor (G2).
//! - Gate-row permutation invariance metamorphic relation (G3).
//! - Receipt single-byte tamper fault-injection chaos check + `<family>[@<site>]`
//!   filter extension (G4).
//! - Twice-on-one-machine G0 receipt determinism lane (G5).

use std::collections::BTreeMap;

use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, EvidenceClass, FlagSet, InputRef, RealityScope, Scope,
    TierMeet,
};
use frob_core::id::hash_blob;
use frob_core::qty::Resistance;

use crate::compendium::d1::cayley_so3;
use crate::compendium::rat::{Rat, r, vec3};
use crate::control_runner::examples::{
    WHEEL_KI, WHEEL_R, evaluate_wheel_loop_host_row, wheel_loop_stage_radius,
};
use crate::controls::{ControlReason, check_registry, validate as validate_controls};
use crate::gates_v0::{GATES_PATH, GateRegistry};

use super::receipt::{
    GAUNTLET_RECEIPT_SCHEMA, GauntletReceipt, ReceiptCounts, ReceiptEntry, ReceiptGate,
};
use super::{
    Budget, ControlRunOutcome, ControlSpec, Ctx, Entry, FilterExtension, FilterResolution,
    Measured, Milestone, Outcome, Site, Tier, TierTable,
};

// ============================================================================
// Exact known-answer kernels (reused by unit tests and tier tables)
// ============================================================================

/// Verify the telescoping level series
/// `Σ_{i=1..=m} (1/20) / (i * (i + 1)) == (1/20) * m / (m + 1)`
/// in exact rationals for every `m` in `1..=max_m`.
pub fn check_level_series_exact(max_m: u64) -> Result<Rat, String> {
    let alpha = r(1, 20);
    let mut sum = Rat::zero();
    for m in 1..=max_m {
        let i = i64::try_from(m).map_err(|_| format!("m={m} exceeds i64"))?;
        #[cfg(feature = "nc-1884")]
        let denom = i
            .checked_mul(i)
            .ok_or_else(|| format!("i*i overflow at m={m}"))?;
        #[cfg(not(feature = "nc-1884"))]
        let denom = i
            .checked_mul(i + 1)
            .ok_or_else(|| format!("i*(i+1) overflow at m={m}"))?;
        let term = &alpha * &r(1, denom);
        sum = &sum + &term;
        let closed = &alpha * &r(i, i + 1);
        if sum != closed {
            return Err(format!(
                "level series mismatch at m={m}: partial_sum={sum}, expected={closed}"
            ));
        }
    }
    Ok(sum)
}

/// Exact rational evaluation of the 561-cell docking grid (`KA-501`, §20.19):
/// `U = 1/2 + i/32` (`i = 0..=16`), `eps = j/64` (`j = 0..=32`),
/// admitting a cell strictly when `eps < (U + 1/2) / 4`.
///
/// Returns `(admitted, excluded, boundary)` = `(344, 217, 9)`.
#[must_use]
pub fn evaluate_docking_grid_exact() -> (u64, u64, u64) {
    let half = r(1, 2);
    let quarter = r(1, 4);
    let mut admitted = 0u64;
    let mut excluded = 0u64;
    let mut boundary = 0u64;
    for i in 0..=16_i64 {
        let u = &half + &r(i, 32);
        let limit = &(&u + &half) * &quarter;
        for j in 0..=32_i64 {
            let eps = r(j, 64);
            if eps < limit {
                admitted += 1;
            } else {
                excluded += 1;
                if eps == limit {
                    boundary += 1;
                }
            }
        }
    }
    (admitted, excluded, boundary)
}

// ============================================================================
// Built-in entries per tier (G0..G5)
// ============================================================================

/// G0 law entry: exact rational level series up to `m = 500`.
pub fn run_level_series_host(_ctx: &mut Ctx) -> Outcome {
    match check_level_series_exact(500) {
        Ok(sum) => Outcome::pass(Measured::exact(
            "level_series_m500",
            sum.to_string(),
            "ratio",
            "== 25/501",
        )),
        Err(diff) => Outcome::fail(diff),
    }
}

/// Check the real register at the requested milestone, including its grace rule.
fn run_construction_register(ctx: &mut Ctx) -> Outcome {
    let mut opts = crate::constructions::CheckOptions::for_tree(&ctx.workspace_root);
    opts.current_milestone = u32::from(ctx.milestone.number());
    match crate::constructions::check_tree(&ctx.workspace_root, &opts) {
        Ok(report) if report.is_ok() => Outcome::pass(Measured::exact(
            "constructions_register_blake3",
            report.register_blake3,
            "blake3",
            format!(
                "rows={} pending={} failing=0",
                report.total_rows,
                report.pending.len()
            ),
        )),
        Ok(report) => Outcome::fail(report.format_summary()),
        Err(error) => Outcome::fail(error),
    }
}

/// G0 law entry: weakest-input-wins `ClaimProduct` meet law (`BD-005`).
pub fn run_claim_product_meet_host(_ctx: &mut Ctx) -> Outcome {
    let ref_a = InputRef::new(hash_blob(b"g0-law-a"), "/a");
    let ref_b = InputRef::new(hash_blob(b"g0-law-b"), "/b");
    let a = ClaimProduct::estimated(
        ClaimKind::Proof,
        ref_a.clone(),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        RealityScope::NoClaim,
        FlagSet::new(),
    );
    let b = ClaimProduct::estimated(
        ClaimKind::KnownAnswer,
        ref_b,
        Scope::default(),
        TierMeet::Referee,
        DetClass::D2PerBackend,
        RealityScope::NoClaim,
        FlagSet::new(),
    );
    match (
        ClaimProduct::combine(ClaimKind::KnownAnswer, &[a.clone(), b.clone()]),
        ClaimProduct::combine(ClaimKind::KnownAnswer, &[b, a]),
    ) {
        (Ok(ab), Ok(ba))
            if ab == ba
                && ab.class() == EvidenceClass::Estimated
                && ab.determinism() == DetClass::D2PerBackend
                && ab.weakest() == &ref_a =>
        {
            Outcome::pass(Measured::exact(
                "claim_product_meet_commutes",
                "1",
                "bool",
                "== 1",
            ))
        }
        (Ok(ab), Ok(ba)) => Outcome::fail(format!(
            "claim product meet invariant violated: ab={ab:?}, ba={ba:?}"
        )),
        (Err(e), _) | (_, Err(e)) => Outcome::Refused {
            code: e.code.as_str().to_owned(),
            detail: e.message,
        },
    }
}

/// G1 known-answer entry: exact rational 561-cell docking grid (`KA-501`).
pub fn run_docking_grid_host(_ctx: &mut Ctx) -> Outcome {
    let (admitted, excluded, boundary) = evaluate_docking_grid_exact();
    if (admitted, excluded, boundary) == (344, 217, 9) {
        Outcome::pass(Measured::exact(
            "docking_grid_561",
            format!("{admitted}/{excluded}/{boundary}"),
            "cells",
            "== 344/217/9",
        ))
    } else {
        Outcome::fail(format!(
            "docking grid counts ({admitted}, {excluded}, {boundary}) != (344, 217, 9)"
        ))
    }
}

/// KA-610 host row. Check the stable case first so NC-0412 must produce its
/// registered observable even when both feedforward conventions are affected.
pub fn run_wheel_loop_host(_ctx: &mut Ctx) -> Outcome {
    let evaluate = || {
        let measured = wheel_loop_stage_radius(Resistance::new(WHEEL_KI))?;
        evaluate_wheel_loop_host_row(measured)?;
        let target = wheel_loop_stage_radius(Resistance::new(WHEEL_KI + WHEEL_R))?;
        if format!("{measured:.4}") != "0.9207" || format!("{target:.4}") != "1.4820" {
            return Err(format!(
                "wheel-loop radii {measured:.6}/{target:.6} differ from KA-610"
            ));
        }
        Ok(Measured::exact(
            "wheel_loop_radii_measured_and_target",
            format!("{measured:.4}/{target:.4}"),
            "ratio",
            "== 0.9207/1.4820 at four decimals",
        ))
    };
    match evaluate() {
        Ok(measurement) => Outcome::Pass {
            measured: Some(measurement),
            determinism: Some(DetClass::D3Tolerance),
            synthetic: true,
        },
        Err(first_diff) => Outcome::Fail {
            first_diff,
            measured: None,
            determinism: Some(DetClass::D3Tolerance),
            synthetic: true,
        },
    }
}

/// G2 parity entry: exact rational SO(3) Cayley rotation agrees with `f64` axis-angle rotation.
pub fn run_se3_cayley_parity_host(_ctx: &mut Ctx) -> Outcome {
    // `compendium::d1::cayley_so3` computes R = I + (4/(4 + ||w||^2))(w_hat + w_hat^2 / 2).
    // For w = (1/2, 0, 0), rotation angle is theta = 2 * atan(||w|| / 2) = 2 * atan(1/4),
    // giving cos(theta) = 15/17 and sin(theta) = 8/17.
    let w = vec3(r(1, 2), Rat::zero(), Rat::zero());
    let rot_exact = cayley_so3(&w);
    let theta = 2.0_f64 * (0.25_f64).atan();
    let (s, c) = theta.sin_cos();
    let rot_f64 = [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]];
    let mut max_err = 0.0_f64;
    for i in 0..3 {
        for j in 0..3 {
            let err = (rot_exact[i][j].to_f64() - rot_f64[i][j]).abs();
            if err > max_err {
                max_err = err;
            }
        }
    }
    use crate::parity::{Comparison, ParityResult, ParityStatus};
    let source = Comparison::new(
        ParityStatus::Synthetic,
        "rational SO(3) Cayley",
        "compendium/d1",
        "w=(1/2,0,0)",
    )
    .expect("static comparison");
    ParityResult::new(
        source,
        Measured::bounded(
            "so3_cayley_parity_max_err",
            format!("{max_err:.3e}"),
            "matrix coefficient",
            frob_core::testkit::CmpOp::Le,
            "1e-12",
            max_err <= 1e-12,
        ),
    )
    .into_outcome()
}

/// `gates.toml` with its `[[gate]]` blocks in reverse order. A block runs from its header to the
/// next one and carries the row's `[[gate.part]]` tables; text before the first `[[gate]]` stays
/// first and any trailing `[[amendment]]` section stays at the end.
fn reverse_gate_blocks(text: &str) -> String {
    let (gate_region, trailing_amendments) = match text.find("\n[[amendment]]\n") {
        Some(idx) => (&text[..idx], Some(&text[idx..])),
        None => (text, None),
    };
    let mut pieces = gate_region.split("\n[[gate]]\n");
    let mut out = pieces.next().unwrap_or("").to_owned();
    let mut rows: Vec<&str> = pieces.collect();
    rows.reverse();
    for row in rows {
        out.push_str("\n[[gate]]\n");
        out.push_str(row.trim_end_matches('\n'));
        out.push('\n');
    }
    if let Some(amds) = trailing_amendments {
        out.push_str(amds);
    }
    out
}

/// G3 metamorphic entry: permuting `[[gate]]` row order leaves `controls::check_registry`
/// report bit-identical (BD-025 / INV-GAUNT-02).
pub fn run_gate_row_permutation_host(ctx: &mut Ctx) -> Outcome {
    let reg_a = match GateRegistry::load(&ctx.workspace_root) {
        Ok(r) => r,
        Err(e) => return Outcome::fail(format!("load gates.toml: {e}")),
    };
    // Reverse the file's own `[[gate]]` blocks, each with its `[[gate.part]]` tables, so every field
    // and every part survives the permutation.
    let text = match std::fs::read_to_string(ctx.workspace_root.join(GATES_PATH)) {
        Ok(t) => t,
        Err(e) => return Outcome::fail(format!("read gates.toml: {e}")),
    };
    let reversed_doc = reverse_gate_blocks(&text);
    let reg_b = match GateRegistry::parse_str(&reversed_doc, GATES_PATH) {
        Ok(r) => r,
        Err(e) => return Outcome::fail(format!("parse reversed gates.toml: {e}")),
    };
    let (ctrls, _) = match frob_core::testkit::registry::Controls::load(&ctx.workspace_root) {
        Ok(c) => c,
        Err(e) => return Outcome::fail(format!("load controls.toml: {e}")),
    };
    let rep_a = check_registry(&reg_a, &ctrls);
    let rep_b = check_registry(&reg_b, &ctrls);
    if rep_a.format_summary() == rep_b.format_summary() {
        Outcome::pass(Measured::exact(
            "gate_row_permutation_invariant",
            "1",
            "bool",
            "== 1",
        ))
    } else {
        Outcome::fail(format!(
            "gate_row permutation changed summary:\nA:\n{}\nB:\n{}",
            rep_a.format_summary(),
            rep_b.format_summary()
        ))
    }
}

/// G4 chaos entry: single-byte fault injection on a canonical `frob.gauntlet.receipt/1`
/// payload is rejected on every injected fault position.
pub fn run_receipt_tamper_chaos_host(ctx: &mut Ctx) -> Outcome {
    let sample = GauntletReceipt {
        schema: GAUNTLET_RECEIPT_SCHEMA.to_owned(),
        tier: Tier::G4Chaos,
        filter: "ch:receipt-tamper@host".to_owned(),
        commit: "0000000000000000000000000000000000000000".to_owned(),
        dirty: false,
        toolchain: "nightly-2026-08-31".to_owned(),
        fingerprint: "0".repeat(64),
        seed: ctx.seed,
        profile: "debug".to_owned(),
        started: "2026-11-25T00:00:00.000Z".to_owned(),
        wall_ms: 0,
        entries: vec![ReceiptEntry {
            id: "ch:receipt-tamper@host".to_owned(),
            site: Site::Host,
            outcome: "pass".to_owned(),
            measured: None,
            first_diff: None,
            determinism: Some(DetClass::D0Exact),
            synthetic: false,
            reduced: None,
        }],
        controls: Vec::new(),
        gates: vec![ReceiptGate {
            id: "GATE-GAUNT-01".to_owned(),
            line: "not-eligible".to_owned(),
            reduced: None,
        }],
        counts: ReceiptCounts {
            pass: 1,
            ..ReceiptCounts::default()
        },
        session: "chaos-probe".to_owned(),
        stack_receipt: frob_core::stack::BUILT_UNDER.receipt.to_string(),
        stack_dev: frob_core::stack::BUILT_UNDER.dev,
        build_identity: frob_core::stack::BUILD_IDENTITY_MODE.to_owned(),
        planted: None,
    };
    let bytes = match sample.to_canonical_bytes() {
        Ok(b) => b,
        Err(e) => return Outcome::fail(format!("canonicalize chaos sample: {e}")),
    };
    let orig_hash = hash_blob(bytes.as_bytes()).to_hex();
    let total = ctx.effective_count().unwrap_or(64);
    let mut checked = 0u64;
    let raw = bytes.as_bytes();
    for k in 0..total {
        let pos = usize::try_from((k.wrapping_mul(31).wrapping_add(ctx.seed)) % (raw.len() as u64))
            .unwrap_or(0);
        let mut tampered = raw.to_vec();
        tampered[pos] ^= 0x01;
        let tampered_hash = hash_blob(&tampered).to_hex();
        if tampered_hash == orig_hash {
            return Outcome::fail(format!("tamper at byte {pos} did not change BLAKE3 digest"));
        }
        checked += 1;
    }
    Outcome::pass(Measured::exact(
        "receipt_tamper_faults_detected",
        checked.to_string(),
        "faults",
        format!("== {total}"),
    ))
}

/// G5 determinism entry: two independent G0 executions with the same seed produce
/// bit-identical canonical receipts once run ephemera (`started`, `wall_ms`, `session`)
/// are stripped (`N38a-02` determinism lane).
pub fn run_g0_determinism_twice_host(ctx: &mut Ctx) -> Outcome {
    let g0 = match g0_table() {
        Ok(t) => t,
        Err(e) => return Outcome::fail(format!("build g0 table: {e}")),
    };
    let tmp_dir = std::env::var_os("FROB_GAUNTLET_RECEIPTS_DIR")
        .filter(|v| !v.is_empty())
        .map(|v| std::path::PathBuf::from(v).join("det_probe"))
        .unwrap_or_else(|| ctx.workspace_root.join("target/gauntlet/det_probe"));
    let mut opts = super::RunOptions::for_scratch(ctx.workspace_root.clone(), tmp_dir);
    opts.seed = ctx.seed;
    opts.filter = Some("law:level-series@host".to_owned());

    let run1 = match super::run_tier(&g0, &opts) {
        Ok(r) => r,
        Err(e) => return Outcome::fail(format!("g0 run 1 failed: {e}")),
    };
    let run2 = match super::run_tier(&g0, &opts) {
        Ok(r) => r,
        Err(e) => return Outcome::fail(format!("g0 run 2 failed: {e}")),
    };
    let b1 = match run1.receipt.without_run_ephemera().to_canonical_bytes() {
        Ok(b) => b,
        Err(e) => return Outcome::fail(format!("canon run1: {e}")),
    };
    let b2 = match run2.receipt.without_run_ephemera().to_canonical_bytes() {
        Ok(b) => b,
        Err(e) => return Outcome::fail(format!("canon run2: {e}")),
    };
    if b1 == b2 {
        Outcome::pass(Measured::exact(
            "g0_receipt_deterministic_twice",
            "1",
            "bool",
            "== 1",
        ))
    } else {
        Outcome::fail(format!(
            "two G0 receipts diverged:\n1={}\n2={}",
            b1.as_str(),
            b2.as_str()
        ))
    }
}

// ============================================================================
// Built-in negative controls (run in the same tier run)
// ============================================================================

/// Live `NC-0001` negative control for `GATE-GAUNT-01`: plants a `pass` gate row
/// with an empty controls list and verifies `check_registry` catches `NoControl`.
pub fn run_control_nc_0001(_ctx: &mut Ctx) -> ControlRunOutcome {
    let planted = r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-GAUNT-01"
claim = "known-answer"
claim_id = "INV-GAUNT-02"
section = "38.15"
threshold = "every pass gate has a caught negative control"
milestone = "M0"
tier = ["G0:host"]
controls = []

[[gate.part]]
milestone = "M0"
status = "pass"
measured = "planted-empty"
evidence = []
recorded = { date = "2026-11-25", session = "nc-0001", implemented_by = "" }
"#;
    let Ok(gates) = GateRegistry::parse_str(planted, GATES_PATH) else {
        return ControlRunOutcome::Stale;
    };
    let ctrls = frob_core::testkit::registry::Controls::default();
    let report = check_registry(&gates, &ctrls);
    if report
        .findings
        .iter()
        .any(|f| f.reason == ControlReason::NoControl)
    {
        ControlRunOutcome::Caught
    } else {
        ControlRunOutcome::Missed
    }
}

/// Live `NC-0002` negative control for `GATE-GAUNT-05`: runs `controls::validate`
/// against `fixtures/gauntlet/v0_missing_fixture_header.toml` (a planted control
/// referencing a missing/unheadered fixture on an active `GATE-GAUNT-05` row) and
/// verifies `ControlReason::FixtureMissing` is caught.
pub fn run_control_nc_0002(ctx: &mut Ctx) -> ControlRunOutcome {
    const FALLBACK_PLANTED_CONTROLS: &str = r#"# synthetic
schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0002"
seed = "GATE-GAUNT-05"
gate = ["GATE-GAUNT-05"]
kind = "planted-input"
target = "frob-conformance::controls::validate"
defect = "planted fixture path with missing file / header on an active gate"
expect = "controls validator fails with fixture-missing"
fixture = "fixtures/gauntlet/does_not_exist_missing_header.toml"
due = "M0"
state = "runnable"
"#;
    const ACTIVE_GATE_05: &str = r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-GAUNT-05"
claim = "known-answer"
claim_id = "INV-GAUNT-02"
section = "38.15"
threshold = "every active fixture carries its synthetic/oracle/recorded header"
milestone = "M0"
tier = ["G2:host"]
controls = ["NC-0002"]

[[gate.part]]
milestone = "M0"
status = "pass"
measured = "planted-active"
evidence = []
recorded = { date = "2026-11-25", session = "nc-0002", implemented_by = "" }
"#;
    let fixture_rel = "fixtures/gauntlet/v0_missing_fixture_header.toml";
    let fixture_path = ctx.workspace_root.join(fixture_rel);
    let controls_src = match std::fs::read_to_string(&fixture_path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            FALLBACK_PLANTED_CONTROLS.to_owned()
        }
        Err(_) => return ControlRunOutcome::Stale,
    };
    let Ok(ctrls) = frob_core::testkit::registry::Controls::parse_str(&controls_src, fixture_rel)
    else {
        return ControlRunOutcome::Stale;
    };
    let Ok(gates) = GateRegistry::parse_str(ACTIVE_GATE_05, GATES_PATH) else {
        return ControlRunOutcome::Stale;
    };
    let findings = validate_controls(&ctrls, None, &gates, &ctx.workspace_root);
    if findings
        .iter()
        .any(|f| f.reason == ControlReason::FixtureMissing)
    {
        ControlRunOutcome::Caught
    } else {
        ControlRunOutcome::Missed
    }
}

// ============================================================================
// Tier filter extensions (Round-4 Review Notes 1 & 3)
// ============================================================================

/// `battery:<name>` extension hook on `g1_known_answers` (extended by `N38a-22` / `BD-146`).
fn resolve_g1_battery(
    battery_name: &str,
    extra_args: &[String],
    table: &TierTable,
) -> Result<FilterResolution, String> {
    if !extra_args.is_empty() {
        return Err(format!(
            "unexpected extra argument(s) for battery filter: {}",
            extra_args.join(" ")
        ));
    }
    let name = battery_name.trim();
    if name.is_empty() {
        return Err(
            "battery filter requires a non-empty battery name (`battery:<name>`)".to_owned(),
        );
    }
    // Seed batteries recognized at M0 (`smoke` and `fixtures` resolve M0 host KA entries);
    // unknown batteries yield an empty selection (which the selector rejects as an error).
    let ids = match name {
        "smoke" | "fixtures" => table
            .entries()
            .iter()
            .filter(|e| e.milestone == Milestone::M0)
            .map(|e| e.id.to_owned())
            .collect(),
        _ => Vec::new(),
    };
    Ok(FilterResolution {
        entry_ids: ids,
        count_override: None,
    })
}

/// `<family>[@<site>]` with optional `--count N` extension on `g4_chaos` (`N38a-23`).
fn resolve_g4_family(
    raw_spec: &str,
    extra_args: &[String],
    table: &TierTable,
) -> Result<FilterResolution, String> {
    let (family, site_filter) = match raw_spec.split_once('@') {
        Some((fam, site_tok)) => {
            let site = Site::parse(site_tok).ok_or_else(|| {
                format!("unknown site `{site_tok}` in G4 family filter `{raw_spec}`")
            })?;
            (fam, Some(site))
        }
        None => (raw_spec, None),
    };
    if family.is_empty() {
        return Err(format!("empty family in G4 filter `{raw_spec}`"));
    }

    let mut count_override = None;
    let mut i = 0usize;
    while i < extra_args.len() {
        if extra_args[i] == "--count" {
            let val = extra_args
                .get(i + 1)
                .ok_or_else(|| "--count requires an integer value".to_owned())?;
            let n = val
                .parse::<u64>()
                .ok()
                .filter(|&v| v > 0)
                .ok_or_else(|| format!("invalid --count value `{val}`"))?;
            count_override = Some(n);
            i += 2;
        } else if let Some(val) = extra_args[i].strip_prefix("--count=") {
            let n = val
                .parse::<u64>()
                .ok()
                .filter(|&v| v > 0)
                .ok_or_else(|| format!("invalid --count value `{val}`"))?;
            count_override = Some(n);
            i += 1;
        } else {
            return Err(format!(
                "unexpected extra argument `{}` for G4 family filter `{raw_spec}`",
                extra_args[i]
            ));
        }
    }

    let entry_ids: Vec<String> = table
        .entries()
        .iter()
        .filter(|e| {
            let stem = super::select::row_stem(e.id);
            let matches_family = stem == family
                || stem.starts_with(&format!("{family}-"))
                || stem.starts_with(&format!("{family}/"));
            let matches_site = site_filter.is_none_or(|s| e.site == s);
            matches_family && matches_site
        })
        .map(|e| e.id.to_owned())
        .collect();

    Ok(FilterResolution {
        entry_ids,
        count_override,
    })
}

// KA-781 compares the reader and writer with independently captured b3sum
// digests. Two calls to the same faulty identity function could agree.
fn key_order_pair(root: &std::path::Path) -> Result<Outcome, Box<dyn std::error::Error>> {
    use crate::known_answers::{ValidationOptions, load_and_validate};
    use crate::oracles::{
        FixtureStatus, OracleRegister, parse_and_verify_fixture, verify_fixture_against_workspace,
    };
    use frob_core::canon::to_canonical_with_identity;
    use frob_core::id::{Blake3, SchemaName};
    use frob_core::json::{Limits, admit};
    use frob_core::registry::toml::{self, Value};
    use frob_core::testkit::registry::{ControlState, Controls};

    const FIXTURE: &str = "tests/fixtures/oracle/key_order_pair.toml";
    const CANONICAL: &str = r#"{"a":2,"b":1}"#;
    const SWAPPED: &str = r#"{"b":1,"a":2}"#;
    let oracles = OracleRegister::load(root)?;
    let capture = std::fs::read_to_string(root.join(FIXTURE))?;
    let fixture = parse_and_verify_fixture(&capture, FIXTURE)?;
    verify_fixture_against_workspace(root, &oracles, &fixture)?;
    let oracle = oracles.get("b3sum").ok_or("missing b3sum pin")?;
    let field = |key: &str| fixture.payload.get(key).and_then(Value::as_str);
    if fixture.status != FixtureStatus::Active
        || fixture.oracle != oracle.id
        || field("tool") != Some(format!("b3sum {}", oracle.pin.value).as_str())
        || field("executable_sha256") != Some(oracle.pin.sha256.as_deref().ok_or("unpinned tool")?)
        || field("canonical") != Some(CANONICAL)
    {
        return Err("inactive or mismatched b3sum capture".into());
    }
    let Some(Value::Table(digests)) = fixture.payload.get("digests") else {
        return Err("missing digest table".into());
    };
    let formats = toml::parse(&std::fs::read(root.join("registries/formats.toml"))?)?;
    let rows = formats
        .get("format")
        .and_then(Value::as_array)
        .ok_or("missing formats")?;
    if rows.len() != 13 || digests.len() != rows.len() {
        return Err(format!(
            "{} formats, {} digests, expected 13 of each",
            rows.len(),
            digests.len()
        )
        .into());
    }
    let mut seen = std::collections::BTreeSet::new();
    for row in rows {
        let Value::Table(format) = &row.value else {
            return Err("expected a format table".into());
        };
        let context = format
            .get("schema")
            .and_then(Value::as_str)
            .ok_or("missing schema")?;
        let schema = SchemaName::parse(context)?;
        let hex = digests
            .get(context)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("missing digest for {context}"))?;
        let expected = Blake3::from_hex(hex)?;
        if !seen.insert(expected) {
            return Err(format!("repeated schema or digest for {context}").into());
        }
        for input in [SWAPPED, CANONICAL] {
            let value = admit(input.as_bytes(), &Limits::default())?;
            let (bytes, digest) = to_canonical_with_identity(&schema, &value)?;
            if bytes.as_bytes() != CANONICAL.as_bytes() || digest != expected {
                return Err(format!(
                    "{context} {input}: got {bytes:?}, {digest:?}, expected {CANONICAL}, {hex}"
                )
                .into());
            }
        }
    }

    // Run the comparison even while registration is outstanding. A mismatch
    // must still fail, and a match alone cannot grant oracle admission.
    let count = seen.len();
    let obligation = |reason: &str| Outcome::Obligation {
        reason: format!("KA-781: {count} schemas matched both spellings, {reason}"),
    };
    let (controls, _) = Controls::load(root)?;
    let mut opts = ValidationOptions::for_root(root);
    opts.controls = Some(&controls);
    let (answers, report) = load_and_validate(root, &opts)?;
    let Some(row) = answers.get("KA-781") else {
        return Ok(obligation("missing registry row"));
    };
    let status = report.row("KA-781").ok_or("missing eligibility")?;
    if !status.is_eligible() {
        return Ok(obligation(&status.eligibility.label()));
    }
    let id = &oracle.admission.control;
    let caught = row.control.nc.contains(id)
        && controls.get(id).is_some_and(|control| {
            control.state == ControlState::Runnable
                && control.gate.iter().any(|gate| gate == "GATE-WS-02")
                && control.last_seen.as_ref().is_some_and(|last| {
                    last.caught && !last.session.is_empty() && !last.date.is_empty()
                })
        });
    if let Err(error) = oracles.request_role("b3sum", "reference:key-order-pair", caught) {
        return Ok(obligation(&error.to_string()));
    }
    Ok(Outcome::pass(Measured::exact(
        "key_order",
        count.to_string(),
        "schemas",
        "== 13",
    )))
}

/// Build the validated static table for Tier G0 (`g0_laws`).
pub fn g0_table() -> Result<TierTable, super::TableError> {
    const ENTRIES: &[Entry] = &[
        Entry {
            id: "ka:KA-781@host",
            tier: Tier::G0Laws,
            site: Site::Host,
            gates: &["GATE-WS-02"],
            controls: &[],
            milestone: Milestone::M0,
            budget: Budget::DEFAULT,
            target_count: None,
            run: |ctx| {
                key_order_pair(&ctx.workspace_root)
                    .unwrap_or_else(|error| Outcome::fail(format!("KA-781: {error}")))
            },
        },
        Entry {
            id: "doctrine:d2@host",
            tier: Tier::G0Laws,
            site: Site::Host,
            gates: &["GATE-GAUNT-01"],
            controls: &["NC-0449", "NC-0450", "NC-0451", "NC-0452", "NC-0453"],
            milestone: Milestone::M0,
            budget: Budget::DEFAULT,
            target_count: None,
            run: run_construction_register,
        },
        Entry {
            id: "law:level-series@host",
            tier: Tier::G0Laws,
            site: Site::Host,
            gates: &["GATE-GAUNT-01"],
            controls: &["NC-0001"],
            milestone: Milestone::M0,
            budget: Budget::DEFAULT,
            target_count: None,
            run: run_level_series_host,
        },
        Entry {
            id: "law:claim-product-meet@host",
            tier: Tier::G0Laws,
            site: Site::Host,
            gates: &["GATE-GAUNT-01"],
            controls: &["NC-0001"],
            milestone: Milestone::M0,
            budget: Budget::DEFAULT,
            target_count: None,
            run: run_claim_product_meet_host,
        },
    ];
    const CONTROLS: &[ControlSpec] = &[ControlSpec {
        id: "NC-0001",
        gate: "GATE-GAUNT-01",
        run: run_control_nc_0001,
    }];
    Ok(TierTable::new(Tier::G0Laws, ENTRIES)?.with_controls(CONTROLS))
}

/// Build the validated static table for Tier G1 (`g1_known_answers`).
pub fn g1_table() -> Result<TierTable, super::TableError> {
    const ENTRIES: &[Entry] = &[
        Entry {
            id: "ka:KA-501@host",
            tier: Tier::G1KnownAnswers,
            site: Site::Host,
            gates: &["GATE-GAUNT-01"],
            controls: &["NC-0001"],
            milestone: Milestone::M0,
            budget: Budget::DEFAULT,
            target_count: None,
            run: run_docking_grid_host,
        },
        Entry {
            id: "ka:KA-610@host",
            tier: Tier::G1KnownAnswers,
            site: Site::Host,
            gates: &["GATE-ARENA-04"],
            controls: &["NC-0412"],
            milestone: Milestone::M1,
            budget: Budget::DEFAULT,
            target_count: None,
            run: run_wheel_loop_host,
        },
    ];
    const CONTROLS: &[ControlSpec] = &[ControlSpec {
        id: "NC-0001",
        gate: "GATE-GAUNT-01",
        run: run_control_nc_0001,
    }];
    const EXTS: &[FilterExtension] = &[FilterExtension {
        name: "g1-battery",
        prefix: "battery:",
        resolve: resolve_g1_battery,
    }];
    TierTable::new(Tier::G1KnownAnswers, ENTRIES)?
        .with_controls(CONTROLS)
        .with_extensions(EXTS)
}

/// Build the validated static table for Tier G2 (`g2_parity`).
pub fn g2_table() -> Result<TierTable, super::TableError> {
    use crate::parity::{self, GATE, REQUIRED_ENTRIES};
    let entry =
        |id: &'static str, control: &'static [&'static str], run: fn(&mut Ctx) -> Outcome| Entry {
            id,
            tier: Tier::G2Parity,
            site: Site::Host,
            gates: &[GATE],
            controls: control,
            milestone: Milestone::M0,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        };
    let entries = [
        entry(
            REQUIRED_ENTRIES[0],
            &["NC-0002", "NC-0540"],
            parity::fixtures,
        ),
        entry(REQUIRED_ENTRIES[1], &["NC-0541"], parity::production),
        entry(REQUIRED_ENTRIES[2], &["NC-0542"], parity::typing),
        Entry {
            id: "par:se3-cayley@host",
            tier: Tier::G2Parity,
            site: Site::Host,
            gates: &["GATE-GAUNT-05"],
            controls: &["NC-0002"],
            milestone: Milestone::M0,
            budget: Budget::DEFAULT,
            target_count: None,
            run: run_se3_cayley_parity_host,
        },
    ];
    const CONTROLS: &[ControlSpec] = &[ControlSpec {
        id: "NC-0002",
        gate: "GATE-GAUNT-05",
        run: run_control_nc_0002,
    }];
    Ok(TierTable::new(Tier::G2Parity, &entries)?.with_controls(CONTROLS))
}

/// Build the validated static table for Tier G3 (`g3_metamorphic`).
pub fn g3_table() -> Result<TierTable, super::TableError> {
    const ENTRIES: &[Entry] = &[Entry {
        id: "mr:gate-row-permutation@host",
        tier: Tier::G3Metamorphic,
        site: Site::Host,
        gates: &["GATE-GAUNT-01"],
        controls: &["NC-0001"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: run_gate_row_permutation_host,
    }];
    const CONTROLS: &[ControlSpec] = &[ControlSpec {
        id: "NC-0001",
        gate: "GATE-GAUNT-01",
        run: run_control_nc_0001,
    }];
    Ok(TierTable::new(Tier::G3Metamorphic, ENTRIES)?.with_controls(CONTROLS))
}

/// Build the validated static table for Tier G4 (`g4_chaos`).
pub fn g4_table() -> Result<TierTable, super::TableError> {
    const ENTRIES: &[Entry] = &[Entry {
        id: "ch:receipt-tamper@host",
        tier: Tier::G4Chaos,
        site: Site::Host,
        gates: &["GATE-GAUNT-01"],
        controls: &["NC-0001"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: Some(64),
        run: run_receipt_tamper_chaos_host,
    }];
    const CONTROLS: &[ControlSpec] = &[ControlSpec {
        id: "NC-0001",
        gate: "GATE-GAUNT-01",
        run: run_control_nc_0001,
    }];
    const EXTS: &[FilterExtension] = &[FilterExtension {
        name: "g4-family",
        prefix: "",
        resolve: resolve_g4_family,
    }];
    TierTable::new(Tier::G4Chaos, ENTRIES)?
        .with_controls(CONTROLS)
        .with_extensions(EXTS)
}

/// Build the validated static table for Tier G5 (`g5_determinism`).
pub fn g5_table() -> Result<TierTable, super::TableError> {
    const ENTRIES: &[Entry] = &[Entry {
        id: "det:g0-twice@host",
        tier: Tier::G5Determinism,
        site: Site::Host,
        gates: &["GATE-GAUNT-01"],
        controls: &["NC-0001"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: run_g0_determinism_twice_host,
    }];
    const CONTROLS: &[ControlSpec] = &[ControlSpec {
        id: "NC-0001",
        gate: "GATE-GAUNT-01",
        run: run_control_nc_0001,
    }];
    Ok(TierTable::new(Tier::G5Determinism, ENTRIES)?.with_controls(CONTROLS))
}

/// Map of all six built-in tier tables, validated disjoint across tiers.
pub fn all_builtin_tables() -> Result<BTreeMap<Tier, TierTable>, super::TableError> {
    let tables = [
        g0_table()?,
        g1_table()?,
        g2_table()?,
        g3_table()?,
        g4_table()?,
        g5_table()?,
    ];
    let refs: Vec<&TierTable> = tables.iter().collect();
    super::validate_disjoint_tiers(&refs)?;
    Ok(tables.into_iter().map(|t| (t.tier(), t)).collect())
}
