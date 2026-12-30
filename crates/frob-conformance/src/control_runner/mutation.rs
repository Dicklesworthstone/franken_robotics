#![deny(unsafe_code)]

//! Mutation-control routing, manifest feature verification, and `cargo test`
//! invocation (`N38b-04`).
//!
//! Enforces:
//! - A `mutation` control is built with **exactly** the feature its record names
//!   (`cx-262` for a seeded control, `nc-<nnnn>` for one registered directly),
//!   one control per build.
//! - A control whose target is a law suite (`crates/<crate>/tests/laws_c<nn>.rs`)
//!   is built in its owning crate via `cargo test -p <crate> --features <feature> --test laws_c<nn>`
//!   (the `frob-conformance` and `frob-cert` crates also require `gauntlet-mutations`).
//! - CX-106 selects exactly the unknown-kind regression in the certificate schema suite.
//! - A control whose target names an annex workspace is routed through `DRIVERS`
//!   (or reported `stale` if none is registered).
//! - Always invokes `cargo` through PATH (`rch` build offload), never by absolute path.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use frob_core::json::{self, Limits};
use frob_core::planted::{
    ENV_VAR as PLANTED_ENV_VAR, INVALID_EXIT_CODE as PLANTED_INVALID_EXIT,
    parse_selection as parse_planted_selection,
};
use frob_core::testkit::prop::MAX_SHRINK_STEPS;
use frob_core::testkit::registry::{Control, ControlKind, Controls, RelationRow, Relations};

use super::{ControlEval, ControlLine, ControlStatus, detect_annex_workspace, expect_matches};
use crate::relations;
use crate::tiers::{GauntletReceipt, Tier, read_and_verify_receipt};

/// Set only on the Cargo invocation that reruns a tier's entries under a mutant.
pub(crate) const MUTATION_CHILD: &str = "FROB_MUTATION_CHILD";

/// Resolved execution route for one `mutation` control.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MutationRoute {
    /// Build a tier target of `frob-conformance` with `--features gauntlet-mutations,<crate>/<feature>`.
    WorkspaceTier {
        crate_name: String,
        feature: String,
        tier_target: String,
        gate_filter: String,
    },
    /// Build a law suite `tests/laws_c<nn>.rs` in its owning crate without `gauntlet-mutations`
    /// (unless `crate_name == "frob-conformance"`).
    LawSuite {
        crate_name: String,
        feature: String,
        test_target: String,
        test_name: Option<String>,
    },
    /// Target belongs to an annex workspace dispatched through `control_runner::DRIVERS`.
    Annex { workspace: String, target: String },
    /// M0 host stand-in inside `frob-conformance` before the owning M1 crate exists.
    HostStandIn { crate_name: String, feature: String },
}

/// Parsed law-suite target descriptor (`crates/<crate>/tests/laws_c<nn>.rs[::test_fn]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LawSuiteSpec {
    pub crate_name: String,
    pub test_target: String,
    pub test_name: Option<String>,
}

/// Parse a law-suite target path or module reference into `(crate_name, test_target, test_name)`.
///
/// Accepts:
/// - `crates/<crate>/tests/laws_c<nn>.rs`
/// - `crates/<crate>/tests/laws_c<nn>.rs::<test_fn>`
/// - `<crate>::tests::laws_c<nn>` or `<crate>::tests::laws_c<nn>::<test_fn>`
#[must_use]
pub fn parse_law_suite_target(target: &str) -> Option<LawSuiteSpec> {
    let trimmed = target.trim();

    if let Some(rest) = trimmed.strip_prefix("crates/") {
        let (path_part, test_name) = match rest.split_once("::") {
            Some((p, t)) => (
                p.trim(),
                Some(t.trim().to_owned()).filter(|s| !s.is_empty()),
            ),
            None => (rest, None),
        };
        let (crate_dir, tail) = path_part.split_once("/tests/")?;
        let stem = tail.strip_suffix(".rs")?;
        if is_law_suite_stem(stem) && !crate_dir.is_empty() {
            return Some(LawSuiteSpec {
                crate_name: crate_dir.replace('_', "-"),
                test_target: stem.to_owned(),
                test_name,
            });
        }
        return None;
    }

    let segs: Vec<&str> = trimmed.split("::").collect();
    if segs.len() >= 3 && segs[1] == "tests" && is_law_suite_stem(segs[2]) {
        let test_name = if segs.len() >= 4 {
            Some(segs[3..].join("::"))
        } else {
            None
        };
        return Some(LawSuiteSpec {
            crate_name: segs[0].trim().replace('_', "-"),
            test_target: segs[2].to_owned(),
            test_name,
        });
    }

    None
}

fn is_law_suite_stem(stem: &str) -> bool {
    let Some(digits) = stem.strip_prefix("laws_c") else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// Resolve the exact `(crate_name, feature_name)` pair from a control's `target` and `feature`.
///
/// Preserves the exact feature spelling written in `control.feature` (e.g. `cx-262`
/// or `nc-0399`); never rewrites a plant feature name to `nc-<nnnn>`.
pub fn resolve_crate_and_feature(control: &Control) -> Result<(String, String), String> {
    let raw_feat = control
        .feature
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("mutation control `{}` lacks `feature` field", control.id))?;

    if let Some((c, f)) = raw_feat.split_once('/') {
        let cn = c.trim().replace('_', "-");
        let fnm = f.trim().to_owned();
        if cn.is_empty() || fnm.is_empty() {
            return Err(format!(
                "malformed crate/feature `{raw_feat}` on control `{}`",
                control.id
            ));
        }
        return Ok((cn, fnm));
    }

    // CX-037 retains the original port construction's unqualified plant.
    if control.target == "SPEC-C-12:cx-037" && raw_feat == "cx-037" {
        return Ok(("frob-design".to_owned(), raw_feat.to_owned()));
    }
    // These catalogue targets name mechanisms in prose. Route the exact
    // plant, including its original feature, without rewriting seeded rows.
    let owner = match (control.seed.as_str(), raw_feat, control.target.as_str()) {
        ("CX-200", "sched-every-13th", target)
            if target.starts_with("frob-sensorium clock contract (BD-078)") =>
        {
            Some("frob-sense")
        }
        ("CX-368", "normalizer-in-segment", "the observation normalizer")
        | ("CX-372", "chol-scale-by-ten", "the diagonal scaling K-scale") => {
            Some("frob-conformance")
        }
        ("CX-371", "sequential-stream", "the stream keying of frob-core") => Some("frob-core"),
        ("KA-613", "nc-0399", "N24b-01:eval-preanalyze-power") => Some("frob-conformance"),
        _ => None,
    };
    if let Some(owner) = owner {
        return Ok((owner.to_owned(), raw_feat.to_owned()));
    }
    if let Some(law) = parse_law_suite_target(&control.target) {
        return Ok((law.crate_name, raw_feat.to_owned()));
    }

    let target_crate = control
        .target
        .split("::")
        .next()
        .unwrap_or("")
        .trim()
        .replace('_', "-");
    if target_crate.is_empty() || target_crate.contains(':') {
        return Err(format!(
            "cannot infer owning crate from target `{}` on control `{}`",
            control.target, control.id
        ));
    }
    Ok((target_crate, raw_feat.to_owned()))
}

