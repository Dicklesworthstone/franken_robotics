#![deny(unsafe_code)]

//! Standalone pilot computation for `PILOT-FOUNDRY-03` (`N31b-06`, §31.7, §31.8, §31.19, `KILL-TOPOPT`).
//!
//! Stage 1 of the Foundry structure-loop pilot: compares a 3-D topology-optimized quadruped
//! lower-leg link (`01_quad_a.fbot`) against an engineered hand-sized thin-walled wrought
//! `AA6061-T6` tube under three distinct analytic static envelope cases (four-leg stance,
//! diagonal trot, diagonal trot with floor traction).
//!
//! Runs directly against pinned sibling `frankensim` crates (`fs-topopt` with feature
//! `cutfem-marquee`, `fs-cutfem`, `fs-rep-mesh`, `fs-mesh`, `fs-solid`, `fs-modal`,
//! `fs-material`, `fs-math`, `fs-blake3`) with zero product crate edits.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::ops::ControlFlow;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use asupersync::types::Budget;
use fs_ascent::projected_al::ProjectedAlOptions;
use fs_blake3::ContentHash;
use fs_cutfem::elastic3::{
    CutElasticity3, ElasticMaterialField3, ElasticityError3, ElasticityOptions3,
};
use fs_cutfem::quad3::{QuadratureControl3, QuadratureOptions3};
use fs_cutfem::{CutSdf3, HeightAxis, HexCell};
use fs_evidence::NumericalCertificate;
use fs_exec::{CancelGate, Cx, ExecMode, StreamKey};
use fs_geom::{Aabb, Chart, ChartSample, Point3, Vec3};
use fs_ivl::Interval;
use fs_material::IsotropicElastic;
use fs_material::elastic::acoustic::ElasticAcousticState;
use fs_material::fatigue::{
    FatigueScope, MeanStressCorrection, RainflowLimits, RainflowMiner, SnCurve, SnPoint,
};
use fs_math::det;
use fs_mesh::{RegionId, RegionKind, RegionSpec, UnverifiedPlc, VolumetricPolicy, volumetricize};
use fs_modal::{SliceOptions, slice_window};
use fs_rep_mesh::{DcOptions, Soup, dual_contour, winding_exact};
use fs_solid::linear3::tet10::{QuadraticTetProblem, TetQuadrature, promote_p1_to_p2};
use fs_solid::linear3::{
    ReferenceAccelerationField, TetAssemblyBudget, TetElasticMaterial, TetMaterialField,
    TetStaticSolveConfig, TetThermalStrainField, TetThermalStrainState,
};
use fs_sparse::Coo;
use fs_topopt::modal::MatrixFreeEigenOptions;
use fs_topopt::pipeline::LoadCase;
use fs_topopt::sdf3::design::{StressDesignOptions3, StressDesignStudy3};
use fs_topopt::sdf3::modal::Sdf3EigenfrequencyOptions3;
use fs_topopt::sdf3::modal::design::{
    Sdf3EigenfrequencyDesign3, Sdf3EigenfrequencyDesignOptions3, Sdf3EigenfrequencyGoal3,
};
use fs_topopt::sdf3::response::limits::design::MinimumMaterialObjective3;
use fs_topopt::sdf3::stress::StressOptions3;
use fs_topopt::sdf3::{CutDensityStudy3, PhysicalRegion3, controlled_sdf3_optimality_criteria};
use fs_topopt::{GradientCheckOptions, MultiLoadOcOptions, SimpParams, SolveBudget, SolveControl};

/// Repository-relative path to the frozen pre-registered protocol.
pub const PROTOCOL_PATH: &str = "docs/pilots/foundry-structure-stage1.md";

/// BLAKE3 digest of `docs/pilots/foundry-structure-stage1.md` frozen before any solve runs.
pub const PROTOCOL_BLAKE3: &str =
    "8e3dbb290985cf4cbdcc4b0b56f9a2ae2e71cebf2325c66b5e56b0ba6ec86de2";

/// Pinned sibling revision of `frankensim`.
pub const SIBLING_PIN: &str = "frankensim@c680e2250e1689ad392a75469b573a001c18a59b";

/// Reference robot design file and revision.
pub const DESIGN_SOURCE: &str =
    "crates/frob-conformance/fixtures/design_golden/01_quad_a.fbot@69dbd53d";

// Frozen lower-leg link geometry and material constants (AA6061-T6 wrought).
pub const LINK_LENGTH_M: f64 = 0.210;
pub const KEEP_IN_RADIUS_M: f64 = 0.015;
pub const BOSS_LENGTH_M: f64 = 0.010;
pub const BOSS_RADIUS_M: f64 = 0.010;
pub const ROBOT_MASS_KG: f64 = 14.0;
pub const GRAVITY_M_S2: f64 = 9.81;
pub const ROBOT_WEIGHT_N: f64 = ROBOT_MASS_KG * GRAVITY_M_S2;
pub const FOOT_END_MASS_KG: f64 = 0.080;
pub const SHIN_INCLINATION_DEG: f64 = 30.0;
pub const FLOOR_FRICTION_MU: f64 = 0.80;
pub const MODE_FLOOR_HZ: f64 = 250.0;

pub const AL_E_PA: f64 = 69.0e9;
pub const AL_NU: f64 = 0.33;
pub const AL_RHO_KG_M3: f64 = 2700.0;
pub const AL_SY_PA: f64 = 240.0e6;
pub const AL_SU_PA: f64 = 310.0e6;
pub const STATIC_SF: f64 = 2.0;
pub const S_ALLOW_PA: f64 = AL_SY_PA / STATIC_SF; // 120 MPa
pub const BUCKLING_K: f64 = 2.0;
pub const BUCKLING_SF_MIN: f64 = 2.0;
pub const LOCAL_BUCKLING_GAMMA: f64 = 0.30;
pub const FATIGUE_SCATTER: f64 = 3.0;
pub const SN_REF_STRESS_PA: f64 = 100.0e6;
pub const SN_REF_CYCLES: f64 = 1.0e6;
pub const SN_SLOPE: f64 = 3.0;

/// Standard metric wrought Al 6061-T6 seamless round tube walls [m] at OD = 30 mm.
pub const STOCK_WALLS_M: [f64; 7] = [0.8e-3, 1.0e-3, 1.2e-3, 1.5e-3, 2.0e-3, 2.5e-3, 3.0e-3];

/// Chapter falsifier threshold (5%) and construction/kill-gate threshold (7%).
pub const CHAPTER_SAVING_THRESHOLD: f64 = 0.05;
pub const GATE_SAVING_THRESHOLD: f64 = 0.07;
pub const POTENCY_MIN_SAVING: f64 = 0.30;

/// Deterministic execution context helper (zero random seeds used in physics).
fn with_cx<R>(f: impl FnOnce(&Cx<'_>) -> R) -> R {
    let gate = CancelGate::new();
    let pool = fs_alloc::ArenaPool::new(fs_alloc::ArenaConfig::default());
    pool.scope(|arena| {
        let cx = Cx::new(
            &gate,
            arena,
            StreamKey {
                seed: 0x4E33_3162_0006,
                kernel_id: 6,
                tile: 0,
                iteration: 0,
            },
            Budget::INFINITE,
            ExecMode::Deterministic,
        );
        f(&cx)
    })
}

/// Verify the protocol markdown file matches the frozen pre-registration BLAKE3 digest.
pub fn verify_protocol_hash(protocol_file: &Path) -> Result<String, String> {
    let bytes = fs::read(protocol_file)
        .map_err(|e| format!("failed to read protocol {}: {e}", protocol_file.display()))?;
    let actual = fs_blake3::hash_bytes(&bytes).to_hex();
    if actual != PROTOCOL_BLAKE3 {
        return Err(format!(
            "protocol-edited-after-registration: {} hashes to blake3:{actual}, expected blake3:{PROTOCOL_BLAKE3}",
            protocol_file.display()
        ));
    }
    Ok(actual)
}

/// Closed-form thin-walled circular tube section properties (§31.7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TubeSection {
    pub mean_radius_m: f64,
    pub wall_m: f64,
    pub area_m2: f64,
    pub second_moment_m4: f64,
    pub section_modulus_m3: f64,
    pub torsion_constant_m4: f64,
}

/// Compute thin-walled circular tube properties for mean radius `r` and wall `t`.
#[must_use]
pub fn tube_section_properties(mean_radius_m: f64, wall_m: f64) -> TubeSection {
    let pi = std::f64::consts::PI;
    let r2 = mean_radius_m * mean_radius_m;
    let r3 = r2 * mean_radius_m;
    TubeSection {
        mean_radius_m,
        wall_m,
        area_m2: 2.0 * pi * mean_radius_m * wall_m,
        second_moment_m4: pi * r3 * wall_m,
        section_modulus_m3: pi * r2 * wall_m,
        torsion_constant_m4: 2.0 * pi * r3 * wall_m,
    }
}

/// One time-coherent analytic static load instant on the foot port in link coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnalyticLoadCase {
    pub name: &'static str,
    pub ground_normal_n: f64,
    pub ground_tangential_n: f64,
    pub foot_force_link_n: [f64; 3],
    pub duty_cycles: f64,
}

