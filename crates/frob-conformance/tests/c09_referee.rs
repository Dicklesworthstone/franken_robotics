#![forbid(unsafe_code)]

//! SPEC-C-09 S1 on the f64 referee. The shipped robot has a sagittal mirror.
//! A fore-aft mirror would negate the calf angle about y, sending [-2.6,-0.5]
//! outside its limits. The two-generator example in laws_c09 is a different model.

use frob_algebra::{FiniteGroup, group::context::Frame};
use frob_core::testkit::prop::{Gen, base_seed};
use frob_fsim::referee::{
    Rational, RefereeState,
    scene::{RefereeScene, SceneOptions, SceneRobot},
};
use std::{array, io::Write};

const TEST: &str = "s1_contact_free_referee_equivariance";
const CASES: u64 = 1000;
const TOL: f64 = 1e-12;

fn unit(q: [f64; 4]) -> [f64; 4] {
    let norm = q.iter().map(|x| x * x).sum::<f64>().sqrt();
    q.map(|x| x / norm)
}

struct Trial {
    case: u64,
    state: RefereeState,
    ctrl: [f64; 12],
}

fn sample(seed: u64, case: u64) -> Trial {
    let mut rng = Gen::new(seed, case);
    let mut draw = |stream, width| (2.0 * rng.f64_unit(stream) - 1.0) * width;
    let mut q = vec![draw(0, 0.1), draw(0, 0.1), 2.0 + draw(0, 0.25)];
    q.extend(unit([1.0, draw(1, 0.24), draw(1, 0.24), draw(1, 0.24)]));
    // Perturb the twelve home angles well inside the stops. Even with
    // damping the initial position servo demand is below the 30 Nm cap.
    q.extend((0..12).map(|i| [0.0, 0.8, -1.6][i % 3] + draw(2, 0.2)));
    let v = (0..18)
        .map(|i| draw(3, if (3..6).contains(&i) { 1.2 } else { 0.6 }))
        .collect();
    let ctrl = array::from_fn(|i| q[7 + i] + draw(4, 0.15));
    Trial {
        case,
        state: RefereeState { q, v },
        ctrl,
    }
}

// FL, FR, RL, RR each have three hinges. Recover the coordinate signs
// from their axial images. A position servo has its hinge's sign.
fn hinges(frame: Frame, src: &[f64]) -> [f64; 12] {
    let signs = frame.vector([1.0; 3], true);
    array::from_fn(|i| {
        let opposite = (i / 3) ^ 1;
        signs[usize::from(i % 3 != 0)] * src[3 * opposite + i % 3]
    })
}

fn triple(frame: Frame, src: &[f64], axial: bool) -> [f64; 3] {
    frame.vector(src.try_into().unwrap(), axial)
}

fn image(frame: Frame, x: &RefereeState, axial_omega: bool) -> RefereeState {
    let mut q = triple(frame, &x.q[..3], false).to_vec();
    // P R P^T fixes the scalar of the unit quaternion and acts axially on xyz.
    q.push(x.q[3]);
    q.extend(triple(frame, &x.q[4..7], true));
    q.extend(hinges(frame, &x.q[7..]));
    let mut v = triple(frame, &x.v[..3], false).to_vec();
    v.extend(triple(frame, &x.v[3..6], axial_omega));
    v.extend(hinges(frame, &x.v[6..]));
    RefereeState { q, v }
}

fn numbers(x: &[f64]) -> String {
    x.iter().map(f64::to_string).collect::<Vec<_>>().join(" ")
}

