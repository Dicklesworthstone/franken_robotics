//! G0 checks the funding rule on candidate packages. Eligibility does not tell
//! us which packages were actually funded, or reproduce the plan-time pilots.

use std::fs;

use frob_conformance::control_runner::ControlEval;
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::pilots::{
    WorkspacePackages, check_funding_eligibility, evaluate_funding_plant, fundable_package_in,
    load_register, scan_gate_gaunt_08,
};
use frob_conformance::tiers::{
    Budget, ControlRunOutcome, ControlSpec, Ctx, Entry, Milestone, Outcome, Site, TableError, Tier,
    TierTable,
};

const GATE: &str = "GATE-GAUNT-08";
const CONTROL: &str = "NC-0557";

fn funding_law(ctx: &mut Ctx) -> Outcome {
    let root = &ctx.workspace_root;
    let register = match load_register(root) {
        Ok(register) => register,
        Err(e) => return Outcome::fail(format!("pilot register: {e}")),
    };
    let gates = match GateRegistry::load(root) {
        Ok(gates) => gates,
        Err(e) => return Outcome::fail(format!("gate register: {e}")),
    };
    let ws = WorkspacePackages::load(root);
    let candidates: Vec<_> = ws.upper_tier_packages.keys().map(String::as_str).collect();
    if candidates.is_empty() {
        return Outcome::fail("no Frontier or Moonshot packages to check");
    }

    // Ask what would happen if each candidate were funded. Every blocked
    // mechanism must appear in the scan and no fundable one may be rejected.
    let scan = scan_gate_gaunt_08(&register, &candidates, Some(&gates), Some(root), None, &ws);
    if scan.packages_scanned != candidates.len() {
        return Outcome::fail("funding scan omitted candidates");
    }
    let mut violations = scan.violations.iter();
    for wp in candidates {
        let package = fundable_package_in(&register, wp, Some(&gates), Some(root), None, &ws);
        for m in package.mechanisms {
            if m.pilot_ids.is_empty() && m.verdict.is_fundable() {
                return Outcome::fail(format!("{wp}: {} admitted without a pilot", m.mechanism));
            }
            if let Some(reason) = m.verdict.reason()
                && !violations.next().is_some_and(|v| {
                    v.work_package == wp && v.mechanism == m.mechanism && v.reason == reason
                })
            {
                return Outcome::fail(format!("{wp}: {} expected {reason:?}", m.mechanism));
            }
        }
    }
    if let Some(extra) = violations.next() {
        return Outcome::fail(format!("unexpected funding refusal: {extra:?}"));
    }

    // A control receipt must not authorize a gate pass. The funding roster
    // and the independent rerun clause are not established by this law.
    Outcome::Obligation {
        reason: format!(
            "checked {} candidate packages ({} blocked mechanisms); funded package roster and plan-time reproduction still required",
            scan.packages_scanned,
            scan.violations.len()
        ),
    }
}

// The normal tier run uses controls.toml and evaluate_control_default. The
// standalone table path must exercise the same fixture and real scanner.
fn without_pilot(ctx: &mut Ctx) -> ControlRunOutcome {
    let root = &ctx.workspace_root;
    let Ok(text) = fs::read_to_string(root.join("fixtures/gauntlet/own_gaunt08_pilots.toml"))
    else {
        return ControlRunOutcome::Stale;
    };
    match evaluate_funding_plant(CONTROL, &text, |packages| {
        check_funding_eligibility(root, packages)
    }) {
        ControlEval::Failed { observed }
            if observed.starts_with("missing: ") && observed.contains("`WP-SYN-99`") =>
        {
            ControlRunOutcome::Caught
        }
        ControlEval::DidNotFail { .. }
        | ControlEval::BaselineFailed { .. }
        | ControlEval::Failed { .. } => ControlRunOutcome::Missed,
        ControlEval::Stale { .. } | ControlEval::DriverLine(_) => ControlRunOutcome::Stale,
    }
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    entries.push(Entry {
        id: "law:pilot-funding@host",
        tier: Tier::G0Laws,
        site: Site::Host,
        gates: &[GATE],
        controls: &[CONTROL],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: funding_law,
    });
    TierTable::new(Tier::G0Laws, &entries)?
        .with_controls(base.controls())
        .with_controls(&[ControlSpec {
            id: CONTROL,
            gate: GATE,
            run: without_pilot,
        }])
        .with_extensions(base.extensions())
}