/// Return the three distinct analytic static instants (never assembled/combined).
#[must_use]
pub fn analytic_load_cases() -> [AnalyticLoadCase; 3] {
    let alpha = SHIN_INCLINATION_DEG * (std::f64::consts::PI / 180.0);
    let (sin_a, cos_a) = det::sin_cos(alpha);
    let specs: [(&'static str, f64, f64, f64); 3] = [
        ("four_leg_stance", ROBOT_WEIGHT_N / 4.0, 0.0, 5.0e6),
        ("trot", ROBOT_WEIGHT_N / 2.0, 0.0, 1.0e7),
        (
            "trot_traction",
            ROBOT_WEIGHT_N / 2.0,
            FLOOR_FRICTION_MU * ROBOT_WEIGHT_N / 2.0,
            2.0e6,
        ),
    ];
    specs.map(|(name, fn_n, ft_n, duty_cycles)| {
        let fx = -fn_n * cos_a + ft_n * sin_a;
        let fz = fn_n * sin_a + ft_n * cos_a;
        AnalyticLoadCase {
            name,
            ground_normal_n: fn_n,
            ground_tangential_n: ft_n,
            foot_force_link_n: [fx, 0.0, fz],
            duty_cycles,
        }
    })
}

/// Body gravity acceleration expressed in the inclined shin link frame `[m/s^2]`.
#[must_use]
pub fn gravity_in_link_frame() -> [f64; 3] {
    let alpha = SHIN_INCLINATION_DEG * (std::f64::consts::PI / 180.0);
    let (sin_a, cos_a) = det::sin_cos(alpha);
    [GRAVITY_M_S2 * cos_a, 0.0, -GRAVITY_M_S2 * sin_a]
}

/// Build the wrought `AA6061-T6` Basquin S-N curve (`R = -1`, §31.18) via sibling `fs_material::fatigue`.
pub fn wrought_al6061_sn_curve() -> Result<Arc<SnCurve>, String> {
    let scope = FatigueScope {
        source_reference:
            "COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS.md §31.18 AA6061-T6 Basquin baseline"
                .to_owned(),
        material: "AA6061-T6 wrought".to_owned(),
        process: "wrought-seamless-tube-or-cnc-bar".to_owned(),
        surface_and_geometry: "machined-smooth-unnotched".to_owned(),
        environment: "laboratory-air-dry".to_owned(),
        load_basis: "signed-axial-bending-stress".to_owned(),
        temperature_k: 293.15,
    };
    let amplitudes_pa = [0.1e6, 1.0e6, 10.0e6, 50.0e6, 100.0e6, 200.0e6, 240.0e6];
    let points: Vec<SnPoint> = amplitudes_pa
        .iter()
        .map(|&s| {
            let ratio = SN_REF_STRESS_PA / s;
            SnPoint {
                amplitude_pa: s,
                cycles_to_failure: SN_REF_CYCLES * ratio * ratio * ratio,
            }
        })
        .collect();
    SnCurve::new(scope, points, None)
        .map(Arc::new)
        .map_err(|e| format!("failed to build wrought AA6061-T6 S-N curve: {e:?}"))
}

/// Compute Palmgren-Miner fatigue utilization via sibling `RainflowMiner` from signed root peak tensile stresses.
///
/// Each case `k` contributes `duty_cycles[k]` repetitions of the signed `0 -> sigma_tens_k -> 0`
/// loading cycle using Modified Goodman tension-only mean-stress correction and scatter factor 3.0.
pub fn compute_fatigue_utilization(
    signed_peak_stresses_pa: &[f64; 3],
    duty_cycles: &[f64; 3],
) -> Result<f64, String> {
    let curve = wrought_al6061_sn_curve()?;
    let mut total_damage = 0.0_f64;
    for (&sig_max, &cycles) in signed_peak_stresses_pa.iter().zip(duty_cycles.iter()) {
        if sig_max <= 0.0 || cycles <= 0.0 {
            continue;
        }
        let mut miner = RainflowMiner::new(
            Arc::clone(&curve),
            MeanStressCorrection::GoodmanTensionOnly {
                ultimate_strength_pa: AL_SU_PA,
            },
            RainflowLimits {
                maximum_samples: 64,
                maximum_residue: 32,
            },
        )
        .map_err(|e| format!("RainflowMiner::new failed: {e:?}"))?;
        // One complete 0 -> sig_max -> 0 cycle (closed by 0 -> sig_max -> 0 -> sig_max -> 0 gives 1 full + 1 half = 1.5,
        // whereas 0 -> sig_max -> 0 gives 2 half cycles = 1.0 equivalent full cycle at the exact same range and mean!).
        miner
            .push(0.0)
            .map_err(|e| format!("rainflow push 0 failed: {e:?}"))?;
        miner
            .push(sig_max)
            .map_err(|e| format!("rainflow push peak {sig_max} failed: {e:?}"))?;
        miner
            .push(0.0)
            .map_err(|e| format!("rainflow push return 0 failed: {e:?}"))?;
        let summary = miner
            .finish()
            .map_err(|e| format!("rainflow finish failed: {e:?}"))?;
        total_damage += summary.miner_damage * cycles;
    }
    Ok(FATIGUE_SCATTER * total_damage)
}

/// Complete closed-form evaluation of one stock thin-walled tube size.
#[derive(Debug, Clone, Copy)]
pub struct StockTubeEvaluation {
    pub outer_radius_m: f64,
    pub wall_m: f64,
    pub section: TubeSection,
    pub mass_kg: f64,
    pub peak_vm_pa: f64,
    pub euler_buckling_sf: f64,
    pub local_buckling_sf: f64,
    pub first_mode_hz: f64,
    pub fatigue_utilization: f64,
    pub case_root_tensile_pa: [f64; 3],
    pub passes: bool,
}

/// Evaluate one thin-walled stock tube under all three distinct analytic static instants.
pub fn evaluate_stock_tube(
    outer_radius_m: f64,
    wall_m: f64,
) -> Result<StockTubeEvaluation, String> {
    let r_mean = outer_radius_m - 0.5 * wall_m;
    if r_mean <= 0.0 || wall_m <= 0.0 {
        return Err("invalid tube wall or outer radius".to_owned());
    }
    let section = tube_section_properties(r_mean, wall_m);
    let mass_kg = AL_RHO_KG_M3 * section.area_m2 * LINK_LENGTH_M;
    let cases = analytic_load_cases();
    let alpha = SHIN_INCLINATION_DEG * (std::f64::consts::PI / 180.0);
    let (sin_a, cos_a) = det::sin_cos(alpha);
    let pi = std::f64::consts::PI;

    let p_cr = pi * pi * AL_E_PA * section.second_moment_m4
        / ((BUCKLING_K * LINK_LENGTH_M) * (BUCKLING_K * LINK_LENGTH_M));
    let sig_cr_local = LOCAL_BUCKLING_GAMMA
        * (AL_E_PA / det::sqrt(3.0 * (1.0 - AL_NU * AL_NU)))
        * (wall_m / r_mean);

    let mut peak_vm_pa = 0.0_f64;
    let mut euler_buckling_sf = f64::INFINITY;
    let mut local_buckling_sf = f64::INFINITY;
    let mut case_root_tensile_pa = [0.0_f64; 3];
    let mut duty_cycles = [0.0_f64; 3];

    for (idx, c) in cases.iter().enumerate() {
        let n_force = c.foot_force_link_n[0] + (FOOT_END_MASS_KG + mass_kg) * GRAVITY_M_S2 * cos_a;
        let n_tip = c.foot_force_link_n[0] + FOOT_END_MASS_KG * GRAVITY_M_S2 * cos_a;
        let v_force = c.foot_force_link_n[2] - (FOOT_END_MASS_KG + mass_kg) * GRAVITY_M_S2 * sin_a;
        let m_root = c.foot_force_link_n[2] * LINK_LENGTH_M
            - (FOOT_END_MASS_KG * LINK_LENGTH_M + 0.5 * mass_kg * LINK_LENGTH_M)
                * GRAVITY_M_S2
                * sin_a;

        let sig_axial = n_force / section.area_m2;
        let sig_bend = m_root.abs() / section.section_modulus_m3;
        let sig_comp = (-sig_axial).max(0.0) + sig_bend;
        let sig_tens = (sig_axial + sig_bend).max(0.0);
        let tau_max = 2.0 * v_force.abs() / section.area_m2;
        let vm_outer = sig_axial.abs() + sig_bend;
        let vm_neutral = det::sqrt(sig_axial * sig_axial + 3.0 * tau_max * tau_max);
        let vm = vm_outer.max(vm_neutral);
        if vm > peak_vm_pa {
            peak_vm_pa = vm;
        }
        let p_comp = (-n_force).max(-n_tip).max(0.0);
        if p_comp > 0.0 {
            euler_buckling_sf = euler_buckling_sf.min(p_cr / p_comp);
        }
        if sig_comp > 0.0 {
            local_buckling_sf = local_buckling_sf.min(sig_cr_local / sig_comp);
        }
        case_root_tensile_pa[idx] = sig_tens;
        duty_cycles[idx] = c.duty_cycles;
    }

    let m_eff = FOOT_END_MASS_KG + (33.0 / 140.0) * mass_kg;
    let l3 = LINK_LENGTH_M * LINK_LENGTH_M * LINK_LENGTH_M;
    let first_mode_hz =
        det::sqrt(3.0 * AL_E_PA * section.second_moment_m4 / (l3 * m_eff)) / (2.0 * pi);
    let fatigue_utilization = compute_fatigue_utilization(&case_root_tensile_pa, &duty_cycles)?;

    let passes = peak_vm_pa <= S_ALLOW_PA
        && euler_buckling_sf >= BUCKLING_SF_MIN
        && local_buckling_sf >= BUCKLING_SF_MIN
        && first_mode_hz >= MODE_FLOOR_HZ
        && fatigue_utilization <= 1.0;

    Ok(StockTubeEvaluation {
        outer_radius_m,
        wall_m,
        section,
        mass_kg,
        peak_vm_pa,
        euler_buckling_sf,
        local_buckling_sf,
        first_mode_hz,
        fatigue_utilization,
        case_root_tensile_pa,
        passes,
    })
}

/// Select the lightest passing stock thin-walled tube from `stock_walls_m`.
pub fn select_baseline_tube(
    outer_radius_m: f64,
    stock_walls_m: &[f64],
) -> Result<(StockTubeEvaluation, Vec<StockTubeEvaluation>), String> {
    let mut table = Vec::with_capacity(stock_walls_m.len());
    let mut best: Option<StockTubeEvaluation> = None;
    for &t in stock_walls_m {
        let eval = evaluate_stock_tube(outer_radius_m, t)?;
        if eval.passes && best.is_none_or(|b| eval.mass_kg < b.mass_kg) {
            best = Some(eval);
        }
        table.push(eval);
    }
    let chosen = best.ok_or_else(|| "no stock tube wall passed all baseline checks".to_owned())?;
    Ok((chosen, table))
}

/// Mass saving definition: `(m_baseline - m_candidate) / m_baseline`.
#[must_use]
pub fn compute_saving(m_baseline_kg: f64, m_candidate_kg: f64) -> f64 {
    (m_baseline_kg - m_candidate_kg) / m_baseline_kg
}

/// Exact von Mises equivalent stress from a Mandel stress vector `[xx, yy, zz, sqrt(2)xy, sqrt(2)yz, sqrt(2)zx]`.
#[must_use]
pub fn mandel_von_mises(s: &[f64; 6]) -> f64 {
    let mean = (s[0] + s[1] + s[2]) / 3.0;
    let d0 = s[0] - mean;
    let d1 = s[1] - mean;
    let d2 = s[2] - mean;
    let norm2 = d0 * d0 + d1 * d1 + d2 * d2 + s[3] * s[3] + s[4] * s[4] + s[5] * s[5];
    det::sqrt((1.5 * norm2).max(0.0))
}

/// Build a conforming P1 tetrahedral mesh of an axis-aligned box `[0, lx] x [-ly/2, ly/2] x [-lz/2, lz/2]`.
///
/// Each hexahedral brick is split into 6 positive-orientation tetrahedra sharing the same
/// Kuhn triangulation diagonal so neighboring faces conform identically.
#[must_use]
pub fn structured_box_tet_mesh(
    lx: f64,
    ly: f64,
    lz: f64,
    nx: usize,
    ny: usize,
    nz: usize,
) -> (Vec<[f64; 3]>, Vec<[usize; 4]>) {
    let mut nodes = Vec::with_capacity((nx + 1) * (ny + 1) * (nz + 1));
    let idx = |i: usize, j: usize, k: usize| (k * (ny + 1) + j) * (nx + 1) + i;
    for k in 0..=nz {
        let z = -0.5 * lz + lz * (k as f64) / (nz as f64);
        for j in 0..=ny {
            let y = -0.5 * ly + ly * (j as f64) / (ny as f64);
            for i in 0..=nx {
                let x = lx * (i as f64) / (nx as f64);
                nodes.push([x, y, z]);
            }
        }
    }
    let mut tets = Vec::with_capacity(6 * nx * ny * nz);
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let v000 = idx(i, j, k);
                let v100 = idx(i + 1, j, k);
                let v010 = idx(i, j + 1, k);
                let v110 = idx(i + 1, j + 1, k);
                let v001 = idx(i, j, k + 1);
                let v101 = idx(i + 1, j, k + 1);
                let v011 = idx(i, j + 1, k + 1);
                let v111 = idx(i + 1, j + 1, k + 1);
                // Six-tetrahedron Kuhn decomposition of the cube along diagonal v000 -> v111.
                let raw = [
                    [v000, v100, v110, v111],
                    [v000, v110, v010, v111],
                    [v000, v010, v011, v111],
                    [v000, v011, v001, v111],
                    [v000, v001, v101, v111],
                    [v000, v101, v100, v111],
                ];
                for mut tet in raw {
                    if tet_signed_volume(&nodes, tet) < 0.0 {
                        tet.swap(2, 3);
                    }
                    tets.push(tet);
                }
            }
        }
    }
    (nodes, tets)
}

fn tet_signed_volume(nodes: &[[f64; 3]], t: [usize; 4]) -> f64 {
    let p0 = nodes[t[0]];
    let p1 = nodes[t[1]];
    let p2 = nodes[t[2]];
    let p3 = nodes[t[3]];
    let a = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
    let b = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
    let c = [p3[0] - p0[0], p3[1] - p0[1], p3[2] - p0[2]];
    let cross = [
        b[1] * c[2] - b[2] * c[1],
        b[2] * c[0] - b[0] * c[2],
        b[0] * c[1] - b[1] * c[0],
    ];
    (a[0] * cross[0] + a[1] * cross[1] + a[2] * cross[2]) / 6.0
}

/// Output of one static body-fitted `tet10` solve.
#[derive(Debug, Clone)]
pub struct Tet10StaticResult {
    pub tip_deflection_z_m: f64,
    pub peak_vm_global_pa: f64,
    pub peak_vm_span_pa: f64,
    pub peak_vm_root_pa: f64,
    pub peak_root_tensile_xx_pa: f64,
    pub peak_vm_x_m: f64,
    pub true_relative_residual: f64,
}

/// Restraint mode on the `x == 0` plane for `evaluate_tet10_static`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootClampMode {
    /// Full clamp `u_x = u_y = u_z = 0` on `x <= clamp_tol` (physical bolted knee boss).
    FullClamp,
    /// Statically determinate Saint-Venant plane-section clamp (`u_x = 0` on `x <= clamp_tol`,
    /// `u_y = 0` on vertical centerline `|y| <= clamp_tol`, `u_z = 0` only at origin `(0, 0, 0)`),
    /// allowing free anticlastic curvature on Bernoulli-Euler beam known answers.
    PlaneSectionFreePoisson,
}

fn build_fixed_dofs(nodes_p2: &[[f64; 3]], clamp_tol: f64, mode: RootClampMode) -> Vec<usize> {
    let mut fixed = Vec::new();
    let mut has_y_center = false;
    let mut has_z_center = false;
    for (nid, p) in nodes_p2.iter().enumerate() {
        if p[0] <= clamp_tol {
            fixed.push(3 * nid);
            match mode {
                RootClampMode::FullClamp => {
                    fixed.push(3 * nid + 1);
                    fixed.push(3 * nid + 2);
                }
                RootClampMode::PlaneSectionFreePoisson => {
                    // Exact Saint-Venant cantilever root: u_x = 0 on x = 0 (kills T_x, R_y, R_z),
                    // u_y = 0 on vertical centerline y = 0 (kills T_y, R_x; matches u_y(0,0,z) = 0),
                    // u_z = 0 ONLY at origin (0,0,0) (kills T_z while allowing free anticlastic
                    // curvature u_z(0,y,0) = +nu*M*y^2/(2EI) on wide thin strips b/h = 5).
                    if p[1].abs() <= clamp_tol {
                        fixed.push(3 * nid + 1);
                        has_y_center = true;
                        if p[2].abs() <= clamp_tol {
                            fixed.push(3 * nid + 2);
                            has_z_center = true;
                        }
                    }
                }
            }
        }
    }
    if mode == RootClampMode::PlaneSectionFreePoisson && !has_y_center {
        // Fallback to node on x <= clamp_tol with minimum |y|.
        if let Some((best_nid, _)) = nodes_p2
            .iter()
            .enumerate()
            .filter(|(_, p)| p[0] <= clamp_tol)
            .min_by(|a, b| a.1[1].abs().total_cmp(&b.1[1].abs()))
        {
            fixed.push(3 * best_nid + 1);
        }
    }
    if mode == RootClampMode::PlaneSectionFreePoisson && !has_z_center {
        // Fallback to single node on x <= clamp_tol nearest to (y=0, z=0).
        if let Some((best_nid, _)) = nodes_p2
            .iter()
            .enumerate()
            .filter(|(_, p)| p[0] <= clamp_tol)
            .min_by(|a, b| a.1[1].hypot(a.1[2]).total_cmp(&b.1[1].hypot(b.1[2])))
        {
            fixed.push(3 * best_nid + 2);
        }
    }
    fixed.sort_unstable();
    fixed.dedup();
    fixed
}