/// Resolve the execution route for a `mutation` control.
pub fn resolve_mutation_route(
    workspace_root: &Path,
    control: &Control,
    gate_id: &str,
    tier_target: &str,
    allow_m0_host_standin: bool,
) -> Result<MutationRoute, String> {
    if let Some(ws) = detect_annex_workspace(&control.target) {
        return Ok(MutationRoute::Annex {
            workspace: ws,
            target: control.target.clone(),
        });
    }

    let (crate_name, feature) = resolve_crate_and_feature(control)?;

    // These controls must execute real CPU scenes with a linked referee.
    let batch_law = match (control.id.as_str(), crate_name.as_str(), feature.as_str()) {
        ("NC-2872", "frob-verbs", "nc-2872") => Some(("cluster_sim", "batch_cpu_permutation")),
        ("NC-2873", "frob-verbs", "nc-2873") => {
            Some(("cluster_sim", "batch_cpu_quarantine_population"))
        }
        ("NC-2874", "frob-fsim", "nc-2874") => {
            Some(("batch_equals_solo", "missed_pair_is_the_same"))
        }
        ("NC-2903", "frob-verbs", "nc-2903") => {
            Some(("cluster_sim", "a_cell_that_runs_out_of_time_has_no_record"))
        }
        ("NC-2907", "frob-fsim", "nc-2907") => {
            Some(("scene_motors", "a_lift_accounts_for_all_it_takes"))
        }
        ("NC-2908", "frob-fsim", "nc-2908") => {
            Some(("scene_motors", "what_comes_down_gives_energy_back"))
        }
        ("NC-2909", "frob-fsim", "nc-2909") => {
            Some(("scene_motors", "a_lift_accounts_for_all_it_takes"))
        }
        ("NC-2910", "frob-fsim", "nc-2910") => {
            Some(("scene_motors", "the_digest_covers_windings_and_battery"))
        }
        _ => None,
    };
    if let Some((target, name)) = batch_law {
        return Ok(MutationRoute::LawSuite {
            crate_name,
            feature,
            test_target: target.to_owned(),
            test_name: Some(name.to_owned()),
        });
    }

    // The added-floor law needs both the verb and a linked referee. The generic
    // conformance tier links the registry alone and cannot exercise this mutation.
    if control.id == "NC-2692" && crate_name == "frob-verbs" && feature == "nc-2692" {
        return Ok(MutationRoute::LawSuite {
            crate_name,
            feature,
            test_target: "cluster_sim".to_owned(),
            test_name: Some("flat_floor_priority_at_point_".to_owned()),
        });
    }

    // The defects of the airlock's admission tests (BD-032) live in those tests. Each one is caught by
    // the hand case whose failure names its number.
    if crate_name == "frob-fsim" && control.target.starts_with("BD-032:") {
        let test = match feature.as_str() {
            "nc-2808" | "nc-2809" => "int_fsim_02::fsim02_hand_wrench_pushforward",
            "nc-2810" => "int_fsim_03::fsim03_two_rods_moved_by_their_rates",
            "nc-2811" => "int_fsim_03::fsim03_two_rods_from_horizontal",
            "nc-2812" => "int_fsim_03::fsim03_point_motion_hand_case",
            _ => return Err(format!("unknown admission defect {feature}")),
        };
        return Ok(MutationRoute::LawSuite {
            crate_name,
            feature,
            test_target: "admission".to_owned(),
            test_name: Some(test.to_owned()),
        });
    }

    if crate_name == "frob-fsim" && control.target.starts_with("N33b-10:") {
        let test = match (gate_id, feature.as_str()) {
            ("INT-FSIM-08", "nc-2820" | "nc-2821") => "int_fsim_08::fsim08_cube_gap_hand_cases",
            ("INT-FSIM-09", "nc-2822") => "int_fsim_09::fsim09_transformer_power_sum_zero",
            ("INT-FSIM-09", "nc-2823") => "int_fsim_09::fsim09_missing_pair_refused_typed",
            ("INT-FSIM-09", "nc-2824") => "int_fsim_09::fsim09_every_parameter_has_provenance",
            ("INT-FSIM-10", "nc-2825" | "nc-2826") => {
                "int_fsim_10::fsim10_linear_fixed_point_closed_form"
            }
            _ => return Err(format!("unregistered admission defect {gate_id}/{feature}")),
        };
        return Ok(MutationRoute::LawSuite {
            crate_name,
            feature,
            test_target: "admission".to_owned(),
            test_name: Some(test.to_owned()),
        });
    }

    if gate_id == relations::GATE {
        let (rows, _) = Relations::load(workspace_root).map_err(|e| e.to_string())?;
        let mut parents = rows.all().iter().filter(|r| {
            r.mutations
                .iter()
                .any(|m| m.control == control.id && m.feature == feature)
        });
        let row = parents
            .next()
            .ok_or_else(|| format!("reason=control-without-relation {}", control.id))?;
        if parents.next().is_some() {
            return Err(format!("ambiguous G3 plant {}", control.id));
        }
        return Ok(MutationRoute::WorkspaceTier {
            crate_name,
            feature,
            tier_target: "g3_metamorphic".to_owned(),
            gate_filter: format!("mutant:{}", row.id),
        });
    }

    // The same projector is covered from multiple tiers and gates.
    // Re-run the labelled G1 oracle even for a caller in G0 or G3.
    if crate_name == "frob-conformance"
        && matches!(
            (control.target.as_str(), feature.as_str()),
            ("SPEC-C-09:ka-067", "ka-067") | ("N13-14:cx-122", "cx-122") | ("N13-18:M8", "M8")
        )
    {
        return Ok(MutationRoute::WorkspaceTier {
            crate_name,
            feature,
            tier_target: "g1_known_answers".to_owned(),
            gate_filter: "GATE-MARROW-02".to_owned(),
        });
    }

    // The plants keep their catalogue identifiers. The law targets are
    // separate from the G0/G1/G3 known-answer carriers.
    if crate_name == "frob-algebra"
        && matches!(feature.as_str(), "ka-043" | "ka-044" | "ka-045" | "ka-046")
        && control.target == format!("SPEC-C-03:{feature}")
    {
        return Ok(MutationRoute::LawSuite {
            crate_name,
            feature,
            test_target: "laws_c03".to_owned(),
            test_name: None,
        });
    }
    if crate_name == "frob-algebra"
        && matches!(
            feature.as_str(),
            "ka-066" | "ka-068" | "ka-069" | "ka-070" | "ka-071" | "cx-032"
        )
        && control.target == format!("SPEC-C-09:{feature}")
    {
        return Ok(MutationRoute::LawSuite {
            crate_name,
            feature,
            test_target: "laws_c09".to_owned(),
            test_name: None,
        });
    }

    if crate_name == "frob-gait" && control.target == format!("SPEC-C-10:{feature}") {
        let test = match feature.as_str() {
            "ka-072" | "skip-normality" => "s1_enumeration_complete",
            "ka-073" => "s4_trot_eigen",
            "cx-034" => "s6_hidden_transverse_instability",
            "cx-035" => "s7_simultaneity_not_refused",
            _ => return Err(format!("unknown C-10 control {feature}")),
        };
        return Ok(MutationRoute::LawSuite {
            crate_name,
            feature,
            test_target: "laws_c10".to_owned(),
            test_name: Some(test.to_owned()),
        });
    }

    if crate_name == "frob-algebra" && control.target == format!("SPEC-C-06:{feature}") {
        let test = match feature.as_str() {
            "ka-055" | "cx-026" => "s7_pyramid_excess",
            "ka-056" => "s1_projection_three_cases_exact",
            "negative-curvature" => "s4_hessian_psd",
            "ka-057" => "s6_factor_reuse_bound",
            _ => return Err(format!("unknown C-06 control {feature}")),
        };
        return Ok(MutationRoute::LawSuite {
            crate_name,
            feature,
            test_target: "laws_c06".to_owned(),
            test_name: Some(test.to_owned()),
        });
    }

    if crate_name == "frob-control" {
        let drive = match (control.id.as_str(), feature.as_str()) {
            ("NC-2883", "nc-2883") | ("NC-2884", "nc-2884") => {
                Some("a_balancer_gets_up_and_goes_back_to_its_place")
            }
            ("NC-2885", "nc-2885") => Some("a_cart_beside_its_line_goes_back_to_it"),
            _ => None,
        };
        if let Some(name) = drive {
            return Ok(MutationRoute::LawSuite {
                crate_name,
                feature,
                test_target: "control_baseline".to_owned(),
                test_name: Some(name.to_owned()),
            });
        }
        let test = match feature.as_str() {
            "inekf-comparator-rank-linearization" => Some("unobservable_subspace_dim4"),
            "inekf-planted-accel-bias" => Some("planted_bias_sets_overconfident"),
            "inekf-trust-slipping-contact" | "inekf-drop-slipping-contact" => {
                Some("slipping_contact_downweighted_not_dropped")
            }
            "inekf-flip-gravity-skew" => Some("linearization_matches_finite_differences"),
            _ => None,
        };
        if let Some(name) = test {
            return Ok(MutationRoute::LawSuite {
                crate_name,
                feature,
                test_target: "inekf".to_owned(),
                test_name: Some(name.to_owned()),
            });
        }
    }

    if crate_name == "frob-arena" {
        let test = match (control.id.as_str(), feature.as_str()) {
            ("NC-0398", "nc-0398") => Some("a_tie_is_not_promised_to_64_pairs"),
            ("NC-2911", "nc-2911") => Some("every_endpoint_lies_outside_the_exact_interval"),
            ("NC-2912", "nc-2912") => Some("the_outcomes_of_64_pairs_are_the_known_ones"),
            ("NC-2913", "nc-2913") => Some("no_outcome_of_64_pairs_is_a_tie"),
            _ => None,
        };
        if let Some(test) = test {
            return Ok(MutationRoute::LawSuite {
                crate_name,
                feature,
                test_target: "preanalysis".to_owned(),
                test_name: Some(test.to_owned()),
            });
        }
    }

    if crate_name == "frob-analyze" {
        let test = match (control.id.as_str(), feature.as_str()) {
            ("NC-2894", "nc-2894") => Some("a_knee_uses_its_torque_over_its_stated_limit"),
            ("NC-2895", "nc-2895") => Some("the_weight_of_a_shank_relieves_its_knee"),
            _ => None,
        };
        if let Some(name) = test {
            return Ok(MutationRoute::LawSuite {
                crate_name,
                feature,
                test_target: "two_link_leg".to_owned(),
                test_name: Some(name.to_owned()),
            });
        }
    }

    if crate_name == "frob-arena" {
        let cells = match (control.id.as_str(), feature.as_str()) {
            ("NC-2898", "nc-2898") => Some("everything_that_changes_a_run_changes_the_id"),
            ("NC-2899", "nc-2899") => Some("every_draw_from_a_scene_is_a_cell"),
            ("NC-2900", "nc-2900") => Some("two_missions_make_two_cells_of_one_run"),
            ("NC-2901", "nc-2901") => Some("every_status_is_in_the_denominator"),
            ("NC-2902", "nc-2902") => Some("equal_designs_rarely_have_a_better_leader"),
            _ => None,
        };
        if let Some(name) = cells {
            return Ok(MutationRoute::LawSuite {
                crate_name,
                feature,
                test_target: "cells".to_owned(),
                test_name: Some(name.to_owned()),
            });
        }
    }

    if crate_name == "frob-spec" {
        let mission = match (control.id.as_str(), feature.as_str()) {
            ("NC-2904", "nc-2904") => Some("the_scale_picks_the_atom_that_decides"),
            ("NC-2905", "nc-2905") => Some("an_unknown_is_not_a_pass"),
            ("NC-2906", "nc-2906") => Some("a_requirement_means_what_its_operator_says"),
            _ => None,
        };
        if let Some(name) = mission {
            return Ok(MutationRoute::LawSuite {
                crate_name,
                feature,
                test_target: "mission".to_owned(),
                test_name: Some(name.to_owned()),
            });
        }
    }

    if crate_name == "frob-scene" {
        let world = match (control.id.as_str(), feature.as_str()) {
            ("NC-2896", "nc-2896") => Some("every_edge_is_rounded"),
            ("NC-2897", "nc-2897") => Some("rubble_never_touches_and_stands_where_it_stood"),
            _ => None,
        };
        if let Some(name) = world {
            return Ok(MutationRoute::LawSuite {
                crate_name,
                feature,
                test_target: "terrain".to_owned(),
                test_name: Some(name.to_owned()),
            });
        }
    }

    if crate_name == "frob-design" {
        let document_law = match (control.id.as_str(), feature.as_str()) {
            ("NC-2875", "nc-2875") => Some("radius_metres_cannot_be_millimetres"),
            ("NC-2876", "nc-2876") => Some("unloaded_cart_chassis_principal_moments"),
            ("NC-2877", "nc-2877") => Some("chassis_edge_survives_compilation"),
            _ => None,
        };
        if let Some(test) = document_law {
            return Ok(MutationRoute::LawSuite {
                crate_name,
                feature,
                test_target: "design_document".to_owned(),
                test_name: Some(test.to_owned()),
            });
        }
        let test = match (control.target.as_str(), feature.as_str()) {
            ("N10a-11:ka-077", "ka-077") => Some("b3_divergent_loop"),
            ("N10a-11:ka-079", "ka-079") => Some("b6_controls"),
            ("N10a-11:ka-080", "ka-080") => Some("b5_two_finger_bus"),
            ("SPEC-C-12:cx-037", "cx-037") => Some("b8_hash_only_reuse_refused"),
            _ => None,
        };
        if let Some(name) = test {
            return Ok(MutationRoute::LawSuite {
                crate_name,
                feature,
                test_target: "laws_c12_budget".to_owned(),
                test_name: Some(name.to_owned()),
            });
        }
    }

    // CX-106 lives in the schema integration suite, outside the G0 law suites.
    if control.target == "frob-cert::tests::schema::unknown_kind_consistent_hashes_rejects"
        && crate_name == "frob-cert"
        && feature == "shortcut-accept-on-hashes"
    {
        return Ok(MutationRoute::LawSuite {
            crate_name,
            feature,
            test_target: "schema".to_owned(),
            test_name: Some("unknown_kind_consistent_hashes_rejects".to_owned()),
        });
    }
    if let Some(law) = parse_law_suite_target(&control.target) {
        return Ok(MutationRoute::LawSuite {
            crate_name: law.crate_name,
            feature,
            test_target: law.test_target,
            test_name: law.test_name,
        });
    }

    // KA-776 has the half turn to itself, so its row alone answers for sinc.
    if crate_name == "frob-conformance"
        && feature == "nc-2871"
        && control
            .target
            .starts_with("frob-conformance::oracles::planar_chord::")
    {
        return Ok(MutationRoute::WorkspaceTier {
            crate_name,
            feature,
            tier_target: "g1_known_answers".to_owned(),
            gate_filter: control.seed.clone(),
        });
    }

    // Thesis known-answer mutations (`N00-33`, `KA-009`..`KA-016`): target the exact
    // row inside `g1_known_answers` with `-- <KA-nnn>`.
    if crate_name == "frob-conformance"
        && control
            .target
            .starts_with("frob-conformance::thesis::calc::")
        && control.seed.starts_with("KA-")
    {
        return Ok(MutationRoute::WorkspaceTier {
            crate_name,
            feature,
            tier_target: "g1_known_answers".to_owned(),
            gate_filter: control.seed.clone(),
        });
    }

    // N38b-30 Conventions, Lemma, Marrow, and Skeleton controls (NC-1871..NC-1908):
    // route `frob-cert` mutations to their exact auditor test suites, `frob-lie` mutations
    // (`cx-100`, `group-inverse`) to `g0_laws`, and `frob-conformance` mutations to their
    // row's exact tier (`g0_laws`, `g1_known_answers`, or `g3_metamorphic`).
    if crate_name == "frob-cert" {
        let cert_route = match (control.seed.as_str(), feature.as_str()) {
            ("KA-222", "nc-skip-key-order") => {
                Some(("json_and_rational", Some("json_canonical_roundtrip")))
            }
            ("KA-223", "nc-blake3-fixed-counter") => {
                Some(("blake3_vectors", Some("blake3_vectors")))
            }
            ("KA-225", "nc-interval-mul-nearest") => {
                Some(("arithmetic_and_intervals", Some("interval_encloses_exact")))
            }
            _ => None,
        };
        if let Some((test_target, test_name)) = cert_route {
            return Ok(MutationRoute::LawSuite {
                crate_name,
                feature,
                test_target: test_target.to_owned(),
                test_name: test_name.map(str::to_owned),
            });
        }
    }
    if crate_name == "frob-lie"
        && matches!(
            (control.seed.as_str(), feature.as_str()),
            ("KA-196", "cx-100") | ("KA-239", "group-inverse")
        )
    {
        return Ok(MutationRoute::WorkspaceTier {
            crate_name,
            feature,
            tier_target: "g0_laws".to_owned(),
            gate_filter: control.seed.clone(),
        });
    }
    if crate_name == "frob-conformance"
        && (control
            .target
            .starts_with("frob-conformance::known_answers::conventions_to_skeleton_controls::")
            || control.target == "frob-conformance::tiers::builtins::check_level_series_exact"
            || (control.seed == "KA-204" && control.target == "N13-06:closed-closed"))
        && control.seed.starts_with("KA-")
    {
        let resolved_tier = match control.seed.as_str() {
            "KA-198" | "KA-226" | "KA-240" | "KA-241" | "KA-246" | "KA-250" | "KA-255"
            | "KA-257" => "g0_laws",
            "KA-290" => "g2_parity",
            "KA-287" | "KA-288" => "g3_metamorphic",
            "KA-292" => "g4_chaos",
            "KA-203" => "g5_determinism",
            _ => "g1_known_answers",
        };
        return Ok(MutationRoute::WorkspaceTier {
            crate_name,
            feature,
            tier_target: resolved_tier.to_owned(),
            gate_filter: control.seed.clone(),
        });
    }

    // N38b-33 Reflex, Cortex, Arena, Augur, Autopsy, and Atelier controls (`NC-0399`,
    // `NC-2657..=NC-2691`): route each control to its row's exact tier (`g0_laws`,
    // `g1_known_answers`, `g2_parity`, or `g3_metamorphic`).
    if crate_name == "frob-conformance"
        && (control
            .target
            .starts_with("frob-conformance::known_answers::decide_controls::")
            || (control.seed == "KA-613" && control.target == "N24b-01:eval-preanalyze-power"))
        && control.seed.starts_with("KA-")
    {
        let resolved_tier = match control.seed.as_str() {
            "KA-694" | "KA-706" => "g0_laws",
            "KA-561" | "KA-655" | "KA-657" | "KA-658" => "g2_parity",
            "KA-617" => "g3_metamorphic",
            _ => "g1_known_answers",
        };
        return Ok(MutationRoute::WorkspaceTier {
            crate_name,
            feature,
            tier_target: resolved_tier.to_owned(),
            gate_filter: control.seed.clone(),
        });
    }

    // M0 host stand-in for NC-0412 (`cx-262`) before `crates/frob-actuate` exists.
    if allow_m0_host_standin
        && control.id == "NC-0412"
        && crate_name == "frob-actuate"
        && feature == "cx-262"
        && find_crate_manifest(workspace_root, "frob-actuate").is_none()
        && find_crate_manifest(workspace_root, "frob-conformance").is_some()
    {
        return Ok(MutationRoute::HostStandIn {
            crate_name: "frob-conformance".to_owned(),
            feature,
        });
    }

    Ok(MutationRoute::WorkspaceTier {
        crate_name,
        feature,
        tier_target: tier_target.to_owned(),
        gate_filter: gate_id.to_owned(),
    })
}

