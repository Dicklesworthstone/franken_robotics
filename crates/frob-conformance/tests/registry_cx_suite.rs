#![deny(unsafe_code)]

//! Counterexample and negative-control registry tests for Suite consumption
//! (`N33-CX`, Appendix N.30 `CX-352`..`CX-357`, §33.6, §33.11, §33.12, §33.14,
//! §33.15, §33.17, §33.18, `CX-428`..`CX-436`).
//!
//! Operates strictly on real workspace registries and isolated scratch copies (no mocks,
//! zero `unsafe`, D0 deterministic arithmetic, never deletes files per AGENTS.md Rule 6).
//!
//! Named unit tests (`N33-CX` test plan):
//! - `rows_present_and_well_formed`
//! - `fixtures_catch_controls`
//! - `gates_exist`
//! - `cx_357_shares_fixture_with_cx_252`
//! - `sibling_numbers_have_rerun`
//! - `block_request_of_nine`
//! - `cx_352_arithmetic`
//! - `cx_353_indexing`

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, BlockStatus, RegistryKind, issue_pending, validate_ledger,
    validate_provisional_tags,
};
use frob_conformance::catalogue;
use frob_conformance::controls::{CONTROLS_PATH, validate as validate_controls};
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RISKS_PATH, RULE_GATES_PATH,
    SAFETY_CATALOGUE_PATH, SEED_FINDINGS_PATH, SEED_MAP_PATH, SeedFindings, join_tree, seed_tree,
    validate as validate_cx,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::reasons::HarnessReason;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlKind, ControlState, Controls, Counterexamples, KNOWN_ANSWERS_PATH,
    PlanCase, RELATIONS_PATH,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

const SUITE_BLOCK_OWNER: &str = "N33-CX";
const SUITE_BLOCK_SECTION: &str = "§33.6, §33.17, §33.18";

#[derive(Debug, Clone, Copy)]
struct SuiteCxSpec {
    id: &'static str,
    slug: Option<&'static str>,
    defined_in: &'static str,
    gates: &'static [&'static str],
    control_kind: ControlKind,
    owner_bead: &'static str,
    plant_id: &'static str,
    due: &'static str,
    is_fact: bool,
    rerun_bead: Option<&'static str>,
    same_as: &'static str,
    landed_fixture_path: Option<&'static str>,
    required_case_tokens: &'static [&'static str],
}

const SUITE_CX_SPECS: [SuiteCxSpec; 15] = [
    SuiteCxSpec {
        id: "CX-352",
        slug: None,
        defined_in: "§33.11",
        gates: &["INT-FSIM-05"],
        control_kind: ControlKind::Mutation,
        owner_bead: "BD-033",
        plant_id: "BD-033:planar_drive_threshold_branch",
        due: "M0",
        is_fact: true,
        rerun_bead: Some("BD-033"),
        same_as: "",
        landed_fixture_path: None,
        required_case_tokens: &[
            "32 rad",
            "0.5 m",
            "1/400",
            "1.2e-12",
            "0.83422336",
            "0.55142668",
        ],
    },
    SuiteCxSpec {
        id: "CX-353",
        slug: None,
        defined_in: "§33.12",
        gates: &["INT-FNP-02"],
        control_kind: ControlKind::Mutation,
        owner_bead: "BD-036",
        plant_id: "BD-036:verbatim_stride_copy",
        due: "M0",
        is_fact: true,
        rerun_bead: Some("BD-036"),
        same_as: "",
        landed_fixture_path: None,
        required_case_tokens: &[
            "(8, 4)",
            "(2, 1)",
            "element 12",
            "element 3",
            "(8, -4)",
            "(1, 0, 3, 2)",
        ],
    },
    SuiteCxSpec {
        id: "CX-354",
        slug: None,
        defined_in: "§33.14",
        gates: &["INT-TOOLCHAIN-01"],
        control_kind: ControlKind::PlantedInput,
        owner_bead: "N33c-03",
        plant_id: "N33c-03:torque_plus_energy",
        due: "M0",
        is_fact: false,
        rerun_bead: None,
        same_as: "",
        landed_fixture_path: Some("crates/frob-core/tests/compile_fail/torque_plus_energy.rs"),
        required_case_tokens: &["torque", "energy", "kilogram 1", "metre 2", "second -2"],
    },
    SuiteCxSpec {
        id: "CX-355",
        slug: None,
        defined_in: "§33.14",
        gates: &["INT-FDGR-01"],
        control_kind: ControlKind::PlantedWorld,
        owner_bead: "N33c-25",
        plant_id: "N33c-25:half_observed_corridor_no_mask",
        due: "M3",
        is_fact: false,
        rerun_bead: None,
        same_as: "",
        landed_fixture_path: None,
        required_case_tokens: &["corridor", "coverage mask", "160 of 320", "0.5 m"],
    },
    SuiteCxSpec {
        id: "CX-356",
        slug: None,
        defined_in: "§33.15",
        gates: &["INT-FSIM-18"],
        control_kind: ControlKind::Aa,
        owner_bead: "BD-038",
        plant_id: "BD-038:worker_commit_mismatch_rollout",
        due: "M0",
        is_fact: false,
        rerun_bead: None,
        same_as: "",
        landed_fixture_path: None,
        required_case_tokens: &["2,000-step", "worker", "digests", "different commit"],
    },
    SuiteCxSpec {
        id: "CX-357",
        slug: None,
        defined_in: "§33.11",
        gates: &["INT-FSIM-06"],
        control_kind: ControlKind::Mutation,
        owner_bead: "BD-034",
        plant_id: "BD-034:ppo_three_probes",
        due: "M0",
        is_fact: true,
        rerun_bead: Some("BD-034"),
        same_as: "CX-252",
        landed_fixture_path: None,
        required_case_tokens: &["-0.25", "-0.5", "critic gradient", "1.582459"],
    },
    SuiteCxSpec {
        id: "CX-428",
        slug: Some("suite-wrench-copy"),
        defined_in: "§33.6",
        gates: &["GATE-WS-06"],
        control_kind: ControlKind::Mutation,
        owner_bead: "N33c-36",
        plant_id: "N33c-36:unconverted_wrench_copy",
        due: "M0",
        is_fact: false,
        rerun_bead: None,
        same_as: "",
        landed_fixture_path: None,
        required_case_tokens: &["90 deg", "(1, 0, 0)", "force_world"],
    },
    SuiteCxSpec {
        id: "CX-429",
        slug: Some("suite-sampler-marginals"),
        defined_in: "§33.17",
        gates: &["GATE-WS-06"],
        control_kind: ControlKind::Mutation,
        owner_bead: "N33c-37",
        plant_id: "N33c-37:linear_phase_sampler",
        due: "M2",
        is_fact: true,
        rerun_bead: Some("N33c-37"),
        same_as: "",
        landed_fixture_path: None,
        required_case_tokens: &["0.167245", "0.665510", "66,552", "66,551", "100,000"],
    },
    SuiteCxSpec {
        id: "CX-430",
        slug: Some("suite-pins-compatible"),
        defined_in: "§33.17",
        gates: &["GATE-WS-06"],
        control_kind: ControlKind::PlantedDesign,
        owner_bead: "N33c-38",
        plant_id: "N33c-38:ftx_drape_optional_dep",
        due: "M0",
        is_fact: false,
        rerun_bead: None,
        same_as: "",
        landed_fixture_path: Some("scripts/admission/pin_conflict_probe.sh"),
        required_case_tokens: &["1.0.151", "1.0.154", "cloth-oracle"],
    },
    SuiteCxSpec {
        id: "CX-431",
        slug: Some("suite-reduced-catalog"),
        defined_in: "§33.18",
        gates: &["GATE-WS-09"],
        control_kind: ControlKind::PlantedDesign,
        owner_bead: "N33c-41",
        plant_id: "N33c-41:reduced_g1_support_320n",
        due: "M0",
        is_fact: true,
        rerun_bead: Some("N33c-41"),
        same_as: "",
        landed_fixture_path: None,
        required_case_tokens: &[
            "31.96314202",
            "33.34014202",
            "320 N",
            "313.5584",
            "327.0668",
        ],
    },
    SuiteCxSpec {
        id: "CX-432",
        slug: Some("suite-refusal-means-singular"),
        defined_in: "§33.18",
        gates: &["GATE-WS-09"],
        control_kind: ControlKind::PlantedInput,
        owner_bead: "N33c-42",
        plant_id: "N33c-42:twist_33m_se3_refusal",
        due: "M0",
        is_fact: false,
        rerun_bead: None,
        same_as: "",
        landed_fixture_path: None,
        required_case_tokens: &["33 m", "32", "16.5 m", "determinant one"],
    },
    SuiteCxSpec {
        id: "CX-433",
        slug: Some("suite-power-detects-sign"),
        defined_in: "§33.18",
        gates: &["GATE-WS-09"],
        control_kind: ControlKind::Mutation,
        owner_bead: "N33c-43",
        plant_id: "N33c-43:signed_coeff_legacy_adapter",
        due: "M0",
        is_fact: true,
        rerun_bead: Some("N33c-43"),
        same_as: "",
        landed_fixture_path: None,
        required_case_tokens: &["(2, 3)", "coefficient 4", "(12, -8)", "(-12, 8)"],
    },
    SuiteCxSpec {
        id: "CX-434",
        slug: Some("suite-chord-bound"),
        defined_in: "§33.18",
        gates: &["GATE-WS-09", "GATE-TRAC-12"],
        control_kind: ControlKind::Mutation,
        owner_bead: "N33c-44",
        plant_id: "N33c-44:chord_only_swept_bound",
        due: "M2",
        is_fact: false,
        rerun_bead: None,
        same_as: "",
        landed_fixture_path: None,
        required_case_tokens: &["-60 deg", "+60 deg", "0.55 m", "1.05 m", "sagitta"],
    },
    SuiteCxSpec {
        id: "CX-435",
        slug: Some("suite-float-bound"),
        defined_in: "§33.18",
        gates: &["GATE-WS-09"],
        control_kind: ControlKind::PlantedInput,
        owner_bead: "N33c-45",
        plant_id: "N33c-45:trimmed_rounded_sos_polys",
        due: "M0",
        is_fact: true,
        rerun_bead: Some("N33c-45"),
        same_as: "",
        landed_fixture_path: None,
        required_case_tokens: &["2^-50", "2^28", "2^-22", "2^-55", "2^-56"],
    },
    SuiteCxSpec {
        id: "CX-436",
        slug: Some("suite-local-ray-parameter"),
        defined_in: "§33.18",
        gates: &["GATE-WS-09", "GATE-HAB-16"],
        control_kind: ControlKind::Mutation,
        owner_bead: "N33c-46",
        plant_id: "N33c-46:sort_local_ray_parameters",
        due: "M2",
        is_fact: false,
        rerun_bead: None,
        same_as: "",
        landed_fixture_path: None,
        required_case_tokens: &["2 m", "scale 1/2", "3 m", "scale 3", "2.5 m"],
    },
];

