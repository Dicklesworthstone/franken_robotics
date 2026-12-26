//! PT-19 and PT-20. Export only the components of M + J^T D J.
//! The Python survey independently forms, scales and factors the matrices.
#![forbid(unsafe_code)]

use frob_core::canon::{self, Array, CanonError, Canonical, Value};
use frob_core::id::hash_blob;
use frob_core::json::{self, Limits};
use frob_core::stack::BUILT_UNDER;
use frob_core::testkit::prop::Gen;
use frob_fsim::referee::conditioning::{Matrices, Robot, SurveyModel};
use frob_fsim::referee::new_referee_dynamics;
use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

const ROBOTS: [Robot; 3] = [Robot::G1, Robot::Quadruped, Robot::Cart];
const POSES: u32 = 201;
// Explicit translational stiffnesses (N/m), x, y, z. The reference
// diagonal is the one used in tools/oracle/rerun/examples. The original
// survey's exact settings are unknown. The second setting is 100x stiffer.
const LEVELS: [(&str, [f64; 3]); 2] = [
    ("default", [1e3, 1e3, 1e4]),
    ("near-rigid", [1e5, 1e5, 1e6]),
];

struct DynamicsSource {
    pin: String,
    revision: Option<String>,
    dirty: Option<bool>,
    label: String,
}

fn full_revision(rev: &str) -> bool {
    rev.len() == 40
        && rev
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[allow(clippy::print_stderr)] // The reason of a failed git call, for the reader of the run.
fn checkout(dir: &Path) -> Option<(String, bool)> {
    // Without its own history, git could silently identify the enclosing project.
    if !dir.join(".git").is_dir() {
        return None;
    }
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .arg("--no-optional-locks")
            .current_dir(dir)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .args(args)
            .output()
            .ok()?;
        if !out.status.success() {
            eprintln!(
                "FrankenSim git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            return None;
        }
        Some(out.stdout)
    };
    let rev = String::from_utf8(git(&["rev-parse", "--verify", "HEAD"])?).ok()?;
    let dirty = !git(&["status", "--porcelain", "--untracked-files=normal"])?.is_empty();
    Some((rev.trim().to_owned(), dirty))
}

fn classify(
    pin: &str,
    clean_stack: bool,
    checked: Option<(String, bool)>,
    reported: Option<String>,
) -> DynamicsSource {
    // An RCH job has no final source-content receipt while it is running.
    // FROB_FSIM_REV names the snapshot but says nothing about its cleanliness.
    let (revision, dirty) = match checked {
        Some((rev, dirty)) if full_revision(&rev) => (Some(rev), Some(dirty)),
        _ => (reported.filter(|r| full_revision(r)), None),
    };
    let pinned = clean_stack && revision.as_deref() == Some(pin) && dirty == Some(false);
    DynamicsSource {
        pin: pin.to_owned(),
        revision,
        dirty,
        label: if pinned {
            format!("referee:fs_mbd@{pin}")
        } else {
            "development-oracle".to_owned()
        },
    }
}

fn source(root: &Path) -> DynamicsSource {
    let hash = BUILT_UNDER.receipt.to_hex();
    let bytes = fs::read(root.join(format!("receipts/{hash}.json"))).expect("built-under receipt");
    assert_eq!(hash_blob(&bytes).to_hex(), hash);
    let doc = json::admit(&bytes, &Limits::default()).expect("stack JSON");
    let siblings = doc
        .value()
        .get("siblings")
        .and_then(|a| a.as_array())
        .expect("siblings");
    let row = siblings
        .iter()
        .find(|s| s.get("fd").and_then(|f| f.as_str()) == Some("FD-FSIM"))
        .expect("FD-FSIM pin");
    let rev = row
        .get("rev")
        .and_then(|r| r.as_str())
        .expect("FrankenSim commit");
    classify(
        rev,
        !BUILT_UNDER.dev && row.get("dirty").and_then(|d| d.as_bool()) == Some(false),
        checkout(&root.join("../frankensim")),
        env::var("FROB_FSIM_REV").ok(),
    )
}

#[test]
fn archive_revision_does_not_establish_a_clean_referee() {
    let pin = "a".repeat(40);
    let other = "b".repeat(40);
    assert!(
        checkout(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .as_path()
        )
        .is_none()
    );
    for reported in [None, Some("deadbeef".into()), Some("G".repeat(40))] {
        let src = classify(&pin, true, None, reported);
        assert_eq!(src.label, "development-oracle");
        assert_eq!((src.revision, src.dirty), (None, None));
    }
    for rev in [&pin, &other] {
        let src = classify(&pin, true, None, Some(rev.clone()));
        assert_eq!(src.label, "development-oracle");
        assert_eq!(src.revision.as_ref(), Some(rev));
        assert_eq!(src.dirty, None);
    }
    for (rev, dirty, clean_stack) in [
        (&other, false, true),
        (&pin, true, true),
        (&pin, false, false),
    ] {
        let src = classify(
            &pin,
            clean_stack,
            Some((rev.clone(), dirty)),
            Some(pin.clone()),
        );
        assert_eq!(src.label, "development-oracle");
        assert_eq!(src.revision.as_ref(), Some(rev));
        assert_eq!(src.dirty, Some(dirty));
    }
    let verified = classify(&pin, true, Some((pin.clone(), false)), Some(other));
    assert_eq!(verified.label, format!("referee:fs_mbd@{pin}"));
}

struct Export<'a> {
    source: &'a DynamicsSource,
    seed: i64,
    pose: u32,
    robot: Robot,
    model: &'a SurveyModel,
    terms: &'a Matrices,
    impedance: &'static str,
    stiffness: [f64; 3],
}

