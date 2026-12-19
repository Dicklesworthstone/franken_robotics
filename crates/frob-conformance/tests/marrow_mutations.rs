#![forbid(unsafe_code)]
//! N13-18. Reevaluate the same fixtures for each scoped mutation.
//! Every catch is a failed numerical comparison against a fixed reference.
//! Refusals, panics and missing fixtures abort the run and never earn credit.

#[path = "marrow_mutations/conventions.rs"]
mod conventions;
#[path = "marrow_mutations/curvature.rs"]
mod curvature;
#[path = "marrow_mutations/projector.rs"]
mod projector;
#[path = "marrow_mutations/registry.rs"]
mod registry;

use frob_algebra::{
    SignedPermOp,
    irreps::{self, Characters, Projector},
};
use frob_conformance::e2e::json::{JsonValue as Json, obj};
use frob_core::id::hash_blob;
use frob_lie::testkit::{MutationId, Ops, with_mutation};
use std::{collections::BTreeSet, fmt::Debug, fs, io::Write as _, path::Path};

#[derive(Debug)]
struct Cell {
    fixture: &'static str,
    source: &'static str,
    expected: String,
    observed: String,
    passed: bool,
    blind: bool,
    cases: u32,
    tolerance: f64,
    first: Option<(u32, f64, f64)>,
}

fn text(x: impl Into<String>) -> Json {
    Json::String(x.into())
}
fn number(x: impl ToString) -> Json {
    Json::Number(x.to_string())
}

impl Cell {
    fn exact<T: Debug + PartialEq>(fixture: &'static str, expected: T, observed: T) -> Self {
        let passed = observed == expected;
        let expected = format!("{expected:?}");
        let observed = format!("{observed:?}");
        for field in [&expected, &observed] {
            assert!(
                !field
                    .split(|c: char| !c.is_ascii_alphabetic())
                    .any(|s| matches!(s, "NaN" | "inf")),
                "nonfinite value in {fixture}"
            );
        }
        Self {
            fixture,
            expected,
            observed,
            passed,
            source: "hand",
            blind: false,
            cases: 1,
            tolerance: 0.,
            first: None,
        }
    }
    fn near(fixture: &'static str, expected: f64, observed: f64, tolerance: f64) -> Self {
        assert!(
            expected.is_finite()
                && observed.is_finite()
                && tolerance.is_finite()
                && tolerance >= 0.
        );
        Self {
            passed: (expected - observed).abs() <= tolerance,
            tolerance,
            ..Self::exact(fixture, expected, observed)
        }
    }
    fn source(self, source: &'static str) -> Self {
        Self { source, ..self }
    }
    fn blind(self) -> Self {
        Self {
            blind: true,
            ..self
        }
    }
    fn random(self, cases: u32, first: Option<(u32, f64, f64)>) -> Self {
        assert_eq!(self.passed, first.is_none());
        Self {
            cases,
            first,
            ..self
        }
    }
    fn json(&self) -> Json {
        obj(vec![
            ("fixture", text(self.fixture)),
            ("source", text(self.source)),
            ("blind", Json::Bool(self.blind)),
            ("cases", number(self.cases)),
            ("expected", text(&self.expected)),
            ("observed", text(&self.observed)),
            ("passed", Json::Bool(self.passed)),
            ("tolerance", number(self.tolerance)),
            (
                "first_failure",
                self.first
                    .map_or(Json::Null, |(index, expected, observed)| {
                        obj(vec![
                            ("index", number(index)),
                            ("expected", number(expected)),
                            ("observed", number(observed)),
                        ])
                    }),
            ),
        ])
    }
}