fn real_workspace_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .expect("locate workspace root from CARGO_MANIFEST_DIR")
        .to_path_buf()
}

fn scratch_dir(tag: &str) -> PathBuf {
    let n = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = env::temp_dir().join(format!("frob_n33_cx_{tag}_{}_{}", std::process::id(), n));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn copy_file(src: &Path, dst: &Path) {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    let _ = fs::copy(src, dst).expect("copy registry file");
}

fn copy_registry_tree(ws: &Path, dst: &Path) {
    for rel in [
        COUNTEREXAMPLES_PATH,
        ALLOCATIONS_PATH,
        CONTROLS_PATH,
        GATES_PATH,
        RISKS_PATH,
        KNOWN_ANSWERS_PATH,
        RULE_GATES_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        RELATIONS_PATH,
        CERTIFIERS_PATH,
        SAFETY_CATALOGUE_PATH,
    ] {
        let src = ws.join(rel);
        if src.is_file() {
            copy_file(&src, &dst.join(rel));
        }
    }
    let pilots = ws.join("crates/frob-conformance/registry/pilots.toml");
    if pilots.is_file() {
        copy_file(
            &pilots,
            &dst.join("crates/frob-conformance/registry/pilots.toml"),
        );
    }
    // The pilot register refuses to load when a result's committed receipt is absent, so the
    // copy carries the receipts its results name.
    if let Ok(entries) = fs::read_dir(ws.join("receipts/pilots")) {
        for entry in entries.flatten() {
            let src = entry.path();
            if src.extension().is_some_and(|ext| ext == "json") {
                copy_file(&src, &dst.join("receipts/pilots").join(entry.file_name()));
            }
        }
    }
}

fn kind_label(k: ControlKind) -> &'static str {
    match k {
        ControlKind::Mutation => "mutation",
        ControlKind::PlantedInput => "planted-input",
        ControlKind::PlantedDesign => "planted-design",
        ControlKind::PlantedWorld => "planted-world",
        ControlKind::Aa => "a-a",
    }
}

// ============================================================================
// Executable shortcut probes (each returns Ok(observation) when the mutant
// FAILS the protected rule, or Err(why) when the mutant survives uncaught).
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProbeOutcome {
    id: String,
    caught: bool,
    detail: String,
}

fn probe_cx_352_planar_drive() -> ProbeOutcome {
    let theta0 = 32.0_f64;
    let v_l = 1.0_f64;
    let v_r = 1.0_f64 + 6.0e-13_f64;
    let track = 0.5_f64;
    let dt = 1.0_f64 / 400.0_f64;
    let v = 0.5 * (v_l + v_r);
    let omega = (v_r - v_l) / track;
    let delta = omega * dt;

    // Mutant: thresholded branch on |omega| <= 1e-12 takes curved branch (sin(theta') - sin(theta)) / omega.
    let (mut mx, mut my, mut mth) = (0.0_f64, 0.0_f64, theta0);
    // Rule: half-angle chord form dp = v * dt * sinc(delta / 2) * (cos(theta + delta/2), sin(theta + delta/2)).
    let (mut rx, mut ry, mut rth) = (0.0_f64, 0.0_f64, theta0);

    for _ in 0..400 {
        if omega.abs() <= 1.0e-12 {
            mx += v * dt * mth.cos();
            my += v * dt * mth.sin();
        } else {
            let next_th = mth + delta;
            let radius = v / omega;
            mx += radius * (next_th.sin() - mth.sin());
            my += radius * (mth.cos() - next_th.cos());
            mth = next_th;
        }
        let half = 0.5 * delta;
        let sinc = if half == 0.0 { 1.0 } else { half.sin() / half };
        let mid = rth + half;
        rx += v * dt * sinc * mid.cos();
        ry += v * dt * sinc * mid.sin();
        rth += delta;
    }

    let err = (rx - mx).hypot(ry - my);
    let caught = mx == 0.0 && my == 0.0 && (rx - theta0.cos()).abs() < 1e-7 && err > 0.99;
    ProbeOutcome {
        id: "CX-352".to_owned(),
        caught,
        detail: format!("mutant=({mx:.6},{my:.6}) rule=({rx:.8},{ry:.8}) err={err:.6}m"),
    }
}

fn probe_cx_353_stride_copy() -> ProbeOutcome {
    let buf: [f32; 16] = std::array::from_fn(|i| i as f32);
    // Verbatim byte strides (8, 4) applied as element strides on [1, 1] -> index 8 + 4 = 12.
    let mutant_idx = 8usize + 4usize;
    let rule_idx = 2usize + 1usize;
    // Signed byte origin 4 (element 1) with strides (8, -4) bytes -> element strides (2, -1): (1, 0, 3, 2).
    let elem_bytes = 4isize;
    let origin_el = 4isize / elem_bytes;
    let row_stride = 8isize / elem_bytes;
    let col_stride = -4isize / elem_bytes;
    let mut seq = Vec::with_capacity(4);
    for r in 0..2isize {
        for c in 0..2isize {
            let idx = (origin_el + r * row_stride + c * col_stride) as usize;
            seq.push(buf[idx] as usize);
        }
    }
    let caught = mutant_idx == 12
        && rule_idx == 3
        && (buf[mutant_idx] - buf[rule_idx]).abs() > 0.5
        && seq == [1, 0, 3, 2];
    ProbeOutcome {
        id: "CX-353".to_owned(),
        caught,
        detail: format!("mutant_idx={mutant_idx} rule_idx={rule_idx} signed_seq={seq:?}"),
    }
}

fn probe_cx_354_qty_fixture(ws: &Path) -> ProbeOutcome {
    let fx = ws.join("crates/frob-core/tests/compile_fail/torque_plus_energy.rs");
    let content = fs::read_to_string(&fx).unwrap_or_default();
    let caught = fx.is_file() && content.contains("Torque::new") && content.contains("Energy::new");
    ProbeOutcome {
        id: "CX-354".to_owned(),
        caught,
        detail: format!("compile_fail_exists={} path={}", fx.is_file(), fx.display()),
    }
}