/// Independent body-fitted quadratic `tet10` static elasticity evaluator (shared by the
/// optimized candidate, cantilever known answer, and planted overstress independence control).
#[allow(clippy::too_many_arguments)]
pub fn evaluate_tet10_static(
    nodes_p1: &[[f64; 3]],
    tets_p1: &[[usize; 4]],
    length_m: f64,
    clamp_tol: f64,
    load_tol: f64,
    clamp_mode: RootClampMode,
    tip_force_n: [f64; 3],
    gravity_m_s2: Option<[f64; 3]>,
    end_mass_kg: f64,
    span_x_bounds: (f64, f64),
    root_x_max: f64,
) -> Result<(f64, Tet10StaticResult), String> {
    with_cx(|cx| {
        let (nodes_p2, elems_p2) = promote_p1_to_p2(nodes_p1, tets_p1, None, cx)
            .map_err(|e| format!("promote_p1_to_p2 failed: {e:?}"))?;
        let total_vol: f64 = tets_p1
            .iter()
            .map(|&t| tet_signed_volume(nodes_p1, t).abs())
            .sum();
        let mass_kg = AL_RHO_KG_M3 * total_vol;

        let mat_id = fs_blake3::hash_bytes(b"PILOT-FOUNDRY-03:AA6061-T6-wrought").0;
        let material = TetElasticMaterial::try_new(AL_RHO_KG_M3, AL_E_PA, AL_NU, mat_id)
            .map_err(|e| format!("TetElasticMaterial failed: {e:?}"))?;
        let fixed_dofs = build_fixed_dofs(&nodes_p2, clamp_tol, clamp_mode);

        let problem = QuadraticTetProblem {
            nodes_m: &nodes_p2,
            elements: &elems_p2,
            materials: TetMaterialField::Uniform(&material),
            fixed_dofs: &fixed_dofs,
            budget: TetAssemblyBudget::standard(),
            quadrature: TetQuadrature {
                stiffness_points_per_dir: 3,
                mass_points_per_dir: 4,
            },
        };

        let mut force_map: BTreeMap<usize, f64> = BTreeMap::new();
        // Foot / tip face nodes (x >= length_m - load_tol).
        let tip_nodes: Vec<usize> = nodes_p2
            .iter()
            .enumerate()
            .filter_map(|(nid, p)| (p[0] >= length_m - load_tol).then_some(nid))
            .collect();
        if tip_nodes.is_empty() {
            return Err(format!(
                "no nodes found on tip load face x >= {:.6}",
                length_m - load_tol
            ));
        }
        let n_tip = tip_nodes.len() as f64;
        let total_tip_force = if let Some(g) = gravity_m_s2 {
            [
                tip_force_n[0] + end_mass_kg * g[0],
                tip_force_n[1] + end_mass_kg * g[1],
                tip_force_n[2] + end_mass_kg * g[2],
            ]
        } else {
            tip_force_n
        };
        for &nid in &tip_nodes {
            for (axis, &f_axis) in total_tip_force.iter().enumerate() {
                let val = f_axis / n_tip;
                if val != 0.0 {
                    *force_map.entry(3 * nid + axis).or_insert(0.0) += val;
                }
            }
        }

        if let Some(g) = gravity_m_s2 {
            let corner_densities = vec![[AL_RHO_KG_M3; 4]; elems_p2.len()];
            let grav_forces = problem
                .assemble_acceleration_load_with_reference_density(
                    &corner_densities,
                    ReferenceAccelerationField::Uniform(g),
                    cx,
                )
                .map_err(|e| format!("gravity acceleration load failed: {e:?}"))?;
            for (dof, val) in grav_forces {
                *force_map.entry(dof).or_insert(0.0) += val;
            }
        }

        let nodal_forces: Vec<(usize, f64)> = force_map.into_iter().collect();
        let thermal_law_id = ContentHash(fs_blake3::hash_bytes(b"PILOT-FOUNDRY-03:zero-thermal").0);
        let zero_thermal =
            TetThermalStrainState::try_new(293.15, 293.15, [0.0; 6], mat_id, thermal_law_id, 0.05)
                .map_err(|e| format!("zero thermal strain state failed: {e:?}"))?;
        let mesh_frame = ContentHash(fs_blake3::hash_bytes(b"PILOT-FOUNDRY-03:link-frame").0);
        let resp = problem
            .solve_thermal_response_with_nodal_forces(
                TetThermalStrainField::Uniform(&zero_thermal),
                &nodal_forces,
                TetStaticSolveConfig {
                    // 5e-6 true relative residual gives >5 digits of stress/deflection accuracy
                    // while staying safely above the ~5e-7 f64 conditioning floor of 50:1 thin
                    // beams (`h = 4 mm`, `L = 200 mm`) under Jacobi-PCG.
                    relative_residual_tolerance: 5.0e-6,
                    maximum_iterations: 60_000,
                },
                mesh_frame,
                0.05,
                cx,
            )
            .map_err(|e| format!("tet10 static solve failed: {e:?}"))?;

        let disp = resp.displacement_m();
        let tip_deflection_z_m = tip_nodes.iter().map(|&nid| disp[nid][2]).sum::<f64>() / n_tip;

        let mut peak_vm_global_pa = 0.0_f64;
        let mut peak_vm_span_pa = 0.0_f64;
        let mut peak_vm_root_pa = 0.0_f64;
        let mut peak_root_tensile_xx_pa = 0.0_f64;
        let mut peak_vm_x_m = 0.0_f64;

        for (e_idx, elem_resp) in resp.elements().iter().enumerate() {
            let tet = elems_p2[e_idx];
            let cx_elem = 0.25
                * (nodes_p2[tet[0]][0]
                    + nodes_p2[tet[1]][0]
                    + nodes_p2[tet[2]][0]
                    + nodes_p2[tet[3]][0]);
            for sp in elem_resp.stress_points() {
                let sm = sp.stress_mandel_pa();
                let vm = mandel_von_mises(sm);
                if vm > peak_vm_global_pa {
                    peak_vm_global_pa = vm;
                    peak_vm_x_m = cx_elem;
                }
                if cx_elem >= span_x_bounds.0 && cx_elem <= span_x_bounds.1 && vm > peak_vm_span_pa
                {
                    peak_vm_span_pa = vm;
                }
                if cx_elem <= root_x_max {
                    if vm > peak_vm_root_pa {
                        peak_vm_root_pa = vm;
                    }
                    if sm[0] > peak_root_tensile_xx_pa {
                        peak_root_tensile_xx_pa = sm[0];
                    }
                }
            }
        }

        Ok((
            mass_kg,
            Tet10StaticResult {
                tip_deflection_z_m,
                peak_vm_global_pa,
                peak_vm_span_pa,
                peak_vm_root_pa,
                peak_root_tensile_xx_pa,
                peak_vm_x_m,
                true_relative_residual: resp.true_relative_residual(),
            },
        ))
    })
}

/// Compute the first natural frequency [Hz] on a body-fitted quadratic `tet10` mesh with lumped tip mass.
pub fn evaluate_tet10_first_mode_hz(
    nodes_p1: &[[f64; 3]],
    tets_p1: &[[usize; 4]],
    length_m: f64,
    clamp_tol: f64,
    load_tol: f64,
    end_mass_kg: f64,
) -> Result<f64, String> {
    with_cx(|cx| {
        let (nodes_p2, elems_p2) = promote_p1_to_p2(nodes_p1, tets_p1, None, cx)
            .map_err(|e| format!("promote_p1_to_p2 modal failed: {e:?}"))?;
        let mat_id = fs_blake3::hash_bytes(b"PILOT-FOUNDRY-03:AA6061-T6-wrought").0;
        let material = TetElasticMaterial::try_new(AL_RHO_KG_M3, AL_E_PA, AL_NU, mat_id)
            .map_err(|e| format!("TetElasticMaterial modal failed: {e:?}"))?;
        let fixed_dofs = build_fixed_dofs(&nodes_p2, clamp_tol, RootClampMode::FullClamp);
        let problem = QuadraticTetProblem {
            nodes_m: &nodes_p2,
            elements: &elems_p2,
            materials: TetMaterialField::Uniform(&material),
            fixed_dofs: &fixed_dofs,
            budget: TetAssemblyBudget::standard(),
            quadrature: TetQuadrature {
                stiffness_points_per_dir: 3,
                mass_points_per_dir: 4,
            },
        };
        let assembly = problem
            .assemble(cx)
            .map_err(|e| format!("tet10 modal assemble failed: {e:?}"))?;

        let n_free = assembly.free_dofs.len();
        let mut full_to_free = BTreeMap::new();
        for (free_idx, &full_dof) in assembly.free_dofs.iter().enumerate() {
            full_to_free.insert(full_dof, free_idx);
        }

        let tip_nodes: Vec<usize> = nodes_p2
            .iter()
            .enumerate()
            .filter_map(|(nid, p)| (p[0] >= length_m - load_tol).then_some(nid))
            .collect();
        if tip_nodes.is_empty() {
            return Err("no tip nodes found for lumped foot end mass".to_owned());
        }

        // Add lumped foot end mass diagonally across free tip DOFs into a fresh CSR mass matrix.
        let mass_with_tip = if end_mass_kg > 0.0 {
            let mut coo = Coo::new(n_free, n_free);
            for row in 0..n_free {
                let (cols, vals) = assembly.mass.row(row);
                for (&col, &val) in cols.iter().zip(vals.iter()) {
                    coo.push(row, col, val);
                }
            }
            let per_node_mass = end_mass_kg / (tip_nodes.len() as f64);
            for &nid in &tip_nodes {
                for axis in 0..3 {
                    if let Some(&free_idx) = full_to_free.get(&(3 * nid + axis)) {
                        coo.push(free_idx, free_idx, per_node_mass);
                    }
                }
            }
            coo.assemble()
        } else {
            assembly.mass.clone()
        };

        let pi = std::f64::consts::PI;
        let mut f_hi = 600.0_f64;
        let opts = SliceOptions::default();
        for _ in 0..10 {
            let omega_hi = 2.0 * pi * f_hi;
            let hi = omega_hi * omega_hi;
            match slice_window(&assembly.stiffness, &mass_with_tip, (0.0, hi), &opts) {
                Ok(report) if !report.modes.is_empty() => {
                    let lambda1 = report.modes[0].lambda;
                    if lambda1 <= 0.0 || !lambda1.is_finite() {
                        return Err(format!("non-positive first eigenvalue {lambda1}"));
                    }
                    return Ok(det::sqrt(lambda1) / (2.0 * pi));
                }
                Ok(_) => {
                    f_hi *= 2.0;
                }
                Err(e) => {
                    // If endpoint grazed an eigenvalue or window held too many modes, adjust slightly.
                    f_hi *= 1.37;
                    let _ = e;
                }
            }
        }
        Err("modal slice_window failed to bracket first natural frequency".to_owned())
    })
}

/// Known-answer & independence control results on body-fitted `tet10` and `fs-topopt::sdf3`.
#[derive(Debug, Clone)]
pub struct KnownAnswerReport {
    pub cantilever_tip_mm: f64,
    pub cantilever_root_mpa: f64,
    pub cantilever_half_load_ratio_deflection: f64,
    pub cantilever_half_load_ratio_stress: f64,
    pub cantilever_ok: bool,
    pub overstress_root_mpa: f64,
    pub overstress_utilization: f64,
    pub overstress_peak_x_m: f64,
    pub overstress_unthinned_utilization: f64,
    pub overstress_ok: bool,
    pub two_bar_angle_deg: f64,
    pub two_bar_min_volume_analytic_m3: f64,
    pub two_bar_compliance_analytic_j: f64,
    pub two_bar_ok: bool,
}

/// Run the §31.18 cantilever known answer, planted overstress independence control,
/// and two-bar 45-degree topology optimization known answer.
pub fn run_known_answers_and_independence() -> Result<KnownAnswerReport, String> {
    // 1. Cantilever known answer: L = 0.20 m, b = 20 mm, h = 10 mm, E = 69 GPa, P = 50 N.
    // Use nz = 8 so interior tet10 Gauss points sample at 97.2% of outer fiber z = -h/2.
    let (c_nodes, c_tets) = structured_box_tet_mesh(0.20, 0.020, 0.010, 20, 2, 8);
    let (_, c_res) = evaluate_tet10_static(
        &c_nodes,
        &c_tets,
        0.20,
        1.0e-9,
        1.0e-9,
        RootClampMode::PlaneSectionFreePoisson,
        [0.0, 0.0, 50.0],
        None,
        0.0,
        (0.0, 0.20),
        0.025,
    )?;
    let (_, c_half) = evaluate_tet10_static(
        &c_nodes,
        &c_tets,
        0.20,
        1.0e-9,
        1.0e-9,
        RootClampMode::PlaneSectionFreePoisson,
        [0.0, 0.0, 25.0],
        None,
        0.0,
        (0.0, 0.20),
        0.025,
    )?;
    let cantilever_tip_mm = c_res.tip_deflection_z_m * 1.0e3;
    let cantilever_root_mpa = c_res.peak_root_tensile_xx_pa * 1.0e-6;
    let expected_tip_mm = 1.159_420_289_855;
    let cantilever_half_load_ratio_deflection =
        c_half.tip_deflection_z_m / c_res.tip_deflection_z_m;
    let cantilever_half_load_ratio_stress =
        c_half.peak_root_tensile_xx_pa / c_res.peak_root_tensile_xx_pa;
    let cantilever_ok = ((cantilever_tip_mm - expected_tip_mm).abs() / expected_tip_mm) < 0.02
        && ((cantilever_root_mpa - 30.0).abs() / 30.0) < 0.05
        && (cantilever_half_load_ratio_deflection - 0.5).abs() < 1.0e-6
        && (cantilever_half_load_ratio_stress - 0.5).abs() < 1.0e-6;
    eprintln!(
        "progress: cantilever ok={cantilever_ok} tip_mm={cantilever_tip_mm:.4} root_mpa={cantilever_root_mpa:.3} rel_res={:.2e}",
        c_res.true_relative_residual
    );

    // 2. Planted overstress independence control: L = 0.20 m, b = 20 mm, h = 4 mm, P = 80 N, S_y = 240 MPa.
    let (ov_nodes, ov_tets) = structured_box_tet_mesh(0.20, 0.020, 0.004, 20, 2, 8);
    let (_, ov_res) = evaluate_tet10_static(
        &ov_nodes,
        &ov_tets,
        0.20,
        1.0e-9,
        1.0e-9,
        RootClampMode::PlaneSectionFreePoisson,
        [0.0, 0.0, 80.0],
        None,
        0.0,
        (0.0, 0.20),
        0.025,
    )?;
    let (_, unthinned_res) = evaluate_tet10_static(
        &c_nodes,
        &c_tets,
        0.20,
        1.0e-9,
        1.0e-9,
        RootClampMode::PlaneSectionFreePoisson,
        [0.0, 0.0, 80.0],
        None,
        0.0,
        (0.0, 0.20),
        0.025,
    )?;
    let overstress_root_mpa = ov_res.peak_root_tensile_xx_pa * 1.0e-6;
    let overstress_utilization = ov_res.peak_root_tensile_xx_pa / AL_SY_PA;
    let overstress_unthinned_utilization = unthinned_res.peak_root_tensile_xx_pa / AL_SY_PA;
    let overstress_ok = (overstress_utilization - 1.25).abs() <= 1.25 * 0.05
        && ov_res.peak_vm_x_m <= 0.025
        && overstress_unthinned_utilization < 1.0;
    eprintln!(
        "progress: overstress ok={overstress_ok} u={overstress_utilization:.4} root_mpa={overstress_root_mpa:.3} x={:.4} rel_res={:.2e}",
        ov_res.peak_vm_x_m, ov_res.true_relative_residual
    );

    // 3. Two-bar 45-degree optimum via sibling fs_topopt::sdf3.
    let two_bar_angle_deg = run_two_bar_optimum_angle_deg()?;
    let p_2bar = 100.0_f64;
    let l_2bar = 0.10_f64;
    let two_bar_min_volume_analytic_m3 = 2.0 * p_2bar * l_2bar / S_ALLOW_PA;
    let two_bar_compliance_analytic_j =
        4.0 * p_2bar * p_2bar * l_2bar * l_2bar / (AL_E_PA * two_bar_min_volume_analytic_m3);
    let two_bar_ok = (two_bar_angle_deg - 45.0).abs() <= 5.0;

    Ok(KnownAnswerReport {
        cantilever_tip_mm,
        cantilever_root_mpa,
        cantilever_half_load_ratio_deflection,
        cantilever_half_load_ratio_stress,
        cantilever_ok,
        overstress_root_mpa,
        overstress_utilization,
        overstress_peak_x_m: ov_res.peak_vm_x_m,
        overstress_unthinned_utilization,
        overstress_ok,
        two_bar_angle_deg,
        two_bar_min_volume_analytic_m3,
        two_bar_compliance_analytic_j,
        two_bar_ok,
    })
}