/// Parsed per-crate runtime-selected defect catalog from `crates/<crate>/src/planted.rs` (`RC2-43`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlantedCrateCatalog {
    pub crate_name: String,
    pub ids: BTreeSet<String>,
    pub aliases: BTreeMap<String, String>,
}

impl PlantedCrateCatalog {
    /// Resolve a canonical defect id or alias to its canonical id.
    #[must_use]
    pub fn resolve(&self, id: &str) -> Option<&str> {
        if let Some(canon) = self.ids.get(id) {
            return Some(canon.as_str());
        }
        if let Some(target) = self.aliases.get(id)
            && let Some(canon) = self.ids.get(target)
        {
            return Some(canon.as_str());
        }
        None
    }

    /// True if `id` is a canonical defect id or alias declared by this crate.
    #[must_use]
    pub fn contains(&self, id: &str) -> bool {
        self.resolve(id).is_some()
    }
}

/// True when `crates/<crate_name>/Cargo.toml` declares the single `planted` feature (`RC2-43`).
#[must_use]
pub fn crate_uses_planted(workspace_root: &Path, crate_name: &str) -> bool {
    let Some(manifest_path) = find_crate_manifest(workspace_root, crate_name) else {
        return false;
    };
    let Ok(content) = fs::read_to_string(&manifest_path) else {
        return false;
    };
    parse_manifest_feature_names(&content).contains("planted")
}