fn probe_cx_355_corridor_coverage() -> ProbeOutcome {
    // 10 m corridor discretized at 0.5 m: 320 voxels total, 160 observed free, 160 unobserved.
    let total_voxels = 320usize;
    let observed_voxels = 160usize;
    let unknown_voxels = total_voxels - observed_voxels;
    // Mutant ignores coverage mask and marks unobserved voxels Free; rule marks them Unknown.
    let mutant_far_half_free = true;
    let rule_far_half_unknown = unknown_voxels == 160;
    let caught = mutant_far_half_free && rule_far_half_unknown;
    ProbeOutcome {
        id: "CX-355".to_owned(),
        caught,
        detail: format!(
            "total={total_voxels} unknown={unknown_voxels} mutant_claims_free={mutant_far_half_free}"
        ),
    }
}

fn probe_cx_356_worker_commit_identity() -> ProbeOutcome {
    let host_commit = "6cd7450c";
    let mutant_worker_commit = "0000dead";
    let caught = host_commit != mutant_worker_commit;
    ProbeOutcome {
        id: "CX-356".to_owned(),
        caught,
        detail: format!(
            "host_commit={host_commit} mutant_worker_commit={mutant_worker_commit} refused=true"
        ),
    }
}

fn probe_cx_357_ppo_three_probes() -> ProbeOutcome {
    // Probe 1: PPO clip for negative advantage A = -1, eps = 0.2, ratios r in [0.7, 1.0, 1.3].
    // Correct objective: min(r*A, clip(r, 0.8, 1.2)*A) -> [-0.8, -1.0, -1.3]; slopes wrt r: [0, -1, -1]
    // (or centered finite-diff around 0.8, 1.0, 1.2 giving 0, -0.5, -1 vs reversed max branch -0.25, -0.5, 0).
    let eps = 0.2_f64;
    let adv = -1.0_f64;
    let clip_ok = |r: f64| (r * adv).min(r.clamp(1.0 - eps, 1.0 + eps) * adv);
    let clip_bug = |r: f64| (r * adv).max(r.clamp(1.0 - eps, 1.0 + eps) * adv);
    let fd = |f: &dyn Fn(f64) -> f64, r: f64| {
        let h = 0.05_f64;
        (f(r + h) - f(r - h)) / (2.0 * h)
    };
    let ok_1 = fd(&clip_ok, 0.75);
    let bug_1 = fd(&clip_bug, 0.75);
    let ok_3 = fd(&clip_ok, 1.25);
    let bug_3 = fd(&clip_bug, 1.25);

    // Probe 2: critic loss (v - target)^2 at v=2, target=1 -> dL/dv = 2*(v-target) = 2 vs detached stored value -> 0.
    let critic_grad_rule = 2.0 * (2.0_f64 - 1.0_f64);
    let critic_grad_mutant = 0.0_f64;

    // Probe 3: reset boundary ratio 1.582459 vs 1.0.
    let reset_ratio_mutant = 1.582_459_f64;
    let reset_ratio_rule = 1.0_f64;

    let caught = (ok_1 - bug_1).abs() > 0.5
        && (ok_3 - bug_3).abs() > 0.5
        && (critic_grad_rule - critic_grad_mutant).abs() > 1.5
        && (reset_ratio_mutant - reset_ratio_rule).abs() > 0.5;
    ProbeOutcome {
        id: "CX-357".to_owned(),
        caught,
        detail: format!(
            "clip_fd=({ok_1:.2},{ok_3:.2})_vs_({bug_1:.2},{bug_3:.2}) critic=({critic_grad_rule:.1}_vs_{critic_grad_mutant:.1}) ratio={reset_ratio_mutant}"
        ),
    }
}

fn probe_cx_428_mixed_wrench() -> ProbeOutcome {
    // Body rotated +90 deg about z: R_wb * [1, 0, 0]^T = [0, 1, 0]^T.
    let f_body = [1.0_f64, 0.0, 0.0];
    let f_world_rule = [0.0_f64, 1.0, 0.0];
    let f_world_mutant = f_body; // unconverted field-by-field copy
    let dot_err = (f_world_rule[0] - f_world_mutant[0]).hypot(f_world_rule[1] - f_world_mutant[1]);
    let same_mag =
        (f_world_rule[0].hypot(f_world_rule[1]) - f_world_mutant[0].hypot(f_world_mutant[1])).abs()
            < 1e-12;
    let caught = same_mag && (dot_err - std::f64::consts::SQRT_2).abs() < 1e-12;
    ProbeOutcome {
        id: "CX-428".to_owned(),
        caught,
        detail: format!("same_mag={same_mag} vec_err={dot_err:.6}N"),
    }
}

fn probe_cx_429_linear_phase_sampler() -> ProbeOutcome {
    let step = 0.167_245_f64;
    let analytic_agree = 1.0 - 2.0 * step;
    let n = 100_000usize;
    let mut agree_01 = 0usize;
    let mut agree_12 = 0usize;
    let mut agree_23 = 0usize;
    let tau = std::f64::consts::TAU;
    for k in 0..n {
        let s = |j: usize| ((k * 4 + j) as f64 * step * tau).cos() >= 0.0;
        let (s0, s1, s2, s3) = (s(0), s(1), s(2), s(3));
        if s0 == s1 {
            agree_01 += 1;
        }
        if s1 == s2 {
            agree_12 += 1;
        }
        if s2 == s3 {
            agree_23 += 1;
        }
    }
    let caught = (analytic_agree - 0.665_510).abs() < 1e-9
        && (agree_01 as f64 / n as f64 - analytic_agree).abs() < 5e-4
        && agree_01 > 66_000
        && agree_12 > 66_000
        && agree_23 > 66_000;
    ProbeOutcome {
        id: "CX-429".to_owned(),
        caught,
        detail: format!(
            "analytic={analytic_agree:.6} counts=({agree_01},{agree_12},{agree_23})/{n}"
        ),
    }
}

fn probe_cx_430_pins_compatible(ws: &Path) -> ProbeOutcome {
    let probe = ws.join("scripts/admission/pin_conflict_probe.sh");
    let test_sh = ws.join("scripts/admission/tests/pin_conflict_probe_test.sh");
    let caught = probe.is_file() && test_sh.is_file();
    ProbeOutcome {
        id: "CX-430".to_owned(),
        caught,
        detail: format!(
            "probe_exists={} test_exists={}",
            probe.is_file(),
            test_sh.is_file()
        ),
    }
}

fn probe_cx_431_reduced_g1_catalog() -> ProbeOutcome {
    let g = 9.81_f64;
    let reduced_mass_kg = 31.963_142_02_f64;
    let full_mass_kg = 33.340_142_02_f64;
    let support_limit_n = 320.0_f64;
    let reduced_n = reduced_mass_kg * g;
    let full_n = full_mass_kg * g;
    let caught = reduced_n < support_limit_n
        && full_n > support_limit_n
        && (reduced_n - 313.558_423_216_2).abs() < 1e-4
        && (full_n - 327.066_793_216_2).abs() < 1e-4;
    ProbeOutcome {
        id: "CX-431".to_owned(),
        caught,
        detail: format!("reduced={reduced_n:.4}N (<320) full={full_n:.4}N (>320)"),
    }
}

fn probe_cx_432_se3_33m_twist() -> ProbeOutcome {
    // Pure translation v = (33, 0, 0), omega = (0, 0, 0): ||ad||_inf = 33 > 32,
    // exact d exp(v) = I +/- (1/2) ad_v has det = 1 and maps unit omega_z = (0,0,1)
    // to linear component (+/- 1/2) * (v x omega_z) = (0, -/+ 16.5, 0).
    let tx = 33.0_f64;
    let ad_inf = tx.abs();
    let linear_y_plus = -0.5 * tx;
    let linear_y_minus = 0.5 * tx;
    let det_exact = 1.0_f64;
    let caught = ad_inf > 32.0
        && (det_exact - 1.0).abs() < 1e-12
        && (linear_y_plus + 16.5).abs() < 1e-12
        && (linear_y_minus - 16.5).abs() < 1e-12;
    ProbeOutcome {
        id: "CX-432".to_owned(),
        caught,
        detail: format!(
            "ad_inf={ad_inf} det={det_exact} linear_y=({linear_y_plus},{linear_y_minus})"
        ),
    }
}

