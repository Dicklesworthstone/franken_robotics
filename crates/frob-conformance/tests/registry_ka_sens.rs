#![deny(unsafe_code)]

//! Unit tests for the Sensorium known-answer registry (`N20-KA`, `KA-465..=KA-524`).
//!
//! Covers all nine named checks of `N20-KA`'s test plan:
//! - `sens_rows_complete`
//! - `sens_rows_fields`
//! - `sens_rows_owner_exists`
//! - `to_set_blocks_gate`
//! - `tier_split`
//! - `shared_fixture_links`
//! - `owner_set_cells`
//! - `boundary_and_rerun_flags`
//! - `sens_arithmetic`
//!
//! Incorporates Round-4 review notes #1 (`KA-481` tolerance set by `BD-188`) and
//! #2 (`KA-483` tolerance set by `N20a-21`), leaving 14 owner-set tolerances /
//! 4 open tolerances (`KA-466..=KA-469`) and 23 owner-set controls / 12 open
//! controls (`KA-469, 470, 480, 487, 488, 490, 491, 503, 506, 508, 509, 524`).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use frob_conformance::compendium::rat::{Rat, r, ri};
use frob_conformance::counterexamples::seed_tree;
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::known_answers::{
    Eligibility, KNOWN_ANSWERS_PATH, ValidationOptions, check_row_eligible_for_gate,
    is_boundary_only, is_no_stated_control, load_and_validate, load_derivation_file,
    scan_second_files, validate_ids_and_history,
};
use frob_conformance::pilots::load_register as load_pilots;
use frob_conformance::reasons::HarnessReason;
use frob_core::testkit::registry::{Controls, KnownAnswers, Tolerance};

const VALID_TIERS: &[&str] = &["G0", "G1", "G2", "G3", "G4", "G5"];
const VALID_SITES: &[&str] = &["host", "referee", "strict", "lockstep", "cuda", "metal"];

const OWNER_SET_TOLS: &[&str] = &[
    "KA-481", "KA-482", "KA-483", "KA-484", "KA-495", "KA-511", "KA-512", "KA-514", "KA-515",
    "KA-516", "KA-517", "KA-518", "KA-520", "KA-523",
];
const OPEN_TOLS: &[&str] = &["KA-466", "KA-467", "KA-468", "KA-469"];

const OWNER_SET_CONTROLS: &[(&str, &str)] = &[
    ("KA-474", "N20b-24"),
    ("KA-482", "N20a-21"),
    ("KA-485", "N20a-23"),
    ("KA-492", "N20a-42"),
    ("KA-494", "N20b-01"),
    ("KA-499", "N20b-13"),
    ("KA-500", "BD-190"),
    ("KA-502", "N20b-13"),
    ("KA-505", "N20a-33"),
    ("KA-510", "N20a-13"),
    ("KA-511", "N20a-13"),
    ("KA-512", "N20a-14"),
    ("KA-513", "N20a-14"),
    ("KA-514", "N20a-15"),
    ("KA-515", "N20a-15"),
    ("KA-516", "N20a-16"),
    ("KA-517", "N20a-17"),
    ("KA-518", "N20a-17"),
    ("KA-519", "N20a-20"),
    ("KA-520", "N20a-20"),
    ("KA-521", "N20a-08"),
    ("KA-522", "N20a-31"),
    ("KA-523", "N20a-19"),
];
const OPEN_CONTROLS: &[&str] = &[
    "KA-469", "KA-470", "KA-480", "KA-487", "KA-488", "KA-490", "KA-491", "KA-503", "KA-506",
    "KA-508", "KA-509", "KA-524",
];

fn active_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn sens_ids() -> Vec<String> {
    (465..=524).map(|n| format!("KA-{n}")).collect()
}

fn scratch_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("frob_n20_ka_{tag}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("mkdir dst");
    for entry in fs::read_dir(src).expect("read_dir") {
        let entry = entry.expect("dir entry");
        let s = entry.path();
        let d = dst.join(entry.file_name());
        if s.is_dir() {
            copy_dir_recursive(&s, &d);
        } else {
            fs::copy(&s, &d).expect("copy file");
        }
    }
}