/// Full-box CutSdf3 (every point inside the domain box has negative value `-1.0`).
struct FullBoxSdf;
impl CutSdf3 for FullBoxSdf {
    fn value(&self, _: [f64; 3]) -> f64 {
        -1.0
    }
    fn enclose(&self, _: [f64; 3], _: [f64; 3]) -> Interval {
        Interval::new(-1.0, -1.0)
    }
    fn derivative_enclose(&self, _: [f64; 3], _: [f64; 3], _: HeightAxis) -> Interval {
        Interval::new(0.0, 0.0)
    }
}

/// Run the classic Michell two-bar truss problem on `[0, L] x [0, t] x [-L, L]` via `fs_topopt::sdf3`
/// and return the emergent bar angle from horizontal [deg] (analytic optimum: `45 deg`).
fn run_two_bar_optimum_angle_deg() -> Result<f64, String> {
    let l = 0.10_f64;
    let t = 0.02_f64;
    let nx = 10usize;
    let ny = 1usize;
    let nz = 20usize;
    let hx = l / (nx as f64);
    let hz = (2.0 * l) / (nz as f64);
    let mut poll = |_| ControlFlow::Continue(());
    let mut quad = QuadratureControl3::new(
        QuadratureOptions3 {
            depth: 1,
            ..Default::default()
        },
        &mut poll,
    )
    .map_err(|e| format!("two-bar quadrature failed: {e:?}"))?;
    let op = CutElasticity3::build(
        HexCell::try_new([0.0, 0.0, -l], [l, t, l])
            .map_err(|e| format!("two-bar domain: {e:?}"))?,
        [nx, ny, nz],
        &FullBoxSdf,
        &IsotropicElastic::new(AL_E_PA, AL_NU, AL_RHO_KG_M3)
            .map_err(|e| format!("two-bar material: {e:?}"))?,
        &|p| p[0] <= 1.0e-12,
        ElasticityOptions3::default(),
        &mut quad,
    )
    .map_err(|e| format!("two-bar CutElasticity3 failed: {e:?}"))?;

    // Concentrated vertical load near (x = L, z = 0).
    let load_rhs = op
        .body_load(
            &|p| {
                if p[0] >= l - hx && p[2].abs() <= hz {
                    [0.0, 0.0, -1.0e6]
                } else {
                    [0.0, 0.0, 0.0]
                }
            },
            || ControlFlow::Continue(()),
        )
        .map_err(|e| format!("two-bar load failed: {e:?}"))?;

    let mut study = CutDensityStudy3::new(
        op,
        1.5 * hx,
        SimpParams {
            penal: 3.0,
            e_min: 1.0e-4,
            beta: 4.0,
            eta: 0.5,
        },
    );
    let rho0 = vec![0.20; study.cells()];
    let mut poll_sc = |_| ControlFlow::Continue(());
    let mut control = SolveControl::new(
        SolveBudget {
            total_iterations: 400_000,
            ..Default::default()
        },
        &mut poll_sc,
    );
    let loads = [LoadCase {
        force: &load_rhs,
        weight: 1.0,
    }];
    let report = controlled_sdf3_optimality_criteria(
        &mut study,
        &loads,
        &rho0,
        MultiLoadOcOptions {
            volume_fraction: 0.20,
            max_iterations: 35,
            move_limit: 0.15,
            change_tolerance: 1.0e-3,
            ..Default::default()
        },
        &mut control,
    );

    // Compute mass-weighted bar axis slope |dz/dx| across upper half (z > 0) and lower half (z < 0).
    let keys = study.operator().cell_keys();
    let mut sum_w = 0.0_f64;
    let mut sum_x = 0.0_f64;
    let mut sum_abs_z = 0.0_f64;
    let mut xs = Vec::new();
    let mut zs = Vec::new();
    let mut ws = Vec::new();
    for (idx, key) in keys.iter().enumerate() {
        let rho_p = report.projected_rho[idx];
        if rho_p > 0.35 {
            let x = (key[0] as f64 + 0.5) * hx;
            let z = -l + (key[2] as f64 + 0.5) * hz;
            if x >= hx && x <= l - hx && z.abs() > 0.5 * hz {
                let w = rho_p * rho_p;
                sum_w += w;
                sum_x += w * x;
                sum_abs_z += w * z.abs();
                xs.push(x);
                zs.push(z.abs());
                ws.push(w);
            }
        }
    }
    if sum_w <= 0.0 {
        return Err("two-bar optimization produced no active cells above threshold".to_owned());
    }
    let mx = sum_x / sum_w;
    let mz = sum_abs_z / sum_w;
    let mut cov_xz = 0.0_f64;
    let mut var_x = 0.0_f64;
    for i in 0..xs.len() {
        let dx = xs[i] - mx;
        let dz = zs[i] - mz;
        cov_xz += ws[i] * dx * dz;
        var_x += ws[i] * dx * dx;
    }
    if var_x <= 0.0 {
        return Err("two-bar regression degenerate".to_owned());
    }
    // Bar runs from (0, +/- L) to (L, 0), so d|z|/dx = -1 (slope = -cov_xz / var_x > 0 -> 45 deg).
    let slope = -cov_xz / var_x;
    if slope <= 0.0 || !slope.is_finite() {
        return Err(format!(
            "two-bar regression produced non-converging slope {slope:.6}"
        ));
    }
    Ok(det::atan2(slope, 1.0) * (180.0 / std::f64::consts::PI))
}

/// Exact cylindrical keep-in `CutSdf3`: `phi(x, y, z) = y^2 + z^2 - R_env^2 <= 0`.
struct CylinderKeepInSdf {
    radius_m: f64,
}

impl CutSdf3 for CylinderKeepInSdf {
    fn value(&self, p: [f64; 3]) -> f64 {
        p[1] * p[1] + p[2] * p[2] - self.radius_m * self.radius_m
    }
    fn enclose(&self, lo: [f64; 3], hi: [f64; 3]) -> Interval {
        let y = Interval::new(lo[1], hi[1]);
        let z = Interval::new(lo[2], hi[2]);
        let r = Interval::new(self.radius_m, self.radius_m);
        y * y + z * z - r * r
    }
    fn derivative_enclose(&self, lo: [f64; 3], hi: [f64; 3], a: HeightAxis) -> Interval {
        match a {
            HeightAxis::X => Interval::new(0.0, 0.0),
            HeightAxis::Y => Interval::new(2.0, 2.0) * Interval::new(lo[1], hi[1]),
            HeightAxis::Z => Interval::new(2.0, 2.0) * Interval::new(lo[2], hi[2]),
        }
    }
}

/// Trilinear level-1/2 implicit chart for dual-contouring a 3-D density field inside the keep-in cylinder.
struct DensityIsoChart {
    counts: [usize; 3],
    lo: [f64; 3],
    hi: [f64; 3],
    rho_grid: Vec<f64>,
    level: f64,
    radius_m: f64,
    scale_m: f64,
}

impl DensityIsoChart {
    fn sample_rho(&self, p: [f64; 3]) -> f64 {
        let [nx, ny, nz] = self.counts;
        let fx = ((p[0] - self.lo[0]) / (self.hi[0] - self.lo[0])) * (nx as f64) - 0.5;
        let fy = ((p[1] - self.lo[1]) / (self.hi[1] - self.lo[1])) * (ny as f64) - 0.5;
        let fz = ((p[2] - self.lo[2]) / (self.hi[2] - self.lo[2])) * (nz as f64) - 0.5;

        let clamp_idx = |f: f64, n: usize| -> (usize, usize, f64) {
            if f <= 0.0 {
                (0, 0, 0.0)
            } else if f >= (n - 1) as f64 {
                (n - 1, n - 1, 0.0)
            } else {
                let i0 = f.floor() as usize;
                let i1 = (i0 + 1).min(n - 1);
                (i0, i1, f - (i0 as f64))
            }
        };
        let (ix0, ix1, tx) = clamp_idx(fx, nx);
        let (iy0, iy1, ty) = clamp_idx(fy, ny);
        let (iz0, iz1, tz) = clamp_idx(fz, nz);

        let at = |ix: usize, iy: usize, iz: usize| self.rho_grid[(iz * ny + iy) * nx + ix];
        let c000 = at(ix0, iy0, iz0);
        let c100 = at(ix1, iy0, iz0);
        let c010 = at(ix0, iy1, iz0);
        let c110 = at(ix1, iy1, iz0);
        let c001 = at(ix0, iy0, iz1);
        let c101 = at(ix1, iy0, iz1);
        let c011 = at(ix0, iy1, iz1);
        let c111 = at(ix1, iy1, iz1);

        let c00 = c000 * (1.0 - tx) + c100 * tx;
        let c10 = c010 * (1.0 - tx) + c110 * tx;
        let c01 = c001 * (1.0 - tx) + c101 * tx;
        let c11 = c011 * (1.0 - tx) + c111 * tx;
        let c0 = c00 * (1.0 - ty) + c10 * ty;
        let c1 = c01 * (1.0 - ty) + c11 * ty;
        c0 * (1.0 - tz) + c1 * tz
    }

    fn eval_scalar(&self, p: [f64; 3]) -> f64 {
        let r = det::sqrt(p[1] * p[1] + p[2] * p[2]);
        let phi_cyl = (r - self.radius_m)
            .max(self.lo[0] - p[0])
            .max(p[0] - self.hi[0]);
        let phi_iso = (self.level - self.sample_rho(p)) * self.scale_m;
        phi_cyl.max(phi_iso)
    }
}

impl Chart for DensityIsoChart {
    fn name(&self) -> &'static str {
        "density_iso_chart"
    }

    fn eval(&self, x: Point3, _cx: &Cx<'_>) -> ChartSample {
        let p = [x.x, x.y, x.z];
        let d = self.eval_scalar(p);
        let eps = 1.0e-5;
        let gx = (self.eval_scalar([p[0] + eps, p[1], p[2]])
            - self.eval_scalar([p[0] - eps, p[1], p[2]]))
            / (2.0 * eps);
        let gy = (self.eval_scalar([p[0], p[1] + eps, p[2]])
            - self.eval_scalar([p[0], p[1] - eps, p[2]]))
            / (2.0 * eps);
        let gz = (self.eval_scalar([p[0], p[1], p[2] + eps])
            - self.eval_scalar([p[0], p[1], p[2] - eps]))
            / (2.0 * eps);
        let gn = det::sqrt(gx * gx + gy * gy + gz * gz);
        let gradient = if gn > 1.0e-12 {
            Some(Vec3::new(gx / gn, gy / gn, gz / gn))
        } else {
            None
        };
        ChartSample {
            signed_distance: d,
            gradient,
            lipschitz: None,
            error: NumericalCertificate::estimate(d - 1.0e-4, d + 1.0e-4),
        }
    }

    fn support(&self) -> Aabb {
        Aabb::new(
            Point3::new(self.lo[0], self.lo[1], self.lo[2]),
            Point3::new(self.hi[0], self.hi[1], self.hi[2]),
        )
    }
}

type PlcSurface = (Vec<[f64; 3]>, Vec<[u32; 3]>);

/// Weld identical vertices in a `Soup` and drop zero-area/degenerate triangles.
fn soup_to_plc(soup: &Soup) -> Result<PlcSurface, String> {
    let mut verts: Vec<[f64; 3]> = Vec::new();
    let mut index: BTreeMap<[u64; 3], u32> = BTreeMap::new();
    let mut remap: Vec<u32> = Vec::with_capacity(soup.positions.len());
    for p in &soup.positions {
        let key = [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
        let id = if let Some(&existing) = index.get(&key) {
            existing
        } else {
            let id = u32::try_from(verts.len())
                .map_err(|_| "extracted surface vertex count exceeds u32::MAX".to_owned())?;
            verts.push([p.x, p.y, p.z]);
            index.insert(key, id);
            id
        };
        remap.push(id);
    }
    let mut tris = Vec::with_capacity(soup.triangles.len());
    for &[a, b, c] in &soup.triangles {
        let ra = remap[a as usize];
        let rb = remap[b as usize];
        let rc = remap[c as usize];
        if ra == rb || rb == rc || ra == rc {
            continue;
        }
        let pa = verts[ra as usize];
        let pb = verts[rb as usize];
        let pc = verts[rc as usize];
        let u = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
        let v = [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]];
        let cx = u[1] * v[2] - u[2] * v[1];
        let cy = u[2] * v[0] - u[0] * v[2];
        let cz = u[0] * v[1] - u[1] * v[0];
        if cx * cx + cy * cy + cz * cz <= 1.0e-28 {
            continue;
        }
        tris.push([ra, rb, rc]);
    }
    Ok((verts, tris))
}

fn signed_shell_volume(verts: &[[f64; 3]], tris: &[[u32; 3]]) -> f64 {
    let mut sum = 0.0_f64;
    for &[a, b, c] in tris {
        let pa = verts[a as usize];
        let pb = verts[b as usize];
        let pc = verts[c as usize];
        let cross = [
            pb[1] * pc[2] - pb[2] * pc[1],
            pb[2] * pc[0] - pb[0] * pc[2],
            pb[0] * pc[1] - pb[1] * pc[0],
        ];
        sum += pa[0] * cross[0] + pa[1] * cross[1] + pa[2] * cross[2];
    }
    sum / 6.0
}

fn split_triangle_components(tris: &[[u32; 3]]) -> Vec<Vec<[u32; 3]>> {
    let mut vert_to_tris: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (ti, &tri) in tris.iter().enumerate() {
        for v in tri {
            vert_to_tris.entry(v).or_default().push(ti);
        }
    }
    let mut visited = vec![false; tris.len()];
    let mut components = Vec::new();
    for start in 0..tris.len() {
        if visited[start] {
            continue;
        }
        let mut stack = vec![start];
        visited[start] = true;
        let mut comp = Vec::new();
        while let Some(ti) = stack.pop() {
            let tri = tris[ti];
            comp.push(tri);
            for v in tri {
                if let Some(adj) = vert_to_tris.get(&v) {
                    for &nti in adj {
                        if !visited[nti] {
                            visited[nti] = true;
                            stack.push(nti);
                        }
                    }
                }
            }
        }
        components.push(comp);
    }
    components
}