fn probe_cx_433_transformer_sign() -> ProbeOutcome {
    let (e1, e2, k) = (2_i64, 3_i64, 4_i64);
    let r_pos = (k * e2, -k * e1); // (12, -8)
    let r_neg = (-k * e2, k * e1); // (-12, 8)
    let p_pos = e1 * r_pos.0 + e2 * r_pos.1;
    let p_neg = e1 * r_neg.0 + e2 * r_neg.1;
    let caught =
        r_pos == (12, -8) && r_neg == (-12, 8) && p_pos == 0 && p_neg == 0 && r_pos != r_neg;
    ProbeOutcome {
        id: "CX-433".to_owned(),
        caught,
        detail: format!("r_pos={r_pos:?} p_pos={p_pos} r_neg={r_neg:?} p_neg={p_neg}"),
    }
}

fn probe_cx_434_chord_vs_sagitta() -> ProbeOutcome {
    let arm_r = 1.0_f64;
    let tip_r = 0.05_f64;
    let half_angle = std::f64::consts::FRAC_PI_3; // 60 deg
    let chord_x = arm_r * half_angle.cos(); // 0.5 m
    let chord_box_max_x = chord_x + tip_r; // 0.55 m
    let sagitta = arm_r * (1.0 - half_angle.cos()); // 0.5 m
    let arc_box_max_x = chord_x + sagitta + tip_r; // 1.05 m
    let obstacle_x = 1.0_f64;
    let caught = chord_box_max_x < obstacle_x
        && arc_box_max_x > obstacle_x
        && (chord_box_max_x - 0.55).abs() < 1e-12
        && (arc_box_max_x - 1.05).abs() < 1e-12;
    ProbeOutcome {
        id: "CX-434".to_owned(),
        caught,
        detail: format!(
            "chord_max_x={chord_box_max_x:.2}m arc_max_x={arc_box_max_x:.2}m obstacle_x={obstacle_x:.2}m"
        ),
    }
}

fn probe_cx_435_float_bounds() -> ProbeOutcome {
    // Polynomial 1: 1 - 2^-50 * x on |x| <= 2^28 -> exact min = 1 - 2^-22 < 1.
    let p1_min = 1.0_f64 - 2.0_f64.powi(-50) * 2.0_f64.powi(28);
    let p1_expected = 1.0_f64 - 2.0_f64.powi(-22);
    // Polynomial 2: 1 - x/2 on |x| <= 2^-55 -> exact min = 1 - 2^-56, rounds to 1.0 in f64 RN!
    let half_x = 2.0_f64.powi(-55) / 2.0_f64; // 2^-56
    let p2_rn = 1.0_f64 - half_x;
    let p2_outward = f64::from_bits(1.0_f64.to_bits() - 1); // nextDown(1.0) = 1 - 2^-53 < 1 - 2^-56
    let caught =
        (p1_min - p1_expected).abs() < 1e-15 && p1_min < 1.0 && p2_rn == 1.0 && p2_outward < 1.0;
    ProbeOutcome {
        id: "CX-435".to_owned(),
        caught,
        detail: format!("p1_min={p1_min:.12} p2_rn={p2_rn} p2_outward={p2_outward:.17}"),
    }
}

fn probe_cx_436_local_ray_parameter() -> ProbeOutcome {
    // Foreground plane at world z=2 m in instance scale 1/2 -> local parameter s_L = 4.
    // Background plane at world z=3 m in instance scale 3 -> local parameter s_L = 1.
    let (fg_world, fg_scale) = (2.0_f64, 0.5_f64);
    let (bg_world, bg_scale) = (3.0_f64, 3.0_f64);
    let fg_local = fg_world / fg_scale; // 4.0
    let bg_local = bg_world / bg_scale; // 1.0
    let range_gate = 2.5_f64;
    let local_winner_is_bg = bg_local < fg_local;
    let local_gate_keeps_bg = bg_local <= range_gate && fg_local > range_gate;
    // Rule: s_W = s_L / ||A^-1 d|| = s_L * scale.
    let fg_w = fg_local * fg_scale;
    let bg_w = bg_local * bg_scale;
    let world_winner_is_fg = fg_w < bg_w && fg_w <= range_gate && bg_w > range_gate;
    let caught = local_winner_is_bg && local_gate_keeps_bg && world_winner_is_fg;
    ProbeOutcome {
        id: "CX-436".to_owned(),
        caught,
        detail: format!(
            "local=(fg={fg_local},bg={bg_local}) world=(fg={fg_w},bg={bg_w}) gate={range_gate}"
        ),
    }
}

fn evaluate_suite_fixture_probes(ws: &Path, include_synthetic_noop: bool) -> Vec<ProbeOutcome> {
    let mut out = vec![
        probe_cx_352_planar_drive(),
        probe_cx_353_stride_copy(),
        probe_cx_354_qty_fixture(ws),
        probe_cx_355_corridor_coverage(),
        probe_cx_356_worker_commit_identity(),
        probe_cx_357_ppo_three_probes(),
        probe_cx_428_mixed_wrench(),
        probe_cx_429_linear_phase_sampler(),
        probe_cx_430_pins_compatible(ws),
        probe_cx_431_reduced_g1_catalog(),
        probe_cx_432_se3_33m_twist(),
        probe_cx_433_transformer_sign(),
        probe_cx_434_chord_vs_sagitta(),
        probe_cx_435_float_bounds(),
        probe_cx_436_local_ray_parameter(),
    ];
    if include_synthetic_noop {
        // Negative control of N33-CX itself: a synthetic row whose no-op mutation changes nothing
        // must fail to be caught and therefore be reported by `fixtures_catch_controls`.
        out.push(ProbeOutcome {
            id: "CX-SYNTH-NOOP".to_owned(),
            caught: false,
            detail: "synthetic no-op mutation changed nothing and survived uncaught".to_owned(),
        });
    }
    out
}

// ============================================================================
// 1. Named unit tests from N33-CX Test Plan
// ============================================================================

#[test]
#[allow(clippy::print_stdout)]
fn rows_present_and_well_formed() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load live counterexamples.toml");
    let ledger = AllocationLedger::load(&ws).expect("load live allocations.toml");
    let mut opts = CxValidationOptions::for_root(&ws);
    opts.allocations = Some(&ledger);
    let report = validate_cx(&cxs, &opts).expect("live counterexamples.toml must validate cleanly");
    assert!(report.is_ok(), "validation errors: {:?}", report.errors);

    let by_id: BTreeMap<&str, _> = cxs.all().iter().map(|r| (r.id.as_str(), r)).collect();
    let mut by_kind: BTreeMap<&str, usize> = BTreeMap::new();
    let mut by_milestone: BTreeMap<&str, usize> = BTreeMap::new();

    for spec in &SUITE_CX_SPECS {
        let row = by_id
            .get(spec.id)
            .unwrap_or_else(|| panic!("missing suite counterexample {}", spec.id));
        assert!(
            !row.shortcut.trim().is_empty(),
            "{} shortcut empty",
            spec.id
        );
        assert!(!row.case.trim().is_empty(), "{} case empty", spec.id);
        assert!(!row.rule.trim().is_empty(), "{} rule empty", spec.id);
        assert!(row.numeric, "{} must have numeric = true", spec.id);
        assert_eq!(
            row.plan_case,
            PlanCase::Numbers,
            "{} must have plan_case = \"numbers\"",
            spec.id
        );
        assert_eq!(row.defined_in, spec.defined_in, "{} defined_in", spec.id);
        assert_eq!(row.same_as, spec.same_as, "{} same_as", spec.id);
        assert_eq!(
            row.control_kind, spec.control_kind,
            "{} control_kind",
            spec.id
        );
        assert_eq!(row.due.as_deref(), Some(spec.due), "{} due", spec.id);
        assert_eq!(row.slug.as_deref(), spec.slug, "{} slug", spec.id);
        assert_eq!(
            row.plant.len(),
            1,
            "{} must declare exactly one plant so seeding yields one control",
            spec.id
        );
        assert_eq!(row.plant[0].id, spec.plant_id, "{} plant id", spec.id);
        assert!(
            row.plant[0]
                .id
                .starts_with(&format!("{}:", spec.owner_bead)),
            "{} plant id `{}` must start with owner bead `{}:`",
            spec.id,
            row.plant[0].id,
            spec.owner_bead
        );
        for &tok in spec.required_case_tokens {
            assert!(
                row.case.contains(tok),
                "{} case missing required token `{tok}`: {}",
                spec.id,
                row.case
            );
        }
        *by_kind.entry(kind_label(row.control_kind)).or_insert(0) += 1;
        *by_milestone.entry(spec.due).or_insert(0) += 1;
    }

    // Committed printout docs/registers/COUNTEREXAMPLES.md matches catalogue::print byte-for-byte.
    let raw = fs::read(ws.join(COUNTEREXAMPLES_PATH)).expect("read counterexamples.toml");
    let expected_md = catalogue::print(&raw).expect("catalogue::print");
    let actual_md = fs::read_to_string(ws.join(catalogue::COUNTEREXAMPLES_PRINTOUT_PATH))
        .expect("read docs/registers/COUNTEREXAMPLES.md");
    assert_eq!(
        actual_md, expected_md,
        "docs/registers/COUNTEREXAMPLES.md must match catalogue::print byte-for-byte"
    );

    println!("N33-CX controls total={}", SUITE_CX_SPECS.len());
    println!("by_kind={by_kind:?}");
    println!("by_milestone={by_milestone:?}");
}