/// True when `defect_id` is explicitly declared as its own Cargo feature in
/// `crates/<crate_name>/Cargo.toml` (e.g. type-changing `nc-torque-alias-first-moment`
/// or an unconverted crate during incremental migration).
#[must_use]
pub fn is_compile_time_feature_defect(
    workspace_root: &Path,
    crate_name: &str,
    defect_id: &str,
) -> bool {
    if defect_id == "planted" || defect_id == "conformance" || defect_id == "gauntlet-mutations" {
        return false;
    }
    let Some(manifest_path) = find_crate_manifest(workspace_root, crate_name) else {
        return false;
    };
    let Ok(content) = fs::read_to_string(&manifest_path) else {
        return false;
    };
    parse_manifest_feature_names(&content).contains(defect_id)
}

/// Load and parse `crates/<crate_name>/src/planted.rs` into a [`PlantedCrateCatalog`].
pub fn load_crate_planted_catalog(
    workspace_root: &Path,
    crate_name: &str,
) -> Result<PlantedCrateCatalog, String> {
    let manifest_path = find_crate_manifest(workspace_root, crate_name).ok_or_else(|| {
        format!(
            "crate `{crate_name}` manifest not found under `{}`",
            workspace_root.display()
        )
    })?;
    let crate_dir = manifest_path
        .parent()
        .ok_or_else(|| format!("manifest `{}` has no parent dir", manifest_path.display()))?;
    let planted_rs = crate_dir.join("src/planted.rs");
    let raw = fs::read_to_string(&planted_rs)
        .map_err(|e| format!("failed to read `{}`: {e}", planted_rs.display()))?;
    parse_planted_catalog_rs(&raw, crate_name).map_err(|e| format!("{}: {e}", planted_rs.display()))
}

fn parse_planted_catalog_rs(
    raw: &str,
    expected_crate: &str,
) -> Result<PlantedCrateCatalog, String> {
    // Strip `//` line comments while preserving string literals.
    let mut cleaned = String::with_capacity(raw.len());
    for line in raw.lines() {
        let bytes = line.as_bytes();
        let (mut in_str, mut esc) = (false, false);
        let mut end = bytes.len();
        let mut i = 0;
        while i < bytes.len() {
            if esc {
                esc = false;
                i += 1;
                continue;
            }
            if in_str {
                if bytes[i] == b'\\' {
                    esc = true;
                } else if bytes[i] == b'"' {
                    in_str = false;
                }
            } else if bytes[i] == b'"' {
                in_str = true;
            } else if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                end = i;
                break;
            }
            i += 1;
        }
        cleaned.push_str(&line[..end]);
        cleaned.push('\n');
    }

    let Some(cat_pos) = cleaned.find("pub const CATALOG") else {
        return Err("missing `pub const CATALOG` declaration".to_owned());
    };
    let tail = &cleaned[cat_pos..];
    let arrays = extract_bracket_slices(tail);
    if arrays.len() < 2 {
        return Err("expected `ids: &[...]` and `aliases: &[...]` slices in CATALOG".to_owned());
    }
    let ids: BTreeSet<String> = extract_quoted_strings(arrays[0]).into_iter().collect();
    let alias_strings = extract_quoted_strings(arrays[1]);
    if !alias_strings.len().is_multiple_of(2) {
        return Err("odd number of strings in CATALOG aliases slice".to_owned());
    }
    let mut aliases = BTreeMap::new();
    for pair in alias_strings.as_chunks::<2>().0 {
        if !ids.contains(&pair[1]) {
            return Err(format!(
                "alias `{}` targets unknown defect `{}`",
                pair[0], pair[1]
            ));
        }
        aliases.insert(pair[0].clone(), pair[1].clone());
    }
    Ok(PlantedCrateCatalog {
        crate_name: expected_crate.to_owned(),
        ids,
        aliases,
    })
}

fn extract_bracket_slices(src: &str) -> Vec<&str> {
    let bytes = src.as_bytes();
    let mut out = Vec::new();
    let (mut in_str, mut esc) = (false, false);
    let mut depth = 0usize;
    let mut start = None;
    let mut i = 0;
    while i < bytes.len() {
        if esc {
            esc = false;
            i += 1;
            continue;
        }
        if in_str {
            if bytes[i] == b'\\' {
                esc = true;
            } else if bytes[i] == b'"' {
                in_str = false;
            }
        } else {
            match bytes[i] {
                b'"' => in_str = true,
                b'[' => {
                    if depth == 0 && i > 0 && bytes[i - 1] == b'&' {
                        start = Some(i + 1);
                    }
                    depth += 1;
                }
                b']' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0
                        && let Some(s) = start.take()
                    {
                        out.push(&src[s..i]);
                    }
                }
                b';' if depth == 0 && !out.is_empty() => break,
                _ => {}
            }
        }
        i += 1;
    }
    out
}

fn extract_quoted_strings(slice: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = slice.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            let mut s = String::new();
            while let Some(ch) = chars.next() {
                if ch == '\\' {
                    if let Some(next) = chars.next() {
                        s.push(next);
                    }
                } else if ch == '"' {
                    break;
                } else {
                    s.push(ch);
                }
            }
            out.push(s);
        }
    }
    out
}

/// Validate `FROB_PLANTED=<crate>/<id>` against BOTH `controls.toml` and `crates/<crate>/src/planted.rs`
/// before launching any test binary (`RC2-43`). A misspelled id returns `Err`, never a control outcome.
pub fn validate_planted_selection(
    workspace_root: &Path,
    controls: &Controls,
    spec: &str,
) -> Result<(String, String), String> {
    let (crate_name, defect_id) = parse_planted_selection(spec).ok_or_else(|| {
        format!("malformed {PLANTED_ENV_VAR} selection `{spec}` (expected `<crate>/<id>`)")
    })?;
    let catalog = load_crate_planted_catalog(workspace_root, crate_name)?;
    let Some(canonical) = catalog.resolve(defect_id) else {
        return Err(format!(
            "unknown planted defect `{defect_id}` for crate `{crate_name}` (not listed in crates/{crate_name}/src/planted.rs)"
        ));
    };
    let in_controls = controls.all().iter().any(|ctrl| {
        ctrl.kind == ControlKind::Mutation
            && resolve_crate_and_feature(ctrl).is_ok_and(|(c, f)| {
                c == crate_name && (f == defect_id || catalog.resolve(&f) == Some(canonical))
            })
    });
    if !in_controls {
        return Err(format!(
            "planted defect `{crate_name}/{defect_id}` is not registered in controls.toml"
        ));
    }
    Ok((crate_name.to_owned(), defect_id.to_owned()))
}

/// Check that `crates/<crate_name>` declares `exact_feature` either directly in
/// `Cargo.toml` (compile-time exception or unconverted crate) or in `src/planted.rs`
/// when `Cargo.toml` declares `planted` (`RC2-43`).
pub fn check_manifest_declares_feature(
    workspace_root: &Path,
    crate_name: &str,
    exact_feature: &str,
) -> Result<(), String> {
    let manifest_path = find_crate_manifest(workspace_root, crate_name).ok_or_else(|| {
        format!(
            "crate `{crate_name}` manifest not found under `{}` for mutation feature `{exact_feature}`",
            workspace_root.display()
        )
    })?;
    let content = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("failed to read `{}`: {e}", manifest_path.display()))?;
    let declared = parse_manifest_feature_names(&content);
    if declared.contains(exact_feature) {
        return Ok(());
    }
    if declared.contains("planted") {
        let catalog = load_crate_planted_catalog(workspace_root, crate_name)?;
        if catalog.contains(exact_feature) {
            return Ok(());
        }
        return Err(format!(
            "planted defect `{exact_feature}` is not declared in `crates/{crate_name}/src/planted.rs` (ids: {:?})",
            catalog.ids
        ));
    }
    Err(format!(
        "mutation feature `{exact_feature}` is not declared in `{}` (declared: {:?})",
        manifest_path.display(),
        declared
    ))
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct BuildKey {
    workspace_root: PathBuf,
    target_dir: PathBuf,
    package: String,
    test_target: String,
    features: String,
}

static BUILD_CACHE: OnceLock<Mutex<BTreeMap<BuildKey, PathBuf>>> = OnceLock::new();

fn build_cache() -> &'static Mutex<BTreeMap<BuildKey, PathBuf>> {
    BUILD_CACHE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// Clear the in-process cache of compiled `--features planted` test executables.
pub fn clear_build_cache() {
    let mut guard = build_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.clear();
}

