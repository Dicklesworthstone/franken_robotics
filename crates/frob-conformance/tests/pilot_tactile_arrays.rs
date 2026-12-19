#![deny(unsafe_code)]

//! In-workspace oracle re-derivation and negative-control tests for the tactile-arrays
//! analytic Hertz indentation pilot (`N20a-18`, `WP-74`, `BD-418`, §20.5, `KILL-TAXEL`, `KA-523`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::pilots::tactile_arrays::{
    HertzFixture, KA_523_F32_REL_TOL, KA_523_F64_REL_TOL, TACTILE_COST_LIMIT,
    TACTILE_FALLBACK_MODEL, TACTILE_KILL_GATE, TACTILE_NOT_DUE_REASON, TactileArrayVerdict,
    TactileDecisionInput, TaxelPlacement, TaxelSamplingMode, clipped_load_closed_form_n,
    decide_tactile_arrays, evaluate_taxel_grid, hertz_peak_pressure_pa, numeric_clipped_load_n,
    numeric_disc_total_load_n, saturation_radius_m,
};
use frob_conformance::pilots::{PILOTS_PATH, PilotStatus, WorkspacePackages, fundable_bead_at};
use frob_conformance::reasons::HarnessReason;

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

fn scratch_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "frob_n20a18_{tag}_{}_{seq}_{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

/// Planted defect selected by the e2e script's `--verify-plants` run (`FROB_PILOT_PLANT`). The
/// named mutant then replaces the honest model in the truth checks below, which must fail.
fn planted(name: &str) -> bool {
    std::env::var("FROB_PILOT_PLANT").is_ok_and(|plant| plant == name)
}

#[test]
fn hertz_total_load() {
    let fixture = HertzFixture::default();
    let total = numeric_disc_total_load_n(&fixture);
    assert!(
        (total - fixture.load_n).abs() < 1.0e-9,
        "numeric integration of p over disc expected 10 N within 1e-9, got {total}"
    );

    // Also verify all 6 taxel placements (d = 1 mm, 2 mm x centre, edge, corner) satisfy KA-523 (1e-12),
    // centre-of-pressure (< d/10), and proportional shear sum == Q.
    let sampling = if planted("centre-sampling-taxel") {
        TaxelSamplingMode::CentreSampleMutant
    } else {
        TaxelSamplingMode::IntegratedFootprint
    };
    for pitch_m in [0.001, 0.002] {
        for placement in TaxelPlacement::ALL {
            let rep = evaluate_taxel_grid(&fixture, pitch_m, placement, false, 3.0, sampling);
            assert!(
                rep.rel_err_vs_p < KA_523_F64_REL_TOL,
                "pitch={pitch_m} placement={placement:?} rel_err={} >= 1e-12",
                rep.rel_err_vs_p
            );
            assert!(
                rep.cop_err_m < pitch_m / 10.0,
                "pitch={pitch_m} placement={placement:?} cop_err={} >= d/10",
                rep.cop_err_m
            );
            assert!(
                (rep.shear_sum_n - 3.0).abs() / 3.0 < KA_523_F64_REL_TOL,
                "pitch={pitch_m} placement={placement:?} shear_sum={}",
                rep.shear_sum_n
            );
        }
    }
}

#[test]
fn hertz_peak_pressure() {
    let fixture = HertzFixture::default();
    let p0_kpa = hertz_peak_pressure_pa(&fixture) / 1000.0;
    assert!(
        (p0_kpa - 298.415_518_297).abs() < 1.0e-5,
        "expected p_0 = 298.4 kPa, got {p0_kpa}"
    );
}

#[test]
fn saturation_radius() {
    let fixture = HertzFixture::default();
    let rho_s_mm = saturation_radius_m(&fixture) * 1000.0;
    assert!(
        (rho_s_mm - 2.968_698_94).abs() < 1.0e-4,
        "expected rho_s = 2.969 mm, got {rho_s_mm}"
    );
}

#[test]
fn clipped_load_closed_form() {
    let fixture = HertzFixture::default();
    let closed = clipped_load_closed_form_n(&fixture);
    let numeric = numeric_clipped_load_n(&fixture);
    assert!(
        (closed - numeric).abs() < 1.0e-9,
        "closed form {closed} vs numeric {numeric} exceeded 1e-9"
    );
    assert!(
        (closed - 1.452_108_95).abs() < 1.0e-3,
        "expected Delta P = 1.452 N, got {closed}"
    );

    // Check saturated taxel grid reproduces P - Delta P across placements.
    let expected_sum = fixture.load_n - closed;
    for pitch_m in [0.001, 0.002] {
        for placement in TaxelPlacement::ALL {
            let rep = evaluate_taxel_grid(
                &fixture,
                pitch_m,
                placement,
                true,
                0.0,
                TaxelSamplingMode::IntegratedFootprint,
            );
            assert!(
                (rep.normal_sum_n - expected_sum).abs() / fixture.load_n < KA_523_F64_REL_TOL,
                "pitch={pitch_m} placement={placement:?} sat sum={} vs {expected_sum}",
                rep.normal_sum_n
            );
        }
    }
}