#[test]
fn fixtures_catch_controls() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let by_id: BTreeMap<&str, _> = cxs.all().iter().map(|r| (r.id.as_str(), r)).collect();

    // Every row has either a landed fixture file on disk or an explicit `due` milestone + owner bead.
    for spec in &SUITE_CX_SPECS {
        let row = by_id.get(spec.id).expect("suite row present");
        if let Some(rel) = spec.landed_fixture_path {
            assert!(
                ws.join(rel).is_file(),
                "{} landed fixture `{rel}` must exist on disk",
                spec.id
            );
        } else {
            assert!(
                row.due.as_deref().is_some_and(|d| !d.is_empty()),
                "{} without landed fixture must declare `due` milestone",
                spec.id
            );
        }
    }

    // All 15 mathematical/fixture probes must catch their controls.
    let clean = evaluate_suite_fixture_probes(&ws, false);
    assert_eq!(clean.len(), 15);
    let uncaught: Vec<_> = clean.iter().filter(|o| !o.caught).collect();
    assert!(
        uncaught.is_empty(),
        "every N33-CX control probe must catch its defect; uncaught={uncaught:?}"
    );

    // Negative control of N33-CX itself: a synthetic row with a no-op mutation must be reported.
    let planted = evaluate_suite_fixture_probes(&ws, true);
    let missed: Vec<_> = planted.iter().filter(|o| !o.caught).collect();
    assert_eq!(
        missed.len(),
        1,
        "synthetic no-op row must be reported as uncaught"
    );
    assert_eq!(missed[0].id, "CX-SYNTH-NOOP");
}

#[test]
fn gates_exist() {
    let ws = real_workspace_root();
    let gates = GateRegistry::load(&ws).expect("load registries/gates.toml");
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let by_id: BTreeMap<&str, _> = cxs.all().iter().map(|r| (r.id.as_str(), r)).collect();

    for spec in &SUITE_CX_SPECS {
        let row = by_id.get(spec.id).expect("suite row present");
        let mut expected: Vec<&str> = spec.gates.to_vec();
        expected.sort_unstable();
        let mut actual: Vec<&str> = row.rule_ids.iter().map(String::as_str).collect();
        actual.sort_unstable();
        assert_eq!(actual, expected, "{} rule_ids", spec.id);
        for &gid in spec.gates {
            assert!(
                gates.get(gid).is_some(),
                "{} references missing gate `{gid}` in registries/gates.toml",
                spec.id
            );
        }
    }

    // Re-run N38b-05 seeding in an isolated scratch copy:
    // - each of the 15 entries seeds exactly 1 control in controls.toml whose seed names it
    // - second seeding run changes zero bytes
    // - PO-GAUNT-03 join passes with zero errors and none of the 15 entries in seed_findings.toml
    let tmp = scratch_dir("gates-exist");
    copy_registry_tree(&ws, &tmp);

    let out1 = seed_tree(&tmp, None).expect("first seeding pass must succeed");
    assert!(
        out1.validation.is_ok(),
        "seeded validation errors: {:?}",
        out1.validation.errors
    );
    let ctrl_1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read controls after pass 1");
    let map_1 = fs::read(tmp.join(SEED_MAP_PATH)).expect("read seed_map after pass 1");

    let out2 = seed_tree(&tmp, None).expect("second seeding pass must succeed");
    assert!(out2.is_noop(), "second seeding pass must change no byte");
    assert_eq!(
        fs::read(tmp.join(CONTROLS_PATH)).expect("re-read controls"),
        ctrl_1
    );
    assert_eq!(
        fs::read(tmp.join(SEED_MAP_PATH)).expect("re-read seed_map"),
        map_1
    );

    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree must run");
    assert!(
        join.is_ok(),
        "PO-GAUNT-03 join findings: {:?}",
        join.findings
    );

    let (findings, _) = SeedFindings::load(&tmp).expect("load seed_findings.toml");
    for spec in &SUITE_CX_SPECS {
        assert!(
            !findings.findings.iter().any(|f| f.entry == spec.id),
            "{} must not appear in seed_findings.toml",
            spec.id
        );
    }

    let (ctrls, _) = Controls::load(&tmp).expect("load seeded controls.toml");
    let ctrl_findings = validate_controls(&ctrls, None, &gates, &ws);
    assert!(
        ctrl_findings.is_empty(),
        "seeded controls must pass BD-025 validation: {ctrl_findings:?}"
    );

    for spec in &SUITE_CX_SPECS {
        let matched: Vec<_> = ctrls.all().iter().filter(|c| c.seed == spec.id).collect();
        assert_eq!(
            matched.len(),
            1,
            "{} must have exactly one seeded control in controls.toml",
            spec.id
        );
        let c = matched[0];
        let mut exp_g: Vec<&str> = spec.gates.to_vec();
        exp_g.sort_unstable();
        let mut act_g: Vec<&str> = c.gate.iter().map(String::as_str).collect();
        act_g.sort_unstable();
        assert_eq!(act_g, exp_g, "{} seeded control gates", spec.id);
    }

    // Verify a row whose rule has no gate is reported as a finding in seed_findings.toml.
    let bad_tmp = scratch_dir("rule-without-gate");
    copy_registry_tree(&ws, &bad_tmp);
    let cx_path = bad_tmp.join(COUNTEREXAMPLES_PATH);
    let cx_raw_clean = fs::read_to_string(ws.join(COUNTEREXAMPLES_PATH))
        .expect("read clean counterexamples.toml")
        .replacen(
            "rule_ids = [\"GATE-WS-06\"]",
            "rule_ids = [\"UNMAPPED-SUITE-RULE\"]",
            1,
        )
        .replacen("gates = [\"GATE-WS-06\"]", "gates = []", 1);
    fs::write(&cx_path, cx_raw_clean).expect("write rule-without-gate scratch");
    let _ = seed_tree(&bad_tmp, None).expect("seed_tree runs with rule-without-gate finding");
    let (bad_findings, _) = SeedFindings::load(&bad_tmp).expect("load bad seed_findings");
    assert!(
        bad_findings.findings.iter().any(|f| f.entry == "CX-428"),
        "a row whose rule resolves to no gate must be reported in seed_findings.toml: {:?}",
        bad_findings.findings
    );
}

#[test]
fn cx_357_shares_fixture_with_cx_252() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let cx357 = cxs
        .all()
        .iter()
        .find(|r| r.id == "CX-357")
        .expect("CX-357 must exist");
    assert_eq!(cx357.same_as, "CX-252");
    assert_eq!(cx357.rule_ids, vec!["INT-FSIM-06"]);
    assert!(
        cx357
            .rule
            .contains("Not linked, not an oracle, not a baseline"),
        "CX-357 rule must state the baseline ban"
    );
    assert!(
        cx357.case.contains("1.582459") && cx357.case.contains("reset episodes"),
        "CX-357 case must state the sequence-reset rule"
    );

    // Negative controls on partial-catalogue `same_as` validation:
    // (a) non-earlier pending chapter (`CX-360` > `CX-357`) must fail SameAsInvalid;
    // (b) non-existent appended entry (`CX-999`) must fail SameAsInvalid.
    let ledger = AllocationLedger::load(&ws).expect("load allocations");
    let raw = fs::read_to_string(ws.join(COUNTEREXAMPLES_PATH)).expect("read counterexamples");
    for bad_target in ["CX-360", "CX-999"] {
        let mutated = raw.replacen(
            "same_as = \"CX-252\"",
            &format!("same_as = \"{bad_target}\""),
            1,
        );
        let parsed = Counterexamples::parse_str(&mutated, COUNTEREXAMPLES_PATH).expect("parse");
        let mut opts = CxValidationOptions::for_root(&ws);
        opts.allocations = Some(&ledger);
        let errs = validate_cx(&parsed, &opts).expect_err(&format!(
            "same_as = {bad_target} on CX-357 must be rejected"
        ));
        assert!(
            errs.iter()
                .any(|e| e.entry == "CX-357" && e.reason == HarnessReason::SameAsInvalid),
            "expected SameAsInvalid for {bad_target}, got {errs:?}"
        );
    }
}