fn scene(trials: &[Trial], gravity: [f64; 3], plane: [f64; 4]) -> RefereeScene {
    let (model, mjcf) = SceneRobot::Quadruped12.file();
    assert!(mjcf);
    // Only the world option, plane orientation and additional keyframes vary.
    let floor = r#"name="floor" type="plane""#;
    assert_eq!(model.matches(floor).count(), 1);
    let xml = model
        .replacen(
            r#"gravity="0 0 -9.81""#,
            &format!(r#"gravity="{}""#, numbers(&gravity)),
            1,
        )
        .replacen(floor, &format!(r#"{floor} quat="{}""#, numbers(&plane)), 1);
    let (head, tail) = xml.split_once("</keyframe>").unwrap();
    let mut input = head.to_owned();
    for t in trials {
        use std::fmt::Write;
        writeln!(
            input,
            r#"<key name="s{}" qpos="{}" qvel="{}" ctrl="{}"/>"#,
            t.case,
            numbers(&t.state.q),
            numbers(&t.state.v),
            numbers(&t.ctrl)
        )
        .unwrap();
    }
    input.push_str("</keyframe>");
    input.push_str(tail);
    let scene = RefereeScene::from_mjcf(&input, &SceneOptions::default()).unwrap();
    let facts = scene.facts();
    assert_eq!((facts.nq, facts.nv, facts.controls.len()), (19, 18, 12));
    assert!(scene.has_fixed_shapes());
    assert_eq!(facts.gravity_m_s2, gravity);
    assert_eq!(facts.file_step_s, 0.002);
    for (i, control) in facts.controls.iter().enumerate() {
        let leg = ["FL", "FR", "RL", "RR"][i / 3];
        let part = ["hip", "thigh", "calf"][i % 3];
        assert_eq!(*control, format!("{leg}_{part}"));
        let axis = if i % 3 == 0 { "1 0 0" } else { "0 1 0" };
        assert!(model.contains(&format!(
            r#"<joint name="{control}" type="hinge" axis="{axis}""#
        )));
    }
    scene
}

fn compare(stage: &str, case: u64, truth: &RefereeState, got: &RefereeState) -> f64 {
    let mut peak = 0.0_f64;
    for (tag, a, b, n) in [("q", &truth.q, &got.q, 19), ("v", &truth.v, &got.v, 18)] {
        assert_eq!((a.len(), b.len()), (n, n));
        for (i, (&expected, &actual)) in a.iter().zip(b).enumerate() {
            let residual = (actual - expected).abs() / expected.abs().max(1.0);
            assert!(
                residual.is_finite() && residual <= TOL,
                "KA-066 {stage} generator=lr case={case} component={tag}[{i}] expected={expected:e} actual={actual:e} residual={residual:e}"
            );
            peak = peak.max(residual);
        }
    }
    peak
}

fn advance(scene: &mut RefereeScene, t: &Trial) -> RefereeState {
    let name = format!("s{}", t.case);
    scene.apply_keyframe(&name).unwrap();
    let ctrl = scene.keyframe_control(&name).unwrap().to_vec();
    assert_eq!(ctrl.as_slice(), t.ctrl, "{name} control");
    let mut start = t.state.clone();
    // The XML specifies a world pose. The free joint in state() is
    // relative to the trunk's initial pose, translated 0.3 m up.
    start.q[2] -= 0.3;
    compare("initial", t.case, &start, &scene.state());
    let step = scene.step(&ctrl, Rational::new(1, 500).unwrap()).unwrap();
    assert_eq!(step.time_s, 0.002, "{name} time since reset");
    assert_eq!((step.contacts, step.contacts_merged), (0, 0), "{name}");
    let after = scene.state();
    assert_ne!(after.v, start.v, "{name} did not advance");
    after
}

#[test]
fn s1_contact_free_referee_equivariance() {
    let seed = std::env::var("FROB_TEST_SEED").map_or(0, |s| s.parse().unwrap());
    let base = base_seed(env!("CARGO_PKG_NAME"), TEST, seed);
    let lr = Frame::new(FiniteGroup::D2, 1).unwrap();
    assert_eq!(lr.vector([1.0; 3], false), [1.0, -1.0, 1.0]);
    let gravity = [0.59, -0.37, -9.81];
    let plane = unit([1.0, 0.06, -0.04, 0.0]);
    let [x, y, z] = triple(lr, &plane[1..], true);
    let mut peak = 0.0_f64;
    let mut states = 0;
    // NC-1932 changes only the angular velocity rule on the measured
    // output. The two engines receive identical trials in both runs.
    let polar = frob_core::planted!(frob_algebra::planted::CATALOG, "cx-032");
    for first in (0..CASES).step_by(100) {
        let trials: Vec<_> = (first..(first + 100).min(CASES))
            .map(|i| sample(base, i))
            .collect();
        let mirrors: Vec<_> = trials
            .iter()
            .map(|t| Trial {
                case: t.case,
                state: image(lr, &t.state, true),
                ctrl: hinges(lr, &t.ctrl),
            })
            .collect();
        let mut left = scene(&trials, gravity, plane);
        let mut right = scene(&mirrors, lr.vector(gravity, false), [plane[0], x, y, z]);
        for (a, b) in trials.iter().zip(&mirrors) {
            let expected = image(lr, &advance(&mut left, a), !polar);
            let actual = advance(&mut right, b);
            peak = peak.max(compare("observed", a.case, &expected, &actual));
            states += 1;
        }
    }
    assert_eq!(states, CASES);
    writeln!(
        std::io::stdout().lock(),
        "c09_referee generator=lr states={states} f64={peak:e} seed={seed} f32=unavailable"
    )
    .unwrap();
}