fn build_sub_soup(verts: &[[f64; 3]], tris: &[[u32; 3]]) -> Soup {
    let positions: Vec<Point3> = verts
        .iter()
        .map(|p| Point3::new(p[0], p[1], p[2]))
        .collect();
    Soup {
        positions,
        triangles: tris.to_vec(),
    }
}

fn find_interior_seed(
    verts: &[[f64; 3]],
    outward_tris: &[[u32; 3]],
    chart: &DensityIsoChart,
    iso_h_m: f64,
) -> Option<[f64; 3]> {
    let sub_soup = build_sub_soup(verts, outward_tris);
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for &[a, b, c] in outward_tris {
        for vid in [a, b, c] {
            let p = verts[vid as usize];
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
    }
    let mut candidates: Vec<[f64; 3]> = Vec::new();
    for ix in 1..=3 {
        for iy in 1..=3 {
            for iz in 1..=3 {
                candidates.push([
                    lo[0] + (hi[0] - lo[0]) * (ix as f64 / 4.0),
                    lo[1] + (hi[1] - lo[1]) * (iy as f64 / 4.0),
                    lo[2] + (hi[2] - lo[2]) * (iz as f64 / 4.0),
                ]);
            }
        }
    }
    let step = (outward_tris.len() / 24).max(1);
    for &[a, b, c] in outward_tris.iter().step_by(step) {
        let pa = verts[a as usize];
        let pb = verts[b as usize];
        let pc = verts[c as usize];
        let u = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
        let v = [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]];
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let nn = det::sqrt(n[0] * n[0] + n[1] * n[1] + n[2] * n[2]);
        if nn <= 1.0e-15 {
            continue;
        }
        let cen = [
            (pa[0] + pb[0] + pc[0]) / 3.0,
            (pa[1] + pb[1] + pc[1]) / 3.0,
            (pa[2] + pb[2] + pc[2]) / 3.0,
        ];
        for &scale in &[0.15, 0.35, 0.75, 1.5] {
            let d = scale * iso_h_m;
            candidates.push([
                cen[0] - d * (n[0] / nn),
                cen[1] - d * (n[1] / nn),
                cen[2] - d * (n[2] / nn),
            ]);
        }
    }
    let mut best: Option<([f64; 3], f64)> = None;
    for p in candidates {
        let w = winding_exact(&sub_soup, Point3::new(p[0], p[1], p[2]));
        if w > 0.9 {
            let margin = chart.eval_scalar(p).abs();
            if best.is_none_or(|(_, bm)| margin > bm) {
                best = Some((p, margin));
            }
        }
    }
    best.map(|(p, _)| p)
}

/// Attempt to extract the level-0.5 surface via `dual_contour`, decompose outer solid and any
/// enclosed hollow cavity shells (`RegionKind::Cavity`), and build a body-fitted conforming
/// tetrahedral mesh via `fs_mesh::volumetricize`.
#[allow(clippy::type_complexity)]
fn extract_and_mesh_density(
    counts: [usize; 3],
    cell_keys: &[[usize; 3]],
    projected_rho: &[f64],
    iso_h_m: f64,
) -> Result<(Vec<[f64; 3]>, Vec<[usize; 4]>, usize), String> {
    let [nx, ny, nz] = counts;
    let mut rho_grid = vec![0.0_f64; nx * ny * nz];
    let mut active = vec![false; nx * ny * nz];
    for (i, key) in cell_keys.iter().enumerate() {
        let slot = (key[2] * ny + key[1]) * nx + key[0];
        rho_grid[slot] = projected_rho[i];
        active[slot] = true;
    }
    // Extrapolate inactive background cells outside the keep-in cylinder from their nearest
    // originally active in-slice neighbor so trilinear interpolation never dips artificially
    // at the curved cylinder wall.
    for iz in 0..nz {
        for iy in 0..ny {
            for ix in 0..nx {
                let slot = (iz * ny + iy) * nx + ix;
                if !active[slot] {
                    let mut best_d2 = usize::MAX;
                    let mut best_val = 0.0_f64;
                    for oy in 0..ny {
                        for oz in 0..nz {
                            let src = (oz * ny + oy) * nx + ix;
                            if active[src] {
                                let dy = iy.abs_diff(oy);
                                let dz = iz.abs_diff(oz);
                                let d2 = dy * dy + dz * dz;
                                if d2 < best_d2 {
                                    best_d2 = d2;
                                    best_val = rho_grid[src];
                                }
                            }
                        }
                    }
                    rho_grid[slot] = best_val;
                }
            }
        }
    }
    let chart = DensityIsoChart {
        counts,
        lo: [0.0, -KEEP_IN_RADIUS_M, -KEEP_IN_RADIUS_M],
        hi: [LINK_LENGTH_M, KEEP_IN_RADIUS_M, KEEP_IN_RADIUS_M],
        rho_grid,
        level: 0.5,
        radius_m: KEEP_IN_RADIUS_M,
        scale_m: iso_h_m,
    };

    with_cx(|cx| {
        let (soup, _stats) = dual_contour(&chart, DcOptions::sharp(iso_h_m), cx)
            .map_err(|e| format!("dual_contour failed: {e:?}"))?;
        let tri_count = soup.triangles.len();
        if tri_count < 4 {
            return Err(format!("dual_contour produced only {tri_count} triangles"));
        }
        let knee_seed = Point3::new(0.5 * BOSS_LENGTH_M, 0.0, 0.0);
        let foot_seed = Point3::new(LINK_LENGTH_M - 0.5 * BOSS_LENGTH_M, 0.0, 0.0);
        let (verts, all_tris) = soup_to_plc(&soup)?;
        let components = split_triangle_components(&all_tris);
        let mut comp_summary = String::new();
        for (ci, comp) in components.iter().enumerate().take(6) {
            let sub = build_sub_soup(&verts, comp);
            let wk = winding_exact(&sub, knee_seed);
            let wf = winding_exact(&sub, foot_seed);
            let mut xmin = f64::INFINITY;
            let mut xmax = f64::NEG_INFINITY;
            for &[a, b, c] in comp {
                for vid in [a, b, c] {
                    let x = verts[vid as usize][0];
                    xmin = xmin.min(x);
                    xmax = xmax.max(x);
                }
            }
            let _ = write!(
                comp_summary,
                " c{ci}[t={},x={xmin:.3}..{xmax:.3},wk={wk:.2},wf={wf:.2}]",
                comp.len()
            );
        }
        eprintln!(
            "progress: mesh_components count={}{comp_summary}",
            components.len()
        );

        // Locate the outer solid shell enclosing the knee boss.
        let mut main_idx: Option<usize> = None;
        let mut main_abs_vol = 0.0_f64;
        for (ci, comp) in components.iter().enumerate() {
            let sub = build_sub_soup(&verts, comp);
            let w = winding_exact(&sub, knee_seed);
            let av = signed_shell_volume(&verts, comp).abs();
            if w.abs() > 0.5 && av > main_abs_vol {
                main_abs_vol = av;
                main_idx = Some(ci);
            }
        }
        let main_ci = main_idx.ok_or_else(|| {
            "extracted level-0.5 surface has no closed shell enclosing knee boss".to_owned()
        })?;
        let mut main_tris = components[main_ci].clone();
        if signed_shell_volume(&verts, &main_tris) < 0.0 {
            for t in &mut main_tris {
                t.swap(1, 2);
            }
        }
        let main_soup = build_sub_soup(&verts, &main_tris);
        let w_foot = winding_exact(&main_soup, foot_seed);
        if w_foot.abs() < 0.5 {
            return Err(format!(
                "extracted level-0.5 solid shell does not connect knee boss to foot boss (w_foot={w_foot:.4})"
            ));
        }

        // Seed any enclosed hollow cavities (`RegionKind::Cavity`) inside the main solid shell
        // and discard detached floating exterior droplets so `volumetricize` receives a clean PLC.
        let mut solid_tris = main_tris;
        let mut cavity_specs: Vec<RegionSpec> = Vec::new();
        let mut next_region_id = 2u32;
        for (ci, comp) in components.iter().enumerate() {
            if ci == main_ci {
                continue;
            }
            let mut outward = comp.clone();
            let vol = signed_shell_volume(&verts, &outward);
            if vol.abs() < 1.0e-12 {
                continue;
            }
            if vol < 0.0 {
                for t in &mut outward {
                    t.swap(1, 2);
                }
            }
            let Some(seed) = find_interior_seed(&verts, &outward, &chart, iso_h_m) else {
                continue;
            };
            let inside_main =
                winding_exact(&main_soup, Point3::new(seed[0], seed[1], seed[2])) > 0.5;
            if !inside_main || chart.eval_scalar(seed) <= 0.0 {
                continue;
            }
            // Enclosed hollow void cavity: add inward-facing boundary to solid shell + outward Cavity region.
            for &[a, b, c] in &outward {
                solid_tris.push([a, c, b]);
            }
            cavity_specs.push(RegionSpec {
                id: RegionId(next_region_id),
                kind: RegionKind::Cavity,
                seed,
                triangles: outward,
            });
            next_region_id += 1;
        }

        // Compact shared vertex table to only vertices referenced by retained solid + cavity shells.
        let mut old_to_new: BTreeMap<u32, u32> = BTreeMap::new();
        let mut compact_verts: Vec<[f64; 3]> = Vec::new();
        let mut remap_tri_list = |tris: &mut Vec<[u32; 3]>| {
            for t in tris.iter_mut() {
                for vid in t.iter_mut() {
                    let nid = *old_to_new.entry(*vid).or_insert_with(|| {
                        let idx = compact_verts.len() as u32;
                        compact_verts.push(verts[*vid as usize]);
                        idx
                    });
                    *vid = nid;
                }
            }
        };
        remap_tri_list(&mut solid_tris);
        for cav in &mut cavity_specs {
            remap_tri_list(&mut cav.triangles);
        }

        let mut regions = Vec::with_capacity(1 + cavity_specs.len());
        regions.push(RegionSpec {
            id: RegionId(1),
            kind: RegionKind::Solid,
            seed: [knee_seed.x, knee_seed.y, knee_seed.z],
            triangles: solid_tris,
        });
        regions.extend(cavity_specs);

        let mut policy = VolumetricPolicy::fixture_default("m");
        policy.max_vertices = 32_768;
        policy.max_tets = 250_000;
        let plc = UnverifiedPlc::new(compact_verts, regions);
        let audited =
            volumetricize(plc, policy, cx).map_err(|e| format!("fs-mesh volumetricize: {e:?}"))?;
        let raw_positions = audited.labeled().positions();
        let raw_tets = audited.labeled().tets();
        if raw_tets.is_empty() {
            return Err("volumetricize returned zero tetrahedra".to_owned());
        }
        // Compact to vertices referenced by retained solid tets so discarded cavity Steiner
        // points never enter `promote_p1_to_p2`.
        let mut vert_remap: BTreeMap<u32, usize> = BTreeMap::new();
        let mut positions: Vec<[f64; 3]> = Vec::new();
        let mut tets: Vec<[usize; 4]> = Vec::with_capacity(raw_tets.len());
        for &t in raw_tets {
            let mut mapped = [0usize; 4];
            for k in 0..4 {
                let vid = t[k];
                let nid = *vert_remap.entry(vid).or_insert_with(|| {
                    let idx = positions.len();
                    positions.push(raw_positions[vid as usize]);
                    idx
                });
                mapped[k] = nid;
            }
            tets.push(mapped);
        }
        Ok((positions, tets, tri_count))
    })
}

type LowerLegOperator = (CutElasticity3, Vec<PhysicalRegion3>, [Vec<f64>; 3]);