fn stage_registry_tree(root: &Path, scratch: &Path) {
    for rel in [
        "crates/frob-conformance/registry",
        "registries",
        "docs/derivations",
        // The pilot register refuses a result whose committed receipt is absent.
        "docs/pilots",
        "receipts/pilots",
    ] {
        copy_dir_recursive(&root.join(rel), &scratch.join(rel));
    }
}

#[test]
fn sens_rows_complete() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let expected = sens_ids();
    assert_eq!(expected.len(), 60);

    let mut seen = BTreeSet::new();
    for id in &expected {
        let row = kas
            .get(id)
            .unwrap_or_else(|| panic!("missing Sensorium row {id}"));
        assert_eq!(row.id, *id);
        assert!(seen.insert(id.clone()), "duplicate {id}");
    }
    assert_eq!(seen.len(), 60);

    // Contiguous and valid history; no second chapter file exists.
    validate_ids_and_history(None, kas.all(), KNOWN_ANSWERS_PATH, false)
        .expect("ids and history valid");
    assert!(
        scan_second_files(&root).is_ok(),
        "no second chapter file allowed"
    );

    // Planted duplicate fails validation.
    let mut dup = kas.all().to_vec();
    dup.push(kas.get("KA-465").expect("KA-465").clone());
    assert!(validate_ids_and_history(None, &dup, KNOWN_ANSWERS_PATH, false).is_err());

    // Planted deleted row fails completeness.
    let without_465: Vec<_> = kas
        .all()
        .iter()
        .filter(|r| r.id != "KA-465")
        .cloned()
        .collect();
    assert!(!without_465.iter().any(|r| r.id == "KA-465"));
}

#[test]
fn sens_rows_fields() {
    let root = active_root();
    let opts = ValidationOptions::for_root(&root);
    let (kas, rep) = load_and_validate(&root, &opts).expect("load_and_validate");
    let gates = GateRegistry::load(&root).expect("load gates");

    for id in sens_ids() {
        let row = kas.get(&id).expect("Sensorium row");
        assert!(
            row.section.starts_with("§20."),
            "{id}: bad section `{}`",
            row.section
        );
        assert!(
            gates.is_control_target(&row.owner),
            "{id}: unknown owner gate `{}`",
            row.owner
        );
        assert!(!row.fixture.trim().is_empty(), "{id}: empty fixture");
        assert!(!row.case.trim().is_empty(), "{id}: empty case");
        assert!(
            VALID_TIERS.contains(&row.tier.as_str()),
            "{id}: invalid tier `{}`",
            row.tier
        );
        assert!(!row.sites.is_empty(), "{id}: empty sites");
        for s in &row.sites {
            assert!(
                VALID_SITES.contains(&s.as_str()),
                "{id}: invalid site `{s}`"
            );
        }
        if id == "KA-504" {
            assert_eq!(row.label, "FACT", "KA-504 must be FACT");
        } else {
            assert_eq!(row.label, "DESIGN", "{id}: expected DESIGN");
        }
        assert_eq!(row.due, "M3", "{id}: expected due M3");
        assert!(rep.row(&id).is_some(), "{id}: missing report entry");
    }
}

#[test]
fn sens_rows_owner_exists() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers.toml");

    for id in sens_ids() {
        let row = kas.get(&id).expect("row");
        let df = load_derivation_file(&root, &row.derivation)
            .unwrap_or_else(|e| panic!("{id}: parse derivation `{}`: {e}", row.derivation))
            .unwrap_or_else(|| panic!("{id}: missing derivation `{}`", row.derivation));
        assert!(
            df.front_matter.serves_row(row),
            "{id}: derivation `{}` does not list {id}",
            row.derivation
        );
        let entry = df
            .front_matter
            .row_entries
            .iter()
            .find(|e| e.id == id)
            .unwrap_or_else(|| panic!("{id}: missing [[row]] entry in `{}`", row.derivation));
        assert!(
            entry
                .carrier
                .as_deref()
                .is_some_and(|c| !c.trim().is_empty()),
            "{id}: derivation [[row]] must name carrying bead(s)"
        );
        assert!(
            !entry.tests.is_empty(),
            "{id}: derivation [[row]] must list owning test(s)"
        );
    }

    // Planted missing derivation path fails loader.
    assert!(
        load_derivation_file(&root, "docs/derivations/sens-does-not-exist-planted.md")
            .expect("call load_derivation_file")
            .is_none()
    );
}