fn numbers(a: &mut Array<'_>, values: &[f64]) -> Result<(), CanonError> {
    values.iter().try_for_each(|&x| a.push_f64_shortest(x))
}

impl Canonical for Export<'_> {
    fn write(&self, w: Value<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.array("D", |a| {
                self.terms
                    .stance_points_m
                    .iter()
                    .try_for_each(|_| numbers(a, &self.stiffness))
            })?;
            o.array("J", |a| {
                self.terms
                    .jacobian
                    .iter()
                    .try_for_each(|r| a.push_array(|v| numbers(v, r)))
            })?;
            o.array("M", |a| {
                self.terms
                    .mass
                    .iter()
                    .try_for_each(|r| a.push_array(|v| numbers(v, r)))
            })?;
            match self.source.dirty {
                Some(dirty) => o.bool("fsim_dirty", dirty)?,
                None => o.null("fsim_dirty")?,
            }
            o.str("fsim_pin", &self.source.pin)?;
            match &self.source.revision {
                Some(revision) => o.str("fsim_revision", revision)?,
                None => o.null("fsim_revision")?,
            }
            o.str("impedance", self.impedance)?;
            o.array("joint_position", |a| numbers(a, &self.terms.joint_position))?;
            o.f64_shortest("mass_kg", self.model.mass_kg)?;
            o.str("model_digest", &self.model.model_digest)?;
            if self.robot == Robot::G1 {
                o.f64_shortest("omitted_mass_kg", 1.377)?;
                o.int53("omitted_rigid_attachments", 8)?;
            }
            o.int53("pose", i64::from(self.pose))?;
            o.str("robot", self.robot.name())?;
            o.int53("seed", self.seed)?;
            o.str("source", &self.source.label)?;
            o.bool("stack_dev", BUILT_UNDER.dev)?;
            o.str("stack_receipt", &BUILT_UNDER.receipt.to_string())?;
            o.array("stance_points_m", |a| {
                self.terms
                    .stance_points_m
                    .iter()
                    .try_for_each(|r| a.push_array(|v| numbers(v, r)))
            })?;
            Ok(())
        })
    }
}

fn inputs(seed: u64, index: u32, n: usize) -> Vec<f64> {
    let generator = Gen::new(seed, u64::from(index));
    (0..n)
        .map(|j| {
            let bits = generator.draw_at(3811, j as u64) >> 11;
            bits as f64 / (1_u64 << 52) as f64 - 1.
        })
        .collect()
}

