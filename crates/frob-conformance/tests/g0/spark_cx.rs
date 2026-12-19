#![deny(unsafe_code)]

//! Tier G0 registry checks for Spark counterexamples (`N21-CX`, `CX-216..=CX-233`).
//!
//! Invoked via `FROB_TEST_SEED=0 cargo test -p frob-conformance --test g0_laws -- registry::spark_cx`.

use std::collections::BTreeSet;
use std::env;
use std::path::{Path, PathBuf};

use frob_conformance::counterexamples::{
    CxValidationOptions, is_fact_label, validate_report as validate_cx,
};
use frob_conformance::invariants::discover_workspace_test_symbols;
use frob_conformance::pilots::load_register as load_pilots;
use frob_conformance::tiers::{
    Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable,
};
use frob_core::evidence::DetClass;
use frob_core::testkit::registry::{Counterexamples, PlanCase};

const SPARK_EXPECTED_IDS: [(&str, bool, &str, &str); 18] = [
    ("CX-216", true, "N21c-30", "M0"),
    ("CX-217", true, "N21b-30", "M2"),
    ("CX-218", false, "N21c-30", "M0"),
    ("CX-219", false, "N21a-10", "M0"),
    ("CX-220", false, "N21c-30", "M0"),
    ("CX-221", true, "BD-013", "M0"),
    ("CX-222", false, "N21b-18", "M2"),
    ("CX-223", false, "N21c-10", "M4"),
    ("CX-224", true, "N21c-16", "M2"),
    ("CX-225", true, "N21c-25", "M2"),
    ("CX-226", false, "N21c-26", "M2"),
    ("CX-227", false, "N21c-26", "M2"),
    ("CX-228", false, "N21c-25", "M2"),
    ("CX-229", false, "N21c-26", "M2"),
    ("CX-230", false, "N21c-25", "M2"),
    ("CX-231", true, "N21c-25", "M2"),
    ("CX-232", false, "N21c-26", "M2"),
    ("CX-233", true, "N21c-26", "M3"),
];

fn active_root() -> PathBuf {
    for var in ["FROB_N21_CX_ROOT", "FROB_CONFORMANCE_ROOT"] {
        if let Some(ov) = env::var_os(var)
            && !ov.is_empty()
        {
            return PathBuf::from(ov);
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from("."))
}

fn catalogue_valid_impl() -> Result<String, String> {
    let root = active_root();
    if root.join("registries/counterexamples.toml").exists() {
        return Err("withdrawn registries/counterexamples.toml exists".to_owned());
    }
    let (cxs, exists) = Counterexamples::load(&root).map_err(|e| e.to_string())?;
    if !exists {
        return Err("counterexamples.toml missing".to_owned());
    }
    let pilots = load_pilots(&root).ok();
    let opts = match pilots.as_ref() {
        Some(p) => CxValidationOptions::with_pilots(&root, p),
        None => CxValidationOptions::for_root(&root),
    };
    let rep = validate_cx(&cxs, &opts);
    if !rep.is_ok() {
        let msgs: Vec<String> = rep.errors.iter().map(ToString::to_string).collect();
        return Err(format!("catalogue validation errors:\n{}", msgs.join("\n")));
    }

    let mut seen = BTreeSet::new();
    for &(id, is_fact, _owner, _ms) in &SPARK_EXPECTED_IDS {
        let row = cxs
            .get(id)
            .ok_or_else(|| format!("missing Spark counterexample {id}"))?;
        seen.insert(id);
        if !row.numeric || row.plan_case != PlanCase::Numbers {
            return Err(format!("{id}: expected numeric=true, plan_case=numbers"));
        }
        if row.plant.is_empty() {
            return Err(format!("{id}: missing plant"));
        }
        if is_fact_label(&row.label) != is_fact {
            return Err(format!("{id}: FACT label mismatch (expected {is_fact})"));
        }
        if is_fact && row.rerun.is_none() {
            return Err(format!("{id}: FACT row missing rerun flag"));
        }
    }
    if seen.len() != 18 {
        return Err(format!("expected 18 Spark rows, found {}", seen.len()));
    }
    Ok("18 Spark CX rows (CX-216..=CX-233; 7 FACT obligations) valid".to_owned())
}

fn test_resolution_impl() -> Result<String, String> {
    let root = active_root();
    let ws = discover_workspace_test_symbols(&root);
    if !ws.contains("lint_rejects_spin_loop") {
        return Err("CX-221 bound test `lint_rejects_spin_loop` missing from workspace".to_owned());
    }
    if !ws.contains("cx_spark_rows_load") || !ws.contains("cx_spark_literals") {
        return Err("N21-CX unit tests missing from crates/frob-conformance/tests".to_owned());
    }
    Ok("Spark CX bound test resolution verified (CX-221 resolved; M2+ pending)".to_owned())
}

fn wrap(name: &'static str, res: Result<String, String>) -> Outcome {
    match res {
        Ok(detail) => Outcome::Pass {
            measured: Some(Measured::exact(name, detail, "exact", "exact")),
            determinism: Some(DetClass::D0Exact),
            synthetic: false,
        },
        Err(msg) => Outcome::fail(format!("{name}: {msg}")),
    }
}

fn run_catalogue_valid(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::spark_cx::catalogue_valid",
        catalogue_valid_impl(),
    )
}

fn run_test_resolution(_: &mut Ctx) -> Outcome {
    wrap(
        "registry::spark_cx::test_resolution",
        test_resolution_impl(),
    )
}

/// Register the `registry::spark_cx::*` G0 laws into `base`.
pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    if base.tier() != Tier::G0Laws {
        return Ok(base);
    }
    let mut entries = base.entries().to_vec();
    type Spec = (&'static str, fn(&mut Ctx) -> Outcome);
    let specs: &[Spec] = &[
        ("registry::spark_cx::catalogue_valid", run_catalogue_valid),
        ("registry::spark_cx::test_resolution", run_test_resolution),
    ];
    for &(id, run) in specs {
        entries.push(Entry {
            id,
            tier: Tier::G0Laws,
            site: Site::Host,
            gates: &["GATE-GAUNT-01", "GATE-SPARK-08"],
            controls: &[],
            milestone: Milestone::M2,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        });
    }
    TierTable::new(Tier::G0Laws, &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