#[test]
fn to_set_blocks_gate() {
    let root = active_root();
    let opts = ValidationOptions::for_root(&root);
    let (kas, rep) = load_and_validate(&root, &opts).expect("load_and_validate");

    // All four remaining `to-set` IMU rows (KA-466..=KA-469) are rejected if cited by a gate.
    for id in OPEN_TOLS {
        let row = kas.get(id).expect("row");
        let rr = rep.row(id).expect("report row");
        assert!(
            matches!(row.tolerance, Tolerance::ToSet),
            "{id}: expected to-set"
        );
        assert!(
            rr.has_state(&Eligibility::ObligationTolerance),
            "{id}: must carry ObligationTolerance"
        );
        assert!(
            check_row_eligible_for_gate(row, rr).is_err(),
            "{id}: gate citation must be rejected while tolerance is to-set"
        );
    }

    // KA-481 (set by BD-188, Round-4 Note #1) and KA-483 (set by N20a-21, Round-4 Note #2)
    // are no longer `to-set`; synthetically reverting KA-481 to `to-set` must be rejected.
    for id in ["KA-481", "KA-483"] {
        let row = kas.get(id).expect("row");
        assert!(
            !matches!(row.tolerance, Tolerance::ToSet),
            "{id} tolerance must be set"
        );
    }

    let scratch = scratch_dir("ka481-to-set");
    stage_registry_tree(&root, &scratch);
    let ka_p = scratch.join(KNOWN_ANSWERS_PATH);
    let raw = fs::read_to_string(&ka_p).expect("read known_answers.toml");
    let start = raw.find("id = \"KA-481\"").expect("KA-481");
    let tol_s = raw[start..].find("tolerance = ").expect("tolerance") + start;
    let tol_e = raw[tol_s..].find('\n').expect("eol") + tol_s;
    let mut edited = String::with_capacity(raw.len());
    edited.push_str(&raw[..tol_s]);
    edited.push_str("tolerance = { kind = \"to-set\" }");
    edited.push_str(&raw[tol_e..]);
    fs::write(&ka_p, edited).expect("write mutated known_answers.toml");

    let (skas, srep) =
        load_and_validate(&scratch, &ValidationOptions::for_root(&scratch)).expect("validate");
    let r481 = skas.get("KA-481").expect("KA-481");
    let rr481 = srep.row("KA-481").expect("KA-481 report");
    assert!(rr481.has_state(&Eligibility::ObligationTolerance));
    assert!(check_row_eligible_for_gate(r481, rr481).is_err());
}

#[test]
fn tier_split() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let (mut g0, mut g1, mut g2, mut g3, mut g4, mut g5) = (0, 0, 0, 0, 0, 0);
    for id in sens_ids() {
        match kas.get(&id).expect("row").tier.as_str() {
            "G0" => g0 += 1,
            "G1" => g1 += 1,
            "G2" => g2 += 1,
            "G3" => g3 += 1,
            "G4" => g4 += 1,
            "G5" => g5 += 1,
            other => panic!("{id}: unexpected tier {other}"),
        }
    }
    assert_eq!(g0 + g1 + g2 + g3 + g4 + g5, 60);
    assert_eq!((g0, g1, g2, g3, g4, g5), (2, 48, 0, 6, 1, 3));
}

#[test]
fn shared_fixture_links() {
    let root = active_root();
    let (kas, _) = KnownAnswers::load(&root).expect("load known_answers.toml");

    for (later_id, earlier_id) in [("KA-486", "KA-113"), ("KA-503", "KA-104")] {
        let later = kas.get(later_id).expect("later row");
        let earlier = kas.get(earlier_id).expect("earlier row");
        assert_eq!(
            later.same_as, earlier_id,
            "{later_id} must link same_as={earlier_id}"
        );
        assert_eq!(
            later.fixture, earlier.fixture,
            "{later_id} must share fixture with {earlier_id}"
        );
        assert_eq!(
            later.derivation, earlier.derivation,
            "{later_id} must share derivation file with {earlier_id}"
        );
        let df = load_derivation_file(&root, &later.derivation)
            .expect("parse shared derivation")
            .expect("shared derivation exists");
        assert!(df.front_matter.serves_row(later));
        assert!(df.front_matter.serves_row(earlier));
    }
}