/// Build one test executable at most once per `(workspace, target_dir, package, target, features)`
/// using PATH `cargo test --no-run --message-format=json` (`rch`), returning `(exe_path, built_now)`.
pub fn build_test_executable_once(
    workspace_root: &Path,
    package: &str,
    test_target: &str,
    features: &str,
    target_dir: &Path,
    offline: bool,
) -> Result<(PathBuf, bool), String> {
    let key = BuildKey {
        workspace_root: workspace_root.to_path_buf(),
        target_dir: target_dir.to_path_buf(),
        package: package.to_owned(),
        test_target: test_target.to_owned(),
        features: features.to_owned(),
    };
    {
        let guard = build_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(exe) = guard.get(&key)
            && exe.is_file()
        {
            return Ok((exe.clone(), false));
        }
    }

    let manifest = workspace_root.join("Cargo.toml");
    let mut cmd = Command::new("cargo");
    cmd.arg("test")
        .arg("--no-run")
        .arg("--message-format=json")
        .arg("--manifest-path")
        .arg(&manifest)
        .current_dir(workspace_root);
    if offline {
        cmd.arg("--offline");
    }
    cmd.args(["-p", package, "--features", features, "--test", test_target])
        .env("CARGO_TARGET_DIR", target_dir)
        .env("CARGO_BUILD_BUILD_DIR", target_dir)
        .env("CARGO_TERM_COLOR", "never")
        .env_remove(PLANTED_ENV_VAR);

    let output = cmd.output().map_err(|e| {
        format!("failed to spawn cargo --no-run for `{package}/{test_target}`: {e}")
    })?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(format!(
            "cargo test --no-run failed for `{package}/{test_target}` (--features {features}): {stderr}"
        ));
    }

    let mut found: Option<PathBuf> = None;
    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        let Ok(admitted) = json::admit(trimmed.as_bytes(), &Limits::default()) else {
            continue;
        };
        let val = admitted.value();
        if val.get("reason").and_then(|v| v.as_str()) != Some("compiler-artifact") {
            continue;
        }
        if val
            .get("profile")
            .and_then(|p| p.get("test"))
            .and_then(|t| t.as_bool())
            != Some(true)
        {
            continue;
        }
        if val
            .get("target")
            .and_then(|t| t.get("name"))
            .and_then(|n| n.as_str())
            != Some(test_target)
        {
            continue;
        }
        if let Some(exe) = val
            .get("executable")
            .and_then(|e| e.as_str())
            .filter(|s| !s.is_empty())
        {
            found = Some(PathBuf::from(exe));
        }
    }

    let exe = found.ok_or_else(|| {
        format!("cargo test --no-run produced no executable artifact for `{package}/{test_target}`")
    })?;
    let exe = if exe.is_file() {
        exe
    } else if let Some(name) = exe.file_name() {
        let local_deps = target_dir.join("debug/deps").join(name);
        if local_deps.is_file() {
            local_deps
        } else {
            exe
        }
    } else {
        exe
    };

    let mut guard = build_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.insert(key, exe.clone());
    Ok((exe, true))
}

/// Summary report from running a batch of runtime-selected planted controls (`RC2-43`).
#[derive(Debug, Clone)]
pub struct BatchRunReport {
    pub builds_executed: usize,
    pub processes_executed: usize,
    pub wall_ms: u64,
    pub lines: Vec<ControlLine>,
}

fn route_uses_runtime_planted(workspace_root: &Path, route: &MutationRoute) -> bool {
    match route {
        MutationRoute::WorkspaceTier {
            crate_name,
            feature,
            ..
        }
        | MutationRoute::LawSuite {
            crate_name,
            feature,
            ..
        }
        | MutationRoute::HostStandIn {
            crate_name,
            feature,
        } => {
            crate_uses_planted(workspace_root, crate_name)
                && !is_compile_time_feature_defect(workspace_root, crate_name, feature)
        }
        MutationRoute::Annex { .. } => false,
    }
}

fn route_build_spec(
    route: &MutationRoute,
    runtime_planted: bool,
) -> Option<(&str, &str, String, Vec<String>, bool)> {
    match route {
        MutationRoute::WorkspaceTier {
            crate_name,
            feature,
            tier_target,
            gate_filter,
        } => {
            let feats = if runtime_planted {
                "planted".to_owned()
            } else if crate_name == "frob-conformance" {
                format!("gauntlet-mutations,{feature}")
            } else {
                format!("gauntlet-mutations,{crate_name}/{feature}")
            };
            let args = if gate_filter.is_empty() {
                Vec::new()
            } else {
                vec![gate_filter.clone()]
            };
            Some(("frob-conformance", tier_target.as_str(), feats, args, true))
        }
        MutationRoute::LawSuite {
            crate_name,
            feature,
            test_target,
            test_name,
        } => {
            // The controllers are driven in the referee, which `frob-control` may not use.
            let drive = crate_name == "frob-control" && test_target == "control_baseline";
            let scene_law = drive
                || (crate_name == "frob-verbs" && test_target == "cluster_sim")
                || (crate_name == "frob-fsim"
                    && ["batch_equals_solo", "scene_motors"].contains(&test_target.as_str()));
            let file_probe = crate_name == "frob-fsim"
                && test_target == "admission"
                && matches!(
                    feature.as_str(),
                    "nc-2820"
                        | "nc-2821"
                        | "nc-2822"
                        | "nc-2823"
                        | "nc-2824"
                        | "nc-2825"
                        | "nc-2826"
                );
            let feats = if runtime_planted && file_probe {
                "planted,actuation,optimize".to_owned()
            } else if runtime_planted && scene_law {
                "planted,referee".to_owned()
            } else if runtime_planted {
                "planted".to_owned()
            } else if crate_name == "frob-conformance" || crate_name == "frob-cert" {
                format!("gauntlet-mutations,{feature}")
            } else {
                feature.clone()
            };
            let mut args = Vec::new();
            if let Some(tn) = test_name {
                if crate_name == "frob-cert" || file_probe {
                    args.push("--exact".to_owned());
                }
                args.push(tn.clone());
            }
            let package = if drive {
                "frob-verbs"
            } else {
                crate_name.as_str()
            };
            Some((package, test_target.as_str(), feats, args, false))
        }
        MutationRoute::HostStandIn {
            crate_name,
            feature,
        } => {
            let feats = if runtime_planted {
                "planted".to_owned()
            } else {
                format!("gauntlet-mutations,{feature}")
            };
            Some((
                crate_name.as_str(),
                "control_runner",
                feats,
                vec!["wheel_loop_host_standin_row".to_owned()],
                false,
            ))
        }
        MutationRoute::Annex { .. } => None,
    }
}

/// Inspect the exact `cargo` argument vector for `route`.
///
/// Converted crates (`Cargo.toml` declares `planted`) pass `--features planted` (with the
/// defect selected via `FROB_PLANTED=<crate>/<id>`). Unconverted crates and compile-time
/// type exceptions retain `--features <feature>`.
#[must_use]
pub fn inspect_cargo_args(
    workspace_root: &Path,
    route: &MutationRoute,
    offline: bool,
) -> Vec<String> {
    let manifest = workspace_root.join("Cargo.toml");
    let mut args = vec![
        "test".to_owned(),
        "--manifest-path".to_owned(),
        manifest.to_string_lossy().into_owned(),
    ];
    if offline {
        args.push("--offline".to_owned());
    }
    let runtime_planted = route_uses_runtime_planted(workspace_root, route);
    if let Some((pkg, target, feats, bin_args, _)) = route_build_spec(route, runtime_planted) {
        args.push("-p".to_owned());
        args.push(pkg.to_owned());
        args.push("--features".to_owned());
        args.push(feats);
        args.push("--test".to_owned());
        args.push(target.to_owned());
        if !bin_args.is_empty() {
            args.push("--".to_owned());
            args.extend(bin_args);
        }
    }
    args
}

fn same_target_dir(a: &Path, b: &Path) -> bool {
    let norm =
        |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.components().collect::<PathBuf>());
    norm(a) == norm(b)
}

// A tier process lasts one selector. For an isolated E2E run, keep the
// compiled dependencies across selectors, never the result of a test.
// Require the run's own target, not a user's global Cargo directory.
fn mutation_target() -> PathBuf {
    if let Ok(run) = env::var("E2E_RUN_ID")
        && !run.is_empty()
        && let Some(parent) = env::var_os("CARGO_TARGET_DIR").map(PathBuf::from)
        && parent.is_absolute()
        && parent
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(&format!("-{run}")))
        && env::var_os("CARGO_BUILD_BUILD_DIR").is_none_or(|dir| Path::new(&dir) == parent)
    {
        return parent.join("control-runner");
    }
    if let Some(shared) = env::var_os("FROB_PLANTED_TARGET_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        for key in ["CARGO_TARGET_DIR", "CARGO_BUILD_BUILD_DIR"] {
            if let Some(prod) = env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
            {
                assert!(
                    !same_target_dir(&shared, &prod),
                    "FROB_PLANTED_TARGET_DIR ({}) must not share the product run's {key} ({})",
                    shared.display(),
                    prod.display()
                );
            }
        }
        return shared;
    }
    let base = env::var_os("RCH_TARGET_BASE")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    base.join(format!("frob-control-runner-{}", std::process::id()))
}

/// Construct a `std::process::Command` invoking PATH `cargo` (never an absolute path)
/// with an isolated `CARGO_TARGET_DIR`.
#[must_use]
pub fn build_cargo_command(
    workspace_root: &Path,
    route: &MutationRoute,
    target_dir: Option<&Path>,
    offline: bool,
) -> Command {
    let args = inspect_cargo_args(workspace_root, route, offline);
    let mut cmd = Command::new("cargo");
    cmd.args(&args).current_dir(workspace_root);
    let isolated_target = target_dir
        .map(PathBuf::from)
        .unwrap_or_else(mutation_target);
    // E2E lanes set both directories. Inheriting the parent's build directory
    // can block the child on a lock held by the Cargo process waiting for it.
    cmd.env("CARGO_TARGET_DIR", &isolated_target)
        .env("CARGO_BUILD_BUILD_DIR", &isolated_target)
        .env("CARGO_TERM_COLOR", "never");
    if matches!(route, MutationRoute::WorkspaceTier { .. }) {
        cmd.env(MUTATION_CHILD, "1");
    }
    if route_uses_runtime_planted(workspace_root, route) {
        match route {
            MutationRoute::WorkspaceTier {
                crate_name,
                feature,
                ..
            }
            | MutationRoute::LawSuite {
                crate_name,
                feature,
                ..
            }
            | MutationRoute::HostStandIn {
                crate_name,
                feature,
            } => {
                cmd.env(PLANTED_ENV_VAR, format!("{crate_name}/{feature}"));
            }
            MutationRoute::Annex { .. } => {}
        }
    }
    cmd
}