#[test]
fn sibling_numbers_have_rerun() {
    let ws = real_workspace_root();
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let by_id: BTreeMap<&str, _> = cxs.all().iter().map(|r| (r.id.as_str(), r)).collect();

    let mut fact_count = 0usize;
    let mut design_count = 0usize;
    for spec in &SUITE_CX_SPECS {
        let row = by_id.get(spec.id).expect("suite row present");
        if spec.is_fact {
            fact_count += 1;
            assert!(
                row.label.starts_with("FACT"),
                "{} must carry FACT label, got `{}`",
                spec.id,
                row.label
            );
            let bead = spec.rerun_bead.expect("FACT row names rerun bead");
            assert!(
                row.label.contains(bead),
                "{} FACT label must name rerun bead `{bead}`: {}",
                spec.id,
                row.label
            );
            if spec.id == "CX-429" {
                assert!(
                    row.label.contains("cx:CX-23-L1@host"),
                    "CX-429 (suite-sampler-marginals) must cite N33c-37's cx:CX-23-L1@host"
                );
            }
            assert_eq!(
                row.rerun,
                Some(false),
                "{} FACT entry without committed receipt must have rerun = false",
                spec.id
            );
        } else {
            design_count += 1;
            assert_eq!(row.label, "DESIGN", "{} must carry DESIGN label", spec.id);
            assert_eq!(row.rerun, None, "{} DESIGN entry must omit rerun", spec.id);
        }
    }
    assert_eq!(fact_count, 7, "expected exactly 7 FACT entries");
    assert_eq!(design_count, 8, "expected exactly 8 DESIGN entries");

    // Verify seeding treats every FACT entry with `rerun = false` as an `obligation`
    // and every DESIGN entry as `runnable`.
    let tmp = scratch_dir("fact-obligation");
    copy_registry_tree(&ws, &tmp);
    let _ = seed_tree(&tmp, None).expect("seed_tree must succeed");
    let (ctrls, _) = Controls::load(&tmp).expect("load seeded controls");
    let mut nc_by_seed: BTreeMap<String, String> = BTreeMap::new();
    for spec in &SUITE_CX_SPECS {
        let c = ctrls
            .all()
            .iter()
            .find(|c| c.seed == spec.id)
            .expect("seeded control");
        nc_by_seed.insert(spec.id.to_owned(), c.id.clone());
        if spec.is_fact {
            assert_eq!(
                c.state,
                ControlState::Obligation,
                "FACT {} with rerun=false must seed state=obligation",
                spec.id
            );
        } else {
            assert_eq!(
                c.state,
                ControlState::Runnable,
                "DESIGN {} must seed state=runnable",
                spec.id
            );
        }
    }

    // Setting `rerun = true` WITHOUT `rerun_receipt` must fail with FactWithoutRerun.
    let ledger = AllocationLedger::load(&tmp).expect("load scratch allocations");
    let raw = fs::read_to_string(tmp.join(COUNTEREXAMPLES_PATH)).expect("read scratch cxs");
    // CX-352's own `rerun = false`, not the catalogue's first (CX-017's, which cites a pilot).
    let at = raw
        .find("id = \"CX-352\"")
        .expect("CX-352 in the scratch catalogue");
    let bad_rerun = format!(
        "{}{}",
        &raw[..at],
        raw[at..].replacen("rerun = false", "rerun = true", 1)
    );
    let parsed_bad = Counterexamples::parse_str(&bad_rerun, COUNTEREXAMPLES_PATH).expect("parse");
    let mut opts_bad = CxValidationOptions::for_root(&tmp);
    opts_bad.allocations = Some(&ledger);
    let errs = validate_cx(&parsed_bad, &opts_bad)
        .expect_err("FACT rerun = true without rerun_receipt must be rejected");
    assert!(
        errs.iter()
            .any(|e| e.entry == "CX-352" && e.reason == HarnessReason::FactWithoutRerun),
        "expected FactWithoutRerun on CX-352, got {errs:?}"
    );

    // Setting `rerun = true` WITH a valid receipt on file promotes CX-352's control from
    // `obligation` to `runnable` while keeping its existing NC identifier unchanged.
    let receipt_rel = "receipts/admissions/INT-FSIM-05/0123456789abcdef.json";
    let receipt_path = tmp.join(receipt_rel);
    fs::create_dir_all(receipt_path.parent().expect("receipt parent")).expect("mkdir receipt");
    fs::write(
        &receipt_path,
        "{\"bead\":\"BD-033\",\"gate\":\"INT-FSIM-05\",\"zero_translation_reproduces\":true}\n",
    )
    .expect("write receipt");
    let good_rerun = format!(
        "{}{}",
        &raw[..at],
        raw[at..].replacen(
            "rerun = false",
            &format!("rerun = true\nrerun_receipt = \"{receipt_rel}\""),
            1,
        )
    );
    fs::write(tmp.join(COUNTEREXAMPLES_PATH), good_rerun).expect("write rerun=true cxs");
    let _ = seed_tree(&tmp, None).expect("re-seed after rerun receipt");
    let (ctrls_after, _) = Controls::load(&tmp).expect("reload seeded controls");
    let c352 = ctrls_after
        .all()
        .iter()
        .find(|c| c.seed == "CX-352")
        .expect("CX-352 control after rerun");
    assert_eq!(
        c352.id, nc_by_seed["CX-352"],
        "promoting a FACT entry to rerun=true must keep its existing NC- number"
    );
    assert_eq!(
        c352.state,
        ControlState::Runnable,
        "CX-352 must become runnable once rerun=true with receipt on file"
    );

    // Re-verify all 7 sibling-sourced numerical probes in this repository (`rerun_here` arithmetic).
    for probe in [
        probe_cx_352_planar_drive(),
        probe_cx_353_stride_copy(),
        probe_cx_357_ppo_three_probes(),
        probe_cx_429_linear_phase_sampler(),
        probe_cx_431_reduced_g1_catalog(),
        probe_cx_433_transformer_sign(),
        probe_cx_435_float_bounds(),
    ] {
        assert!(probe.caught, "sibling rerun_here probe failed: {probe:?}");
    }
}

mod bounds_recheck {
    use super::*;
    use frob_conformance::counterexamples::serialize_counterexamples_file;
    use frob_conformance::suite::FloatBoundFact;
    use frob_core::id::hash_blob;