#[test]
#[ignore = "writes the requested pose exports for the independent survey"]
fn export_contact_hessians() {
    let cwd = env::current_dir().expect("workspace");
    let root = cwd
        .ancestors()
        .find(|p| p.join("franken-stack.lock").is_file())
        .expect("root");
    let source = source(root);
    let dir =
        PathBuf::from(env::var_os("FROB_CONDITIONING_OUT").expect("set FROB_CONDITIONING_OUT"));
    fs::create_dir_all(&dir).expect("output directory");
    let seed = env::var("FROB_TEST_SEED")
        .unwrap_or_else(|_| "0".into())
        .parse::<u64>()
        .expect("seed");
    assert!(seed < 1 << 53);
    let adapter = new_referee_dynamics().expect("referee feature");
    for robot in ROBOTS {
        let model = adapter.survey_model(robot).expect("model");
        if robot == Robot::G1 {
            assert!((model.mass_kg - 31.96314202).abs() < 1e-8);
        }
        for pose in 0..POSES {
            let q = model
                .pose(&inputs(seed, pose, model.joints()))
                .expect("stance");
            let terms = model.matrices(&q).expect("mass and point Jacobian");
            for (impedance, stiffness) in LEVELS {
                if robot != Robot::G1 && impedance != "default" {
                    continue;
                }
                let doc = Export {
                    source: &source,
                    seed: seed as i64,
                    pose,
                    robot,
                    model: &model,
                    terms: &terms,
                    impedance,
                    stiffness,
                };
                let bytes = canon::to_canonical(&doc).expect("finite canonical matrices");
                let path = dir.join(format!("{}-{impedance}-{pose:03}.json", robot.name()));
                let mut file = File::create_new(&path).expect("fresh output file");
                file.write_all(bytes.as_bytes()).expect("pose export");
            }
        }
    }
}

#[test]
fn mass_and_stance_jacobians_share_the_model() {
    let adapter = new_referee_dynamics().expect("referee");
    for robot in ROBOTS {
        let model = adapter.survey_model(robot).expect("model");
        let q = model.pose(&inputs(314, 1, model.joints())).expect("pose");
        let sample = model.matrices(&q).expect("matrices");
        let n = 6 + q.len();
        assert_eq!(sample.mass.len(), n);
        for (i, row) in sample.mass.iter().enumerate() {
            assert_eq!(row.len(), n);
            assert!(row[i] > 0.);
            for (j, x) in row.iter().enumerate() {
                assert!((x - sample.mass[j][i]).abs() < 1e-12);
            }
        }
        let points = if robot == Robot::G1 { 2 } else { 4 };
        assert_eq!(sample.jacobian.len(), 3 * points);
        // Base translations are in slots 3..6, in an identity world basis.
        for (i, row) in sample.jacobian.iter().enumerate() {
            assert_eq!(row.len(), n);
            for j in 0..3 {
                let expected = if j == i % 3 { 1. } else { 0. };
                assert!((row[3 + j] - expected).abs() < 1e-12);
            }
        }
        if robot == Robot::Cart {
            // Rolling contact velocity involves the surface at the bottom,
            // even though the location of the lowest point is invariant to spin.
            let mut speeds = (6..n)
                .map(|col| {
                    sample
                        .jacobian
                        .iter()
                        .map(|row| row[col].powi(2))
                        .sum::<f64>()
                        .sqrt()
                })
                .collect::<Vec<_>>();
            speeds.sort_by(f64::total_cmp);
            for (speed, radius) in speeds.into_iter().zip([0.06, 0.06, 0.075, 0.075]) {
                assert!((speed - radius).abs() < 1e-12);
            }
        } else if robot == Robot::G1 {
            // For fixed sole sites, vary one joint at a time and compare
            // point velocities against central differences of the positions.
            let h = 1e-6;
            for j in 0..q.len() {
                let mut perturbed = q.clone();
                perturbed[j] += h;
                let plus = model.matrices(&perturbed).expect("q+h");
                perturbed[j] -= 2. * h;
                let minus = model.matrices(&perturbed).expect("q-h");
                for (k, row) in sample.jacobian.iter().enumerate() {
                    let dx =
                        plus.stance_points_m[k / 3][k % 3] - minus.stance_points_m[k / 3][k % 3];
                    assert!(
                        (dx / (2. * h) - row[6 + j]).abs() < 1e-8,
                        "joint {j} row {k}"
                    );
                }
            }
        }
    }
}