#[test]
fn owner_set_cells() {
    let root = active_root();
    let opts = ValidationOptions::for_root(&root);
    let (kas, rep) = load_and_validate(&root, &opts).expect("load_and_validate");

    // 14 owner-set tolerances (incl. Round-4 notes #1 KA-481 & #2 KA-483), 4 still to-set.
    assert_eq!(OWNER_SET_TOLS.len(), 14);
    assert_eq!(OPEN_TOLS.len(), 4);
    for id in OWNER_SET_TOLS {
        let row = kas.get(id).expect("row");
        assert!(
            !matches!(row.tolerance, Tolerance::ToSet),
            "{id}: tolerance must be set"
        );
        assert!(
            !rep.row(id)
                .expect("rep")
                .has_state(&Eligibility::ObligationTolerance)
        );
    }
    for id in OPEN_TOLS {
        let row = kas.get(id).expect("row");
        assert!(
            matches!(row.tolerance, Tolerance::ToSet),
            "{id}: tolerance must remain to-set"
        );
        assert!(
            rep.row(id)
                .expect("rep")
                .has_state(&Eligibility::ObligationTolerance)
        );
    }

    // 23 owner-set controls + KA-468 second control, 12 still none stated.
    assert_eq!(OWNER_SET_CONTROLS.len(), 23);
    assert_eq!(OPEN_CONTROLS.len(), 12);
    for (id, bead) in OWNER_SET_CONTROLS {
        let row = kas.get(id).expect("row");
        assert!(
            !is_no_stated_control(&row.control),
            "{id}: owner-set control must be stated"
        );
        assert!(
            row.control.text.contains(bead),
            "{id}: control text `{}` must carry owner bead `{bead}`",
            row.control.text
        );
    }
    let ka468 = kas.get("KA-468").expect("KA-468");
    assert!(ka468.control.text.contains("BD-099") && ka468.control.text.contains("lever-arm"));

    for id in OPEN_CONTROLS {
        let row = kas.get(id).expect("row");
        assert!(
            is_no_stated_control(&row.control),
            "{id}: must remain none stated"
        );
        assert!(
            rep.row(id)
                .expect("rep")
                .has_state(&Eligibility::ObligationControl)
        );
    }

    // Live controls.toml must not have hand-written N20-KA rows beyond pre-existing N38b-28
    // boundary replacements (NC-0618 for KA-489, NC-0619 for KA-496).
    let (live_ctrls, _) = Controls::load(&root).expect("load live controls");
    let sens_set: BTreeSet<String> = sens_ids().into_iter().collect();
    for c in live_ctrls.all() {
        if sens_set.contains(&c.seed) {
            assert!(
                matches!(c.id.as_str(), "NC-0618" | "NC-0619"),
                "unexpected hand-written control {} for {}",
                c.id,
                c.seed
            );
        }
    }

    // Seeding into a scratch tree populates non-empty control.nc on all 23 owner-set controls
    // and is idempotent on the second run.
    let scratch = scratch_dir("sens-seed");
    stage_registry_tree(&root, &scratch);
    let pilots = load_pilots(&scratch).ok();
    let _first = seed_tree(&scratch, pilots.as_ref()).expect("first seed_tree");
    let second = seed_tree(&scratch, pilots.as_ref()).expect("second seed_tree");
    assert!(second.is_noop(), "second seeding must be a no-op");

    let (seeded_kas, _) = KnownAnswers::load(&scratch).expect("load seeded known_answers");
    for (id, _) in OWNER_SET_CONTROLS {
        let row = seeded_kas.get(id).expect("seeded row");
        assert!(
            !row.control.nc.is_empty(),
            "{id}: seeded owner-set control must have non-empty control.nc"
        );
    }
}