/// Build the 3-D CutFEM cylindrical keep-in operator with wrought Al 6061-T6 stiffness and
/// exact lumped foot end mass embedded in the frozen foot-boss cell density.
fn build_lower_leg_operator(
    counts: [usize; 3],
    include_end_mass: bool,
) -> Result<LowerLegOperator, String> {
    let domain = HexCell::try_new(
        [0.0, -KEEP_IN_RADIUS_M, -KEEP_IN_RADIUS_M],
        [LINK_LENGTH_M, KEEP_IN_RADIUS_M, KEEP_IN_RADIUS_M],
    )
    .map_err(|e| format!("domain HexCell failed: {e:?}"))?;
    let sdf = CylinderKeepInSdf {
        radius_m: KEEP_IN_RADIUS_M,
    };

    // Mandel stiffness matrix for isotropic AA6061-T6.
    let lambda = AL_E_PA * AL_NU / ((1.0 + AL_NU) * (1.0 - 2.0 * AL_NU));
    let mu_shear = AL_E_PA / (2.0 * (1.0 + AL_NU));
    let mut tensor = [[0.0_f64; 6]; 6];
    for (r, row) in tensor.iter_mut().enumerate().take(3) {
        for cell in row.iter_mut().take(3) {
            *cell = lambda;
        }
        row[r] += 2.0 * mu_shear;
    }
    for (r, row) in tensor.iter_mut().enumerate().skip(3) {
        row[r] = 2.0 * mu_shear;
    }
    let body_hash = ContentHash(fs_blake3::hash_bytes(b"PILOT-FOUNDRY-03:AA6061-body").0);
    let foot_hash = ContentHash(fs_blake3::hash_bytes(b"PILOT-FOUNDRY-03:AA6061-foot-boss").0);

    // Measure foot boss volume first on a probe pass so end mass density is exact.
    let mut poll = |_| ControlFlow::Continue(());
    let mut q_probe = QuadratureControl3::new(
        QuadratureOptions3 {
            depth: 1,
            ..Default::default()
        },
        &mut poll,
    )
    .map_err(|e| format!("probe quadrature failed: {e:?}"))?;
    let probe_op = CutElasticity3::build(
        domain,
        counts,
        &sdf,
        &IsotropicElastic::new(AL_E_PA, AL_NU, AL_RHO_KG_M3)
            .map_err(|e| format!("probe elastic: {e:?}"))?,
        &|p| p[0] <= 1.0e-12,
        ElasticityOptions3::default(),
        &mut q_probe,
    )
    .map_err(|e| format!("probe CutElasticity3 failed: {e:?}"))?;

    let hx = LINK_LENGTH_M / (counts[0] as f64);
    let hy = (2.0 * KEEP_IN_RADIUS_M) / (counts[1] as f64);
    let hz = (2.0 * KEEP_IN_RADIUS_M) / (counts[2] as f64);
    let keys = probe_op.cell_keys();
    let vols = probe_op.volumes();
    let mut foot_boss_vol = 0.0_f64;
    let mut regions = Vec::with_capacity(keys.len());
    for (i, key) in keys.iter().enumerate() {
        let cx = (key[0] as f64 + 0.5) * hx;
        let cy = -KEEP_IN_RADIUS_M + (key[1] as f64 + 0.5) * hy;
        let cz = -KEEP_IN_RADIUS_M + (key[2] as f64 + 0.5) * hz;
        let r2 = cy * cy + cz * cz;
        let in_knee =
            cx <= BOSS_LENGTH_M + 1.0e-12 && r2 <= BOSS_RADIUS_M * BOSS_RADIUS_M + 1.0e-12;
        let in_foot = cx >= LINK_LENGTH_M - BOSS_LENGTH_M - 1.0e-12
            && r2 <= BOSS_RADIUS_M * BOSS_RADIUS_M + 1.0e-12;
        if in_foot {
            foot_boss_vol += vols[i];
        }
        regions.push(if in_knee || in_foot {
            PhysicalRegion3::Solid
        } else {
            PhysicalRegion3::Design
        });
    }
    if foot_boss_vol <= 0.0 {
        return Err("foot port boss captured zero volume on CutFEM grid".to_owned());
    }
    let foot_rho = if include_end_mass {
        AL_RHO_KG_M3 + FOOT_END_MASS_KG / foot_boss_vol
    } else {
        AL_RHO_KG_M3
    };

    let field = |cell: HexCell| {
        let lo = cell.lo();
        let hi = cell.hi();
        let cx = 0.5 * (lo[0] + hi[0]);
        let cy = 0.5 * (lo[1] + hi[1]);
        let cz = 0.5 * (lo[2] + hi[2]);
        let r2 = cy * cy + cz * cz;
        let in_foot = cx >= LINK_LENGTH_M - BOSS_LENGTH_M - 1.0e-12
            && r2 <= BOSS_RADIUS_M * BOSS_RADIUS_M + 1.0e-12;
        let (rho, h) = if in_foot {
            (foot_rho, foot_hash)
        } else {
            (AL_RHO_KG_M3, body_hash)
        };
        ElasticAcousticState::try_new_mandel(tensor, rho, h, 0.05)
            .map_err(|_| ElasticityError3::Invalid("invalid wrought AA6061-T6 state"))
    };

    let mut poll2 = |_| ControlFlow::Continue(());
    let mut q_main = QuadratureControl3::new(
        QuadratureOptions3 {
            depth: 1,
            ..Default::default()
        },
        &mut poll2,
    )
    .map_err(|e| format!("main quadrature failed: {e:?}"))?;
    let op = CutElasticity3::build_with_material_field(
        domain,
        counts,
        &sdf,
        ElasticMaterialField3::ByCell(&field),
        &|p| p[0] <= 1.0e-12,
        ElasticityOptions3::default(),
        &mut q_main,
    )
    .map_err(|e| format!("CutElasticity3::build_with_material_field failed: {e:?}"))?;

    // Build the 3 distinct static load vectors on the foot boss + uniform gravity.
    // Measure the exact quadrature-integrated foot-boss volume on `op` so the applied
    // force resultant equals `(F_x, F_y, F_z)` to floating-point precision.
    let in_foot_pt = |p: [f64; 3]| -> bool {
        let r2 = p[1] * p[1] + p[2] * p[2];
        p[0] >= LINK_LENGTH_M - BOSS_LENGTH_M - 1.0e-12
            && r2 <= BOSS_RADIUS_M * BOSS_RADIUS_M + 1.0e-12
    };
    let unit_foot_rhs = op
        .body_load(
            &|p| {
                if in_foot_pt(p) {
                    [1.0, 0.0, 0.0]
                } else {
                    [0.0, 0.0, 0.0]
                }
            },
            || ControlFlow::Continue(()),
        )
        .map_err(|e| format!("unit foot boss volume integral failed: {e:?}"))?;
    let foot_quad_vol: f64 = unit_foot_rhs.iter().step_by(3).sum();
    if foot_quad_vol <= 0.0 || !foot_quad_vol.is_finite() {
        return Err("foot port boss quadrature volume is non-positive".to_owned());
    }

    let cases = analytic_load_cases();
    let g_link = gravity_in_link_frame();
    let mut load_vecs: Vec<Vec<f64>> = Vec::with_capacity(3);
    for c in &cases {
        let f_density = [
            c.foot_force_link_n[0] / foot_quad_vol,
            c.foot_force_link_n[1] / foot_quad_vol,
            c.foot_force_link_n[2] / foot_quad_vol,
        ];
        let rhs = op
            .body_load(
                &|p| {
                    if in_foot_pt(p) {
                        [
                            f_density[0] + foot_rho * g_link[0],
                            f_density[1] + foot_rho * g_link[1],
                            f_density[2] + foot_rho * g_link[2],
                        ]
                    } else {
                        [
                            AL_RHO_KG_M3 * g_link[0],
                            AL_RHO_KG_M3 * g_link[1],
                            AL_RHO_KG_M3 * g_link[2],
                        ]
                    }
                },
                || ControlFlow::Continue(()),
            )
            .map_err(|e| format!("body_load for {} failed: {e:?}", c.name))?;
        load_vecs.push(rhs);
    }
    let [l0, l1, l2]: [Vec<f64>; 3] = load_vecs
        .try_into()
        .map_err(|_| "expected 3 load vectors".to_owned())?;
    Ok((op, regions, [l0, l1, l2]))
}

/// Result of one candidate optimization + extraction + independent body-fitted evaluation.
#[derive(Debug, Clone)]
pub struct CandidateEval {
    pub attempt: usize,
    pub target_mode_hz: f64,
    pub optimizer_mass_kg: f64,
    pub optimizer_volume_fraction: f64,
    pub optimizer_first_mode_hz: f64,
    pub optimizer_stress_max_mpa: f64,
    pub meshed: bool,
    pub mesh_triangles: usize,
    pub mesh_tets: usize,
    pub mesh_error: Option<String>,
    pub m_opt_kg: Option<f64>,
    pub f_opt_hz: Option<f64>,
    pub peak_vm_opt_mpa: Option<f64>,
    pub u_fatigue_opt: Option<f64>,
    pub feasible: bool,
    pub wall_s: f64,
}

/// Run the 3-D topology optimization for the lower-leg link at target first-mode floor `target_mode_hz`
/// and stress cap `stress_cap_pa`, then extract level 0.5, mesh via `fs-mesh`, and run independent `tet10` checks.
fn run_candidate_solve(
    counts: [usize; 3],
    attempt: usize,
    target_mode_hz: f64,
    stress_cap_pa: f64,
    enforced_mode: bool,
    u_tube: f64,
    f_tube: f64,
) -> Result<CandidateEval, String> {
    let t0 = Instant::now();
    let (op, regions, [l0, l1, l2]) = build_lower_leg_operator(counts, true)?;
    let mass_op = op
        .prepare_material_mass(500_000, || ControlFlow::Continue(()))
        .map_err(|e| format!("prepare_material_mass failed: {e:?}"))?;

    let mut study = CutDensityStudy3::new(
        op,
        4.5e-3, // 4.5 mm Helmholtz minimum length scale
        SimpParams {
            penal: 3.0,
            e_min: if enforced_mode { 2.0e-3 } else { 1.0e-4 },
            beta: if enforced_mode { 5.0 } else { 2.0 },
            eta: 0.5,
        },
    )
    .with_physical_regions(regions.clone())
    .map_err(|e| format!("with_physical_regions failed: {e:?}"))?;

    let loads = [
        LoadCase {
            force: &l0,
            weight: 0.2,
        },
        LoadCase {
            force: &l1,
            weight: 0.3,
        },
        LoadCase {
            force: &l2,
            weight: 0.5,
        },
    ];
    let mut poll_sc = |_| ControlFlow::Continue(());
    let mut control = SolveControl::new(
        SolveBudget {
            total_iterations: 2_000_000,
            ..Default::default()
        },
        &mut poll_sc,
    );

    // Stage A: Multi-load compliance initialization (shapes sagittal flanges for cases a/b/c).
    // Bisect a feasible uniform design density so the projected volume (including frozen Solid
    // knee/foot bosses at rho=1.0) strictly respects `init_vf` before entering OC.
    let init_vf: f64 = if enforced_mode {
        match attempt {
            0 => 0.18,
            1 => 0.28,
            2 => 0.40,
            _ => 0.55,
        }
    } else {
        0.25
    };
    let make_uniform_rho = |r_design: f64| -> Vec<f64> {
        regions
            .iter()
            .map(|reg| match reg {
                PhysicalRegion3::Solid => 1.0,
                PhysicalRegion3::Void => 0.0,
                PhysicalRegion3::Design => r_design,
            })
            .collect()
    };
    let mut lo_r = if enforced_mode { 0.05_f64 } else { 0.08_f64 };
    let mut hi_r = 0.95_f64;
    let target_start_vf = (init_vf - 2.0e-3).max(if enforced_mode { 0.05 } else { 0.08 });
    let mut rho_init = make_uniform_rho(lo_r);
    for _ in 0..18 {
        let mid = 0.5 * (lo_r + hi_r);
        let probe = make_uniform_rho(mid);
        let (vol, _) = study
            .volume_and_gradient(&probe, &mut control)
            .map_err(|e| format!("initial volume probe failed: {e:?}"))?;
        if vol <= target_start_vf {
            lo_r = mid;
            rho_init = probe;
        } else {
            hi_r = mid;
        }
    }

    // Use density_floor = 0.05 with beta = 5.0, e_min = 2e-3 for modal optimization (crisp void
    // preventing ersatz stiffness bridging while keeping matrix-free CG well conditioned within E0)
    // and density_floor = 0.08 with beta = 2.0, e_min = 1e-4 for the relaxed-stress null control
    // (projected(0.08) = 0.04975 > r_turnover(q=1.0, p=3.0, e_min=1e-4) = 0.03684).
    let (projected_rho, opt_mass_kg, opt_vf, opt_mode_hz, opt_stress_mpa) = if enforced_mode {
        let (start_vol, _) = study
            .volume_and_gradient(&rho_init, &mut control)
            .map_err(|e| format!("final initial volume probe failed: {e:?}"))?;
        let oc_vf = init_vf.max(start_vol + 2.0e-3).min(0.95);
        let oc_rep = controlled_sdf3_optimality_criteria(
            &mut study,
            &loads,
            &rho_init,
            MultiLoadOcOptions {
                volume_fraction: oc_vf,
                max_iterations: 10,
                move_limit: 0.15,
                change_tolerance: 2.0e-3,
                ..Default::default()
            },
            &mut control,
        );
        {
            let mut oc_slices = vec![0usize; counts[0]];
            if oc_rep.projected_rho.len() == study.cells() {
                for (i, key) in study.operator().cell_keys().iter().enumerate() {
                    if oc_rep.projected_rho[i] >= 0.5 {
                        oc_slices[key[0]] += 1;
                    }
                }
            }
            eprintln!(
                "progress: stage_a attempt={attempt} enforced={enforced_mode} iters={} term={:?} wall_s={:.1} oc_slices={oc_slices:?}",
                oc_rep.history.len(),
                oc_rep.termination,
                t0.elapsed().as_secs_f64()
            );
        }
        let seed_rho = if oc_rep.rho.len() == study.cells() {
            &oc_rep.rho
        } else {
            &rho_init
        };
        let rho_start: Vec<f64> = seed_rho.iter().map(|r| r.clamp(0.05, 1.0)).collect();
        // Stage B: Minimum-mass eigenfrequency design subject to f_1 >= target_mode_hz.
        // Start with count = 2 to aggregate the nearly-axisymmetric {y, z} fundamental bending
        // doublet of the cylindrical link without triggering a false cluster-crossing breakdown;
        // fall back to count = 1 or 3 if an asymmetric iterate puts a gap elsewhere.
        let pi = std::f64::consts::PI;
        let omega_req = 2.0 * pi * target_mode_hz;
        let eig_req = omega_req * omega_req;
        let mut chosen_modal = None;
        let mut last_modal_err = String::new();
        for mode_count in [2usize, 1, 3] {
            let candidate_opts = Sdf3EigenfrequencyOptions3 {
                solver: MatrixFreeEigenOptions {
                    count: mode_count,
                    oversampling: 2,
                    max_iterations: 8,
                    relative_tolerance: 2.0e-3,
                    linear_tolerance: 5.0e-5,
                    seed: 17,
                },
                aggregation_beta: 20.0 / eig_req,
            };
            match study.evaluate_eigenfrequency(&mass_op, &rho_start, candidate_opts, &mut control)
            {
                Ok(ev) => {
                    chosen_modal = Some((candidate_opts, ev));
                    break;
                }
                Err(e) => {
                    last_modal_err = format!("{e:?}");
                }
            }
        }
        let (freq_opts, base_eval) = chosen_modal
            .ok_or_else(|| format!("baseline modal evaluate failed: {last_modal_err}"))?;
        let goal = Sdf3EigenfrequencyGoal3::MinimumMaterial {
            objective: MinimumMaterialObjective3::MassKg {
                scale_kg: base_eval.physical_mass_kg,
            },
            volume_scale: 1.0,
        };
        let settings = Sdf3EigenfrequencyDesignOptions3 {
            frequency: freq_opts,
            eigenvalue_reference: eig_req,
            density_floor: 0.05,
            gradient_check: GradientCheckOptions {
                step: 1.0e-4,
                relative_tolerance: 5.0e-2,
            },
            optimizer: ProjectedAlOptions {
                max_evaluations: 12,
                max_backtracks: 4,
                max_spectral_step: 0.15,
                tolerance: 1.0e-2,
                ..Default::default()
            },
        };
        let mut design = Sdf3EigenfrequencyDesign3::new(
            &mut study,
            &mass_op,
            &rho_start,
            goal,
            settings,
            &mut control,
        )
        .map_err(|e| format!("Sdf3EigenfrequencyDesign3::new failed: {e:?}"))?;
        if let Err(e) = design.run(3) {
            eprintln!("warn: modal design.run attempt {attempt} stopped: {e:?}");
        }
        let best_pt = design
            .recheck_best()
            .ok()
            .flatten()
            .unwrap_or_else(|| design.accepted().clone());
        let rho_best = best_pt.rho.clone();
        let proj = best_pt.evaluation.projected_rho.clone();
        let m_struct = (best_pt.evaluation.physical_mass_kg - FOOT_END_MASS_KG).max(0.0);
        let vf = best_pt.evaluation.volume_fraction;
        let f_opt_cut =
            det::sqrt(best_pt.evaluation.objective.modal.values[0].max(0.0)) / (2.0 * pi);
        let s_eval = study
            .evaluate_stress(&rho_best, &loads, StressOptions3::default(), &mut control)
            .map_err(|e| format!("post-modal stress check failed: {e:?}"))?;
        (
            proj,
            m_struct,
            vf,
            f_opt_cut,
            s_eval.sampled_physical_max * 1.0e-6,
        )
    } else {
        // Null control: stress cap relaxed 10x (1200 MPa) and mode floor removed (0 Hz).
        // Start directly in StressDesignStudy3 from the feasible uniform field (skipping Stage A OC,
        // which rejects slightly positive body-force compliance sensitivities under gravity).
        let rho_start: Vec<f64> = rho_init.iter().map(|r| r.clamp(0.08, 1.0)).collect();
        let s_opts = StressDesignOptions3 {
            stress: StressOptions3::default(),
            stress_limit: stress_cap_pa,
            density_floor: 0.08,
            optimizer: ProjectedAlOptions {
                max_evaluations: 24,
                max_backtracks: 4,
                max_spectral_step: 0.15,
                tolerance: 1.0e-2,
                ..Default::default()
            },
        };
        let mut s_design =
            StressDesignStudy3::new(&mut study, &loads, &rho_start, s_opts, &mut control)
                .map_err(|e| format!("StressDesignStudy3::new (null control) failed: {e:?}"))?;
        if let Err(e) = s_design.run(12) {
            eprintln!("warn: null-control StressDesignStudy3::run stopped: {e:?}");
        }
        let retained = s_design
            .best_feasible()
            .unwrap_or_else(|| s_design.accepted());
        let proj = retained.projected_rho.clone();
        let vf = retained.volume_fraction;
        let stress_max_mpa = retained.sampled_physical_max * 1.0e-6;
        drop(s_design);
        let m_struct = AL_RHO_KG_M3
            * study
                .operator()
                .volumes()
                .iter()
                .zip(proj.iter())
                .map(|(&v, &r)| v * r)
                .sum::<f64>();
        (proj, m_struct, vf, 0.0, stress_max_mpa)
    };

    // Level-0.5 surface extraction & independent body-fitted tetrahedral volumetricization.
    let cell_keys = study.operator().cell_keys();
    let iso_h = 4.0e-3; // 4 mm dual-contouring cell spacing
    let ge_half = projected_rho.iter().filter(|&&r| r >= 0.5).count();
    let mut slice_counts = vec![0usize; counts[0]];
    for (i, key) in cell_keys.iter().enumerate() {
        if projected_rho[i] >= 0.5 {
            slice_counts[key[0]] += 1;
        }
    }
    eprintln!(
        "progress: pre-mesh attempt={attempt} enforced={enforced_mode} cells={} ge_0.5={ge_half} slices={slice_counts:?} vf={opt_vf:.4} opt_mass={opt_mass_kg:.5}",
        projected_rho.len()
    );
    match extract_and_mesh_density(counts, &cell_keys, &projected_rho, iso_h) {
        Ok((nodes_p1, tets_p1, tri_count)) => {
            // Independent body-fitted tet10 evaluation across all 3 static cases + modal + fatigue.
            let cases = analytic_load_cases();
            let g_link = gravity_in_link_frame();
            let mut m_opt_kg = 0.0_f64;
            let mut peak_vm_pa = 0.0_f64;
            let mut root_tens = [0.0_f64; 3];
            let mut duties = [0.0_f64; 3];
            for (idx, c) in cases.iter().enumerate() {
                let (m_kg, st) = evaluate_tet10_static(
                    &nodes_p1,
                    &tets_p1,
                    LINK_LENGTH_M,
                    BOSS_LENGTH_M * 0.25,
                    BOSS_LENGTH_M * 0.5,
                    RootClampMode::FullClamp,
                    c.foot_force_link_n,
                    Some(g_link),
                    FOOT_END_MASS_KG,
                    (BOSS_LENGTH_M, LINK_LENGTH_M - BOSS_LENGTH_M),
                    BOSS_LENGTH_M * 3.0,
                )?;
                m_opt_kg = m_kg;
                peak_vm_pa = peak_vm_pa.max(st.peak_vm_span_pa);
                root_tens[idx] = st.peak_root_tensile_xx_pa.max(0.0);
                duties[idx] = c.duty_cycles;
            }
            let u_opt = compute_fatigue_utilization(&root_tens, &duties)?;
            let f_opt = if enforced_mode {
                evaluate_tet10_first_mode_hz(
                    &nodes_p1,
                    &tets_p1,
                    LINK_LENGTH_M,
                    BOSS_LENGTH_M * 0.25,
                    BOSS_LENGTH_M * 0.5,
                    FOOT_END_MASS_KG,
                )?
            } else {
                0.0
            };
            let feasible = if enforced_mode {
                f_opt >= f_tube && u_opt <= u_tube && peak_vm_pa <= stress_cap_pa
            } else {
                peak_vm_pa <= stress_cap_pa
            };
            Ok(CandidateEval {
                attempt,
                target_mode_hz,
                optimizer_mass_kg: opt_mass_kg,
                optimizer_volume_fraction: opt_vf,
                optimizer_first_mode_hz: opt_mode_hz,
                optimizer_stress_max_mpa: opt_stress_mpa,
                meshed: true,
                mesh_triangles: tri_count,
                mesh_tets: tets_p1.len(),
                mesh_error: None,
                m_opt_kg: Some(m_opt_kg),
                f_opt_hz: Some(f_opt),
                peak_vm_opt_mpa: Some(peak_vm_pa * 1.0e-6),
                u_fatigue_opt: Some(u_opt),
                feasible,
                wall_s: t0.elapsed().as_secs_f64(),
            })
        }
        Err(mesh_err) => Ok(CandidateEval {
            attempt,
            target_mode_hz,
            optimizer_mass_kg: opt_mass_kg,
            optimizer_volume_fraction: opt_vf,
            optimizer_first_mode_hz: opt_mode_hz,
            optimizer_stress_max_mpa: opt_stress_mpa,
            meshed: false,
            mesh_triangles: 0,
            mesh_tets: 0,
            mesh_error: Some(mesh_err),
            m_opt_kg: None,
            f_opt_hz: None,
            peak_vm_opt_mpa: None,
            u_fatigue_opt: None,
            feasible: false,
            wall_s: t0.elapsed().as_secs_f64(),
        }),
    }
}