fn spawn_test_binary(
    workspace_root: &Path,
    package: &str,
    exe: &Path,
    bin_args: &[String],
    is_workspace_tier: bool,
    planted_spec: Option<&str>,
) -> Result<(std::process::Output, Option<PathBuf>), String> {
    if !exe.is_absolute() || !exe.is_file() {
        return Err(format!(
            "refusing non-absolute or missing test binary `{}`",
            exe.display()
        ));
    }
    let manifest_dir = find_crate_manifest(workspace_root, package)
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| workspace_root.to_path_buf());
    let mut cmd = Command::new(exe); // ubs:ignore - Cargo compiler-artifact test executable validated above
    cmd.args(bin_args)
        .current_dir(&manifest_dir)
        .env("CARGO_MANIFEST_DIR", &manifest_dir)
        .env("CARGO_PKG_NAME", package)
        .env("RUST_TEST_THREADS", "1");
    let child_receipts_dir = if is_workspace_tier {
        static RECEIPT_SEQ: AtomicUsize = AtomicUsize::new(0);
        let seq = RECEIPT_SEQ.fetch_add(1, Ordering::Relaxed);
        let receipts_dir = env::temp_dir().join(format!(
            "frob-planted-receipts-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::create_dir_all(&receipts_dir);
        cmd.env(MUTATION_CHILD, "1")
            .env("FROB_GAUNTLET_RECEIPTS_DIR", &receipts_dir);
        Some(receipts_dir)
    } else {
        None
    };
    match planted_spec {
        Some(spec) => {
            cmd.env(PLANTED_ENV_VAR, spec);
        }
        None => {
            cmd.env_remove(PLANTED_ENV_VAR);
        }
    }
    let output = cmd
        .output()
        .map_err(|e| format!("failed to execute test binary `{}`: {e}", exe.display()))?;
    Ok((output, child_receipts_dir))
}

#[allow(clippy::too_many_arguments)]
fn eval_planted_against_binary(
    workspace_root: &Path,
    control: &Control,
    route: &MutationRoute,
    package: &str,
    exe: &Path,
    bin_args: &[String],
    is_workspace_tier: bool,
    planted_spec: &str,
) -> Result<ControlEval, String> {
    // 1. Baseline run (no planted defect). If the test already fails without a defect,
    // classify `baseline-failed` (counts like `missed` for the gate).
    // For G3 metamorphic relations (`mutant:<id>`), the baseline checks the clean relation `<id>`.
    let baseline_args: Vec<String> = if let MutationRoute::WorkspaceTier { gate_filter, .. } = route
        && let Some(id) = gate_filter.strip_prefix("mutant:")
    {
        vec![id.to_owned()]
    } else {
        bin_args.to_vec()
    };
    let (base, _) = spawn_test_binary(
        workspace_root,
        package,
        exe,
        &baseline_args,
        is_workspace_tier,
        None,
    )?;
    if base.status.code() == Some(PLANTED_INVALID_EXIT) {
        return Err(format!(
            "baseline process for `{}` unexpectedly exited with invalid-plant code {PLANTED_INVALID_EXIT}",
            control.id
        ));
    }
    let base_stdout = String::from_utf8_lossy(&base.stdout);
    let base_stderr = String::from_utf8_lossy(&base.stderr);
    if !base.status.success() {
        return Ok(ControlEval::BaselineFailed {
            detail: format!(
                "baseline without defect already failed for `{}` (exit {:?}): {}\n{}",
                control.id,
                base.status.code(),
                base_stdout.trim(),
                base_stderr.trim()
            ),
        });
    }
    if base_stdout
        .lines()
        .any(|line| line.trim() == "running 0 tests")
    {
        return Ok(ControlEval::Stale {
            detail: format!(
                "baseline for `{}` matched 0 tests under route {route:?} (empty test filter match)",
                control.id
            ),
        });
    }

    // 2. Planted-defect run (`FROB_PLANTED=<crate>/<id>`).
    let (out, child_receipts_dir) = spawn_test_binary(
        workspace_root,
        package,
        exe,
        bin_args,
        is_workspace_tier,
        Some(planted_spec),
    )?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    if out.status.code() == Some(PLANTED_INVALID_EXIT) {
        return Err(format!(
            "planted selection `{planted_spec}` for `{}` aborted child with exit {PLANTED_INVALID_EXIT}: {}",
            control.id,
            stderr.trim()
        ));
    }
    if out.status.success() {
        if stdout.lines().any(|line| line.trim() == "running 0 tests") {
            return Ok(ControlEval::Stale {
                detail: format!(
                    "mutant `{}` matched 0 tests under route {route:?} (empty test filter match)",
                    control.id
                ),
            });
        }
        return Ok(ControlEval::DidNotFail {
            detail: format!(
                "planted defect `{planted_spec}` (`{}`) passed all entries under route {route:?}",
                control.id
            ),
        });
    }

    if let MutationRoute::WorkspaceTier { gate_filter, .. } = route
        && let Some(id) = gate_filter.strip_prefix("mutant:")
    {
        return Ok(verify_g3_child_receipt(
            workspace_root,
            control,
            id,
            &stdout,
            child_receipts_dir.as_deref(),
        ));
    }

    Ok(ControlEval::Failed {
        observed: format!("{stdout}\n{stderr}").trim().to_owned(),
    })
}

/// Execute one `mutation` control, surfacing unknown/misspelled planted ids as `Err`
/// (never as a control outcome) and using a single cached `--features planted` test build
/// for every converted crate (`RC2-43`).
pub fn run_mutation_control_checked(
    workspace_root: &Path,
    control: &Control,
    gate_id: &str,
    tier_target: &str,
    target_dir: Option<&Path>,
    offline: bool,
    allow_m0_host_standin: bool,
) -> Result<ControlEval, String> {
    let route = resolve_mutation_route(
        workspace_root,
        control,
        gate_id,
        tier_target,
        allow_m0_host_standin,
    )?;

    let (crate_name, feature) = match &route {
        MutationRoute::Annex { workspace, .. } => {
            return Ok(ControlEval::Stale {
                detail: format!("annex workspace `{workspace}` must run via DRIVERS"),
            });
        }
        MutationRoute::WorkspaceTier {
            crate_name,
            feature,
            ..
        }
        | MutationRoute::LawSuite {
            crate_name,
            feature,
            ..
        }
        | MutationRoute::HostStandIn {
            crate_name,
            feature,
        } => (crate_name.as_str(), feature.as_str()),
    };

    if route_uses_runtime_planted(workspace_root, &route) {
        let catalog = load_crate_planted_catalog(workspace_root, crate_name)?;
        if !catalog.contains(feature) {
            return Err(format!(
                "unknown planted defect `{crate_name}/{feature}` on control `{}`",
                control.id
            ));
        }
        let (pkg, test_target, feats, bin_args, is_ws_tier) =
            route_build_spec(&route, true).ok_or_else(|| "unsupported route".to_owned())?;
        let isolated = target_dir
            .map(PathBuf::from)
            .unwrap_or_else(mutation_target);
        let (exe, _) = build_test_executable_once(
            workspace_root,
            pkg,
            test_target,
            &feats,
            &isolated,
            offline,
        )?;
        let spec = format!("{crate_name}/{feature}");
        return eval_planted_against_binary(
            workspace_root,
            control,
            &route,
            pkg,
            &exe,
            &bin_args,
            is_ws_tier,
            &spec,
        );
    }

    Ok(run_legacy_cargo_mutation(
        workspace_root,
        control,
        &route,
        crate_name,
        feature,
        target_dir,
        offline,
    ))
}

pub(crate) fn is_runtime_planted_route(workspace_root: &Path, route: &MutationRoute) -> bool {
    route_uses_runtime_planted(workspace_root, route)
}

/// Evaluate a slice of runtime-planted mutation controls with one build per unique test binary
/// and up to `max_jobs` (clamped `1..=8`) concurrent baseline+mutant processes (`RC2-43`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_planted_controls_concurrent(
    workspace_root: &Path,
    controls: &[&Control],
    gate_id: &str,
    tier_target: &str,
    target_dir: Option<&Path>,
    offline: bool,
    allow_m0_host_standin: bool,
    max_jobs: usize,
) -> Vec<ControlEval> {
    if controls.is_empty() {
        return Vec::new();
    }
    let isolated = target_dir
        .map(PathBuf::from)
        .unwrap_or_else(mutation_target);
    let jobs = max_jobs.clamp(1, 8);

    enum Item<'a> {
        Ready {
            ctrl: &'a Control,
            route: MutationRoute,
            pkg: String,
            exe: PathBuf,
            bin_args: Vec<String>,
            is_ws_tier: bool,
            spec: String,
        },
        Immediate(ControlEval),
    }

    let mut items: Vec<Item<'_>> = Vec::with_capacity(controls.len());
    for &ctrl in controls {
        let route = match resolve_mutation_route(
            workspace_root,
            ctrl,
            gate_id,
            tier_target,
            allow_m0_host_standin,
        ) {
            Ok(r) => r,
            Err(why) => {
                items.push(Item::Immediate(ControlEval::Stale { detail: why }));
                continue;
            }
        };
        let (crate_name, feature) = match &route {
            MutationRoute::WorkspaceTier {
                crate_name,
                feature,
                ..
            }
            | MutationRoute::LawSuite {
                crate_name,
                feature,
                ..
            }
            | MutationRoute::HostStandIn {
                crate_name,
                feature,
            } => (crate_name.clone(), feature.clone()),
            MutationRoute::Annex { workspace, .. } => {
                items.push(Item::Immediate(ControlEval::Stale {
                    detail: format!("annex workspace `{workspace}` must run via DRIVERS"),
                }));
                continue;
            }
        };
        let catalog = match load_crate_planted_catalog(workspace_root, &crate_name) {
            Ok(c) => c,
            Err(e) => {
                items.push(Item::Immediate(ControlEval::Stale { detail: e }));
                continue;
            }
        };
        if !catalog.contains(&feature) {
            items.push(Item::Immediate(ControlEval::Stale {
                detail: format!(
                    "unknown planted defect `{crate_name}/{feature}` on control `{}`",
                    ctrl.id
                ),
            }));
            continue;
        }
        let Some((pkg, tgt, feats, bin_args, is_ws_tier)) = route_build_spec(&route, true) else {
            items.push(Item::Immediate(ControlEval::Stale {
                detail: format!("control `{}` has no runnable build route", ctrl.id),
            }));
            continue;
        };
        let (pkg, tgt) = (pkg.to_owned(), tgt.to_owned());
        match build_test_executable_once(workspace_root, &pkg, &tgt, &feats, &isolated, offline) {
            Ok((exe, _)) => items.push(Item::Ready {
                ctrl,
                route,
                pkg,
                exe,
                bin_args,
                is_ws_tier,
                spec: format!("{crate_name}/{feature}"),
            }),
            Err(e) => items.push(Item::Immediate(ControlEval::Stale { detail: e })),
        }
    }

    let cursor = AtomicUsize::new(0);
    let out: Mutex<Vec<(usize, ControlEval)>> = Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|scope| {
        for _ in 0..jobs.min(items.len().max(1)) {
            scope.spawn(|| {
                loop {
                    let idx = cursor.fetch_add(1, Ordering::Relaxed);
                    if idx >= items.len() {
                        break;
                    }
                    let eval = match &items[idx] {
                        Item::Immediate(ev) => ev.clone(),
                        Item::Ready {
                            ctrl,
                            route,
                            pkg,
                            exe,
                            bin_args,
                            is_ws_tier,
                            spec,
                        } => eval_planted_against_binary(
                            workspace_root,
                            ctrl,
                            route,
                            pkg,
                            exe,
                            bin_args,
                            *is_ws_tier,
                            spec,
                        )
                        .unwrap_or_else(|detail| ControlEval::Stale { detail }),
                    };
                    out.lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push((idx, eval));
                }
            });
        }
    });

    let mut pairs = out
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    pairs.sort_by_key(|(idx, _)| *idx);
    pairs.into_iter().map(|(_, ev)| ev).collect()
}