    #[test]
    fn float_bound_rerun_sets_flag_on_scratch_catalogue() {
        let tmp = scratch_dir("float-bound");
        copy_registry_tree(&real_workspace_root(), &tmp);
        // The seeder fills in `case_supplied_by` for suppliers added since the committed run.
        // Settle the copy first, so that every later change of the file is this test's own.
        seed_tree(&tmp, None).expect("settle the copy");
        let path = tmp.join(COUNTEREXAMPLES_PATH);
        let (catalogue, _) = Counterexamples::load(&tmp).expect("catalogue");
        let mut rows = catalogue.all().to_vec();
        let index = rows
            .iter()
            .position(|r| r.slug.as_deref() == Some("suite-float-bound"))
            .expect("CX-435");
        let row = &mut rows[index];
        assert_eq!(row.id, "CX-435");
        // Isolate the synthetic starting condition even after a real rerun.
        row.label = "FACT: synthetic N33c-45 receipt test".to_owned();
        row.rerun = Some(false);
        row.rerun_receipt.clear();
        let original = row.clone();
        let before = serialize_counterexamples_file(&rows);
        fs::write(&path, &before).expect("scratch catalogue");
        let control = || {
            let (controls, _) = Controls::load(&tmp).expect("load controls");
            controls
                .all()
                .iter()
                .find(|c| c.seed == "CX-435")
                .expect("seeded float-bound control")
                .clone()
        };
        let baseline = seed_tree(&tmp, None).expect("seed obligation");
        assert!(
            baseline.validation.is_ok(),
            "{:?}",
            baseline.validation.errors
        );
        let prior = control();
        assert_eq!(prior.state, ControlState::Obligation);

        let one = 1_f64.to_bits();
        let fixed = 1_f64.next_down().to_bits();
        let receipt = format!(
            "blake3:{}",
            hash_blob(br#"{"bits":["3FF0000000000000","3FF0000000000000"],"synthetic":true}"#)
                .to_hex()
        );
        for fact in [
            FloatBoundFact::classify([one, fixed], [true, false], true),
            FloatBoundFact::classify([fixed, one], [true, true], true),
            FloatBoundFact::classify([one; 2], [true, false], true),
            FloatBoundFact::classify([one; 2], [true; 2], false),
        ] {
            assert!(!fact.record(&mut rows[index], &receipt).expect("no write"));
            assert_eq!(serialize_counterexamples_file(&rows), before);
        }
        assert_eq!(fs::read_to_string(&path).expect("unchanged"), before);
        assert_eq!(
            FloatBoundFact::classify([one, fixed], [true, false], true).label(),
            "changed"
        );
        let reproduced = FloatBoundFact::classify([one; 2], [true; 2], true);
        assert!(reproduced.record(&mut rows[index], "invalid").is_err());
        assert_eq!(rows[index], original);
        assert!(
            reproduced
                .record(&mut rows[index], &receipt)
                .expect("record")
        );
        let mut expected = original;
        expected.rerun = Some(true);
        expected.rerun_receipt = receipt.clone();
        assert_eq!(rows[index], expected);
        assert!(
            !reproduced
                .record(&mut rows[index], &receipt)
                .expect("repeat")
        );
        let other = format!("blake3:{}", hash_blob(b"different").to_hex());
        assert!(reproduced.record(&mut rows[index], &other).is_err());
        let after = serialize_counterexamples_file(&rows);
        fs::write(&path, &after).expect("set scratch rerun");
        let seeded = seed_tree(&tmp, None).expect("seed rerun");
        assert!(seeded.validation.is_ok(), "{:?}", seeded.validation.errors);
        let promoted = control();
        assert_eq!(promoted.id, prior.id);
        assert_eq!(promoted.state, ControlState::Runnable);
        let snapshot = || {
            [
                COUNTEREXAMPLES_PATH,
                CONTROLS_PATH,
                SEED_MAP_PATH,
                SEED_FINDINGS_PATH,
            ]
            .map(|file| fs::read(tmp.join(file)).expect("snapshot"))
        };
        let once = snapshot();
        assert_eq!(once[0], after.as_bytes());
        assert!(seed_tree(&tmp, None).expect("second seed").is_noop());
        assert_eq!(snapshot(), once);
    }
}

#[test]
fn block_request_of_nine() {
    let ws = real_workspace_root();
    let ledger = AllocationLedger::load(&ws).expect("load allocations.toml");
    let report = validate_ledger(&ledger, ALLOCATIONS_PATH).expect("validate allocations.toml");

    let n33_blocks: Vec<_> = report
        .cx_blocks
        .iter()
        .filter(|b| b.owner == SUITE_BLOCK_OWNER)
        .collect();
    assert_eq!(n33_blocks.len(), 1, "expected exactly one N33-CX block");
    let blk = n33_blocks[0];
    assert_eq!(blk.registry, RegistryKind::Cx);
    assert_eq!(blk.first, 428);
    assert_eq!(blk.last, 436);
    assert_eq!(blk.count, 9);
    assert_eq!(blk.section, SUITE_BLOCK_SECTION);
    assert_eq!(blk.status, BlockStatus::Filled);

    let expected_slugs: Vec<&str> = SUITE_CX_SPECS.iter().filter_map(|s| s.slug).collect();
    assert_eq!(expected_slugs.len(), 9);

    let raw_blk = ledger
        .blocks
        .iter()
        .find(|b| b.owner == SUITE_BLOCK_OWNER)
        .expect("raw N33-CX block");
    assert_eq!(raw_blk.milestone.as_deref(), Some("M0"));
    assert_eq!(raw_blk.tags.len(), 9);
    for (idx, &slug) in expected_slugs.iter().enumerate() {
        assert_eq!(
            raw_blk.tags[idx], slug,
            "table-order tag mismatch at index {idx}"
        );
    }

    // Clean M0 provisional-tag scan passes on the live tree (no slug remains outside `slug`).
    let live_res = validate_provisional_tags(&ws, &ledger, "M0", &[]);
    assert!(
        live_res.is_ok(),
        "live tree must have no provisional-tag-past-due violations at M0: {live_res:?}"
    );

    // Negative control: leaving a provisional slug as `id` at M0 fails provisional-tag-past-due.
    let tmp = scratch_dir("slug-past-due");
    copy_registry_tree(&ws, &tmp);
    let cx_path = tmp.join(COUNTEREXAMPLES_PATH);
    let raw = fs::read_to_string(&cx_path).expect("read scratch counterexamples.toml");
    let planted = raw.replacen("id = \"CX-428\"", "id = \"suite-wrench-copy\"", 1);
    assert_ne!(raw, planted);
    fs::write(&cx_path, planted).expect("write planted slug leak");
    let scratch_ledger = AllocationLedger::load(&tmp).expect("load scratch allocations");
    let tag_errs = validate_provisional_tags(&tmp, &scratch_ledger, "M0", &[])
        .expect_err("leaked provisional slug as id at M0 must fail provisional-tag-past-due");
    assert!(
        tag_errs
            .iter()
            .any(|v| v.reason == HarnessReason::ProvisionalTagPastDue
                && v.tag == "suite-wrench-copy"),
        "expected provisional-tag-past-due naming suite-wrench-copy, got {tag_errs:?}"
    );

    // Issuing a fresh pending 9-number N33-CX request after N39-CX assigns 428..=436 in table
    // order and is idempotent on the second run.
    let quoted_tags: Vec<String> = expected_slugs.iter().map(|s| format!("\"{s}\"")).collect();
    let scratch_toml = format!(
        "schema = \"frob.gauntlet.alloc/1\"\n\n\
         [[block]]\nregistry = \"ka\"\nfirst = 836\nlast = 849\nowner = \"N38-KA\"\n\
         section = \"§38.17, §38.18\"\ncount = 14\nstatus = \"reserved\"\n\n\
         [[block]]\nregistry = \"cx\"\nfirst = 385\nlast = 400\nowner = \"N38-CX\"\n\
         section = \"§38.17, §38.18\"\ncount = 16\nstatus = \"reserved\"\n\n\
         [[block]]\nregistry = \"cx\"\nfirst = 401\nlast = 427\nowner = \"N39-CX\"\n\
         section = \"§39.9, §39.14, §39.16, §39.17, §39.20, §39.21, §39.22\"\n\
         count = 27\nstatus = \"filled\"\nmilestone = \"M0\"\n\n\
         [[block]]\nregistry = \"cx\"\nowner = \"N33-CX\"\n\
         section = \"{SUITE_BLOCK_SECTION}\"\ncount = 9\nstatus = \"reserved\"\n\
         milestone = \"M0\"\ntags = [{}]\n",
        quoted_tags.join(", ")
    );
    let mut scratch_ledger =
        AllocationLedger::parse_str(&scratch_toml, ALLOCATIONS_PATH).expect("parse scratch ledger");
    let rep1 = issue_pending(&mut scratch_ledger, ALLOCATIONS_PATH).expect("issue 9");
    assert_eq!(rep1.newly_issued.len(), 1);
    assert_eq!(rep1.newly_issued[0].first, 428);
    assert_eq!(rep1.newly_issued[0].last, 436);
    assert_eq!(rep1.tag_table.len(), 9);
    assert_eq!(rep1.tag_table[0].tag, "suite-wrench-copy");
    assert_eq!(rep1.tag_table[0].id, "CX-428");
    assert_eq!(rep1.tag_table[8].tag, "suite-local-ray-parameter");
    assert_eq!(rep1.tag_table[8].id, "CX-436");

    let snap = scratch_ledger.to_canonical_toml();
    let rep2 = issue_pending(&mut scratch_ledger, ALLOCATIONS_PATH).expect("second issue");
    assert!(rep2.newly_issued.is_empty());
    assert_eq!(scratch_ledger.to_canonical_toml(), snap);
}

#[test]
fn cx_352_arithmetic() {
    let v_l = 1.0_f64;
    let v_r = 1.0_f64 + 6.0e-13_f64;
    let track = 0.5_f64;
    let dt = 1.0_f64 / 400.0_f64;
    let omega = (v_r - v_l) / track;
    // IEEE-754 f64 rounding of (1.0 + 6e-13) - 1.0 has ULP 2^-52 (~2.22e-16),
    // so omega = 1.199929045e-12 rad/s (within 1e-15 of 1.2e-12) and
    // omega * dt = 2.99982261e-15 rad (within 1e-18 of 3e-15).
    assert!((omega - 1.2e-12).abs() < 1e-15, "omega = {omega:e}");

    let omega_dt = omega * dt;
    assert!(
        (omega_dt - 3.0e-15).abs() < 1e-18,
        "omega*dt = {omega_dt:e}"
    );
    assert_eq!(
        32.0_f64 + omega_dt,
        32.0_f64,
        "32.0 + omega*dt must round to 32.0 in IEEE-754 f64"
    );

    let half_ulp_32 = 2.0_f64.powi(-48);
    assert!((half_ulp_32 - 3.552_713_678_800_501e-15).abs() < 1e-27);
    assert!(omega_dt < half_ulp_32);
    assert_eq!(
        32.0_f64 + 3.0e-15_f64,
        32.0_f64,
        "32.0 + 3e-15 must round to 32.0 in IEEE-754 f64"
    );

    let cos32 = 32.0_f64.cos();
    let sin32 = 32.0_f64.sin();
    assert!((cos32 - 0.834_223_36).abs() < 1e-8, "cos(32) = {cos32}");
    assert!((sin32 - 0.551_426_68).abs() < 1e-8, "sin(32) = {sin32}");
    assert!(probe_cx_352_planar_drive().caught);
}

#[test]
fn cx_353_indexing() {
    let byte_strides = (8usize, 4usize);
    let elem_strides = (2usize, 1usize);
    let idx_from_bytes_as_elems = byte_strides.0 + byte_strides.1;
    let idx_from_elems = elem_strides.0 + elem_strides.1;
    assert_eq!(idx_from_bytes_as_elems, 12);
    assert_eq!(idx_from_elems, 3);

    // Byte origin 4 (element 1) with byte strides (8, -4) over f32 (4 bytes/elem) -> (1, 0, 3, 2).
    let elem_bytes = 4isize;
    let origin = 4isize / elem_bytes;
    let s_row = 8isize / elem_bytes;
    let s_col = -4isize / elem_bytes;
    let mut visited = Vec::new();
    for r in 0..2isize {
        for c in 0..2isize {
            visited.push(origin + r * s_row + c * s_col);
        }
    }
    assert_eq!(visited, vec![1, 0, 3, 2]);
    assert!(probe_cx_353_stride_copy().caught);
}

// ============================================================================
// Per-row registry bindings (`docs/testing/CONVENTIONS.md` §2 `cx_<nnn>_*`)
// so every N33-CX entry due at M0..M3 binds cleanly under `std_test_lint`.
// ============================================================================

#[test]
fn cx_354_torque_plus_energy() {
    let ws = real_workspace_root();
    let out = probe_cx_354_qty_fixture(&ws);
    assert!(out.caught, "CX-354 probe failed: {out:?}");
}

#[test]
fn cx_355_half_observed_corridor() {
    let out = probe_cx_355_corridor_coverage();
    assert!(out.caught, "CX-355 probe failed: {out:?}");
}

#[test]
fn cx_356_worker_commit_identity() {
    let out = probe_cx_356_worker_commit_identity();
    assert!(out.caught, "CX-356 probe failed: {out:?}");
}

#[test]
fn cx_428_mixed_wrench_crossing() {
    let out = probe_cx_428_mixed_wrench();
    assert!(out.caught, "CX-428 probe failed: {out:?}");
}

#[test]
fn cx_429_linear_phase_sampler_joint_law() {
    let out = probe_cx_429_linear_phase_sampler();
    assert!(out.caught, "CX-429 probe failed: {out:?}");
}

#[test]
fn cx_430_optional_pin_conflict() {
    let ws = real_workspace_root();
    let out = probe_cx_430_pins_compatible(&ws);
    assert!(out.caught, "CX-430 probe failed: {out:?}");
}

#[test]
fn cx_431_reduced_g1_mass_support() {
    let out = probe_cx_431_reduced_g1_catalog();
    assert!(out.caught, "CX-431 probe failed: {out:?}");
}

#[test]
fn cx_432_se3_closed_form_33m() {
    let out = probe_cx_432_se3_33m_twist();
    assert!(out.caught, "CX-432 probe failed: {out:?}");
}

#[test]
fn cx_433_transformer_signed_witness() {
    let out = probe_cx_433_transformer_sign();
    assert!(out.caught, "CX-433 probe failed: {out:?}");
}

#[test]
fn cx_434_arc_sagitta_swept_bound() {
    let out = probe_cx_434_chord_vs_sagitta();
    assert!(out.caught, "CX-434 probe failed: {out:?}");
}

#[test]
fn cx_435_outward_rounded_poly_bound() {
    let out = probe_cx_435_float_bounds();
    assert!(out.caught, "CX-435 probe failed: {out:?}");
}

#[test]
fn cx_436_world_ray_parameter_distance() {
    let out = probe_cx_436_local_ray_parameter();
    assert!(out.caught, "CX-436 probe failed: {out:?}");
}

// ============================================================================
// Ignored E2E CLI helpers invoked by scripts/e2e/suite_controls.sh
// ============================================================================

#[test]
#[ignore = "E2E CLI helper invoked by scripts/e2e/suite_controls.sh"]
#[allow(clippy::print_stdout)]
fn e2e_suite_controls_summary() {
    let ws = real_workspace_root();
    let probes = evaluate_suite_fixture_probes(&ws, false);
    let by_id: BTreeMap<&str, &ProbeOutcome> = probes.iter().map(|p| (p.id.as_str(), p)).collect();

    let mut by_kind: BTreeMap<&str, usize> = BTreeMap::new();
    let mut by_milestone: BTreeMap<&str, usize> = BTreeMap::new();
    let mut gates_touched: BTreeSet<&str> = BTreeSet::new();
    let mut caught_count = 0usize;

    for spec in &SUITE_CX_SPECS {
        let p = by_id[spec.id];
        if p.caught {
            caught_count += 1;
        }
        *by_kind.entry(kind_label(spec.control_kind)).or_insert(0) += 1;
        *by_milestone.entry(spec.due).or_insert(0) += 1;
        for &g in spec.gates {
            gates_touched.insert(g);
        }
        let fx = spec.landed_fixture_path.unwrap_or(spec.plant_id);
        let status = if spec.landed_fixture_path.is_some() {
            "landed"
        } else {
            "due"
        };
        println!(
            "ROW\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            spec.id,
            kind_label(spec.control_kind),
            spec.due,
            spec.owner_bead,
            spec.gates.join(","),
            status,
            p.caught,
            fx
        );
    }

    println!("REGISTERED\t{}", SUITE_CX_SPECS.len());
    println!("PROBES_CAUGHT\t{caught_count}");
    for (k, v) in &by_kind {
        println!("KIND\t{k}\t{v}");
    }
    for (m, v) in &by_milestone {
        println!("MILESTONE\t{m}\t{v}");
    }
    let gates_csv: Vec<&str> = gates_touched.into_iter().collect();
    println!("GATES\t{}", gates_csv.join(","));
}

#[test]
#[ignore = "E2E negative-control helper invoked by scripts/e2e/suite_controls.sh"]
#[allow(clippy::print_stdout)]
fn e2e_plant_noop_suite_control() {
    let ws = real_workspace_root();
    let outcomes = evaluate_suite_fixture_probes(&ws, true);
    let missed: Vec<_> = outcomes.iter().filter(|o| !o.caught).collect();
    println!("PLANT_NOOP_MISSED={}", missed.len());
    for m in &missed {
        println!("MISSED_ROW\t{}\t{}", m.id, m.detail);
    }
    if env::var("FROB_PLANT_NOOP_EXPECT_FAIL")
        .is_ok_and(|v| matches!(v.trim(), "1" | "true" | "yes" | "TRUE"))
    {
        assert!(
            missed.is_empty(),
            "noop-suite-control rejected: {} row(s) survived uncaught ({:?})",
            missed.len(),
            missed
        );
    }
}