/// Complete registered pilot report for `PILOT-FOUNDRY-03`.
#[derive(Debug, Clone)]
pub struct StructureStage1Report {
    pub protocol_path: String,
    pub protocol_blake3: String,
    pub sibling_pin: String,
    pub design_source: String,
    pub m_rod_kg: f64,
    pub baseline: StockTubeEvaluation,
    pub stock_table: Vec<StockTubeEvaluation>,
    pub candidate: CandidateEval,
    pub attempts: Vec<CandidateEval>,
    pub null_control: CandidateEval,
    pub known_answers: KnownAnswerReport,
    pub saving_vs_tube: Option<f64>,
    pub passes_5pct_clause: Option<bool>,
    pub passes_7pct_clause: Option<bool>,
    pub potency_saving_vs_rod: Option<f64>,
    pub potency_ok: bool,
    pub null_saving_vs_tube: Option<f64>,
    pub null_ok: bool,
    pub verdict: String,
    pub reason: String,
    pub consequence: String,
}

/// Run the complete registered `PILOT-FOUNDRY-03` (`N31b-06`) stage-1 experiment and all controls.
pub fn run_registered_pilot(protocol_file: &Path) -> Result<StructureStage1Report, String> {
    let protocol_blake3 = verify_protocol_hash(protocol_file)?;
    let (baseline, stock_table) = select_baseline_tube(KEEP_IN_RADIUS_M, &STOCK_WALLS_M)?;
    let m_rod_kg =
        AL_RHO_KG_M3 * std::f64::consts::PI * KEEP_IN_RADIUS_M * KEEP_IN_RADIUS_M * LINK_LENGTH_M;

    // Known answers & independence control on body-fitted tet10 + fs-topopt::sdf3.
    let known_answers = run_known_answers_and_independence()?;
    eprintln!(
        "progress: known_answers done (cantilever_ok={} tip_mm={:.4} root_mpa={:.3}, overstress_ok={} u={:.4} x={:.4}, two_bar_ok={} deg={:.2})",
        known_answers.cantilever_ok,
        known_answers.cantilever_tip_mm,
        known_answers.cantilever_root_mpa,
        known_answers.overstress_ok,
        known_answers.overstress_utilization,
        known_answers.overstress_peak_x_m,
        known_answers.two_bar_ok,
        known_answers.two_bar_angle_deg,
    );

    // Constrained 3-D topology optimization with up to 3 tightening retries (4 attempts total).
    // Grid `[21, 4, 4]` gives `hx = 10.0 mm == BOSS_LENGTH_M` and `hy = hz = 7.5 mm` (1.33:1
    // aspect ratio), aligning frozen 10 mm knee/foot bosses exactly with slices 0 and 20 and
    // giving clean 3-D Helmholtz coupling (`r_min = 4.5 mm`: 0.45*hx, 0.60*hy) within E0.
    let counts = [21usize, 4usize, 4usize];
    let target_scales = [1.00_f64, 1.15, 1.35, 1.60];
    let mut attempts = Vec::new();
    let mut chosen: Option<CandidateEval> = None;
    for (idx, &scale) in target_scales.iter().enumerate() {
        let target_hz = baseline.first_mode_hz * scale;
        let eval = run_candidate_solve(
            counts,
            idx,
            target_hz,
            S_ALLOW_PA,
            true,
            baseline.fatigue_utilization,
            baseline.first_mode_hz,
        )?;
        eprintln!(
            "progress: attempt={idx} target_hz={target_hz:.2} opt_mass={:.5} f_cut={:.2} meshed={} m_opt={:?} f_opt={:?} peak_vm={:?} u_opt={:?} feasible={} wall_s={:.1} err={:?}",
            eval.optimizer_mass_kg,
            eval.optimizer_first_mode_hz,
            eval.meshed,
            eval.m_opt_kg,
            eval.f_opt_hz,
            eval.peak_vm_opt_mpa,
            eval.u_fatigue_opt,
            eval.feasible,
            eval.wall_s,
            eval.mesh_error
        );
        let done = eval.feasible;
        attempts.push(eval.clone());
        let replace = match &chosen {
            None => true,
            Some(prev) => {
                eval.feasible
                    || (eval.meshed && !prev.meshed)
                    || (eval.meshed == prev.meshed && !prev.feasible)
            }
        };
        if replace {
            chosen = Some(eval);
        }
        if done {
            break;
        }
    }
    let candidate = chosen.ok_or_else(|| "no candidate solve executed".to_owned())?;

    // Null control: stress cap relaxed 10x (1200 MPa) and mode floor removed (0 Hz).
    let null_control = run_candidate_solve(
        counts,
        0,
        0.0,
        S_ALLOW_PA * 10.0,
        false,
        baseline.fatigue_utilization,
        baseline.first_mode_hz,
    )?;
    eprintln!(
        "progress: null_control opt_mass={:.5} meshed={} m_opt={:?} wall_s={:.1} err={:?}",
        null_control.optimizer_mass_kg,
        null_control.meshed,
        null_control.m_opt_kg,
        null_control.wall_s,
        null_control.mesh_error
    );

    // Evaluate potency & null controls honestly using body-fitted mesh mass when meshed,
    // or optimizer physical mass when surfacing the tool meshing finding.
    let cand_mass_for_controls = candidate.m_opt_kg.unwrap_or(candidate.optimizer_mass_kg);
    let null_mass_for_controls = null_control
        .m_opt_kg
        .unwrap_or(null_control.optimizer_mass_kg);
    let potency_saving_vs_rod = Some(compute_saving(m_rod_kg, cand_mass_for_controls));
    let potency_ok = potency_saving_vs_rod.is_some_and(|s| s > POTENCY_MIN_SAVING);
    let null_saving_vs_tube = Some(compute_saving(baseline.mass_kg, null_mass_for_controls));
    let cand_saving_for_null = compute_saving(baseline.mass_kg, cand_mass_for_controls);
    let null_ok = null_saving_vs_tube.is_some_and(|sn| sn > cand_saving_for_null);

    let known_answers_ok =
        known_answers.cantilever_ok && known_answers.overstress_ok && known_answers.two_bar_ok;
    let (saving_vs_tube, passes_5pct, passes_7pct, verdict, reason, consequence) =
        if !known_answers_ok {
            (
                None,
                None,
                None,
                "inconclusive".to_owned(),
                format!(
                    "inconclusive: known-answer or independence control failed (cantilever_ok={}, overstress_ok={}, two_bar_ok={})",
                    known_answers.cantilever_ok,
                    known_answers.overstress_ok,
                    known_answers.two_bar_ok
                ),
                "inconclusive: independent evaluator known-answer or planted-overstress control failed; no positive or negative verdict may be certified".to_owned(),
            )
        } else if !candidate.meshed {
            let err_msg = candidate
                .mesh_error
                .as_deref()
                .unwrap_or("surface extraction or fs-mesh volumetricization failed");
            (
                None,
                None,
                None,
                "inconclusive".to_owned(),
                format!("inconclusive: tool — {err_msg}"),
                "inconclusive tool finding (OPEN-FOUNDRY-1 / FD-FSIM-30): body-fitted tetrahedral meshing of the extracted level-0.5 density surface failed; topology rung remains blocked and beam-rung catalogue sizing holds until upstream meshing conformity or same-family check decision (N31b-24) resolves it".to_owned(),
            )
        } else {
            let m_opt = candidate.m_opt_kg.unwrap_or(f64::INFINITY);
            let s = compute_saving(baseline.mass_kg, m_opt);
            let p5 = candidate.feasible && s >= CHAPTER_SAVING_THRESHOLD;
            let p7 = candidate.feasible && s >= GATE_SAVING_THRESHOLD;
            if p5 {
                let extra = if p7 {
                    "passes both 5% chapter clause and 7% KILL-TOPOPT line"
                } else {
                    "passes 5% chapter clause but falls below 7% KILL-TOPOPT line"
                };
                (
                    Some(s),
                    Some(p5),
                    Some(p7),
                    "falsifier-rejected".to_owned(),
                    format!("positive stage 1: saving {:.2}% ({extra})", s * 100.0),
                    "positive stage 1: funds stage 2 (N31b-07, 1,000 simulated episodes and 5 loads-mass loop iterations), not the WP-70 topology work package directly; 7% line and window-halving fatigue clause remain gated at stage 2 / M5 GATE-FOUNDRY-05".to_owned(),
                )
            } else {
                let why = if !candidate.feasible {
                    "candidate could not satisfy f_opt >= f_tube and U_opt <= U_tube within three tightening retries".to_owned()
                } else {
                    format!(
                        "saving {:.2}% is below 5% chapter falsifier and 7% KILL-TOPOPT threshold",
                        s * 100.0
                    )
                };
                (
                    Some(s),
                    Some(p5),
                    Some(p7),
                    "falsifier-holds".to_owned(),
                    format!("negative stage 1: {why}"),
                    "negative stage 1: topology optimization rung is not funded; beam-rung sizing of catalogue sections ships as the KILL-TOPOPT fallback (A-15 unaffected)".to_owned(),
                )
            }
        };

    Ok(StructureStage1Report {
        protocol_path: PROTOCOL_PATH.to_owned(),
        protocol_blake3,
        sibling_pin: SIBLING_PIN.to_owned(),
        design_source: DESIGN_SOURCE.to_owned(),
        m_rod_kg,
        baseline,
        stock_table,
        candidate,
        attempts,
        null_control,
        known_answers,
        saving_vs_tube,
        passes_5pct_clause: passes_5pct,
        passes_7pct_clause: passes_7pct,
        potency_saving_vs_rod,
        potency_ok,
        null_saving_vs_tube,
        null_ok,
        verdict,
        reason,
        consequence,
    })
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn fmt_opt_f64(val: Option<f64>, decimals: usize) -> String {
    match val {
        Some(v) if v.is_finite() => format!("{v:.decimals$}"),
        _ => "null".to_owned(),
    }
}

fn fmt_opt_bool(val: Option<bool>) -> &'static str {
    match val {
        Some(true) => "true",
        Some(false) => "false",
        None => "null",
    }
}