// Keep the cross-crate operation table here. Neither production library
// depends on the other, and no fixture has to know which column is active.
type Project = fn(&Characters<'_>, &[SignedPermOp], usize) -> irreps::Result<Projector>;
const PROJECT: Project = |table, action, row| table.projector(action, row);
#[derive(Clone, Copy)]
enum Plant {
    Lie(MutationId),
    Character(Project),
}
const MUTATIONS: [Plant; 8] = [
    Plant::Lie(MutationId::ReversedCoadjoint),
    Plant::Lie(MutationId::InverseCoadjoint),
    Plant::Lie(MutationId::PullbackAtUseSite),
    Plant::Lie(MutationId::PolarAxis),
    Plant::Lie(MutationId::LinearFirst),
    Plant::Lie(MutationId::SwappedBracket),
    Plant::Lie(MutationId::CurvatureSign),
    Plant::Character(|table, action, row| table.projector_without_conjugate(action, row)),
];
const FULL: u32 = 1_000_000;
const MUTATED: u32 = 10_000;
const REQUIRED: [&[&str]; 8] = [
    &[
        "free_body_rate",
        "coad_pair",
        "spatial_rate",
        "world_velocity",
    ],
    &[
        "coadjoint_host",
        "coadjoint_power",
        "coadjoint_hand",
        "inverse_transpose",
    ],
    &["two_link", "two_link_power", "frame_power", "frame_inverse"],
    &[
        "mirrored_revolute",
        "mirror_power",
        "sagittal_yaw",
        "quadruped_signs",
    ],
    &["twist_host", "two_link", "watts31", "twist_bracket"],
    &[
        "bracket_host",
        "bch_mixed",
        "adjoint_series",
        "curvature_so3",
    ],
    &["curvature_so3", "curvature_se2", "curvature_series"],
    &[
        "C3-trace",
        "C5-trace",
        "C7-trace",
        "C3-mode",
        "C5-mode",
        "C7-mode",
        "C3-labelled",
        "C5-labelled",
        "C7-labelled",
    ],
];

/// Column 0 is the neutral run, 1..=8 are the intended defects and
/// column 9 is a harmless argument rename that must be rejected.
fn fixtures(column: usize, seed: u64, budget: u32) -> Vec<Cell> {
    let evaluate = |ops, project| {
        let mut cells = conventions::cells(ops);
        cells.extend(curvature::cells(ops));
        cells.extend(projector::m8(project));
        if budget > 0 {
            cells.extend(conventions::random(ops, seed, budget));
        }
        cells
    };
    match column {
        0 => evaluate(Ops::default(), PROJECT),
        9 => {
            let mut harmless = Ops::default();
            harmless.twist = |renamed_angular, linear| frob_lie::twist(renamed_angular, linear);
            evaluate(harmless, PROJECT)
        }
        _ => match MUTATIONS
            .get(column - 1)
            .copied()
            .expect("registered mutation")
        {
            Plant::Lie(id) => with_mutation(id, |ops| evaluate(ops, PROJECT)),
            Plant::Character(build) => evaluate(Ops::default(), build),
        },
    }
}

fn check_schema(baseline: &[Cell], rows: &[Cell]) {
    assert_eq!(rows.len(), baseline.len());
    let mut names = BTreeSet::new();
    for (expected, cell) in baseline.iter().zip(rows) {
        assert!(
            names.insert(cell.fixture),
            "repeated fixture {}",
            cell.fixture
        );
        assert_eq!(expected.fixture, cell.fixture);
        assert_eq!(expected.source, cell.source);
        assert_eq!(expected.blind, cell.blind);
        assert_eq!(
            expected.expected, cell.expected,
            "the reference changed under mutation"
        );
        assert_eq!(expected.tolerance, cell.tolerance);
        assert!(cell.cases > 0);
    }
}

fn findings(rows: &[Cell]) -> (BTreeSet<&'static str>, BTreeSet<&'static str>) {
    let catches: BTreeSet<_> = rows
        .iter()
        .filter(|c| !c.passed && !c.blind)
        .map(|c| c.fixture)
        .collect();
    let sources = rows
        .iter()
        .filter(|c| catches.contains(c.fixture))
        .map(|c| c.source)
        .collect();
    (catches, sources)
}

fn accepted(id: usize, rows: &[Cell]) -> bool {
    if rows.iter().any(|c| c.blind && !c.passed) {
        return false;
    }
    let (hits, sources) = findings(rows);
    if id == 0 {
        return hits.is_empty();
    }
    hits.len() >= 3
        && sources.len() >= 3
        && (id > 8 || REQUIRED[id - 1].iter().all(|name| hits.contains(name)))
}

fn pack(id: usize, rows: &[Cell]) -> Json {
    let (catches, sources) = findings(rows);
    let label = match id {
        0 => "neutral".to_owned(),
        9 => "harmless".to_owned(),
        _ => format!("M{id}"),
    };
    obj(vec![
        ("id", text(label)),
        ("accepted", Json::Bool(accepted(id, rows))),
        (
            "catches",
            Json::Array(catches.into_iter().map(text).collect()),
        ),
        (
            "sources",
            Json::Array(sources.into_iter().map(text).collect()),
        ),
        ("cells", Json::Array(rows.iter().map(Cell::json).collect())),
    ])
}

fn budget() -> (u64, u32) {
    let spec = frob_lie::testkit::LawSpec::new(
        frob_lie::testkit::LawId::Pairing,
        frob_lie::testkit::Group::Se3,
        frob_lie::testkit::Scalar::F64,
    )
    .configured()
    .unwrap();
    assert!((1..=FULL).contains(&spec.cases));
    (spec.seed, spec.cases)
}

#[test]
fn mutation_matrix_complete() {
    let (seed, n) = budget();
    let n_active = MUTATED.min(n);
    let baseline = fixtures(0, seed, n);
    check_schema(&baseline, &baseline);
    assert!(
        accepted(0, &baseline),
        "neutral fixture failed: {:?}",
        findings(&baseline)
    );
    let mut columns = vec![pack(0, &baseline)];
    let mut failed = Vec::new();
    for id in 1..=9 {
        let rows = fixtures(id, seed, n_active);
        check_schema(&baseline, &rows);
        if accepted(id, &rows) != (id != 9) || (id == 9 && rows.iter().any(|c| !c.passed)) {
            failed.push((id, findings(&rows)));
        }
        columns.push(pack(id, &rows));
    }
    let header = obj(vec![
        ("schema", text("frob.marrow-mutations/1")),
        ("seed", number(seed)),
        ("cases", number(n)),
        ("mutated_cases", number(n_active)),
        ("partial", Json::Bool(n < FULL)),
    ]);
    // Keep each worker-output line short. The script reconstructs the exact
    // matrix from these rows and checks the BLAKE3 digest after transport.
    let mut out = std::io::stdout().lock();
    writeln!(out, "marrow_matrix_header {}", header.to_json_string()).unwrap();
    for column in &columns {
        writeln!(out, "marrow_matrix_column {}", column.to_json_string()).unwrap();
    }
    let matrix = obj(vec![("header", header), ("columns", Json::Array(columns))]).to_json_string();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/marrow-laws");
    fs::create_dir_all(&root).unwrap();
    let file = root.join("mutation-matrix.json");
    fs::write(&file, matrix.as_bytes()).unwrap();
    assert_eq!(fs::read(&file).unwrap(), matrix.as_bytes());
    writeln!(
        out,
        "marrow_matrix_blake3 {}",
        hash_blob(matrix.as_bytes()).to_hex()
    )
    .unwrap();
    assert!(
        failed.is_empty(),
        "uncaught, off-target or spurious mutation in {file:?}: {failed:?}"
    );
}

fn cell(id: usize, fixture: &str) -> Cell {
    fixtures(id, 0, 0)
        .into_iter()
        .find(|c| c.fixture == fixture)
        .expect("required witness")
}
fn value(id: usize, fixture: &str) -> f64 {
    cell(id, fixture).observed.parse().unwrap()
}
fn components(id: usize, fixture: &str) -> Vec<f64> {
    let raw = cell(id, fixture).observed;
    raw.strip_prefix('[')
        .unwrap()
        .strip_suffix(']')
        .unwrap()
        .split(',')
        .map(|piece| piece.trim().parse().unwrap())
        .collect()
}

#[test]
fn m1_reversed_coad_values() {
    assert_eq!(components(0, "free_body_rate"), [0., 0., -1.]);
    assert_eq!(components(1, "free_body_rate"), [0., 0., 1.]);
    assert_eq!(components(1, "spatial_rate"), [0., 0., 2.]);
    assert_eq!(value(1, "energy_blind"), 0.);
}
#[test]
fn m2_coadjoint_inverse_values() {
    assert_eq!(components(0, "coadjoint_hand"), [0., -1., 0.]);
    assert_eq!(components(2, "coadjoint_hand"), [0., 1., 0.]);
}
#[test]
fn m3_pullback_at_use_site_values() {
    assert_eq!(components(0, "two_link"), [-3., -3.]);
    assert_eq!(components(3, "two_link"), [3., 3.]);
    assert!((value(3, "two_link_power") - 0.3).abs() < 4. * f64::EPSILON);
}
#[test]
fn m4_missing_parity_values() {
    assert_eq!(components(4, "sagittal_yaw"), [0., 0., 1.]);
    assert!(!cell(4, "mirrored_revolute").passed);
    let good = components(0, "quadruped_signs");
    let bad = components(4, "quadruped_signs");
    assert_eq!((good.len(), bad.len()), (48, 48));
    for (i, (a, b)) in good.into_iter().zip(bad).enumerate() {
        assert_eq!(a.abs(), 1.);
        assert_eq!(b, if (12..36).contains(&i) { -a } else { a });
    }
}
#[test]
fn m5_swapped_twist_values() {
    assert_eq!(value(0, "watts31"), 31.);
    assert_eq!(value(5, "watts31"), 0.);
}
#[test]
fn m6_bracket_swapped_values() {
    let good = value(0, "bch_mixed");
    assert!(good > 0.);
    assert_eq!(value(6, "bch_mixed"), -good);
}
#[test]
fn m7_curvature_sign_values() {
    let delta = value(0, "curvature_so3") - value(7, "curvature_so3");
    assert!((delta / curvature::AREA - 2.).abs() < 16. * f64::EPSILON);
    assert!(!cell(7, "curvature_series").passed);
}
#[test]
fn m8_missing_conjugate_values() {
    assert_eq!(cell(0, "C3-mode").observed, "true");
    assert_eq!(cell(8, "C3-mode").observed, "false");
}
#[test]
fn blind_fixtures_stay_green() {
    for id in [1, 6, 8] {
        let rows = fixtures(id, 0, 0);
        let blind = rows.iter().filter(|c| c.blind).collect::<Vec<_>>();
        assert_eq!(blind.len(), 8);
        assert!(blind.iter().all(|c| c.passed));
    }
}
#[test]
fn harmless_mutation_is_uncaught() {
    let neutral = fixtures(0, 0, 0);
    let names_only = fixtures(9, 0, 0);
    check_schema(&neutral, &names_only);
    assert!(names_only.iter().all(|c| c.passed));
    assert!(!accepted(9, &names_only));
    assert!(findings(&names_only).0.is_empty());
}

#[test]
fn repeated_or_dependent_checks_cannot_make_three_catches() {
    let repeated = [
        Cell::exact("one", 0, 1),
        Cell::exact("one", 0, 1),
        Cell::exact("one", 0, 1),
    ];
    let dependent = [
        Cell::exact("one", 0, 1),
        Cell::exact("two", 0, 1),
        Cell::exact("three", 0, 1),
    ];
    assert!(!accepted(9, &repeated));
    assert!(!accepted(9, &dependent));
}
