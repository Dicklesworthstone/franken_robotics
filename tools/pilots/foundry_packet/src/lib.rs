#![deny(unsafe_code)]

//! Standalone pilot runner library for `PILOT-FOUNDRY-02` (`N31b-09`, `KILL-PACKET`).
//!
//! Runs directly against sibling `frankensim` crates (`fs-io`, `fs-rep-mesh`,
//! `fs-fab`, `fs-blake3`, `fs-geom`, `fs-exec`, `fs-evidence`, `fs-alloc`)
//! without modifying any product crate in `franken_robotics`.

use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::fs;
use std::path::Path;

use fs_alloc::{ArenaConfig, ArenaPool};
use fs_evidence::vv::UnitId;
use fs_exec::{Budget, CancelGate, Cx, ExecMode, StreamKey};
use fs_geom::Point3;
use fs_io::{
    ImportReceipt, Quarantined, StepDocument, StepEntity, StepFacetedExportLimits,
    StepFacetedExportMetadata, StepFacetedLimits, StepHeader, StepInstance, StepLimits, StepValue,
    decode_faceted_brep_with_limits, export_3mf, export_decoded_faceted_brep_with_limits,
    export_glb, import_faceted_brep, parse_step_with_limits, promote, stl, write_step_with_limits,
};
use fs_rep_mesh::{HalfEdgeMesh, MeshQuality, Soup, assess_quality};

/// Registered protocol identifier.
pub const PILOT_ID: &str = "PILOT-FOUNDRY-02";
/// Expected BLAKE3 hex digest of the frozen protocol `docs/pilots/foundry-packet.md`.
pub const REGISTERED_PROTOCOL_BLAKE3: &str =
    "09318d5bbfc3e60f9dc2ec6f5c57cf1d3c64cd07dd8195f9d31f0f33020fb369";
/// Pinned sibling `frankensim` revision.
pub const TOOL_PIN: &str = "frankensim@472fde6211d854e4d2c56ba8c234ccd973d9b19a";

/// Made-part frozen parameters (`tube-256`).
pub const TUBE_OUTER_RADIUS_M: f64 = 0.015;
pub const TUBE_INNER_RADIUS_M: f64 = 0.013;
pub const TUBE_LENGTH_M: f64 = 0.20;
pub const TUBE_SIDES: usize = 256;
pub const TUBE_DENSITY_KG_M3: f64 = 2_700.0;
pub const TUBE_EXPECTED_VERTICES: usize = 4 * TUBE_SIDES; // 1,024
pub const TUBE_EXPECTED_TRIANGLES: usize = 8 * TUBE_SIDES; // 2,048
pub const TUBE_EXPECTED_STEP_INSTANCES: usize =
    3 * TUBE_EXPECTED_TRIANGLES + TUBE_EXPECTED_VERTICES + 2; // 7,170

/// Purchased-part frozen card reference (no price).
pub const ACTUATOR_CARD_ID: &str = "CARD-ACT-PILOT-01";
/// Cross-export relative mass-property tolerance (falsifier threshold).
pub const MASS_REL_DIFF_THRESHOLD: f64 = 1.0e-6;

/// Exact polyhedral mass properties about the centre of mass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MassProperties {
    pub volume_m3: f64,
    pub mass_kg: f64,
    pub com_m: [f64; 3],
    /// Symmetric 3x3 inertia tensor about CoM: `[Ixx, Iyy, Izz, Ixy, Ixz, Iyz]` (kg*m^2).
    pub inertia_kgm2: [f64; 6],
}

/// Relative comparison metrics between a candidate geometry and the reference model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MassDiff {
    pub mass_rel_diff: f64,
    pub com_abs_diff_m: f64,
    pub com_rel_diff: f64,
    pub inertia_rel_diff: f64,
    pub max_rel_diff: f64,
}

/// Export and read-back metrics for one geometry format.
#[derive(Debug, Clone)]
pub struct FormatRecord {
    pub format: &'static str,
    pub rel_path: String,
    pub blake3: String,
    pub bytes: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub mass: MassProperties,
    pub diff: MassDiff,
    pub step_instances: Option<usize>,
    pub replay_bit_exact: Option<bool>,
}

/// Result of running Controls 1, 2, and 3 against sibling libraries.
#[derive(Debug, Clone)]
pub struct SiblingControlsReport {
    pub tetrahedron_instances: usize,
    pub tetrahedron_replay_bit_exact: bool,
    pub open_shell_step1_refused: bool,
    pub open_shell_step1_reason: String,
    pub open_shell_step3_refused: bool,
    pub open_shell_step3_reason: String,
    pub flipped_bit_replay_refused: bool,
    pub flipped_bit_reason: String,
}

/// Manufacturability check item from `fs_fab::check_all`.
#[derive(Debug, Clone)]
pub struct FabCheckItem {
    pub name: String,
    pub value_mm: f64,
    pub limit_mm: f64,
    pub margin_mm: f64,
    pub satisfied: bool,
}

/// Complete pilot measurement report produced by the writer harness.
#[derive(Debug, Clone)]
pub struct PilotRunReport {
    pub pilot_id: &'static str,
    pub protocol_blake3: String,
    pub tool_pin: &'static str,
    pub model_vertices: usize,
    pub model_triangles: usize,
    pub model_euler_characteristic: i64,
    pub model_quality: MeshQuality,
    pub model_mass: MassProperties,
    pub smooth_tube_mass_kg: f64,
    pub smooth_tube_izz_kgm2: f64,
    pub smooth_tube_ixx_kgm2: f64,
    pub formats: Vec<FormatRecord>,
    pub mass_rel_diff_max: f64,
    pub step_instances: usize,
    pub replay_bit_exact: bool,
    pub fab_feasible: bool,
    pub fab_checks: Vec<FabCheckItem>,
    pub packet_manifest_blake3: String,
    pub controls: SiblingControlsReport,
    pub verdict: &'static str,
}

fn clean_zero(v: f64) -> f64 {
    if v == 0.0 { 0.0 } else { v }
}

/// Construct the frozen 256-sided faceted hollow tube centered at `(0, 0, 0)`.
///
/// Layout:
/// - `0..N`: outer bottom ring (`z = -L/2`)
/// - `N..2N`: outer top ring (`z = +L/2`)
/// - `2N..3N`: inner bottom ring (`z = -L/2`)
/// - `3N..4N`: inner top ring (`z = +L/2`)
///
/// All 2,048 triangles are outward-oriented (CCW seen from outside the solid).
#[must_use]
pub fn build_faceted_tube(r_outer: f64, r_inner: f64, length: f64, sides: usize) -> Soup {
    assert!(sides >= 3, "prism requires at least 3 sides");
    assert!(r_outer > r_inner && r_inner > 0.0 && length > 0.0);

    let half_l = 0.5 * length;
    let mut positions = Vec::with_capacity(4 * sides);
    let angles: Vec<(f64, f64)> = (0..sides)
        .map(|k| {
            let theta = 2.0 * PI * (k as f64) / (sides as f64);
            (clean_zero(theta.cos()), clean_zero(theta.sin()))
        })
        .collect();

    // Ring 0: outer bottom
    for &(c, s) in &angles {
        positions.push(Point3::new(
            clean_zero(r_outer * c),
            clean_zero(r_outer * s),
            -half_l,
        ));
    }
    // Ring 1: outer top
    for &(c, s) in &angles {
        positions.push(Point3::new(
            clean_zero(r_outer * c),
            clean_zero(r_outer * s),
            half_l,
        ));
    }
    // Ring 2: inner bottom
    for &(c, s) in &angles {
        positions.push(Point3::new(
            clean_zero(r_inner * c),
            clean_zero(r_inner * s),
            -half_l,
        ));
    }
    // Ring 3: inner top
    for &(c, s) in &angles {
        positions.push(Point3::new(
            clean_zero(r_inner * c),
            clean_zero(r_inner * s),
            half_l,
        ));
    }

    let n = sides as u32;
    let mut triangles = Vec::with_capacity(8 * sides);
    for k in 0..n {
        let kn = (k + 1) % n;
        let ob0 = k;
        let ob1 = kn;
        let ot0 = n + k;
        let ot1 = n + kn;
        let ib0 = 2 * n + k;
        let ib1 = 2 * n + kn;
        let it0 = 3 * n + k;
        let it1 = 3 * n + kn;

        // Outer cylindrical wall (normal +r)
        triangles.push([ob0, ob1, ot1]);
        triangles.push([ob0, ot1, ot0]);
        // Inner cylindrical bore wall (normal -r, outward from solid into bore)
        triangles.push([ib0, it1, ib1]);
        triangles.push([ib0, it0, it1]);
        // Top annular cap at z = +L/2 (normal +z)
        triangles.push([ot0, ot1, it1]);
        triangles.push([ot0, it1, it0]);
        // Bottom annular cap at z = -L/2 (normal -z)
        triangles.push([ob0, ib1, ob1]);
        triangles.push([ob0, ib0, ib1]);
    }

    Soup {
        positions,
        triangles,
    }
}