fn fmt_opt_str(val: Option<&str>) -> String {
    match val {
        Some(s) => json_escape(s),
        None => "null".to_owned(),
    }
}

/// Serialize [`StructureStage1Report`] as deterministic sorted-key compact UTF-8 JSON with trailing LF.
///
/// Note: wall-clock timing is intentionally excluded from the canonical deterministic receipt
/// digest so repeated runs on the same host are byte-for-byte identical; wall times are printed
/// to stderr/NDJSON logs by the runner script.
#[must_use]
pub fn report_to_canonical_json(r: &StructureStage1Report) -> String {
    let mut out = String::with_capacity(2048);
    let _ = writeln!(
        out,
        "{{\
\"attempts_count\":{},\
\"baseline\":{{\
\"euler_buckling_sf\":{:.3},\
\"f_tube_hz\":{:.6},\
\"local_buckling_sf\":{:.3},\
\"m_tube_kg\":{:.6},\
\"mean_radius_mm\":{:.3},\
\"outer_radius_mm\":{:.3},\
\"peak_vm_mpa\":{:.6},\
\"u_fatigue_tube\":{:.6},\
\"wall_mm\":{:.3}\
}},\
\"candidate\":{{\
\"attempt\":{},\
\"f_opt_hz\":{},\
\"feasible\":{},\
\"m_opt_kg\":{},\
\"mesh_error\":{},\
\"mesh_tets\":{},\
\"mesh_triangles\":{},\
\"meshed\":{},\
\"optimizer_first_mode_hz\":{:.6},\
\"optimizer_mass_kg\":{:.6},\
\"optimizer_stress_max_mpa\":{:.6},\
\"optimizer_volume_fraction\":{:.6},\
\"peak_vm_opt_mpa\":{},\
\"target_mode_hz\":{:.6},\
\"u_fatigue_opt\":{}\
}},\
\"ceiling_robot_mass_max\":0.081000,\
\"consequence\":{},\
\"controls\":{{\
\"independence_planted_overstress\":{{\
\"ok\":{},\
\"peak_x_m\":{:.6},\
\"root_mpa\":{:.6},\
\"unthinned_utilization\":{:.6},\
\"utilization\":{:.6}\
}},\
\"null_relaxed_constraints\":{{\
\"m_null_kg\":{:.6},\
\"meshed\":{},\
\"ok\":{},\
\"saving_vs_tube\":{}\
}},\
\"potency_solid_rod\":{{\
\"m_rod_kg\":{:.6},\
\"meaningless_saving_vs_rod\":{},\
\"ok\":{}\
}}\
}},\
\"design_source\":{},\
\"f_opt_hz\":{},\
\"f_tube_hz\":{:.6},\
\"known_answers\":{{\
\"cantilever\":{{\
\"half_load_deflection_ratio\":{:.6},\
\"half_load_stress_ratio\":{:.6},\
\"ok\":{},\
\"root_mpa\":{:.6},\
\"tip_mm\":{:.6}\
}},\
\"two_bar\":{{\
\"angle_deg\":{:.6},\
\"compliance_analytic_j\":{:.9},\
\"min_volume_analytic_m3\":{:.9},\
\"ok\":{}\
}}\
}},\
\"m_opt_kg\":{},\
\"m_tube_kg\":{:.6},\
\"meshed\":{},\
\"passes_5pct_clause\":{},\
\"passes_7pct_clause\":{},\
\"pilot_id\":\"PILOT-FOUNDRY-03\",\
\"protocol_blake3\":{},\
\"protocol_path\":{},\
\"reason\":{},\
\"saving\":{},\
\"sibling_pin\":{},\
\"u_fatigue_opt\":{},\
\"u_fatigue_tube\":{:.6},\
\"verdict\":{},\
\"window_clause_status\":\"deferred-to-stage-2-N31b-07\"\
}}",
        r.attempts.len(),
        r.baseline.euler_buckling_sf,
        r.baseline.first_mode_hz,
        r.baseline.local_buckling_sf,
        r.baseline.mass_kg,
        r.baseline.section.mean_radius_m * 1.0e3,
        r.baseline.outer_radius_m * 1.0e3,
        r.baseline.peak_vm_pa * 1.0e-6,
        r.baseline.fatigue_utilization,
        r.baseline.wall_m * 1.0e3,
        r.candidate.attempt,
        fmt_opt_f64(r.candidate.f_opt_hz, 6),
        r.candidate.feasible,
        fmt_opt_f64(r.candidate.m_opt_kg, 6),
        fmt_opt_str(r.candidate.mesh_error.as_deref()),
        r.candidate.mesh_tets,
        r.candidate.mesh_triangles,
        r.candidate.meshed,
        r.candidate.optimizer_first_mode_hz,
        r.candidate.optimizer_mass_kg,
        r.candidate.optimizer_stress_max_mpa,
        r.candidate.optimizer_volume_fraction,
        fmt_opt_f64(r.candidate.peak_vm_opt_mpa, 6),
        r.candidate.target_mode_hz,
        fmt_opt_f64(r.candidate.u_fatigue_opt, 6),
        json_escape(&r.consequence),
        r.known_answers.overstress_ok,
        r.known_answers.overstress_peak_x_m,
        r.known_answers.overstress_root_mpa,
        r.known_answers.overstress_unthinned_utilization,
        r.known_answers.overstress_utilization,
        r.null_control
            .m_opt_kg
            .unwrap_or(r.null_control.optimizer_mass_kg),
        r.null_control.meshed,
        r.null_ok,
        fmt_opt_f64(r.null_saving_vs_tube, 6),
        r.m_rod_kg,
        fmt_opt_f64(r.potency_saving_vs_rod, 6),
        r.potency_ok,
        json_escape(&r.design_source),
        fmt_opt_f64(r.candidate.f_opt_hz, 6),
        r.baseline.first_mode_hz,
        r.known_answers.cantilever_half_load_ratio_deflection,
        r.known_answers.cantilever_half_load_ratio_stress,
        r.known_answers.cantilever_ok,
        r.known_answers.cantilever_root_mpa,
        r.known_answers.cantilever_tip_mm,
        r.known_answers.two_bar_angle_deg,
        r.known_answers.two_bar_compliance_analytic_j,
        r.known_answers.two_bar_min_volume_analytic_m3,
        r.known_answers.two_bar_ok,
        fmt_opt_f64(r.candidate.m_opt_kg, 6),
        r.baseline.mass_kg,
        r.candidate.meshed,
        fmt_opt_bool(r.passes_5pct_clause),
        fmt_opt_bool(r.passes_7pct_clause),
        json_escape(&format!("blake3:{}", r.protocol_blake3)),
        json_escape(&r.protocol_path),
        json_escape(&r.reason),
        fmt_opt_f64(r.saving_vs_tube, 6),
        json_escape(&r.sibling_pin),
        fmt_opt_f64(r.candidate.u_fatigue_opt, 6),
        r.baseline.fatigue_utilization,
        json_escape(&r.verdict),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tube_section_formulas() {
        let s = tube_section_properties(15.0e-3, 2.0e-3);
        assert!(
            (s.area_m2 - 1.884_955_592e-4).abs() < 1.0e-11,
            "A={}",
            s.area_m2
        );
        assert!(
            (s.section_modulus_m3 - 1.413_716_694e-6).abs() < 1.0e-13,
            "Z={}",
            s.section_modulus_m3
        );
        assert!(
            (s.second_moment_m4 - 2.120_575_041e-8).abs() < 1.0e-15,
            "I={}",
            s.second_moment_m4
        );
    }

    #[test]
    fn three_cases_are_distinct_instants() {
        let cases = analytic_load_cases();
        assert_eq!(cases.len(), 3);
        assert_eq!(cases[0].name, "four_leg_stance");
        assert_eq!(cases[1].name, "trot");
        assert_eq!(cases[2].name, "trot_traction");
        // Verify each case is a distinct static instant and none combines peaks across instants.
        assert!((cases[0].ground_normal_n - ROBOT_WEIGHT_N / 4.0).abs() < 1.0e-12);
        assert_eq!(cases[0].ground_tangential_n, 0.0);
        assert!((cases[1].ground_normal_n - ROBOT_WEIGHT_N / 2.0).abs() < 1.0e-12);
        assert_eq!(cases[1].ground_tangential_n, 0.0);
        assert!((cases[2].ground_normal_n - ROBOT_WEIGHT_N / 2.0).abs() < 1.0e-12);
        assert!(
            (cases[2].ground_tangential_n - FLOOR_FRICTION_MU * ROBOT_WEIGHT_N / 2.0).abs()
                < 1.0e-12
        );
        // Case c axial compression is strictly smaller in magnitude than Case b (propulsive traction
        // unloads axial compression along the inclined shin), proving Case c is NOT a peak-assembled envelope.
        assert!(cases[2].foot_force_link_n[0].abs() < cases[1].foot_force_link_n[0].abs());
        assert!(cases[2].foot_force_link_n[2] > cases[1].foot_force_link_n[2]);
    }

    #[test]
    fn baseline_is_lightest_passing_stock() {
        let (best, table) = select_baseline_tube(KEEP_IN_RADIUS_M, &STOCK_WALLS_M)
            .expect("baseline selection must succeed");
        assert_eq!(table.len(), STOCK_WALLS_M.len());
        // 0.8 mm and 1.0 mm fail first bending frequency floor (250 Hz); 1.2 mm is lightest passing.
        assert!(!table[0].passes);
        assert!(!table[1].passes);
        assert!(table[2].passes);
        assert!((best.wall_m - 1.2e-3).abs() < 1.0e-12);
        assert!((best.mass_kg - 0.061_561).abs() < 1.0e-5);
        assert!((best.first_mode_hz - 259.68).abs() < 0.05);
        assert!((best.fatigue_utilization - 0.010_95).abs() < 1.0e-4);
        for row in &table {
            if row.passes {
                assert!(best.mass_kg <= row.mass_kg + 1.0e-15);
            }
        }
    }

    #[test]
    fn saving_definition() {
        let s = compute_saving(0.20, 0.18);
        assert!((s - 0.10).abs() < 1.0e-15, "s={s}");
    }

    #[test]
    fn mandel_von_mises_and_rainflow_match_closed_forms() {
        // Uniaxial tension 100 MPa -> von Mises = 100 MPa.
        assert!((mandel_von_mises(&[100.0, 0.0, 0.0, 0.0, 0.0, 0.0]) - 100.0).abs() < 1.0e-12);
        // Pure shear tau = 50 MPa -> Mandel entry = sqrt(2)*50 -> von Mises = sqrt(3)*50.
        let s_mandel = std::f64::consts::SQRT_2 * 50.0;
        assert!(
            (mandel_von_mises(&[0.0, 0.0, 0.0, s_mandel, 0.0, 0.0]) - det::sqrt(3.0) * 50.0).abs()
                < 1.0e-12
        );
        // Hydrostatic pressure -> von Mises = 0.
        assert!(mandel_von_mises(&[-80.0, -80.0, -80.0, 0.0, 0.0, 0.0]).abs() < 1.0e-12);

        // Fatigue rainflow matches exact Goodman + Basquin formula for 1e6 cycles at 0..100 MPa.
        let u = compute_fatigue_utilization(&[100.0e6, 0.0, 0.0], &[1.0e6, 0.0, 0.0])
            .expect("rainflow utilization");
        let s_eq = 50.0e6 / (1.0 - 50.0e6 / AL_SU_PA);
        let expected_u =
            FATIGUE_SCATTER * 1.0e6 / (SN_REF_CYCLES * (SN_REF_STRESS_PA / s_eq).powi(3));
        assert!(
            (u - expected_u).abs() / expected_u < 1.0e-9,
            "u={u} expected={expected_u}"
        );
    }

    #[test]
    fn structured_box_mesh_volume_is_exact() {
        let (nodes, tets) = structured_box_tet_mesh(0.20, 0.020, 0.010, 4, 2, 2);
        let vol: f64 = tets.iter().map(|&t| tet_signed_volume(&nodes, t)).sum();
        assert!(tets.iter().all(|&t| tet_signed_volume(&nodes, t) > 0.0));
        assert!((vol - 0.20 * 0.020 * 0.010).abs() < 1.0e-15);
    }
}