/// Run a batch of runtime-selected controls with one build per unique test binary and up to
/// `max_jobs` (clamped `1..=8`) concurrent test processes (`RC2-43`).
#[allow(clippy::too_many_arguments)]
pub fn run_planted_batch(
    workspace_root: &Path,
    controls: &Controls,
    selections: &[(&str, &str)],
    tier_target: &str,
    target_dir: &Path,
    offline: bool,
    max_jobs: usize,
) -> Result<BatchRunReport, String> {
    let timer = Instant::now();
    let jobs = max_jobs.clamp(1, 8);

    struct PlannedControl<'a> {
        ctrl: &'a Control,
        gate_id: String,
        route: MutationRoute,
        pkg: String,
        tgt: String,
        feats: String,
        bin_args: Vec<String>,
        is_ws_tier: bool,
        spec: String,
    }

    // 1. Validate every requested (control_id, gate_id) pair BEFORE starting any build.
    let mut plan: Vec<PlannedControl<'_>> = Vec::with_capacity(selections.len());
    for &(ctrl_id, gate_id) in selections {
        let ctrl = controls
            .get(ctrl_id)
            .ok_or_else(|| format!("unknown control id `{ctrl_id}` in controls.toml"))?;
        if ctrl.kind != ControlKind::Mutation {
            return Err(format!("control `{ctrl_id}` is not a mutation control"));
        }
        let route = resolve_mutation_route(workspace_root, ctrl, gate_id, tier_target, false)?;
        let (crate_name, feature) = match &route {
            MutationRoute::WorkspaceTier {
                crate_name,
                feature,
                ..
            }
            | MutationRoute::LawSuite {
                crate_name,
                feature,
                ..
            }
            | MutationRoute::HostStandIn {
                crate_name,
                feature,
            } => (crate_name.clone(), feature.clone()),
            MutationRoute::Annex { workspace, .. } => {
                return Err(format!("control `{ctrl_id}` targets annex `{workspace}`"));
            }
        };
        let spec = format!("{crate_name}/{feature}");
        validate_planted_selection(workspace_root, controls, &spec)?;
        let (pkg, tgt, feats, bin_args, is_ws_tier) = route_build_spec(&route, true)
            .ok_or_else(|| format!("control `{ctrl_id}` has no runnable build route"))?;
        let (pkg, tgt) = (pkg.to_owned(), tgt.to_owned());
        plan.push(PlannedControl {
            ctrl,
            gate_id: gate_id.to_owned(),
            route,
            pkg,
            tgt,
            feats,
            bin_args,
            is_ws_tier,
            spec,
        });
    }

    // 2. Build each unique (package, test_target, features) executable ONCE.
    let mut builds_executed = 0usize;
    let mut exes: Vec<PathBuf> = Vec::with_capacity(plan.len());
    for item in &plan {
        let (exe, built_now) = build_test_executable_once(
            workspace_root,
            &item.pkg,
            &item.tgt,
            &item.feats,
            target_dir,
            offline,
        )?;
        if built_now {
            builds_executed += 1;
        }
        exes.push(exe);
    }

    // 3. Execute baseline + mutant for every control across up to `jobs` (<= 8) threads.
    let cursor = AtomicUsize::new(0);
    let results: Mutex<Vec<(usize, Result<ControlLine, String>)>> = Mutex::new(Vec::new());
    let procs = AtomicUsize::new(0);

    std::thread::scope(|scope| {
        for _ in 0..jobs.min(plan.len().max(1)) {
            scope.spawn(|| {
                loop {
                    let idx = cursor.fetch_add(1, Ordering::Relaxed);
                    if idx >= plan.len() {
                        break;
                    }
                    let item = &plan[idx];
                    let exe = &exes[idx];
                    procs.fetch_add(2, Ordering::Relaxed);
                    let res = eval_planted_against_binary(
                        workspace_root,
                        item.ctrl,
                        &item.route,
                        &item.pkg,
                        exe,
                        &item.bin_args,
                        item.is_ws_tier,
                        &item.spec,
                    )
                    .map(|eval| classify_eval(item.ctrl, &item.gate_id, eval));
                    results
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push((idx, res));
                }
            });
        }
    });

    let mut pairs = results
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    pairs.sort_by_key(|(idx, _)| *idx);
    let mut lines = Vec::with_capacity(pairs.len());
    for (_, res) in pairs {
        lines.push(res?);
    }

    Ok(BatchRunReport {
        builds_executed,
        processes_executed: procs.load(Ordering::Relaxed),
        wall_ms: u64::try_from(timer.elapsed().as_millis()).unwrap_or(u64::MAX),
        lines,
    })
}

fn classify_eval(ctrl: &Control, gate_id: &str, eval: ControlEval) -> ControlLine {
    match eval {
        ControlEval::DriverLine(mut dl) => {
            if dl.gate.is_empty() {
                dl.gate = gate_id.to_owned();
            }
            dl
        }
        ControlEval::Stale { detail } => {
            ControlLine::new(ctrl, gate_id, ControlStatus::Stale, detail.clone(), detail)
        }
        ControlEval::DidNotFail { detail } => ControlLine::new(
            ctrl,
            gate_id,
            ControlStatus::Missed,
            detail.clone(),
            format!("reason=missed: {detail}"),
        ),
        ControlEval::BaselineFailed { detail } => ControlLine::new(
            ctrl,
            gate_id,
            ControlStatus::BaselineFailed,
            detail.clone(),
            format!("reason=missed: baseline-failed: {detail}"),
        ),
        ControlEval::Failed { observed } => {
            if expect_matches(&ctrl.expect, &observed) {
                ControlLine::new(
                    ctrl,
                    gate_id,
                    ControlStatus::Caught,
                    observed,
                    "caught with expected observable",
                )
            } else {
                ControlLine::new(
                    ctrl,
                    gate_id,
                    ControlStatus::CaughtUnexpected,
                    observed.clone(),
                    format!(
                        "reason=caught-unexpected: failed with `{observed}`, expected `{}`",
                        ctrl.expect
                    ),
                )
            }
        }
    }
}

/// Execute a single `mutation` control by building and running its route.
#[must_use]
pub fn run_mutation_control(
    workspace_root: &Path,
    control: &Control,
    gate_id: &str,
    tier_target: &str,
    target_dir: Option<&Path>,
    offline: bool,
    allow_m0_host_standin: bool,
) -> ControlEval {
    match run_mutation_control_checked(
        workspace_root,
        control,
        gate_id,
        tier_target,
        target_dir,
        offline,
        allow_m0_host_standin,
    ) {
        Ok(eval) => eval,
        Err(why) => ControlEval::Stale { detail: why },
    }
}

