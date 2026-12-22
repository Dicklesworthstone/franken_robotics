//! Check registered sites against the actual executable, including shared plants.

#[path = "g3_table.rs"]
mod g3_table;

use std::collections::BTreeSet;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use frob_conformance::control_runner::{
    ControlEval, ControlRunnerConfig, ControlStatus, check_manifest_declares_feature,
    mutation::resolve_crate_and_feature, run_controls_for_gate,
};
use frob_conformance::relations::{self, GATE, TARGET};
use frob_conformance::tiers::Milestone;
use frob_core::testkit::registry::{ControlState, Controls, Relations};

pub fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}

pub fn registry() -> (Relations, Controls) {
    let (rows, have_rows) = Relations::load(root()).unwrap();
    let (controls, have_controls) = Controls::load(root()).unwrap();
    assert!(have_rows && have_controls);
    relations::validate(&rows, &controls).unwrap();
    (rows, controls)
}

/// Counts are cumulative site obligations at M1 through M4, not plant counts.
/// MR-01 and MR-08 each require two controls on each site.
pub fn check_sites(prefix: &str, numbers: RangeInclusive<u8>, counts: [usize; 4]) {
    let (rows, controls) = registry();
    let table = g3_table::table().unwrap();
    // None falls back to FROB_TEST_EVIDENCE_DIR. A preflight must never write
    // its deliberately missed controls into the caller's release evidence.
    let evidence = std::env::var_os("BIG_SCRATCH")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join(format!("frob-mr-preflight-{}", std::process::id()));
    let milestones = [Milestone::M1, Milestone::M2, Milestone::M3, Milestone::M4];
    for (milestone, due_count) in milestones.into_iter().zip(counts) {
        let mut config = ControlRunnerConfig::new(root().to_owned(), milestone);
        config.evidence_dir = Some(evidence.join(milestone.to_string()));
        config.tier_target = "g3_metamorphic".into();
        let verdict = run_controls_for_gate(GATE, true, &controls, &config, |_, _| {
            ControlEval::DidNotFail {
                detail: "preflight only".into(),
            }
        });
        // Compare the whole diagnostic. One group's missing sites cannot
        // hide an absent or premature binding in another group.
        let mut missing = BTreeSet::new();
        for row in rows.all() {
            if Milestone::parse(&row.due).unwrap() <= milestone {
                for site in &row.sites {
                    let key = format!("{}@{site}", row.entry);
                    if table.get(&key).is_none() {
                        assert!(missing.insert(key));
                    }
                }
            }
        }
        let check = relations::check_bindings(&rows, &table, milestone);
        if missing.is_empty() {
            check.unwrap();
        } else {
            let error = check.unwrap_err();
            let reported: Vec<_> = error
                .strip_prefix("reason=due-unbound ")
                .expect(&error)
                .split(", ")
                .map(str::to_owned)
                .collect();
            assert_eq!(reported.len(), missing.len(), "{error}");
            assert_eq!(reported.into_iter().collect::<BTreeSet<_>>(), missing);
        }
        let mut due = 0;
        for n in numbers.clone() {
            let row = rows.get(&format!("{prefix}{n:02}")).unwrap();
            let row_due = Milestone::parse(&row.due).unwrap() <= milestone;
            if row_due {
                due += row.sites.len();
            }
            for plant in &row.mutations {
                let c = controls.get(&plant.control).unwrap();
                let line = verdict.lines.iter().find(|l| l.id == c.id).unwrap();
                let (owner, feature) = resolve_crate_and_feature(c).unwrap();
                let declared = check_manifest_declares_feature(root(), &owner, &feature);
                let control_due = Milestone::parse(c.due.as_deref().unwrap()).unwrap() <= milestone;
                let expected = if !control_due {
                    ControlStatus::NotYetDue
                } else if c.state == ControlState::Obligation {
                    ControlStatus::Obligation
                } else if declared.is_err() {
                    ControlStatus::Stale
                } else {
                    ControlStatus::Missed
                };
                assert_eq!(line.status, expected, "{line:?}");
                for site in &row.sites {
                    let key = format!("{}@{site}", row.entry);
                    if let Some(bound) = table.get(&key) {
                        assert_eq!(bound.target_count, Some(TARGET));
                        assert!(bound.controls.contains(&c.id.as_str()));
                        if row_due {
                            assert!(declared.is_ok(), "{key}: {declared:?}");
                        }
                    }
                }
            }
        }
        assert_eq!(due, due_count, "{milestone}");
    }
}