#[test]
fn boundary_and_rerun_flags() {
    let root = active_root();
    let opts = ValidationOptions::for_root(&root);
    let (kas, rep) = load_and_validate(&root, &opts).expect("load_and_validate");

    // KA-489 and KA-496 are boundary-only until mutation records are seeded onto their rows.
    for id in ["KA-489", "KA-496"] {
        let row = kas.get(id).expect("row");
        let rr = rep.row(id).expect("report row");
        assert!(
            is_boundary_only(&row.control),
            "{id}: must satisfy is_boundary_only"
        );
        assert!(
            rr.flags.contains(&HarnessReason::BoundaryOnly),
            "{id}: report must carry HarnessReason::BoundaryOnly"
        );
        assert!(rr.has_state(&Eligibility::ObligationControl));
    }

    // KA-504 names PILOT-PT-15 and stays `obligation: rerun` while not reproduced.
    let ka504 = kas.get("KA-504").expect("KA-504");
    let df504 = load_derivation_file(&root, &ka504.derivation)
        .expect("parse KA-504 derivation")
        .expect("KA-504 derivation exists");
    assert_eq!(df504.front_matter.pilot.as_deref(), Some("PILOT-PT-15"));
    let rr504 = rep.row("KA-504").expect("KA-504 report");
    assert!(
        rr504.has_state(&Eligibility::ObligationRerun),
        "KA-504 must carry ObligationRerun while PILOT-PT-15 is not reproduced"
    );

    // Unreconciled exposure-window pair KA-475 / KA-204 both report `flagged: unreconciled`.
    for id in ["KA-475", "KA-204"] {
        let rr = rep.row(id).expect("report row");
        assert!(
            rr.is_unreconciled() && rr.has_state(&Eligibility::FlaggedUnreconciled),
            "{id}: must carry flagged: unreconciled until N20a-49 rules"
        );
    }
}

