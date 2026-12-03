#![deny(unsafe_code)]

//! Conformance test target for plan-time docking pilots (`BD-041`, `PILOT-PT-06`,
//! `PILOT-PT-07`, `N41-24`, `GATE-GAUNT-08`, §20.16, §25.15, §25.22, §38.5, C-19, T-23).
//!
//! Calls the standalone standard-library-only `tools/pilots/docking_exact` crate
//! directly so zero arithmetic is duplicated between the session binary and the
//! Gauntlet battery. Under `--features gauntlet-mutations,docking_exact/non-strict-docking-classifier`,
//! `grid_counts` fails reporting 353 admitted cells instead of 344 (`X41-34`).

use std::path::PathBuf;

use docking_exact::{
    CartConstants, DEFAULT_CART_CONSTANTS_PATH, GRID_EPS_STEPS, GRID_U_STEPS, Rat,
    check_manifest_has_no_dependencies, check_source_has_no_float_type,
    classify_cell_with_strictness, classify_grid, classify_grid_with_strictness, compute_cart_rows,
    equality_witness, grid_eps, grid_u, integer_corpus_counts, integrate_cart,
    late_packet_excluded_cells, max_abs_command, nonstrict_control_changed_cells, render_json,
    run_all, third_gain_summary, third_gain_worst_error_for_c, verify_optimal_probe_across_u_grid,
};
use frob_conformance::pilots::{PilotRecord, RerunStatus, load_register, rerun_status_in};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve workspace root")
}

fn default_constants() -> CartConstants {
    let path = repo_root().join(DEFAULT_CART_CONSTANTS_PATH);
    CartConstants::load_from_path(&path).expect("load cart_sill_dock_constants.toml")
}

#[test]
fn grid_counts() {
    let g = classify_grid();
    assert_eq!(g.cells, 561);
    assert_eq!(
        g.admitted, 344,
        "expected 344 strict admitted cells, got {} (non-strict comparator admits 353)",
        g.admitted
    );
    assert_eq!(g.excluded, 217);
    assert_eq!(g.boundary_cells.len(), 9);
}

#[test]
fn late_packet_all_excluded() {
    assert_eq!(late_packet_excluded_cells(), 561);
}

#[test]
fn boundary_cells_are_even_k() {
    let g = classify_grid_with_strictness(true);
    let expected: Vec<(u32, u32)> = (0..=8).map(|m| (2 * m, 16 + m)).collect();
    assert_eq!(g.boundary_cells, expected);
    assert_eq!(g.boundary_cells.len(), 9);
}

#[test]
fn rational_type_reduces() {
    let r = Rat::new(2, 4);
    assert_eq!(r.num(), 1);
    assert_eq!(r.den(), 2);
    assert_eq!(r.to_string(), "1/2");
}

#[test]
fn lip_lever_r60_is_36_exact() {
    let rows = compute_cart_rows(&default_constants());
    assert_eq!(rows.lip_lever_a_sq_mm2, Rat::from_int(1296));
    assert_eq!(rows.lip_lever_a_exact_mm, Some(Rat::from_int(36)));
    assert_eq!(rows.lip_lever_a_mm_str, "36.000");
}

#[test]
fn lip_lever_r75_squared_is_1656() {
    let rows = compute_cart_rows(&default_constants());
    assert_eq!(rows.lip_lever_b_sq_mm2, Rat::from_int(1656));
    assert_eq!(rows.lip_lever_b_mm_str, "40.694");
}

#[test]
fn friction_demand_three_quarters_exact() {
    let rows = compute_cart_rows(&default_constants());
    assert_eq!(rows.friction_demand_a_exact, Some(Rat::new(3, 4)));
    assert_eq!(rows.friction_demand_a_str, "0.7500");
}

#[test]
fn manifest_has_no_dependencies() {
    let manifest = repo_root().join("tools/pilots/docking_exact/Cargo.toml");
    check_manifest_has_no_dependencies(&manifest)
        .expect("tools/pilots/docking_exact/Cargo.toml must have empty dependency tables");
}

#[test]
fn source_has_no_float_type() {
    let src_dir = repo_root().join("tools/pilots/docking_exact/src");
    check_source_has_no_float_type(&src_dir)
        .expect("tools/pilots/docking_exact/src must contain zero floating-point types");
}

#[test]
fn witness_g1() {
    let cmds = [Rat::new(1, 4), Rat::new(1, 2), Rat::new(-3, 4)];
    assert!(max_abs_command(cmds) <= Rat::new(3, 4));
    assert_eq!(
        integrate_cart(Rat::from_int(1), cmds),
        (Rat::one(), Rat::zero())
    );
}

#[test]
fn witness_g2() {
    let cmds = [Rat::new(1, 4), Rat::zero(), Rat::new(-1, 4)];
    assert!(max_abs_command(cmds) <= Rat::new(3, 4));
    assert_eq!(
        integrate_cart(Rat::from_int(2), cmds),
        (Rat::one(), Rat::zero())
    );
}

#[test]
fn probe_tradeoff() {
    let u = Rat::new(3, 4);
    let p_fixed = Rat::new(1, 4);
    let p_opt = (u + Rat::new(1, 2)) / Rat::from_int(2);
    assert_eq!(p_opt, Rat::new(5, 8));
    assert_eq!(p_fixed / Rat::from_int(2), Rat::new(1, 8));
    assert_eq!(p_opt / Rat::from_int(2), Rat::new(5, 16));
    assert!(verify_optimal_probe_across_u_grid());
}

#[test]
fn equality_reading() {
    let eq = equality_witness();
    assert_eq!(eq.shared_reading, Rat::new(15, 16));
    assert_eq!(eq.u1_g1, Rat::new(-1, 4));
    assert_eq!(eq.u1_g2, Rat::new(-3, 4));
}