#[test]
fn centre_sampling_mutant_fails() {
    let fixture = HertzFixture::default();
    // At d = 2 mm: centre = 0.8705 P, edge = 0.992 P, corner = 1.031 P; all fail KA-523.
    let expected_2mm = [
        (TaxelPlacement::Centre, 0.8705),
        (TaxelPlacement::Edge, 0.992),
        (TaxelPlacement::Corner, 1.031),
    ];
    for (placement, expected_ratio) in expected_2mm {
        let rep = evaluate_taxel_grid(
            &fixture,
            0.002,
            placement,
            false,
            0.0,
            TaxelSamplingMode::CentreSampleMutant,
        );
        let ratio = rep.normal_sum_n / fixture.load_n;
        assert!(
            (ratio - expected_ratio).abs() < 0.002,
            "d=2mm {placement:?}: expected ratio ~{expected_ratio}, got {ratio}"
        );
        assert!(
            rep.rel_err_vs_p > KA_523_F32_REL_TOL.max(KA_523_F64_REL_TOL),
            "centre-sampling mutant must fail resultant check at d=2mm {placement:?}"
        );
    }

    // At d = 1 mm: centre = 0.971 P, edge = 0.984 P, corner = 1.026 P; all fail KA-523 too.
    let expected_1mm = [
        (TaxelPlacement::Centre, 0.971),
        (TaxelPlacement::Edge, 0.984),
        (TaxelPlacement::Corner, 1.026),
    ];
    for (placement, expected_ratio) in expected_1mm {
        let rep = evaluate_taxel_grid(
            &fixture,
            0.001,
            placement,
            false,
            0.0,
            TaxelSamplingMode::CentreSampleMutant,
        );
        let ratio = rep.normal_sum_n / fixture.load_n;
        assert!(
            (ratio - expected_ratio).abs() < 0.002,
            "d=1mm {placement:?}: expected ratio ~{expected_ratio}, got {ratio}"
        );
        assert!(
            rep.rel_err_vs_p > KA_523_F32_REL_TOL.max(KA_523_F64_REL_TOL),
            "centre-sampling mutant must fail resultant check at d=1mm {placement:?}"
        );
    }
}

#[test]
fn not_due_record() {
    let v = decide_tactile_arrays(&TactileDecisionInput {
        registering_task: None,
        taxel_decision_accuracy: 0.99,
        resultant_decision_accuracy: 0.50,
        added_cost_fraction: 0.05,
    });
    assert_eq!(
        v,
        TactileArrayVerdict::Withdrawn {
            reason: TACTILE_NOT_DUE_REASON,
        }
    );
    assert_eq!(v.pilot_status(), PilotStatus::Withdrawn);
    assert_eq!(TACTILE_KILL_GATE, "KILL-TAXEL");
    assert_eq!(TACTILE_FALLBACK_MODEL, "the mask-only model");
}

#[test]
fn falsifier_rule_table() {
    assert_eq!(
        decide_tactile_arrays(&TactileDecisionInput {
            registering_task: Some("TASK-DEXTEROUS-CENTERING".to_owned()),
            taxel_decision_accuracy: 0.94,
            resultant_decision_accuracy: 0.72,
            added_cost_fraction: 0.18,
        }),
        TactileArrayVerdict::Fund
    );
    assert!(matches!(
        decide_tactile_arrays(&TactileDecisionInput {
            registering_task: Some("TASK-DEXTEROUS-CENTERING".to_owned()),
            taxel_decision_accuracy: 0.72,
            resultant_decision_accuracy: 0.72,
            added_cost_fraction: 0.10,
        }),
        TactileArrayVerdict::Fallback { .. }
    ));
    assert!(matches!(
        decide_tactile_arrays(&TactileDecisionInput {
            registering_task: Some("TASK-DEXTEROUS-CENTERING".to_owned()),
            taxel_decision_accuracy: 0.98,
            resultant_decision_accuracy: 0.70,
            added_cost_fraction: TACTILE_COST_LIMIT + 0.01,
        }),
        TactileArrayVerdict::Fallback { .. }
    ));

    // Emit measured oracle values for `scripts/e2e/pilot_tactile_arrays.sh` under `--nocapture`.
    let fx = HertzFixture::default();
    let p0_kpa = hertz_peak_pressure_pa(&fx) / 1000.0;
    let rho_s_mm = saturation_radius_m(&fx) * 1000.0;
    let delta_p_n = clipped_load_closed_form_n(&fx);
    let rep = evaluate_taxel_grid(
        &fx,
        0.002,
        TaxelPlacement::Centre,
        false,
        0.0,
        TaxelSamplingMode::IntegratedFootprint,
    );
    let mut_rep = evaluate_taxel_grid(
        &fx,
        0.002,
        TaxelPlacement::Centre,
        false,
        0.0,
        TaxelSamplingMode::CentreSampleMutant,
    );
    #[allow(clippy::print_stdout)]
    {
        println!(
            "TACTILE_ARRAYS_METRICS {{\"p0_kpa\":{:.6},\"rho_s_mm\":{:.6},\"delta_p_n\":{:.6},\"honest_sum_n\":{:.12},\"mutant_centre_2mm_ratio\":{:.6}}}",
            p0_kpa,
            rho_s_mm,
            delta_p_n,
            rep.normal_sum_n,
            mut_rep.normal_sum_n / fx.load_n,
        );
    }
}