/// Construct the frozen registered tube (`r_o=15 mm, r_i=13 mm, L=0.20 m, 256 sides`).
#[must_use]
pub fn registered_tube() -> Soup {
    build_faceted_tube(
        TUBE_OUTER_RADIUS_M,
        TUBE_INNER_RADIUS_M,
        TUBE_LENGTH_M,
        TUBE_SIDES,
    )
}

/// Construct an outward-oriented closed tetrahedron (`V=4, F=4`, 18 STEP instances).
#[must_use]
pub fn build_tetrahedron() -> Soup {
    let positions = vec![
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(0.02, 0.0, 0.0),
        Point3::new(0.0, 0.02, 0.0),
        Point3::new(0.0, 0.0, 0.02),
    ];
    // Outward-facing CCW winding:
    // z=0 base normal -z: (0, 2, 1)
    // y=0 face normal -y: (0, 1, 3)
    // x=0 face normal -x: (0, 3, 2)
    // slanted face normal +(1,1,1): (1, 2, 3)
    let triangles = vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
    Soup {
        positions,
        triangles,
    }
}

/// Analytic faceted cross-section area of an `N`-sided hollow prism.
#[must_use]
pub fn faceted_cross_section_area(r_outer: f64, r_inner: f64, sides: usize) -> f64 {
    0.5 * (sides as f64)
        * (2.0 * PI / (sides as f64)).sin()
        * (r_outer * r_outer - r_inner * r_inner)
}

/// STEP faceted-B-rep dense instance formula `3*F + V + 2`.
#[must_use]
pub const fn step_instance_formula(vertices: usize, triangles: usize) -> usize {
    3 * triangles + vertices + 2
}

/// Scale every vertex of a soup by `factor`.
#[must_use]
pub fn scale_soup(soup: &Soup, factor: f64) -> Soup {
    let positions = soup
        .positions
        .iter()
        .map(|p| {
            Point3::new(
                clean_zero(p.x * factor),
                clean_zero(p.y * factor),
                clean_zero(p.z * factor),
            )
        })
        .collect();
    Soup {
        positions,
        triangles: soup.triangles.clone(),
    }
}

/// Compute Euler characteristic `V - E + F` from undirected edge count.
#[must_use]
pub fn euler_characteristic(soup: &Soup) -> (usize, usize, usize, i64) {
    let mut edges = std::collections::BTreeSet::new();
    for &[a, b, c] in &soup.triangles {
        for (u, v) in [(a, b), (b, c), (c, a)] {
            edges.insert(if u < v { (u, v) } else { (v, u) });
        }
    }
    let v = soup.positions.len();
    let e = edges.len();
    let f = soup.triangles.len();
    let chi = (v as i64) - (e as i64) + (f as i64);
    (v, e, f, chi)
}

/// Compute exact polyhedral mass, centre of mass, and centroidal inertia tensor
/// by signed tetrahedron decomposition from the origin.
#[must_use]
pub fn compute_mass_properties(soup: &Soup, density_kg_m3: f64) -> MassProperties {
    let mut vol6 = 0.0_f64;
    let mut com_num = [0.0_f64; 3];
    // Symmetric covariance matrix C_ij = \int x_i x_j dV about origin:
    // [xx, yy, zz, xy, xz, yz]
    let mut cov_origin = [0.0_f64; 6];

    for &[ia, ib, ic] in &soup.triangles {
        let a = soup.positions[ia as usize];
        let b = soup.positions[ib as usize];
        let c = soup.positions[ic as usize];

        let det = a.x * (b.y * c.z - b.z * c.y)
            + a.y * (b.z * c.x - b.x * c.z)
            + a.z * (b.x * c.y - b.y * c.x);

        vol6 += det;
        com_num[0] += det * (a.x + b.x + c.x);
        com_num[1] += det * (a.y + b.y + c.y);
        com_num[2] += det * (a.z + b.z + c.z);

        let w = det / 120.0;
        cov_origin[0] += w
            * (2.0 * (a.x * a.x + b.x * b.x + c.x * c.x)
                + 2.0 * (a.x * b.x + a.x * c.x + b.x * c.x));
        cov_origin[1] += w
            * (2.0 * (a.y * a.y + b.y * b.y + c.y * c.y)
                + 2.0 * (a.y * b.y + a.y * c.y + b.y * c.y));
        cov_origin[2] += w
            * (2.0 * (a.z * a.z + b.z * b.z + c.z * c.z)
                + 2.0 * (a.z * b.z + a.z * c.z + b.z * c.z));
        cov_origin[3] += w
            * (2.0 * (a.x * a.y + b.x * b.y + c.x * c.y)
                + a.x * b.y
                + b.x * a.y
                + a.x * c.y
                + c.x * a.y
                + b.x * c.y
                + c.x * b.y);
        cov_origin[4] += w
            * (2.0 * (a.x * a.z + b.x * b.z + c.x * c.z)
                + a.x * b.z
                + b.x * a.z
                + a.x * c.z
                + c.x * a.z
                + b.x * c.z
                + c.x * b.z);
        cov_origin[5] += w
            * (2.0 * (a.y * a.z + b.y * b.z + c.y * c.z)
                + a.y * b.z
                + b.y * a.z
                + a.y * c.z
                + c.y * a.z
                + b.y * c.z
                + c.y * b.z);
    }

    let volume_m3 = vol6 / 6.0;
    let mass_kg = density_kg_m3 * volume_m3;
    let com_m = if vol6.abs() > 0.0 {
        [
            com_num[0] / (4.0 * vol6),
            com_num[1] / (4.0 * vol6),
            com_num[2] / (4.0 * vol6),
        ]
    } else {
        [0.0; 3]
    };

    // Shift covariance to CoM: C_com = C_origin - V * (c c^T)
    let cxx = cov_origin[0] - volume_m3 * com_m[0] * com_m[0];
    let cyy = cov_origin[1] - volume_m3 * com_m[1] * com_m[1];
    let czz = cov_origin[2] - volume_m3 * com_m[2] * com_m[2];
    let cxy = cov_origin[3] - volume_m3 * com_m[0] * com_m[1];
    let cxz = cov_origin[4] - volume_m3 * com_m[0] * com_m[2];
    let cyz = cov_origin[5] - volume_m3 * com_m[1] * com_m[2];

    let inertia_kgm2 = [
        density_kg_m3 * (cyy + czz),
        density_kg_m3 * (cxx + czz),
        density_kg_m3 * (cxx + cyy),
        -density_kg_m3 * cxy,
        -density_kg_m3 * cxz,
        -density_kg_m3 * cyz,
    ];

    MassProperties {
        volume_m3,
        mass_kg,
        com_m,
        inertia_kgm2,
    }
}

/// Compare candidate mass properties against the reference model using the
/// frozen protocol's relative metrics (`L_ref = TUBE_LENGTH_M`).
#[must_use]
pub fn compare_mass_properties(
    reference: &MassProperties,
    candidate: &MassProperties,
    length_ref_m: f64,
) -> MassDiff {
    let mass_rel_diff = (candidate.mass_kg - reference.mass_kg).abs() / reference.mass_kg.abs();
    let dx = candidate.com_m[0] - reference.com_m[0];
    let dy = candidate.com_m[1] - reference.com_m[1];
    let dz = candidate.com_m[2] - reference.com_m[2];
    let com_abs_diff_m = (dx * dx + dy * dy + dz * dz).sqrt();
    let ref_com_norm =
        (reference.com_m[0].powi(2) + reference.com_m[1].powi(2) + reference.com_m[2].powi(2))
            .sqrt();
    let com_rel_diff = com_abs_diff_m / ref_com_norm.max(length_ref_m);

    let mut inertia_rel_diff = 0.0_f64;
    for i in 0..3 {
        let rel = (candidate.inertia_kgm2[i] - reference.inertia_kgm2[i]).abs()
            / reference.inertia_kgm2[i].abs();
        inertia_rel_diff = inertia_rel_diff.max(rel);
    }
    let off_scale = reference.inertia_kgm2[2].abs();
    for i in 3..6 {
        let rel = (candidate.inertia_kgm2[i] - reference.inertia_kgm2[i]).abs() / off_scale;
        inertia_rel_diff = inertia_rel_diff.max(rel);
    }

    let max_rel_diff = mass_rel_diff.max(com_rel_diff).max(inertia_rel_diff);
    MassDiff {
        mass_rel_diff,
        com_abs_diff_m,
        com_rel_diff,
        inertia_rel_diff,
        max_rel_diff,
    }
}