#[test]
fn third_gain_worst_error() {
    let summary = third_gain_summary();
    assert_eq!(summary.optimal_c, Rat::new(64, 65));
    assert_eq!(summary.min_worst_error_m, Rat::new(1, 65));
    assert_eq!(third_gain_worst_error_for_c(Rat::one()), Rat::new(1, 32));
    assert_eq!(
        third_gain_worst_error_for_c(Rat::new(32, 33)),
        Rat::new(1, 33)
    );
}

#[test]
fn third_gain_attained() {
    let cmds = [Rat::new(1, 2), Rat::new(-1, 65), Rat::new(-63, 130)];
    assert_eq!(
        integrate_cart(Rat::from_int(1), cmds),
        (Rat::new(64, 65), Rat::zero())
    );
    assert_eq!(
        integrate_cart(Rat::new(33, 32), cmds),
        (Rat::new(66, 65), Rat::zero())
    );
}

#[test]
fn corpus_counts() {
    assert_eq!(integer_corpus_counts(1), (34_590, 65_536));
    assert_eq!(integer_corpus_counts(2048), (34_590, 65_536));
}

#[test]
fn nc_nonstrict_changes_nine() {
    let strict = classify_grid_with_strictness(true);
    let nonstrict = classify_grid_with_strictness(false);
    let changed = nonstrict_control_changed_cells();
    assert_eq!(strict.admitted, 344);
    assert_eq!(nonstrict.admitted, 353);
    assert_eq!(changed.len(), 9);
    assert_eq!(changed, strict.boundary_cells);
    assert_ne!(nonstrict.admitted, 344);
}

#[test]
fn cart_rows() {
    let rows = compute_cart_rows(&default_constants());
    assert_eq!(rows.total_mass_a_str, "8.000");
    assert_eq!(rows.total_mass_b_str, "8.225");
    assert_eq!(rows.tread_force_cap_a_str, "40");
    assert_eq!(rows.tread_force_cap_b_str, "32");
    assert_eq!(rows.lip_lever_a_mm_str, "36.000");
    assert_eq!(rows.lip_lever_b_mm_str, "40.694");
    assert_eq!(rows.friction_demand_a_str, "0.7500");
    assert_eq!(rows.friction_demand_b_str, "0.6459");
}

#[test]
fn metamorphic_power_of_two_scaling() {
    let scale = Rat::from_int(16);
    for i in 0..GRID_U_STEPS {
        let u = grid_u(i);
        for j in 0..GRID_EPS_STEPS {
            let eps = grid_eps(j);
            let orig = classify_cell_with_strictness(i, j, true);
            let scaled = (eps * scale) < ((u * scale + Rat::new(1, 2) * scale) / Rat::from_int(4));
            assert_eq!(orig, scaled);
        }
    }
}

#[test]
fn docking_registry_rows_exact_and_d0() {
    let root = repo_root();
    let consts_path = root.join(DEFAULT_CART_CONSTANTS_PATH);
    let rep1 = run_all(&consts_path).expect("run docking_exact 1");
    let rep2 = run_all(&consts_path).expect("run docking_exact 2");
    assert_eq!(render_json(&rep1), render_json(&rep2));

    let reg = load_register(&root).expect("load pilots.toml");
    let pt06 = reg.get("PILOT-PT-06").expect("PILOT-PT-06");
    let pt07 = reg.get("PILOT-PT-07").expect("PILOT-PT-07");

    for exp in pt06.expected.iter().chain(pt07.expected.iter()) {
        assert_eq!(
            exp.kind, "exact",
            "expected `{}` must be typed `exact`",
            exp.name
        );
    }

    let check_val = |rec: &PilotRecord, name: &str, actual: &str| {
        let exp = rec
            .expected
            .iter()
            .find(|e| e.name == name)
            .unwrap_or_else(|| panic!("missing expected `{name}` on {}", rec.id));
        assert_eq!(
            exp.value, actual,
            "{}:{} expected `{}` vs docking_exact `{actual}`",
            rec.id, name, exp.value
        );
    };

    check_val(pt06, "cells_total", &rep1.grid.cells.to_string());
    check_val(pt06, "cells_admitted", &rep1.grid.admitted.to_string());
    check_val(pt06, "cells_excluded", &rep1.grid.excluded.to_string());
    check_val(
        pt06,
        "cells_on_boundary",
        &rep1.grid.boundary_cells.len().to_string(),
    );
    check_val(
        pt06,
        "late_packet_cells_excluded",
        &rep1.late_packet_excluded.to_string(),
    );

    check_val(pt07, "added_gain", &rep1.third_gain.added_gain.to_string());
    check_val(
        pt07,
        "exact_docking_satisfiable",
        &rep1.third_gain.exact_docking_satisfiable.to_string(),
    );
    check_val(
        pt07,
        "worst_error_lower_bound",
        &rep1.third_gain.min_worst_error_m.to_string(),
    );
    check_val(
        pt07,
        "positive_labels_reversed_per_grid",
        &rep1.corpus_scale_1.0.to_string(),
    );
    check_val(
        pt07,
        "positive_labels_total_per_grid",
        &rep1.corpus_scale_2048.0.to_string(),
    );

    if !pt06.results.is_empty() {
        assert_eq!(
            rerun_status_in(&reg, "PILOT-PT-06", Some(&root), None),
            Some(RerunStatus::Reproduced)
        );
    }
    if !pt07.results.is_empty() {
        assert_eq!(
            rerun_status_in(&reg, "PILOT-PT-07", Some(&root), None),
            Some(RerunStatus::Reproduced)
        );
    }
}