#[test]
fn n20a_19_blocked_until_tactile_pilot_registered() {
    let root = workspace_root();
    let ws = WorkspacePackages::load(&root);
    assert_eq!(
        ws.bead_to_package.get("BD-418").map(String::as_str),
        Some("WP-74"),
        "BD-418 tactile epic must resolve to WP-74"
    );
    assert_eq!(
        ws.bead_to_package.get("N20a-19").map(String::as_str),
        Some("WP-74"),
        "N20a-19 (child of BD-418 -> WP-74) must transitively resolve to WP-74"
    );

    let pilots_raw = fs::read_to_string(root.join(PILOTS_PATH)).expect("read pilots.toml");
    if !pilots_raw.contains("docs/pilots/sense-tactile-arrays.md") {
        let bf = fundable_bead_at(&root, "N20a-19").expect("fundable_bead_at N20a-19");
        assert_eq!(bf.work_package.as_deref(), Some("WP-74"));
        assert!(
            !bf.fundable,
            "N20a-19 must not be fundable while no tactile pilot is registered in pilots.toml: {bf:?}"
        );
        assert_eq!(bf.reason, Some(HarnessReason::Missing));
    }
}

#[test]
fn transitive_epic_parent_resolved_without_beads_jsonl_and_with_cycles() {
    let root = workspace_root();
    // 1. Staging-file fallback (no `.beads/issues.jsonl`) resolves 2-hop N20a-19 -> BD-418 -> WP-74.
    let staging_only = scratch_dir("staging_fallback");
    for rel in [
        "docs/delivery/work-packages.plan.tsv",
        "planning/fable/beads/defs/U44/WP-74.md",
        "planning/fable/beads/defs/U38a/BD-418.md",
        "planning/fable/beads/defs/U20a/N20a-19.md",
    ] {
        let dst = staging_only.join(rel);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).expect("mkdir parent");
        }
        fs::copy(root.join(rel), &dst).expect("copy staging file");
    }
    let ws_staging = WorkspacePackages::load(&staging_only);
    assert!(ws_staging.upper_tier_packages.contains_key("WP-74"));
    assert_eq!(
        ws_staging
            .bead_to_package
            .get("N20a-19")
            .map(String::as_str),
        Some("WP-74")
    );

    // 2. `.beads/issues.jsonl` transitive resolution handles both multi-hop epics and cyclic parents.
    let jsonl_scratch = scratch_dir("jsonl_transitive");
    fs::create_dir_all(jsonl_scratch.join(".beads")).expect("mkdir .beads");
    let synthetic_jsonl = concat!(
        "{\"id\":\"frob-wp-74-ajd\",\"external_ref\":\"WP-74\",\"title\":\"WP-74 Frontier\",\"labels\":[\"m6\",\"frontier\",\"moonshot\"],\"dependencies\":[]}\n",
        "{\"id\":\"frob-bd-418-6rd\",\"external_ref\":\"BD-418\",\"title\":\"Epic tactile\",\"labels\":[\"m6\",\"moonshot\"],\"dependencies\":[{\"type\":\"parent-child\",\"depends_on_id\":\"frob-wp-74-ajd\"}]}\n",
        "{\"id\":\"frob-n20a-19-ekqxb\",\"external_ref\":\"N20a-19\",\"title\":\"Tactile arrays\",\"labels\":[\"m6\",\"frontier\"],\"dependencies\":[{\"type\":\"parent-child\",\"depends_on_id\":\"frob-bd-418-6rd\"}]}\n",
        "{\"id\":\"frob-cyc-a\",\"external_ref\":\"CYC-A\",\"title\":\"Cycle A\",\"labels\":[],\"dependencies\":[{\"type\":\"parent-child\",\"depends_on_id\":\"frob-cyc-b\"}]}\n",
        "{\"id\":\"frob-cyc-b\",\"external_ref\":\"CYC-B\",\"title\":\"Cycle B\",\"labels\":[],\"dependencies\":[{\"type\":\"parent-child\",\"depends_on_id\":\"frob-cyc-a\"}]}\n",
    );
    fs::write(jsonl_scratch.join(".beads/issues.jsonl"), synthetic_jsonl)
        .expect("write synthetic issues.jsonl");
    let ws_jsonl = WorkspacePackages::load(&jsonl_scratch);
    assert_eq!(
        ws_jsonl.bead_to_package.get("N20a-19").map(String::as_str),
        Some("WP-74")
    );
    assert_eq!(
        ws_jsonl.bead_to_package.get("BD-418").map(String::as_str),
        Some("WP-74")
    );
    assert!(!ws_jsonl.bead_to_package.contains_key("CYC-A"));
    assert!(!ws_jsonl.bead_to_package.contains_key("CYC-B"));
}