/// Validate mesh watertightness, manifoldness, and outward orientation using
/// sibling `fs_rep_mesh` and `fs_io::quarantine::promote` (`max_hole_edges = 0`).
pub fn validate_mesh_step1(soup: &Soup) -> Result<MeshQuality, String> {
    let quality = assess_quality(soup);
    if !quality.passes_basic_orientation_checks() {
        return Err(format!(
            "mesh quality failed: invalid_triangles={} boundary_edges={} nonmanifold_edges={} orientation_conflicts={} outward={}",
            quality.invalid_triangles,
            quality.boundary_edges,
            quality.nonmanifold_edges,
            quality.orientation_conflicts,
            quality.outward_oriented
        ));
    }
    HalfEdgeMesh::from_triangles(soup.positions.clone(), &soup.triangles)
        .map_err(|e| format!("half-edge manifold check refused: {e}"))?;

    let receipt = ImportReceipt {
        format: "pilot-model",
        source_hash: 0,
        parser_version: fs_io::VERSION,
        parsed: (soup.positions.len(), soup.triangles.len()),
    };
    let quarantined = Quarantined::new(soup.clone(), receipt, Vec::new());
    promote(quarantined, 0).map_err(|refusal| {
        format!(
            "quarantine promotion refused: {}",
            refusal.blocking.join(", ")
        )
    })?;

    Ok(quality)
}

fn with_cx<R>(f: impl FnOnce(&Cx<'_>) -> R) -> R {
    let gate = CancelGate::new_clock_free();
    let pool = ArenaPool::new(ArenaConfig::default());
    pool.scope(|arena| {
        let cx = Cx::new(
            &gate,
            arena,
            StreamKey {
                seed: 0x4E33_3162_3039_0001,
                kernel_id: 1,
                tile: 0,
                iteration: 0,
            },
            Budget::INFINITE,
            ExecMode::Deterministic,
        );
        f(&cx)
    })
}

fn step_number(value: f64) -> String {
    let mut token = clean_zero(value).to_string();
    if let Some(mut exponent) = token.find('e') {
        if !token[..exponent].contains('.') {
            token.insert_str(exponent, ".0");
            exponent += 2;
        }
        token.replace_range(exponent..exponent + 1, "E");
    }
    token
}

fn simple_instance(id: u64, name: &str, parameters: Vec<StepValue>) -> StepInstance {
    StepInstance {
        id,
        components: vec![StepEntity {
            name: name.to_string(),
            parameters,
        }],
    }
}

/// Build the syntax-level ISO 10303-21 `StepDocument` for a closed triangular soup
/// (`3*F + V + 2` dense instances, schema `CONFIG_CONTROL_DESIGN`).
#[must_use]
pub fn build_faceted_step_document(soup: &Soup, file_name: &str) -> (StepDocument, u64) {
    let v = soup.positions.len();
    let f = soup.triangles.len();
    let total = step_instance_formula(v, f);
    let mut instances = Vec::with_capacity(total);

    for (idx, p) in soup.positions.iter().enumerate() {
        let id = (idx + 1) as u64;
        instances.push(simple_instance(
            id,
            "CARTESIAN_POINT",
            vec![
                StepValue::String(String::new()),
                StepValue::Aggregate(vec![
                    StepValue::Number(step_number(p.x)),
                    StepValue::Number(step_number(p.y)),
                    StepValue::Number(step_number(p.z)),
                ]),
            ],
        ));
    }

    let mut face_refs = Vec::with_capacity(f);
    for (face_idx, tri) in soup.triangles.iter().enumerate() {
        let base = v + face_idx * 3;
        let loop_id = (base + 1) as u64;
        let bound_id = (base + 2) as u64;
        let face_id = (base + 3) as u64;
        instances.push(simple_instance(
            loop_id,
            "POLY_LOOP",
            vec![
                StepValue::String(String::new()),
                StepValue::Aggregate(vec![
                    StepValue::Reference(u64::from(tri[0]) + 1),
                    StepValue::Reference(u64::from(tri[1]) + 1),
                    StepValue::Reference(u64::from(tri[2]) + 1),
                ]),
            ],
        ));
        instances.push(simple_instance(
            bound_id,
            "FACE_OUTER_BOUND",
            vec![
                StepValue::String(String::new()),
                StepValue::Reference(loop_id),
                StepValue::Enumeration("T".to_string()),
            ],
        ));
        instances.push(simple_instance(
            face_id,
            "FACE",
            vec![
                StepValue::String(String::new()),
                StepValue::Aggregate(vec![StepValue::Reference(bound_id)]),
            ],
        ));
        face_refs.push(StepValue::Reference(face_id));
    }

    let shell_id = (total - 1) as u64;
    let root_id = total as u64;
    instances.push(simple_instance(
        shell_id,
        "CLOSED_SHELL",
        vec![
            StepValue::String(String::new()),
            StepValue::Aggregate(face_refs),
        ],
    ));
    instances.push(simple_instance(
        root_id,
        "FACETED_BREP",
        vec![
            StepValue::String(String::new()),
            StepValue::Reference(shell_id),
        ],
    ));

    let header = StepHeader {
        file_description: vec![
            StepValue::Aggregate(vec![StepValue::String(
                "PILOT-FOUNDRY-02 faceted B-rep".to_string(),
            )]),
            StepValue::String("2;1".to_string()),
        ],
        file_name: vec![
            StepValue::String(file_name.to_string()),
            StepValue::String("2026-12-13T00:00:00".to_string()),
            StepValue::Aggregate(vec![StepValue::String("PILOT-FOUNDRY-02".to_string())]),
            StepValue::Aggregate(vec![StepValue::String("FrankenRobotics".to_string())]),
            StepValue::String(format!("fs-io@{}", fs_io::VERSION)),
            StepValue::String("FrankenSim".to_string()),
            StepValue::String("pilot-no-authorization".to_string()),
        ],
        file_schema: vec![StepValue::Aggregate(vec![StepValue::String(
            "CONFIG_CONTROL_DESIGN".to_string(),
        )])],
    };

    (StepDocument { header, instances }, root_id)
}

/// Compare two triangle soups bit-for-bit across every vertex coordinate and triangle index.
pub fn verify_soups_bit_exact(expected: &Soup, actual: &Soup) -> Result<(), String> {
    if expected.positions.len() != actual.positions.len() {
        return Err(format!(
            "vertex count mismatch: expected {} vs actual {}",
            expected.positions.len(),
            actual.positions.len()
        ));
    }
    if expected.triangles.len() != actual.triangles.len() {
        return Err(format!(
            "triangle count mismatch: expected {} vs actual {}",
            expected.triangles.len(),
            actual.triangles.len()
        ));
    }
    for (i, (a, b)) in expected.positions.iter().zip(&actual.positions).enumerate() {
        let ab = [a.x.to_bits(), a.y.to_bits(), a.z.to_bits()];
        let bb = [b.x.to_bits(), b.y.to_bits(), b.z.to_bits()];
        if ab != bb {
            return Err(format!(
                "vertex {i} bit mismatch: expected {ab:016x?} ({:?}) vs actual {bb:016x?} ({:?})",
                [a.x, a.y, a.z],
                [b.x, b.y, b.z]
            ));
        }
    }
    for (t, (a, b)) in expected.triangles.iter().zip(&actual.triangles).enumerate() {
        if a != b {
            return Err(format!(
                "triangle {t} mismatch: expected {a:?} vs actual {b:?}"
            ));
        }
    }
    Ok(())
}

/// Step 3: write syntax STEP `b1`, parse & decode with limits, run closedness check via
/// `import_faceted_brep`, re-emit via `export_decoded_faceted_brep_with_limits` -> `b2`,
/// and independently replay `b2` asserting bit-exact coordinates and triangle indices.
pub fn roundtrip_faceted_step(
    soup: &Soup,
    file_name: &str,
    target_h_m: f64,
) -> Result<(Vec<u8>, usize, Soup), String> {
    let (doc, root_id) = build_faceted_step_document(soup, file_name);
    let syntax_limits = StepLimits::default();
    let faceted_limits = StepFacetedLimits::default();
    let b1 = write_step_with_limits(&doc, syntax_limits)
        .map_err(|e| format!("write_step_with_limits failed: {e}"))?;
    let p1 = parse_step_with_limits(&b1, syntax_limits)
        .map_err(|e| format!("parse_step_with_limits(b1) failed: {e}"))?;

    with_cx(|cx| {
        // Topology/closedness check through sibling `import_faceted_brep` (refuses open shells).
        let unit_m = UnitId::try_new("m").map_err(|e| format!("unit id m: {e:?}"))?;
        let _import = import_faceted_brep(&p1, root_id, unit_m, target_h_m, cx)
            .map_err(|e| format!("import_faceted_brep refused: {e}"))?;

        let decoded = decode_faceted_brep_with_limits(&p1, root_id, faceted_limits, cx)
            .map_err(|e| format!("decode_faceted_brep_with_limits(b1) failed: {e}"))?;

        let metadata = StepFacetedExportMetadata::new(
            file_name,
            "2026-12-13T00:00:00",
            "PILOT-FOUNDRY-02",
            "FrankenRobotics",
            "pilot-no-authorization",
        );
        let export_limits = StepFacetedExportLimits {
            syntax: syntax_limits,
            faceted: faceted_limits,
        };
        let exported =
            export_decoded_faceted_brep_with_limits(&decoded, metadata, export_limits, cx)
                .map_err(|e| format!("export_decoded_faceted_brep_with_limits failed: {e}"))?;

        let b2 = exported.bytes().to_vec();
        let p2 = parse_step_with_limits(&b2, syntax_limits)
            .map_err(|e| format!("parse_step_with_limits(b2) failed: {e}"))?;
        let replayed_instances = p2.receipt().instance_count();
        let replayed_root = exported.receipt().output_decoder_receipt().root_id();
        let replayed = decode_faceted_brep_with_limits(&p2, replayed_root, faceted_limits, cx)
            .map_err(|e| format!("decode_faceted_brep_with_limits(b2) failed: {e}"))?;

        verify_soups_bit_exact(soup, replayed.soup())?;
        Ok((b2, replayed_instances, replayed.soup().clone()))
    })
}

/// Read a STORED-entry 3MF ZIP archive (`3D/3dmodel.model`) and convert vertices to SI metres
/// according to the `<model unit="...">` attribute.
pub fn read_3mf_to_si(bytes: &[u8]) -> Result<Soup, String> {
    let mut pos = 0usize;
    let mut model_xml: Option<&[u8]> = None;

    while pos + 30 <= bytes.len() && &bytes[pos..pos + 4] == b"PK\x03\x04" {
        let method = u16::from_le_bytes([bytes[pos + 8], bytes[pos + 9]]);
        let comp_len = u32::from_le_bytes([
            bytes[pos + 18],
            bytes[pos + 19],
            bytes[pos + 20],
            bytes[pos + 21],
        ]) as usize;
        let uncomp_len = u32::from_le_bytes([
            bytes[pos + 22],
            bytes[pos + 23],
            bytes[pos + 24],
            bytes[pos + 25],
        ]) as usize;
        let name_len = u16::from_le_bytes([bytes[pos + 26], bytes[pos + 27]]) as usize;
        let extra_len = u16::from_le_bytes([bytes[pos + 28], bytes[pos + 29]]) as usize;
        if method != 0 || comp_len != uncomp_len {
            return Err(format!(
                "3MF ZIP entry uses unsupported compression method {method}"
            ));
        }
        let name_start = pos + 30;
        let data_start = name_start + name_len + extra_len;
        let data_end = data_start + comp_len;
        if data_end > bytes.len() {
            return Err("truncated 3MF ZIP entry".to_string());
        }
        let name = std::str::from_utf8(&bytes[name_start..name_start + name_len])
            .map_err(|e| format!("invalid UTF-8 ZIP entry name: {e}"))?;
        if name == "3D/3dmodel.model" {
            model_xml = Some(&bytes[data_start..data_end]);
        }
        pos = data_end;
    }

    let xml_bytes = model_xml.ok_or_else(|| "3MF missing 3D/3dmodel.model".to_string())?;
    let xml = std::str::from_utf8(xml_bytes).map_err(|e| format!("3MF XML UTF-8 error: {e}"))?;

    let unit_scale = if xml.contains("unit=\"millimeter\"") {
        1.0e-3
    } else if xml.contains("unit=\"meter\"") {
        1.0
    } else {
        return Err("3MF XML missing supported unit attribute (millimeter|meter)".to_string());
    };

    let mut positions = Vec::new();
    let mut scan = xml;
    while let Some(idx) = scan.find("<vertex ") {
        let rest = &scan[idx + 8..];
        let end = rest
            .find("/>")
            .ok_or_else(|| "unterminated <vertex> element in 3MF".to_string())?;
        let attrs = &rest[..end];
        let x = extract_xml_attr(attrs, "x")?
            .parse::<f64>()
            .map_err(|e| format!("bad 3MF vertex x: {e}"))?;
        let y = extract_xml_attr(attrs, "y")?
            .parse::<f64>()
            .map_err(|e| format!("bad 3MF vertex y: {e}"))?;
        let z = extract_xml_attr(attrs, "z")?
            .parse::<f64>()
            .map_err(|e| format!("bad 3MF vertex z: {e}"))?;
        positions.push(Point3::new(x * unit_scale, y * unit_scale, z * unit_scale));
        scan = &rest[end + 2..];
    }

    let mut triangles = Vec::new();
    let mut tscan = xml;
    while let Some(idx) = tscan.find("<triangle ") {
        let rest = &tscan[idx + 10..];
        let end = rest
            .find("/>")
            .ok_or_else(|| "unterminated <triangle> element in 3MF".to_string())?;
        let attrs = &rest[..end];
        let v1 = extract_xml_attr(attrs, "v1")?
            .parse::<u32>()
            .map_err(|e| format!("bad 3MF triangle v1: {e}"))?;
        let v2 = extract_xml_attr(attrs, "v2")?
            .parse::<u32>()
            .map_err(|e| format!("bad 3MF triangle v2: {e}"))?;
        let v3 = extract_xml_attr(attrs, "v3")?
            .parse::<u32>()
            .map_err(|e| format!("bad 3MF triangle v3: {e}"))?;
        triangles.push([v1, v2, v3]);
        tscan = &rest[end + 2..];
    }

    if positions.is_empty() || triangles.is_empty() {
        return Err("3MF decoded empty mesh".to_string());
    }
    Ok(Soup {
        positions,
        triangles,
    })
}

fn extract_xml_attr<'a>(attrs: &'a str, key: &str) -> Result<&'a str, String> {
    let needle = format!("{key}=\"");
    let start = attrs
        .find(&needle)
        .ok_or_else(|| format!("missing XML attribute {key}"))?
        + needle.len();
    let rest = &attrs[start..];
    let end = rest
        .find('"')
        .ok_or_else(|| format!("unterminated XML attribute {key}"))?;
    Ok(&rest[..end])
}

