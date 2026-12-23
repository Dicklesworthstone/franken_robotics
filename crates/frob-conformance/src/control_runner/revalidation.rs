//! KA-106 and the GATE-ATEL-11 stale-key plant use the same amendment,
//! index and independent recomputation of the docking decision.

use std::collections::{BTreeMap, BTreeSet};

use frob_core::{
    id::hash_blob,
    proof::{CellRef, ProofRef},
    registry::toml,
};
use frob_mission::revalidate::{
    Amendment, FieldRef, Provenance, RevalidationIndex, RevalidationScope, missing_dependencies,
};

use super::{Control, ControlEval};
use crate::compendium::{
    d6,
    rat::{Rat, r, ri},
};

pub(super) const FIXTURE: &str = "crates/frob-conformance/fixtures/gauntlet/omitted_delivery.toml";
const DELIVERY: &str = "packet.on_time";
const NOISE: &str = "packet.noisy";

/// The two-gain docking construction used by the mission known answers.
#[must_use]
pub fn docking_query(eps: Rat, packet_on_time: bool) -> d6::DockingQuery {
    d6::DockingQuery {
        u_max: r(3, 4),
        eps,
        gains: vec![ri(1), ri(2)],
        packet_on_time,
        pos_tol: ri(0),
        require_v2_nonneg: false,
    }
}

/// Return whether a stale inherited verdict was exposed by the shadow scan.
/// An unexpected mask or disagreement between the two detectors is an error,
/// so a broken oracle cannot earn a catch.
pub fn delivery_witness(record_delivery: bool) -> Result<bool, String> {
    let delivery = FieldRef::new(DELIVERY).expect("valid delivery field");
    let noise = FieldRef::new(NOISE).expect("valid noise field");
    let before = BTreeMap::from([(delivery.clone(), true), (noise.clone(), false)]);
    let mut after = before.clone();
    after.insert(delivery.clone(), false);
    let evaluate = |inputs: &BTreeMap<FieldRef, bool>| {
        let eps = if inputs[&noise] { r(3, 8) } else { ri(0) };
        d6::docking_query_feasible(&docking_query(eps, inputs[&delivery]))
    };
    let baseline = evaluate(&before);
    let fresh = evaluate(&after);
    if !baseline || fresh {
        return Err("moving delivery past the decision must reverse docking".into());
    }
    let edit = Amendment::between(hash_blob(b"on-time"), hash_blob(b"late"), &before, &after);
    let cell = CellRef::new("docking").expect("valid cell");
    let mut fields = BTreeSet::from([noise.clone()]);
    if record_delivery {
        fields.insert(delivery.clone());
    }
    let proof = ProofRef::new("packet-policy").expect("valid proof");
    let claim = (cell.clone(), Provenance::product(fields.iter().cloned()));
    let index = RevalidationIndex::new(edit.from_id, BTreeMap::from([(proof, claim)]));
    let mask = index
        .revalidate(&edit, RevalidationScope::TouchedObligationsOnly)
        .map_err(|_| "revalidation rejected its own source")?;
    let inherited = mask.inherited.contains(&cell);
    if !mask.verifies(&index, &edit)
        || mask.invalidated.contains(&cell) == inherited
        || inherited == record_delivery
    {
        return Err(format!("unexpected delivery mask: {mask:?}"));
    }
    // Index and full scan can agree on an incomplete proof. Recompute with
    // each omitted field changed independently of both.
    let missing = missing_dependencies(
        &fields,
        before.keys().cloned(),
        &[u8::from(baseline)],
        |field| {
            let mut changed = before.clone();
            changed.insert(field.clone(), !before[field]);
            vec![u8::from(evaluate(&changed))]
        },
    );
    let promoted = if inherited { baseline } else { fresh };
    let stale = promoted != fresh;
    if missing.contains(&delivery) != stale || missing.len() != usize::from(stale) {
        return Err(format!(
            "shadow mismatch, inherited={inherited}: {missing:?}"
        ));
    }
    Ok(stale)
}

pub(super) fn evaluate(ctrl: &Control, text: &str) -> ControlEval {
    if ctrl.target != "frob-conformance::control_runner::revalidation::evaluate"
        || ctrl.seed != "GATE-ATEL-11"
    {
        return ControlEval::Stale {
            detail: "wrong delivery plant target or seed".into(),
        };
    }
    let support = toml::parse(text.as_bytes()).ok();
    let Some(fields) = support
        .as_ref()
        .filter(|t| t.len() == 1)
        .and_then(|t| t.get("support"))
        .and_then(toml::Value::as_array)
    else {
        return ControlEval::Stale {
            detail: "expected a delivery proof support".into(),
        };
    };
    let names: BTreeSet<_> = fields.iter().filter_map(|f| f.value.as_str()).collect();
    let record_delivery = names.contains(DELIVERY);
    if !names.contains(NOISE)
        || names.len() != fields.len()
        || names.len() != 1 + usize::from(record_delivery)
    {
        return ControlEval::Stale {
            detail: "invalid, repeated or unknown packet support field".into(),
        };
    }
    match delivery_witness(record_delivery) {
        Ok(true) => ControlEval::Failed {
            observed: "KA-106 shadow caught 1 stale verdict from omitted packet.on_time".into(),
        },
        Ok(false) => ControlEval::DidNotFail {
            detail: "late packet invalidated the docking verdict".into(),
        },
        Err(detail) => ControlEval::Stale { detail },
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::control_runner::{
        ControlRunnerConfig, ControlStatus, Controls, run_controls_for_gate_default,
    };
    use crate::tiers::Milestone;

    #[test]
    fn shadow_catches_only_the_omitted_delivery() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (controls, _) = Controls::load(&root).expect("read controls");
        let plant = controls
            .for_gate("GATE-ATEL-11")
            .into_iter()
            .find(|c| c.fixture.as_deref() == Some(FIXTURE))
            .expect("delivery plant");
        let mut cfg = ControlRunnerConfig::new(root, Milestone::M1);
        cfg.evidence_dir = None;
        let result = run_controls_for_gate_default("GATE-ATEL-11", true, &controls, &cfg);
        let line = result.lines.iter().find(|l| l.id == plant.id).unwrap();
        assert_eq!(line.status, ControlStatus::Caught, "{line:?}");
        assert!(matches!(
            evaluate(plant, r#"support = ["packet.noisy", "packet.on_time"]"#),
            ControlEval::DidNotFail { .. }
        ));
        for bad in [
            r#"support = ["packet.unknown"]"#,
            r#"support = ["packet.noisy", "packet.noisy"]"#,
            r#"support = ["packet.noisy", 3]"#,
            r#"support = []"#,
        ] {
            assert!(matches!(evaluate(plant, bad), ControlEval::Stale { .. }));
        }
    }
}