fn verify_g3_child_receipt(
    workspace_root: &Path,
    control: &Control,
    id: &str,
    stdout: &str,
    receipts_dir_override: Option<&Path>,
) -> ControlEval {
    let Some(filename) = stdout
        .lines()
        .rev()
        .find_map(|s| s.strip_prefix("receipt: "))
        .and_then(|s| Path::new(s).file_name())
    else {
        return ControlEval::Stale {
            detail: format!("reason=mutation-stale {id} missing G3 receipt"),
        };
    };
    let directory = receipts_dir_override
        .map(Path::to_path_buf)
        .unwrap_or_else(|| {
            env::var_os("FROB_GAUNTLET_RECEIPTS_DIR")
                .filter(|d| !d.is_empty())
                .map_or_else(|| PathBuf::from("target/gauntlet/receipts"), PathBuf::from)
        });
    let (rows, _) = match Relations::load(workspace_root) {
        Ok(registry) => registry,
        Err(e) => {
            return ControlEval::Stale {
                detail: format!("reason=mutation-stale {id} {e}"),
            };
        }
    };
    let Some(row) = rows.get(id) else {
        return ControlEval::Stale {
            detail: format!("reason=mutation-stale {id} missing relation"),
        };
    };
    match read_and_verify_receipt(&workspace_root.join(directory).join(filename)) {
        Ok((receipt, _)) => relation_verdict(control, row, &receipt),
        Err(e) => ControlEval::Stale {
            detail: format!("reason=mutation-stale {id} {e}"),
        },
    }
}

fn run_legacy_cargo_mutation(
    workspace_root: &Path,
    control: &Control,
    route: &MutationRoute,
    crate_name: &str,
    feature: &str,
    target_dir: Option<&Path>,
    offline: bool,
) -> ControlEval {
    if let Err(why) = check_manifest_declares_feature(workspace_root, crate_name, feature) {
        return ControlEval::Stale { detail: why };
    }

    let mut cmd = build_cargo_command(workspace_root, route, target_dir, offline);
    let output = match cmd.output() {
        Ok(o) => o,
        Err(e) => {
            return ControlEval::Stale {
                detail: format!("failed to spawn cargo for `{}`: {e}", control.id),
            };
        }
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.success() {
        if stdout.lines().any(|line| line.trim() == "running 0 tests") {
            return ControlEval::Stale {
                detail: format!(
                    "mutant build `{}` matched 0 tests under route {route:?} (empty test filter match)",
                    control.id
                ),
            };
        }
        return ControlEval::DidNotFail {
            detail: format!(
                "mutant build `{}` passed all entries under route {route:?}",
                control.id
            ),
        };
    }

    let test_failed = stderr
        .lines()
        .any(|line| line.starts_with("error: test failed"))
        || stdout
            .lines()
            .any(|line| line.starts_with("test result: FAILED."));
    if !test_failed || stderr.contains("empty selection for filter") {
        return ControlEval::Stale {
            detail: format!(
                "mutant {} did not run its test: {stdout}\n{stderr}",
                control.id
            ),
        };
    }

    if let MutationRoute::WorkspaceTier { gate_filter, .. } = route
        && let Some(id) = gate_filter.strip_prefix("mutant:")
    {
        return verify_g3_child_receipt(workspace_root, control, id, &stdout, None);
    }

    let runtime = stderr
        .rsplit_once("Running ")
        .and_then(|(_, invocation)| invocation.split_once('\n'))
        .map_or(stderr.as_ref(), |(_, rest)| rest)
        .split("error: test failed")
        .next()
        .unwrap_or_default();
    ControlEval::Failed {
        observed: format!("{stdout}\n{runtime}").trim().to_owned(),
    }
}

/// Classify a verified G3 child receipt against its registered plant and sites.
/// Catalogue controls can have several gates and free-form expectations.
#[must_use]
pub fn relation_verdict(
    control: &Control,
    row: &RelationRow,
    receipt: &GauntletReceipt,
) -> ControlEval {
    let id = &row.id;
    let stale = || ControlEval::Stale {
        detail: format!("reason=mutation-stale {id} {}", control.id),
    };
    let Some(feature) = control.feature.as_deref() else {
        return stale();
    };
    if receipt.tier != Tier::G3Metamorphic
        || receipt.filter != format!("mutant:{id}")
        || !receipt.controls.is_empty()
        || !row
            .mutations
            .iter()
            .any(|m| m.control == control.id && m.feature == feature)
    {
        return stale();
    }
    let mut caught = None;
    let mut survived = None;
    let mut missing: BTreeSet<_> = row.sites.iter().map(String::as_str).collect();
    if missing.len() != row.sites.len() {
        return stale();
    }
    for entry in &receipt.entries {
        let site = entry.site.as_str();
        if !missing.remove(site)
            || entry.id != format!("mr:{id}@{site}")
            || entry.synthetic != relations::synthetic_campaign(id)
            || entry.outcome != "fail"
        {
            return stale();
        }
        let Some(count) = entry
            .measured
            .as_ref()
            .filter(|m| {
                m.name == "relation_scenarios"
                    && m.unit == "scenarios"
                    && m.threshold == "violations == 0"
                    && m.parity.is_none()
            })
            .and_then(|m| m.value.parse::<u64>().ok())
            .filter(|&n| n <= relations::MUTATION_LIMIT)
        else {
            return stale();
        };
        let Some(diff) = entry.first_diff.as_deref() else {
            return stale();
        };
        if count > 0
            && diff == format!("reason=mutation-survived {id} feature={feature} scenarios={count}")
        {
            survived = Some(diff);
        } else if let Some(witness) = diff.strip_prefix(&format!(
            "{id} reports at least one violation feature={feature} "
        )) {
            // relations::run counts fresh cases up to and including the
            // violation. Only replay of a saved case can precede case zero.
            let Some((location, detail)) = witness.split_once(": ") else {
                return stale();
            };
            let valid = if count == 0 {
                location
                    .strip_prefix("regression=")
                    .is_some_and(|s| s.parse::<usize>().is_ok())
            } else {
                location
                    .strip_prefix(&format!("case={} shrink_steps=", count - 1))
                    .is_some_and(|s| s.parse::<usize>().is_ok_and(|n| n <= MAX_SHRINK_STEPS))
            };
            if !valid || detail.trim().is_empty() {
                return stale();
            }
            caught = Some(diff);
        } else {
            return stale();
        }
    }
    // One site's result cannot stand for another site's missing run.
    if !missing.is_empty() {
        return stale();
    }
    if let Some(diff) = survived {
        return ControlEval::DidNotFail {
            detail: diff.to_owned(),
        };
    }
    match caught {
        Some(diff) => ControlEval::DriverLine(ControlLine::new(
            control,
            relations::GATE,
            ControlStatus::Caught,
            diff,
            "registered G3 violation",
        )),
        None => stale(),
    }
}

/// Locate `crates/<crate_name>/Cargo.toml` (or workspace member manifest with `[package].name`).
#[must_use]
pub fn find_crate_manifest(workspace_root: &Path, crate_name: &str) -> Option<PathBuf> {
    let direct = workspace_root
        .join("crates")
        .join(crate_name)
        .join("Cargo.toml");
    if direct.is_file() {
        return Some(direct);
    }
    let root_manifest = workspace_root.join("Cargo.toml");
    if root_manifest.is_file()
        && let Ok(txt) = fs::read_to_string(&root_manifest)
        && parse_manifest_package_name(&txt).as_deref() == Some(crate_name)
    {
        return Some(root_manifest);
    }
    let crates_dir = workspace_root.join("crates");
    let rd = fs::read_dir(crates_dir).ok()?;
    let mut dirs: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    dirs.sort();
    for dir in dirs {
        let m = dir.join("Cargo.toml");
        if !m.is_file() {
            continue;
        }
        if let Ok(txt) = fs::read_to_string(&m)
            && parse_manifest_package_name(&txt).as_deref() == Some(crate_name)
        {
            return Some(m);
        }
    }
    None
}

pub(crate) fn parse_manifest_package_name(content: &str) -> Option<String> {
    let mut in_pkg = false;
    for raw in content.lines() {
        let line = strip_toml_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_pkg = line == "[package]";
            continue;
        }
        if in_pkg
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == "name"
        {
            return Some(v.trim().trim_matches('"').trim_matches('\'').to_owned());
        }
    }
    None
}

pub(crate) fn parse_manifest_feature_names(content: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut in_features = false;
    for raw in content.lines() {
        let line = strip_toml_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_features = line == "[features]";
            continue;
        }
        if in_features && let Some((k, _)) = line.split_once('=') {
            let key = k.trim().trim_matches('"').trim_matches('\'');
            if !key.is_empty() {
                names.insert(key.to_owned());
            }
        }
    }
    names
}

pub(crate) fn strip_toml_comment(line: &str) -> &str {
    let (mut in_dq, mut in_sq, mut esc) = (false, false, false);
    for (i, b) in line.bytes().enumerate() {
        if esc {
            esc = false;
            continue;
        }
        if in_dq {
            if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_dq = false;
            }
        } else if in_sq {
            if b == b'\'' {
                in_sq = false;
            }
        } else if b == b'"' {
            in_dq = true;
        } else if b == b'\'' {
            in_sq = true;
        } else if b == b'#' {
            return &line[..i];
        }
    }
    line
}