/// Read a binary glTF 2.0 (`.glb`) file written by `fs_io::export_glb` back into a `Soup`.
pub fn read_glb(bytes: &[u8]) -> Result<Soup, String> {
    if bytes.len() < 28 || &bytes[0..4] != b"glTF" {
        return Err("invalid GLB header".to_string());
    }
    let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let total_len = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    if version != 2 || total_len != bytes.len() {
        return Err(format!(
            "unexpected GLB version={version} total_len={total_len} actual={}",
            bytes.len()
        ));
    }
    let json_len = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
    if &bytes[16..20] != b"JSON" || 20 + json_len + 8 > bytes.len() {
        return Err("malformed GLB JSON chunk".to_string());
    }
    let json = std::str::from_utf8(&bytes[20..20 + json_len])
        .map_err(|e| format!("GLB JSON UTF-8 error: {e}"))?;
    let bin_hdr = 20 + json_len;
    let bin_len = u32::from_le_bytes([
        bytes[bin_hdr],
        bytes[bin_hdr + 1],
        bytes[bin_hdr + 2],
        bytes[bin_hdr + 3],
    ]) as usize;
    if &bytes[bin_hdr + 4..bin_hdr + 8] != b"BIN\0" || bin_hdr + 8 + bin_len > bytes.len() {
        return Err("malformed GLB BIN chunk".to_string());
    }
    let bin = &bytes[bin_hdr + 8..bin_hdr + 8 + bin_len];

    // Parse VEC3 position count and SCALAR index count from the two accessors in JSON.
    let v_count = extract_json_usize_after(json, "\"componentType\":5126,\"count\":")?;
    let i_count = extract_json_usize_after(json, "\"componentType\":5125,\"count\":")?;
    if !i_count.is_multiple_of(3) {
        return Err(format!("GLB index count {i_count} is not a multiple of 3"));
    }
    let pos_bytes = v_count * 12;
    let idx_bytes = i_count * 4;
    if pos_bytes + idx_bytes > bin.len() {
        return Err("GLB BIN buffer shorter than declared accessors".to_string());
    }

    let mut positions = Vec::with_capacity(v_count);
    for v in 0..v_count {
        let base = v * 12;
        let x = f32::from_le_bytes([bin[base], bin[base + 1], bin[base + 2], bin[base + 3]]);
        let y = f32::from_le_bytes([bin[base + 4], bin[base + 5], bin[base + 6], bin[base + 7]]);
        let z = f32::from_le_bytes([bin[base + 8], bin[base + 9], bin[base + 10], bin[base + 11]]);
        positions.push(Point3::new(f64::from(x), f64::from(y), f64::from(z)));
    }

    let mut triangles = Vec::with_capacity(i_count / 3);
    for t in 0..(i_count / 3) {
        let base = pos_bytes + t * 12;
        let a = u32::from_le_bytes([bin[base], bin[base + 1], bin[base + 2], bin[base + 3]]);
        let b = u32::from_le_bytes([bin[base + 4], bin[base + 5], bin[base + 6], bin[base + 7]]);
        let c = u32::from_le_bytes([bin[base + 8], bin[base + 9], bin[base + 10], bin[base + 11]]);
        triangles.push([a, b, c]);
    }
    Ok(Soup {
        positions,
        triangles,
    })
}

