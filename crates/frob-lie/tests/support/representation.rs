//! ADR-MARROW-01. Geometry is stored in fs-ga objects. Check the fields
//! of each permitted wrapper as well as its name and source file. Keep
//! this check shared between the contract and parity suites.
use std::{fs, path::Path};

fn declarations(path: &str) -> &'static [&'static str] {
    match path {
        "charts.rs" => &[
            "struct ChartCut { pub operation: &'static str, pub quaternion: [f64; 4],
                pub translation: Option<[f64; 3]>, pub margin_rad: f64,
                pub requested_chart: RotationChart, pub covering_charts: [bool; 4],
                pub suggested_chart: RotationChart, }",
        ],
        "steps.rs" => &[
            "struct CayleyBound { pub omega: [f64; 3], pub step_seconds: f64,
                pub omega_h: f64, pub substeps: u64, pub substep_seconds: f64, }",
            "struct CayleySubdivisionLimit { pub omega: [f64; 3], pub step_seconds: f64,
                pub maximum_substeps: u64, }",
        ],
        "so2.rs" => &[
            "struct So2Tangent(pub f64);",
            "struct So2 { cos: f64, sin: f64, turns: i64, }",
        ],
        // Opt-in test metadata may reference host operations, but may
        // neither introduce nor hide additional geometry storage.
        "testkit/mod.rs" => &[
            "struct Ops { pub compose: fn(Se3, Se3) -> Result<Se3, LieError>,
                 pub coad: fn(Twist, Wrench) -> Wrench, pub bracket: fn(Twist, Twist) -> Twist,
                 pub se2_column: fn([f64; 2]) -> [f64; 2], mutation: Option<MutationId>, }",
            "struct LawSpec { pub id: LawId, pub group: Group, pub cases: u32, pub tol_ulp: u32,
                 pub scalar: Scalar, pub expected_refusals: &'static [(Boundary, RefusalKind)],
                 pub seed: u64, pub threads: u8, pub ops: Ops, }",
        ],
        "testkit/generate.rs" => &[
            "struct Case { pub index: u32, pub seed: u64, pub law: LawId, pub group: Group,
                 pub boundary: Option<Boundary>, pub ops: Ops, }",
        ],
        "testkit/metrics.rs" => &[
            "struct Residual { pub ulp: f64, pub component: usize, pub left: u64, pub right: u64, }",
        ],
        "testkit/runner.rs" => &[
            "struct LawReport { pub spec: LawSpec, pub cases: u32, pub boundary: u32,
                 pub refused_expected: u32, pub worst: Option<(u32, Residual)>,
                 pub first_failure: Option<(u32, Failure)>, pub wall: Duration, }",
        ],
        "isometry.rs" => &[
            "struct Isometry { p: Mat3, t: Vec3, det: Parity, }",
            "struct MirroredJoint { pub axis: Vec3, pub sign: JointSign, }",
        ],
        "frames.rs" => &[
            "struct $name<F: Frame>($value, In<F>);",
            "in_frame!(TwistIn, Twist);",
            "in_frame!(WrenchIn, Wrench);",
            "in_frame!(PointIn, Vec3);",
            "in_frame!(ForceIn, Vec3);",
            "in_frame!(VelocityIn, Vec3);",
            "struct Transform<A: Frame, B: Frame>(Se3, In<(A, B)>);",
            "struct TwistMap<A: Frame, B: Frame>(Transform<A, B>);",
            "struct WrenchPushforward<A: Frame, B: Frame>(Transform<A, B>);",
            "struct WrenchPullback<A: Frame, B: Frame>(Transform<A, B>);",
            "struct FrameTag(pub u32);",
            "struct Tagged<T> { pub frame: FrameTag, pub value: T, }",
            "struct TaggedTransform { pub a: FrameTag, pub b: FrameTag, pub motor: Se3, }",
            "struct JointForces(Vec<f64>);",
            "struct ScrewJacobian<F: Frame>(Vec<TwistIn<F>>);",
            "struct PointJacobian<F: Frame> { point: PointIn<F>, columns: Vec<VelocityIn<F>>, }",
        ],
        _ => &[],
    }
}