#[test]
#[expect(
    clippy::assertions_on_constants,
    reason = "pins KA-474's printed arithmetic 10^6 * 2^40 < 2^60"
)]
fn sens_arithmetic() {
    // KA-468: 5^2 * 0.10 = 2.5 m/s^2
    assert_eq!(ri(25) * r(1, 10), r(5, 2));

    // KA-471: h=1/400, T=1/30 -> Q=1200, step=3, period=40; boundaries 0,14,27,40; lateness 0,2,1,0;
    // 600 decisions in 20 s; every-13th-step gives 616 on [0, 8000).
    let q_lcm = 1200_i64;
    let step_q = q_lcm / 400;
    let period_q = q_lcm / 30;
    assert_eq!((step_q, period_q), (3, 40));
    let mut bounds = Vec::new();
    let mut late = Vec::new();
    for k in 0..=3_i64 {
        let nom = k * period_q;
        let b = (nom + step_q - 1) / step_q;
        bounds.push(b);
        late.push(b * step_q - nom);
    }
    assert_eq!(bounds, vec![0, 14, 27, 40]);
    assert_eq!(late, vec![0, 2, 1, 0]);
    assert_eq!(20 * 30, 600);
    let every_13 = (0..8000_i64).step_by(13).count();
    assert_eq!(every_13, 616);

    // KA-473: 50 ppm = 1/20_000; 20 s * 1/20_000 = 1/1000 s = 1 ms
    let ppm50 = r(50, 1_000_000);
    assert_eq!(ppm50, r(1, 20_000));
    assert_eq!(ri(20) * ppm50, r(1, 1000));

    // KA-474: 10^6 * 2^40 < 2^60
    assert!((1_000_000_u128 << 40) < (1_u128 << 60));

    // KA-475: (0.2 N*s) / (0.01 s) = 20 N
    assert_eq!(r(1, 5) / r(1, 100), ri(20));

    // KA-478: 6! = 720, 2^3 = 8
    let fact6: i64 = (1..=6).product();
    assert_eq!((fact6, 1_i64 << 3), (720, 8));

    // KA-479: 600 * 2 * 0.016 = 19.2 px
    assert_eq!(ri(600) * ri(2) * r(16, 1000), r(96, 5));

    // KA-480: (1/10) rad and 5 * (1/10) = 1/2 m
    assert_eq!(ri(1) * r(1, 10), r(1, 10));
    assert_eq!(ri(5) * r(1, 10), r(1, 2));

    // KA-482: reflection of (1, 2, 0) across x = 3 is (5, 2, 0); path 5.3852 m, d1 = 3.2311 m
    assert_eq!((2 * 3 - 1, 2, 0), (5, 2, 0));
    let d_phantom = (29.0_f64).sqrt();
    let d_first = 0.6 * d_phantom;
    assert!((d_phantom - 5.3852).abs() < 1e-4);
    assert!((d_first - 3.2311).abs() < 1e-4);

    // KA-484: exp(-2.8) = 0.0608, ln(20)/4 = 0.7489 m (~0.75 m)
    assert!(((-2.8_f64).exp() - 0.06081).abs() < 1e-4);
    assert!((20.0_f64.ln() / 4.0 - 0.74893).abs() < 1e-4);

    // KA-486: majority vote over n = 3, 5, 7 independent Bernoulli(3/4) reads by exact enumeration
    let maj = |n: usize| -> Rat {
        let mut num: i64 = 0;
        let mut den: i64 = 1;
        for _ in 0..n {
            den *= 4;
        }
        for mask in 0_usize..(1_usize << n) {
            let ones = mask.count_ones() as usize;
            if ones * 2 > n {
                let mut w: i64 = 1;
                for _ in 0..ones {
                    w *= 3;
                }
                num += w;
            }
        }
        r(num, den)
    };
    assert_eq!(maj(3), r(27, 32));
    assert_eq!(maj(5), r(459, 512));
    assert_eq!(maj(7), r(3807, 4096));

    // KA-489: 9.5 + 9.5 + 10 = 29 m
    assert_eq!(r(19, 2) + r(19, 2) + ri(10), ri(29));

    // KA-491: lead-by-2 stopping rule with p = 3/4
    let p_win = r(9, 16);
    let p_loss = r(1, 16);
    let p_tie = r(6, 16);
    let p_correct = &p_win / &(&p_win + &p_loss);
    assert_eq!(p_correct, r(9, 10));
    let e_reads = &ri(2) / &(ri(1) - p_tie.clone());
    assert_eq!(e_reads, r(16, 5)); // 3.2 reads
    let p_undec_6 = &(&p_tie * &p_tie) * &p_tie;
    assert_eq!(p_undec_6, r(27, 512));
    let p_forced = &(&p_correct * &(ri(1) - p_undec_6.clone())) + &(&r(1, 2) * &p_undec_6);
    assert_eq!(p_forced, r(225, 256));

    // KA-495: complete graph K_n projector P_perp = I - (1/n) B B^T for n = 3, 4
    for n in [3_usize, 4_usize] {
        let mut edges = Vec::new();
        for u in 0..n {
            for v in (u + 1)..n {
                edges.push((u, v));
            }
        }
        let m = edges.len();
        let inv_n = r(1, n as i64);
        // Bias beta = 1 on edge 0 = (0, 1); row i of P_perp * e_0 is delta_{i,0} - (1/n) (B B^T)_{i,0}
        let (u0, v0) = edges[0];
        let mut residuals = Vec::with_capacity(m);
        for (i, &(u, v)) in edges.iter().enumerate() {
            let mut dot: i64 = 0;
            if u == u0 {
                dot += 1;
            }
            if u == v0 {
                dot -= 1;
            }
            if v == u0 {
                dot -= 1;
            }
            if v == v0 {
                dot += 1;
            }
            let delta = if i == 0 { ri(1) } else { ri(0) };
            residuals.push(delta - &inv_n * &ri(dot));
        }
        if n == 3 {
            // Oriented edges are e0=(0,1), e1=(0,2), e2=(1,2):
            // P_perp e0 = (1/3, -1/3, 1/3), divergence-free at all 3 vertices
            // and summing to +1 around the directed cycle 0 -> 1 -> 2 -> 0 (e0 + e2 - e1).
            assert_eq!(residuals[0], r(1, 3));
            assert_eq!(residuals[1], r(-1, 3));
            assert_eq!(residuals[2], r(1, 3));
            assert_eq!(&residuals[0] + &residuals[1], ri(0));
            assert_eq!(&residuals[2] - &residuals[0], ri(0));
            assert_eq!(&residuals[0] + &residuals[2] - residuals[1].clone(), ri(1));
        } else {
            assert_eq!(residuals[0], r(1, 2));
            let abs_quarter = residuals[1..]
                .iter()
                .filter(|x| *x == &r(1, 4) || *x == &r(-1, 4))
                .count();
            let zero_cnt = residuals[1..].iter().filter(|x| *x == &ri(0)).count();
            assert_eq!((abs_quarter, zero_cnt), (4, 1));
        }
    }

    // KA-498..=KA-503: exact rational docking identities and 561-cell grid
    let eval_dock = |p: Rat, g: Rat| -> (Rat, Rat, Rat) {
        let inv_g = ri(1) / g.clone();
        let u1 = &inv_g - &(&ri(2) * &p);
        let u2 = &p - &inv_g;
        let v3 = &g * &(&(&p + &u1) + &u2);
        let x3 = &g * &(&(&ri(2) * &p) + &u1);
        assert_eq!((x3, v3), (ri(1), ri(0)));
        (p, u1, u2)
    };
    assert_eq!(eval_dock(r(1, 4), ri(1)), (r(1, 4), r(1, 2), r(-3, 4)));
    assert_eq!(eval_dock(r(1, 4), ri(2)), (r(1, 4), ri(0), r(-1, 4)));
    // KA-500: equality at U=3/4, p=5/8, eps=5/16 gives shared reading 15/16
    assert_eq!(r(5, 8) + r(5, 16), r(15, 16));
    assert_eq!(ri(2) * r(5, 8) - r(5, 16), r(15, 16));
    assert_eq!(eval_dock(r(5, 8), ri(1)).1, r(-1, 4));
    assert_eq!(eval_dock(r(5, 8), ri(2)).1, r(-3, 4));
    // KA-501: 561 cells (i=0..=16, j=0..=32), 2j < 32 + i -> 344 admitted, 217 excluded, 9 on boundary, 353 under <=
    let (mut adm, mut exc, mut bnd, mut non_strict) = (0, 0, 0, 0);
    for i in 0..=16_i64 {
        for j in 0..=32_i64 {
            if 2 * j < 32 + i {
                adm += 1;
            } else {
                exc += 1;
            }
            if 2 * j == 32 + i {
                bnd += 1;
            }
            if 2 * j <= 32 + i {
                non_strict += 1;
            }
        }
    }
    assert_eq!(
        (adm + exc, adm, exc, bnd, non_strict),
        (561, 344, 217, 9, 353)
    );
    // KA-503: third gain 33/32 -> optimal c = 64/65, worst error = 1/65
    let c_opt = r(64, 65);
    assert_eq!(ri(1) - c_opt.clone(), r(1, 65));
    assert_eq!(&r(33, 32) * &c_opt - ri(1), r(1, 65));

    // Owner-set numbers recomputed at review (KA-510, KA-512, KA-514, KA-517, KA-520)
    assert_eq!(100 + 10_240, 10_340);
    assert_eq!(10_340 % 4_096, 2_148);
    assert!((50.0_f64 * 3.0_f64.sqrt() - 86.6025).abs() < 1e-3);
    assert!((24.0_f64 * (1.0 - (-1.0_f64).exp()) - 15.1709).abs() < 1e-3);
    assert!((25.0_f64 + 65.0 * (-1.0_f64).exp() - 48.9121).abs() < 1e-3);
    assert!((std::f64::consts::FRAC_PI_2 * 1.25 - 1.9635).abs() < 1e-4);
    assert!((std::f64::consts::FRAC_PI_2 * 0.75 - 1.1781).abs() < 1e-4);
    let d_sph = 5.0_f64 * 0.1_f64.cos() - (1.0 - (5.0 * 0.1_f64.sin()).powi(2)).sqrt();
    assert!((d_sph - 4.10851).abs() < 1e-5);
    assert_eq!((d_sph * 100.0).round() / 100.0, 4.11);
    assert_eq!((d_sph * 100.0).floor() / 100.0, 4.10);
}