fn extract_json_usize_after(json: &str, needle: &str) -> Result<usize, String> {
    let start = json
        .find(needle)
        .ok_or_else(|| format!("GLB JSON missing {needle}"))?
        + needle.len();
    let digits: String = json[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits
        .parse::<usize>()
        .map_err(|e| format!("bad GLB JSON integer after {needle}: {e}"))
}

/// Step 5: manufacturability checks via sibling `fs_fab::check_all`.
#[must_use]
pub fn run_manufacturability_checks() -> (bool, Vec<FabCheckItem>) {
    let wall_mm = (TUBE_OUTER_RADIUS_M - TUBE_INNER_RADIUS_M) * 1_000.0; // 2.0 mm
    let bore_radius_mm = TUBE_INNER_RADIUS_M * 1_000.0; // 13.0 mm
    let pairs = [
        (fs_fab::min_feature_size(1.0), wall_mm),
        (fs_fab::cnc_tool_radius(3.0), bore_radius_mm),
    ];
    let report = fs_fab::check_all(&pairs);
    let items = pairs
        .iter()
        .zip(&report.results)
        .map(|((c, _), r)| FabCheckItem {
            name: r.name.to_string(),
            value_mm: r.value,
            limit_mm: c.limit,
            margin_mm: r.margin,
            satisfied: r.satisfied,
        })
        .collect();
    (report.feasible, items)
}

/// Run Controls 1, 2, and 3 directly against sibling `fs-io` and `fs-rep-mesh`.
pub fn run_sibling_controls() -> Result<SiblingControlsReport, String> {
    // Control 1: Known answer — tetrahedron through Step 3 gives 18 instances & bit-exact replay.
    let tetra = build_tetrahedron();
    let (_tetra_bytes, tetra_instances, _tetra_replayed) =
        roundtrip_faceted_step(&tetra, "tetrahedron.step", 0.005)?;
    let tetra_exact = tetra_instances == 18;

    // Control 2: Potency — open shell (one triangle removed) refused at Step 1 and Step 3.
    let mut open_tetra = build_tetrahedron();
    open_tetra.triangles.pop();
    let (open_step1_refused, open_step1_reason) = match validate_mesh_step1(&open_tetra) {
        Ok(_) => (false, "unexpectedly accepted open shell".to_string()),
        Err(reason) => (true, reason),
    };
    let (open_step3_refused, open_step3_reason) =
        match roundtrip_faceted_step(&open_tetra, "tetrahedron-open.step", 0.005) {
            Ok(_) => (
                false,
                "unexpectedly accepted open shell in STEP".to_string(),
            ),
            Err(reason) => (true, reason),
        };

    // Control 3: Potency — one flipped coordinate bit after STEP write makes replay refuse.
    let (doc, root_id) = build_faceted_step_document(&tetra, "tetrahedron.step");
    let b1 = write_step_with_limits(&doc, StepLimits::default())
        .map_err(|e| format!("control 3 write_step failed: {e}"))?;
    let b1_str = std::str::from_utf8(&b1).map_err(|e| format!("control 3 UTF-8: {e}"))?;
    let orig_val = 0.02_f64;
    let flipped_val = f64::from_bits(orig_val.to_bits() ^ 1);
    let orig_tok = step_number(orig_val);
    let flipped_tok = step_number(flipped_val);
    let mutated_str = b1_str.replacen(&orig_tok, &flipped_tok, 1);
    if mutated_str == b1_str {
        return Err("control 3 failed to locate coordinate token for 1-ULP bit flip".to_string());
    }
    let mutated_parsed = parse_step_with_limits(mutated_str.as_bytes(), StepLimits::default())
        .map_err(|e| format!("control 3 parse mutated STEP failed: {e}"))?;
    let (flipped_refused, flipped_reason) = with_cx(|cx| -> Result<(bool, String), String> {
        let mutated_decoded = decode_faceted_brep_with_limits(
            &mutated_parsed,
            root_id,
            StepFacetedLimits::default(),
            cx,
        )
        .map_err(|e| format!("control 3 decode mutated STEP failed: {e}"))?;
        let re_emitted = export_decoded_faceted_brep_with_limits(
            &mutated_decoded,
            StepFacetedExportMetadata::new(
                "tetrahedron-flipped.step",
                "2026-12-13T00:00:00",
                "PILOT-FOUNDRY-02",
                "FrankenRobotics",
                "pilot-no-authorization",
            ),
            StepFacetedExportLimits::default(),
            cx,
        )
        .map_err(|e| format!("control 3 re-emit failed: {e}"))?;
        let re_parsed = parse_step_with_limits(re_emitted.bytes(), StepLimits::default())
            .map_err(|e| format!("control 3 re-parse failed: {e}"))?;
        let re_decoded = decode_faceted_brep_with_limits(
            &re_parsed,
            re_emitted.receipt().output_decoder_receipt().root_id(),
            StepFacetedLimits::default(),
            cx,
        )
        .map_err(|e| format!("control 3 re-decode failed: {e}"))?;
        match verify_soups_bit_exact(&tetra, re_decoded.soup()) {
            Ok(()) => Ok((false, "unexpectedly matched after 1-bit flip".to_string())),
            Err(msg) => Ok((true, msg)),
        }
    })?;

    Ok(SiblingControlsReport {
        tetrahedron_instances: tetra_instances,
        tetrahedron_replay_bit_exact: tetra_exact,
        open_shell_step1_refused: open_step1_refused,
        open_shell_step1_reason: open_step1_reason,
        open_shell_step3_refused: open_step3_refused,
        open_shell_step3_reason: open_step3_reason,
        flipped_bit_replay_refused: flipped_refused,
        flipped_bit_reason: flipped_reason,
    })
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

fn fmt_f64(v: f64) -> String {
    if !v.is_finite() {
        "null".to_string()
    } else if v == 0.0 {
        "0.0".to_string()
    } else {
        format!("{v:.17e}")
    }
}

fn fmt_f64_slice(vals: &[f64]) -> String {
    let joined: Vec<String> = vals.iter().map(|&v| fmt_f64(v)).collect();
    format!("[{}]", joined.join(","))
}

const FOUR_FLAGS_JSON: &str = "{\"execution_authorized\":false,\"fabrication_released\":false,\"hardware_safety_signoff\":false,\"sim_to_real_certified\":false}";

/// Execute Steps 1–6 and Controls 1–3, writing a minimal pilot packet directory into `packet_dir`.
pub fn execute_pilot_export(
    protocol_path: &Path,
    packet_dir: &Path,
) -> Result<PilotRunReport, String> {
    let protocol_bytes = fs::read(protocol_path)
        .map_err(|e| format!("failed to read protocol {}: {e}", protocol_path.display()))?;
    let protocol_blake3 = fs_blake3::hash_bytes(&protocol_bytes).to_hex();
    if protocol_blake3 != REGISTERED_PROTOCOL_BLAKE3 {
        return Err(format!(
            "protocol-edited-after-registration: observed blake3:{protocol_blake3}, expected blake3:{REGISTERED_PROTOCOL_BLAKE3}"
        ));
    }

    let tube = registered_tube();
    let (v, _e, f, chi) = euler_characteristic(&tube);
    let model_quality = validate_mesh_step1(&tube)?;
    let model_mass = compute_mass_properties(&tube, TUBE_DENSITY_KG_M3);

    // Smooth-tube plausibility values.
    let smooth_area = PI * (TUBE_OUTER_RADIUS_M.powi(2) - TUBE_INNER_RADIUS_M.powi(2));
    let smooth_tube_mass_kg = TUBE_DENSITY_KG_M3 * smooth_area * TUBE_LENGTH_M;
    let r2_sum = TUBE_OUTER_RADIUS_M.powi(2) + TUBE_INNER_RADIUS_M.powi(2);
    let smooth_tube_izz_kgm2 = 0.5 * smooth_tube_mass_kg * r2_sum;
    let smooth_tube_ixx_kgm2 =
        (1.0 / 12.0) * smooth_tube_mass_kg * (3.0 * r2_sum + TUBE_LENGTH_M.powi(2));

    // Step 2: STL, 3MF (with mm-scaling workaround for fs-io hardcoded unit="millimeter"), GLB.
    let stl_bytes = stl::write_stl(&tube);
    let stl_soup = stl::read_stl(&stl_bytes).map_err(|e| format!("read_stl failed: {e}"))?;

    let tube_mm = scale_soup(&tube, 1_000.0);
    let threemf_bytes = export_3mf(&tube_mm);
    let threemf_soup = read_3mf_to_si(&threemf_bytes)?;

    let glb_bytes = export_glb(&tube);
    let glb_soup = read_glb(&glb_bytes)?;

    // Step 3: STEP write -> parse -> decode -> import check -> re-emit -> bit-exact replay.
    let (step_bytes, step_instances, step_soup) =
        roundtrip_faceted_step(&tube, "tube-256.step", 0.01)?;

    // Step 4: mass properties & relative comparison for all four formats.
    struct FormatSpec<'a> {
        format: &'static str,
        rel_path: &'static str,
        raw_bytes: &'a [u8],
        soup_back: &'a Soup,
        step_instances: Option<usize>,
        replay_bit_exact: Option<bool>,
    }

    let mut formats = Vec::with_capacity(4);
    let format_specs = [
        FormatSpec {
            format: "stl",
            rel_path: "geometry/tube-256.stl",
            raw_bytes: &stl_bytes,
            soup_back: &stl_soup,
            step_instances: None,
            replay_bit_exact: None,
        },
        FormatSpec {
            format: "3mf",
            rel_path: "geometry/tube-256.3mf",
            raw_bytes: &threemf_bytes,
            soup_back: &threemf_soup,
            step_instances: None,
            replay_bit_exact: None,
        },
        FormatSpec {
            format: "glb",
            rel_path: "geometry/tube-256.glb",
            raw_bytes: &glb_bytes,
            soup_back: &glb_soup,
            step_instances: None,
            replay_bit_exact: None,
        },
        FormatSpec {
            format: "step",
            rel_path: "geometry/tube-256.step",
            raw_bytes: &step_bytes,
            soup_back: &step_soup,
            step_instances: Some(step_instances),
            replay_bit_exact: Some(true),
        },
    ];

    let mut mass_rel_diff_max = 0.0_f64;
    let mut all_counts_match = true;
    for spec in format_specs {
        let m = compute_mass_properties(spec.soup_back, TUBE_DENSITY_KG_M3);
        let diff = compare_mass_properties(&model_mass, &m, TUBE_LENGTH_M);
        mass_rel_diff_max = mass_rel_diff_max.max(diff.max_rel_diff);
        if spec.soup_back.triangles.len() != TUBE_EXPECTED_TRIANGLES {
            all_counts_match = false;
        }
        formats.push(FormatRecord {
            format: spec.format,
            rel_path: spec.rel_path.to_string(),
            blake3: fs_blake3::hash_bytes(spec.raw_bytes).to_hex(),
            bytes: spec.raw_bytes.len(),
            vertices: spec.soup_back.positions.len(),
            triangles: spec.soup_back.triangles.len(),
            mass: m,
            diff,
            step_instances: spec.step_instances,
            replay_bit_exact: spec.replay_bit_exact,
        });
    }

    // Step 5: manufacturability report via fs-fab.
    let (fab_feasible, fab_checks) = run_manufacturability_checks();

    // Controls 1–3 via sibling libraries.
    let controls = run_sibling_controls()?;

    // Step 6: write minimal labelled pilot packet directory (deterministic, no timestamps/hosts).
    let geom_dir = packet_dir.join("geometry");
    fs::create_dir_all(&geom_dir)
        .map_err(|e| format!("create packet geometry dir {}: {e}", geom_dir.display()))?;

    let mut listed_files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    listed_files.insert("geometry/tube-256.stl".to_string(), stl_bytes);
    listed_files.insert("geometry/tube-256.3mf".to_string(), threemf_bytes);
    listed_files.insert("geometry/tube-256.glb".to_string(), glb_bytes);
    listed_files.insert("geometry/tube-256.step".to_string(), step_bytes);

    let design_id = "pilot-foundry-02-design";
    let model_id = "pilot-foundry-02-model";

    let parts_json = format!(
        "{{\"authorization\":{FOUR_FLAGS_JSON},\"design\":\"{design_id}\",\"made_parts\":[{{\"density_kg_m3\":{},\"geometry\":{{\"3mf\":\"geometry/tube-256.3mf\",\"glb\":\"geometry/tube-256.glb\",\"step\":\"geometry/tube-256.step\",\"stl\":\"geometry/tube-256.stl\"}},\"id\":\"tube-256\",\"length_m\":{},\"mass_kg\":{},\"material\":\"aluminium-6061-pilot\",\"process\":\"cnc-3axis\",\"r_inner_m\":{},\"r_outer_m\":{},\"sides\":{TUBE_SIDES},\"triangles\":{TUBE_EXPECTED_TRIANGLES},\"vertices\":{TUBE_EXPECTED_VERTICES}}}],\"model\":\"{model_id}\",\"pilot_artifact\":true,\"purchased_parts\":[{{\"card_ref\":\"{ACTUATOR_CARD_ID}\",\"id\":\"act-01\",\"kind\":\"actuator\",\"quantity\":1}}],\"schema\":\"frob.build.parts/1\"}}",
        fmt_f64(TUBE_DENSITY_KG_M3),
        fmt_f64(TUBE_LENGTH_M),
        fmt_f64(model_mass.mass_kg),
        fmt_f64(TUBE_INNER_RADIUS_M),
        fmt_f64(TUBE_OUTER_RADIUS_M),
    );
    listed_files.insert("parts.json".to_string(), parts_json.into_bytes());

    let per_format_mass_json: Vec<String> = formats
        .iter()
        .map(|rec| {
            format!(
                "\"{}\":{{\"com_m\":{},\"inertia_kgm2\":{},\"mass_kg\":{},\"triangles\":{},\"volume_m3\":{}}}",
                rec.format,
                fmt_f64_slice(&rec.mass.com_m),
                fmt_f64_slice(&rec.mass.inertia_kgm2),
                fmt_f64(rec.mass.mass_kg),
                rec.triangles,
                fmt_f64(rec.mass.volume_m3),
            )
        })
        .collect();
    let mass_json = format!(
        "{{\"authorization\":{FOUR_FLAGS_JSON},\"design\":\"{design_id}\",\"formats\":{{{}}},\"model\":\"{model_id}\",\"model_mass\":{{\"com_m\":{},\"density_kg_m3\":{},\"inertia_kgm2\":{},\"mass_kg\":{},\"volume_m3\":{}}},\"part_id\":\"tube-256\",\"pilot_artifact\":true,\"schema\":\"frob.build.mass/1\",\"units\":\"SI\"}}",
        per_format_mass_json.join(","),
        fmt_f64_slice(&model_mass.com_m),
        fmt_f64(TUBE_DENSITY_KG_M3),
        fmt_f64_slice(&model_mass.inertia_kgm2),
        fmt_f64(model_mass.mass_kg),
        fmt_f64(model_mass.volume_m3),
    );
    listed_files.insert("mass.json".to_string(), mass_json.into_bytes());

    let tolerances_json = format!(
        "{{\"authorization\":{FOUR_FLAGS_JSON},\"design\":\"{design_id}\",\"features\":[{{\"feature\":\"tube_outer_radius\",\"nominal_m\":{},\"part_id\":\"tube-256\",\"tolerance_m\":5.0e-5}}],\"model\":\"{model_id}\",\"pilot_artifact\":true,\"schema\":\"frob.build.tolerances/1\",\"units\":\"SI\"}}",
        fmt_f64(TUBE_OUTER_RADIUS_M),
    );
    listed_files.insert("tolerances.json".to_string(), tolerances_json.into_bytes());

    let harness_json = format!(
        "{{\"authorization\":{FOUR_FLAGS_JSON},\"design\":\"{design_id}\",\"model\":\"{model_id}\",\"nets\":[{{\"conductor_awg\":16,\"ends\":[\"controller:bus-48v\",\"joint-01:{ACTUATOR_CARD_ID}:power\"],\"id\":\"net-act-01-power\",\"length_m\":0.35,\"voltage_v\":48.0}}],\"pilot_artifact\":true,\"schema\":\"frob.build.harness/1\",\"units\":\"SI\"}}"
    );
    listed_files.insert("harness.json".to_string(), harness_json.into_bytes());

    let schedule_json = format!(
        "{{\"authorization\":{FOUR_FLAGS_JSON},\"design\":\"{design_id}\",\"joints\":[{{\"actuator_card\":\"{ACTUATOR_CARD_ID}\",\"id\":\"joint-01\",\"part_ref\":\"act-01\",\"quantity\":1}}],\"model\":\"{model_id}\",\"pilot_artifact\":true,\"schema\":\"frob.build.schedule/1\"}}"
    );
    listed_files.insert("schedule.json".to_string(), schedule_json.into_bytes());

    let fab_items_json: Vec<String> = fab_checks
        .iter()
        .map(|item| {
            format!(
                "{{\"limit_mm\":{},\"margin_mm\":{},\"name\":\"{}\",\"satisfied\":{},\"value_mm\":{}}}",
                fmt_f64(item.limit_mm),
                fmt_f64(item.margin_mm),
                json_escape(&item.name),
                item.satisfied,
                fmt_f64(item.value_mm),
            )
        })
        .collect();
    let fab_json = format!(
        "{{\"authorization\":{FOUR_FLAGS_JSON},\"checks\":[{}],\"design\":\"{design_id}\",\"feasible\":{fab_feasible},\"model\":\"{model_id}\",\"part_id\":\"tube-256\",\"pilot_artifact\":true,\"process\":\"cnc-3axis\",\"schema\":\"frob.build.fab/1\"}}",
        fab_items_json.join(","),
    );
    listed_files.insert("fab.json".to_string(), fab_json.into_bytes());

    // Write every listed file first and build sorted manifest file table.
    let mut manifest_entries = Vec::with_capacity(listed_files.len());
    for (rel, data) in &listed_files {
        let out_path = packet_dir.join(rel);
        fs::write(&out_path, data)
            .map_err(|e| format!("failed writing {}: {e}", out_path.display()))?;
        let digest = fs_blake3::hash_bytes(data).to_hex();
        manifest_entries.push(format!(
            "{{\"blake3\":\"{digest}\",\"path\":\"{rel}\",\"size\":{}}}",
            data.len()
        ));
    }

    let manifest_json = format!(
        "{{\"authorization\":{FOUR_FLAGS_JSON},\"design\":\"{design_id}\",\"exploratory\":false,\"files\":[{}],\"geometry_statements\":{{\"step\":{{\"conformance_claim\":\"none\",\"curved_surfaces\":false,\"kind\":\"faceted solid (triangles)\",\"role\":\"interchange evidence\",\"units\":\"metre (stated here; the file has no units entity)\"}}}},\"model\":\"{model_id}\",\"pilot_artifact\":true,\"pilot_id\":\"{PILOT_ID}\",\"qualification\":\"pilot-fixture-verdict-01\",\"reality\":\"no-claim\",\"review\":\"no-claim\",\"schema\":\"frob.build/1\",\"units\":\"SI\"}}",
        manifest_entries.join(","),
    );
    let manifest_bytes = manifest_json.into_bytes();
    let packet_manifest_blake3 = fs_blake3::hash_bytes(&manifest_bytes).to_hex();
    fs::write(packet_dir.join("manifest.json"), &manifest_bytes)
        .map_err(|e| format!("failed writing manifest.json: {e}"))?;

    let verdict = if all_counts_match
        && step_instances == TUBE_EXPECTED_STEP_INSTANCES
        && mass_rel_diff_max <= MASS_REL_DIFF_THRESHOLD
        && fab_feasible
        && controls.tetrahedron_replay_bit_exact
        && controls.open_shell_step1_refused
        && controls.open_shell_step3_refused
        && controls.flipped_bit_replay_refused
    {
        "falsifier-rejected"
    } else {
        "falsifier-holds"
    };

    Ok(PilotRunReport {
        pilot_id: PILOT_ID,
        protocol_blake3,
        tool_pin: TOOL_PIN,
        model_vertices: v,
        model_triangles: f,
        model_euler_characteristic: chi,
        model_quality,
        model_mass,
        smooth_tube_mass_kg,
        smooth_tube_izz_kgm2,
        smooth_tube_ixx_kgm2,
        formats,
        mass_rel_diff_max,
        step_instances,
        replay_bit_exact: true,
        fab_feasible,
        fab_checks,
        packet_manifest_blake3,
        controls,
        verdict,
    })
}

/// Emit a millimetre-scaled STL of the registered tube (Control 5 negative control).
pub fn write_millimetre_control_stl(out_path: &Path) -> Result<String, String> {
    let tube_mm = scale_soup(&registered_tube(), 1_000.0);
    let bytes = stl::write_stl(&tube_mm);
    fs::write(out_path, &bytes)
        .map_err(|e| format!("failed writing mm STL {}: {e}", out_path.display()))?;
    Ok(fs_blake3::hash_bytes(&bytes).to_hex())
}

/// Serialize a [`PilotRunReport`] to deterministic canonical JSON.
#[must_use]
pub fn report_to_json(r: &PilotRunReport) -> String {
    let files_json: Vec<String> = r
        .formats
        .iter()
        .map(|f| {
            format!(
                "{{\"blake3\":\"{}\",\"bytes\":{},\"com_abs_diff_m\":{},\"com_m\":{},\"com_rel_diff\":{},\"format\":\"{}\",\"inertia_kgm2\":{},\"inertia_rel_diff\":{},\"mass_kg\":{},\"mass_rel_diff\":{},\"max_rel_diff\":{},\"path\":\"{}\",\"replay_bit_exact\":{},\"step_instances\":{},\"triangles\":{},\"vertices\":{},\"volume_m3\":{}}}",
                f.blake3,
                f.bytes,
                fmt_f64(f.diff.com_abs_diff_m),
                fmt_f64_slice(&f.mass.com_m),
                fmt_f64(f.diff.com_rel_diff),
                f.format,
                fmt_f64_slice(&f.mass.inertia_kgm2),
                fmt_f64(f.diff.inertia_rel_diff),
                fmt_f64(f.mass.mass_kg),
                fmt_f64(f.diff.mass_rel_diff),
                fmt_f64(f.diff.max_rel_diff),
                json_escape(&f.rel_path),
                f.replay_bit_exact
                    .map_or_else(|| "null".to_string(), |b| b.to_string()),
                f.step_instances
                    .map_or_else(|| "null".to_string(), |n| n.to_string()),
                f.triangles,
                f.vertices,
                fmt_f64(f.mass.volume_m3),
            )
        })
        .collect();

    let fab_json: Vec<String> = r
        .fab_checks
        .iter()
        .map(|c| {
            format!(
                "{{\"limit_mm\":{},\"margin_mm\":{},\"name\":\"{}\",\"satisfied\":{},\"value_mm\":{}}}",
                fmt_f64(c.limit_mm),
                fmt_f64(c.margin_mm),
                json_escape(&c.name),
                c.satisfied,
                fmt_f64(c.value_mm),
            )
        })
        .collect();

    let workarounds = "[{\"sibling_crate\":\"fs-io\",\"limitation\":\"export_decoded_faceted_brep accepts only DecodedFacetedBrep with no direct Soup entry point\",\"workaround\":\"construct syntax StepDocument, write_step_with_limits, parse_step_with_limits, decode_faceted_brep_with_limits, then re-emit via export_decoded_faceted_brep_with_limits\",\"upstream_item\":\"FD-FSIM-26\"},{\"sibling_crate\":\"fs-io\",\"limitation\":\"export_3mf hardcodes unit=millimeter in 3D/3dmodel.model without scaling metre inputs or accepting a unit parameter\",\"workaround\":\"scale canonical metre mesh by 1000.0 before calling fs_io::export_3mf and convert back to SI metres from the declared unit attribute on read-back\",\"upstream_item\":\"FD-FSIM (fs-io 3MF unit parameter; interim posture in N31a-34)\"},{\"sibling_crate\":\"fs-io\",\"limitation\":\"provides export_3mf and export_glb writers without read_3mf or read_glb readers\",\"workaround\":\"parse STORED-ZIP/XML 3MF and binary glTF 2.0 GLB directly in the writer read-back and in the separate independent verifier\",\"upstream_item\":\"FD-FSIM (fs-io 3MF/GLB import parity; interim posture in N31a-34)\"},{\"sibling_crate\":\"fs-fab\",\"limitation\":\"min_feature_size is tagged Process::Additive and evaluates caller-supplied scalar mm dimensions rather than extracting features from a mesh\",\"workaround\":\"pass tube wall thickness (2.0 mm) to fs_fab::min_feature_size(1.0) and bore radius (13.0 mm) to fs_fab::cnc_tool_radius(3.0) via fs_fab::check_all\",\"upstream_item\":\"FD-FSIM (fs-fab CNC wall-thickness constraint and geometry evaluators; interim posture in N31a-26..N31a-28)\"}]";

    format!(
        "{{\"bead\":\"N31b-09\",\"controls\":{{\"flipped_bit_reason\":\"{}\",\"flipped_bit_replay_refused\":{},\"open_shell_step1_reason\":\"{}\",\"open_shell_step1_refused\":{},\"open_shell_step3_reason\":\"{}\",\"open_shell_step3_refused\":{},\"tetrahedron_instances\":{},\"tetrahedron_replay_bit_exact\":{}}},\"fab\":{{\"checks\":[{}],\"feasible\":{}}},\"files\":[{}],\"kill_gate\":\"KILL-PACKET\",\"mass_rel_diff_max\":{},\"mass_rel_diff_threshold\":{},\"model\":{{\"com_m\":{},\"euler_characteristic\":{},\"inertia_kgm2\":{},\"mass_kg\":{},\"outward_oriented\":{},\"smooth_tube_ixx_kgm2\":{},\"smooth_tube_izz_kgm2\":{},\"smooth_tube_mass_kg\":{},\"triangles\":{},\"vertices\":{},\"volume_m3\":{}}},\"packet_manifest_blake3\":\"{}\",\"pilot_id\":\"{}\",\"protocol_blake3\":\"blake3:{}\",\"replay_bit_exact\":{},\"sibling_workarounds\":{workarounds},\"step_instances\":{},\"tool_pin\":\"{}\",\"verdict\":\"{}\"}}",
        json_escape(&r.controls.flipped_bit_reason),
        r.controls.flipped_bit_replay_refused,
        json_escape(&r.controls.open_shell_step1_reason),
        r.controls.open_shell_step1_refused,
        json_escape(&r.controls.open_shell_step3_reason),
        r.controls.open_shell_step3_refused,
        r.controls.tetrahedron_instances,
        r.controls.tetrahedron_replay_bit_exact,
        fab_json.join(","),
        r.fab_feasible,
        files_json.join(","),
        fmt_f64(r.mass_rel_diff_max),
        fmt_f64(MASS_REL_DIFF_THRESHOLD),
        fmt_f64_slice(&r.model_mass.com_m),
        r.model_euler_characteristic,
        fmt_f64_slice(&r.model_mass.inertia_kgm2),
        fmt_f64(r.model_mass.mass_kg),
        r.model_quality.outward_oriented,
        fmt_f64(r.smooth_tube_ixx_kgm2),
        fmt_f64(r.smooth_tube_izz_kgm2),
        fmt_f64(r.smooth_tube_mass_kg),
        r.model_triangles,
        r.model_vertices,
        fmt_f64(r.model_mass.volume_m3),
        r.packet_manifest_blake3,
        r.pilot_id,
        r.protocol_blake3,
        r.replay_bit_exact,
        r.step_instances,
        r.tool_pin,
        r.verdict,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tube_mesh_counts() {
        let tube = registered_tube();
        let (v, e, f, chi) = euler_characteristic(&tube);
        assert_eq!(f, 2_048, "faceted tube must have 8 * 256 = 2,048 triangles");
        assert_eq!(v, 1_024, "faceted tube must have 4 * 256 = 1,024 vertices");
        assert_eq!(e, 3_072, "closed 2-manifold must have 3F/2 = 3,072 edges");
        assert_eq!(chi, 0, "genus-1 tube must have Euler characteristic 0");
        let quality = validate_mesh_step1(&tube).expect("tube must pass Step 1 validity checks");
        assert!(quality.passes_basic_orientation_checks());
    }

    #[test]
    fn faceted_area() {
        let area = faceted_cross_section_area(TUBE_OUTER_RADIUS_M, TUBE_INNER_RADIUS_M, TUBE_SIDES);
        let expected = 128.0 * (PI / 128.0).sin() * (0.015_f64.powi(2) - 0.013_f64.powi(2));
        assert!((area - expected).abs() <= 1.0e-18);
        assert!(
            (area - 1.75912e-4).abs() < 1.0e-9,
            "faceted area {area:.10e} must match 1.75912e-4 m^2"
        );
        let mass = TUBE_DENSITY_KG_M3 * area * TUBE_LENGTH_M;
        assert!(
            (mass - 0.094992).abs() < 5.0e-7,
            "faceted model mass {mass:.9} must match 0.094992 kg"
        );
    }

    #[test]
    fn instance_formula() {
        assert_eq!(step_instance_formula(1_024, 2_048), 7_170);
        assert_eq!(step_instance_formula(4, 4), 18);
    }

    #[test]
    fn volume_from_triangles_matches_prism() {
        let tube = registered_tube();
        let props = compute_mass_properties(&tube, TUBE_DENSITY_KG_M3);
        let area = faceted_cross_section_area(TUBE_OUTER_RADIUS_M, TUBE_INNER_RADIUS_M, TUBE_SIDES);
        let prism_vol = area * TUBE_LENGTH_M;
        let rel_err = (props.volume_m3 - prism_vol).abs() / prism_vol;
        assert!(
            rel_err < 1.0e-12,
            "divergence-theorem volume {:.17e} differs from area*length {:.17e} by rel={:.3e}",
            props.volume_m3,
            prism_vol,
            rel_err
        );

        // CoM must be zero to machine epsilon by 256-fold symmetry.
        let com_norm =
            (props.com_m[0].powi(2) + props.com_m[1].powi(2) + props.com_m[2].powi(2)).sqrt();
        assert!(com_norm < 1.0e-15, "centered tube CoM norm {com_norm:.3e}");

        // Exact faceted regular-polygon polar second moment:
        // J_poly = (N/12) * sin(2*pi/N) * (2 + cos(2*pi/N)) * (r_o^4 - r_i^4) / 2 ...
        // Wait: for one triangle (0, r*e_0, r*e_1) of angle dtheta = 2*pi/N:
        // I_z = (1/6) * area_tri * r^2 * (2 + cos(dtheta))... let's verify:
        // For equilateral / general triangle (0, a, b), \int (x^2 + y^2) dA = (A/6)*(|a|^2 + |b|^2 + a.b)
        // Here |a|^2 = |b|^2 = r^2 and a.b = r^2 cos(dtheta), so (A/6)*r^2*(2 + cos(dtheta))!
        // Wait: \int_T (x^2+y^2) dA = (A/6)*(2 + cos(dtheta))*r^2 for a solid triangle,
        // and for annulus sector it's (1/6) * (0.5*sin(dtheta)) * (2 + cos(dtheta)) * (r_o^4 - r_i^4)!
        // Wait check N -> inf: N * (1/6) * (0.5 * 2pi/N) * 3 * (r_o^4 - r_i^4) = (pi/2)*(r_o^4 - r_i^4)!
        // YES! Exact polar moment of inertia of an annulus is (pi/2)*(r_o^4 - r_i^4) = 0.5*A*(r_o^2+r_i^2)!
        let dtheta = 2.0 * PI / (TUBE_SIDES as f64);
        let j_z_exact = (TUBE_SIDES as f64)
            * (1.0 / 12.0)
            * dtheta.sin()
            * (2.0 + dtheta.cos())
            * (TUBE_OUTER_RADIUS_M.powi(4) - TUBE_INNER_RADIUS_M.powi(4));
        let izz_exact = TUBE_DENSITY_KG_M3 * TUBE_LENGTH_M * j_z_exact;
        let izz_rel = (props.inertia_kgm2[2] - izz_exact).abs() / izz_exact;
        assert!(
            izz_rel < 1.0e-12,
            "polyhedral Izz {:.15e} vs exact faceted {:.15e} (rel={:.3e})",
            props.inertia_kgm2[2],
            izz_exact,
            izz_rel
        );

        // Plausibility vs smooth tube values cited in N31b-09 (0.0950 kg, 1.87e-5, 3.26e-4).
        assert!((props.inertia_kgm2[2] - 1.87e-5).abs() < 1.0e-7);
        assert!((props.inertia_kgm2[0] - 3.26e-4).abs() < 1.0e-6);
        assert!((props.inertia_kgm2[1] - 3.26e-4).abs() < 1.0e-6);
    }

    #[test]
    fn sibling_controls_tetrahedron_open_shell_and_bit_flip() {
        let ctrl = run_sibling_controls().expect("sibling controls must run cleanly");
        assert_eq!(ctrl.tetrahedron_instances, 18);
        assert!(ctrl.tetrahedron_replay_bit_exact);
        assert!(
            ctrl.open_shell_step1_refused,
            "open shell must be refused at Step 1"
        );
        assert!(
            ctrl.open_shell_step3_refused,
            "open shell must be refused at Step 3"
        );
        assert!(
            ctrl.flipped_bit_replay_refused,
            "1-bit coordinate flip must make replay refuse"
        );
    }

    #[test]
    fn manufacturability_checks_pass_tube_limits() {
        let (feasible, items) = run_manufacturability_checks();
        assert!(
            feasible,
            "2 mm wall and 13 mm bore radius must pass fs-fab limits"
        );
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|i| i.satisfied));
    }
}