// Compare identifiers and punctuation, so e.g. 'pub x' and 'pubx' cannot
// match. Fail closed for unseen declarations even inside private modules.
fn tokens(source: &str) -> Vec<&str> {
    let mut words = Vec::new();
    for line in source.lines() {
        let mut text = line.split_once("//").map_or(line, |(s, _)| s).trim_start();
        while let Some(c) = text.chars().next() {
            let len = text
                .find(|ch: char| !ch.is_alphanumeric() && ch != '_')
                .unwrap_or(text.len());
            let (token, rest) = text.split_at(len.max(c.len_utf8()));
            words.push(token);
            text = rest.trim_start();
        }
    }
    words
}

fn check(path: &str, source: &str) -> Result<(), String> {
    let mut allowed: Vec<_> = declarations(path).iter().map(|s| tokens(s)).collect();
    let words = tokens(source);
    for (i, &word) in words.iter().enumerate() {
        if word != "struct" && !(word == "in_frame" && words.get(i + 1) == Some(&"!")) {
            continue;
        }
        let tail = &words[i..];
        let Some(index) = allowed.iter().position(|sig| tail.starts_with(sig)) else {
            return Err(format!(
                "{path}: unrecognized declaration {:?}",
                &tail[..tail.len().min(14)]
            ));
        };
        allowed.swap_remove(index);
    }
    if allowed.is_empty() {
        Ok(())
    } else {
        Err(format!("{path}: stale declarations {allowed:?}"))
    }
}

pub fn assert_host_storage() {
    fn visit(root: &Path, dir: &Path) -> usize {
        let mut n = 0;
        for item in fs::read_dir(dir).expect("read frob-lie sources") {
            let path = item.expect("read entry").path();
            if path.is_dir() {
                n += visit(root, &path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let name = path.strip_prefix(root).unwrap().to_str().unwrap();
                check(name, &fs::read_to_string(&path).expect("read source"))
                    .expect("ADR-MARROW-01: storage declaration");
                n += 1;
            }
        }
        n
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    assert!(visit(&root, &root) > 0, "no Rust sources scanned");
}

#[test]
fn rejects_private_storage_and_disguised_replacements() {
    for source in [
        "struct Point([f64; 3]);",
        "#[repr(C)] pub(crate) struct\nQuat { w: f64, xyz: [f64;3] }",
        "mod hidden { pub struct Pose(Se3); }",
        "in_frame!(FakeIn, [f64; 3]);",
    ] {
        assert!(check("other.rs", source).is_err());
    }
    let iso = declarations("isometry.rs").join("\n");
    check("isometry.rs", &iso).unwrap();
    for replacement in ["[f64; 3]", "Vec3, xyz: [f64; 3]"] {
        assert!(check("isometry.rs", &iso.replacen("Vec3", replacement, 1)).is_err());
    }
    let frames = declarations("frames.rs").join("\n");
    check("frames.rs", &frames).unwrap();
    assert!(
        check(
            "frames.rs",
            &frames.replace("PointIn, Vec3", "PointIn, [f64; 3]")
        )
        .is_err()
    );
}

#[test]
fn test_metadata_cannot_substitute_or_hide_host_storage() {
    for (path, field) in [
        ("testkit/mod.rs", "Twist"),
        ("testkit/generate.rs", "LawId"),
        ("testkit/metrics.rs", "usize"),
        ("testkit/runner.rs", "Duration"),
    ] {
        let valid = declarations(path).join("\n");
        check(path, &valid).unwrap();
        for invalid in [
            valid.replacen(field, "[f64; 3]", 1),
            valid.replacen('}', "private: Quat, }", 1),
            format!("{valid}\nstruct Hidden([f64; 6]);"),
            declarations(path)[1..].join("\n"),
        ] {
            assert!(check(path, &invalid).is_err(), "{path} accepted {invalid}");
        }
    }
}
