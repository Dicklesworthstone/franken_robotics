//! The Spot body (web/src/kitchen/spot_body.ts writes `tests/fixtures/spot.urdf`, kept equal by
//! web/src/kitchen_spot_body.test.ts) in the kitchen world: it imports, takes Menagerie's `home` pose and stands on its
//! four foot spheres, the floor carrying its reconciled 40.5 kg.

use std::collections::BTreeMap;

use frob_kitchen_world::World;

const G: f64 = 9.80665;
const H: f64 = 0.002;

/// Menagerie's `home` keyframe (`SPOT_HOME` in spot_body.ts) in the world's names and angles (`spotWorldAngle`): its
/// -1.8 rad knee bend is the world's knee zero, so the knees are at 0, and pitch joints turn the other way. The arm's
/// 3.14 is the keyframe's literal value.
#[allow(clippy::approx_constant)]
fn home(joint: &str) -> f64 {
    match joint {
        j if j.ends_with(".thigh") => -1.04,
        "arm.shoulder.pitch" => 3.14,
        "arm.elbow.pitch" => -3.06,
        _ => 0.0,
    }
}

#[test]
fn spot_stands_on_four_feet_at_its_home_pose() {
    let xml = std::fs::read_to_string(format!("{}/tests/fixtures/spot.urdf", env!("CARGO_MANIFEST_DIR"))).expect("urdf");
    let mut w = World::new(H, [0.0, 0.0, -G]);
    w.add_floor(0.0, 0.8);
    w.add_robot_urdf("spot", &xml, &BTreeMap::new(), [0.0, 0.0, 0.8], [1.0, 0.0, 0.0, 0.0], 0.9).expect("import");
    // Menagerie's `<exclude>`s: the body never collides with an upper leg.
    for leg in ["fore.left", "fore.right", "hind.left", "hind.right"] {
        w.exclude_self_contacts("spot", &["base", &format!("{leg}.thigh")]).expect("exclude");
    }
    let mass = w.owner_mass("spot").expect("mass");
    assert!((mass - 40.5).abs() < 1e-9, "Spot weighs {mass} kg, not the reconciled 40.5");
    let names = w.owner_q_names("spot").expect("names");
    assert_eq!(names.len(), 19, "{names:?}");
    let (mut q, _) = w.owner_state("spot").expect("state");
    for (k, name) in names.iter().enumerate() {
        q[7 + k] = home(name);
    }
    w.set_owner_configuration("spot", &q).expect("home pose");
    w.place_on("spot", 0.0, 0.001).expect("place");
    // Hold the home pose: kp = effort / 0.08 rad, critically damped for 0.3 kg m² (as tests/world.rs holds its robots).
    let (q, v) = w.owner_state("spot").expect("state");
    let effort = |name: &str| if name.starts_with("arm.shoulder") || name.starts_with("arm.elbow") { 90.0 }
        else if name.starts_with("arm.") { 30.0 } else { 48.0 };
    let kp: Vec<f64> = (0..v.len()).map(|i| if i < 6 { 0.0 } else { effort(&names[i - 6]) / 0.08 }).collect();
    let kd: Vec<f64> = kp.iter().map(|k| 2.0 * (k * 0.3).sqrt()).collect();
    w.set_joint_targets("spot", &q, &kp, &kd).expect("targets");
    let (q0, _) = w.owner_state("spot").expect("state");
    let seconds = 4.0;
    let range = w.owner_links("spot").expect("links");
    let (mut fz_sum, mut n, mut zs) = (0.0, 0usize, Vec::new());
    let mut feet_min = usize::MAX;
    for k in 0..(seconds / H) as usize {
        w.step(H).expect("step");
        if k as f64 * H > seconds - 2.0 {
            let f = w.link_contact_forces().expect("forces");
            fz_sum += f[range.clone()].iter().map(|f| f[2]).sum::<f64>();
            n += 1;
            zs.push(w.owner_state("spot").expect("state").0[2]);
            let feet = range.clone().filter(|&l| f[l][2] > 1.0).count();
            feet_min = feet_min.min(feet);
        }
    }
    let (q1, _) = w.owner_state("spot").expect("state");
    let ratio = fz_sum / n as f64 / (mass * G);
    let drift = ((q1[0] - q0[0]).powi(2) + (q1[1] - q0[1]).powi(2)).sqrt();
    let mean = zs.iter().sum::<f64>() / zs.len() as f64;
    let sd = (zs.iter().map(|z| (z - mean).powi(2)).sum::<f64>() / zs.len() as f64).sqrt();
    println!("spot: {mass:.2} kg; floor carries {:.3} % of its weight over the last 2 s on at least {feet_min} loaded \
        links; base drift {:.2} mm; base height {mean:.4} m ± {:.3} mm (Menagerie home: 0.46 m)", ratio * 100.0,
        drift * 1e3, sd * 1e3);
    assert!((ratio - 1.0).abs() < 0.01, "ground reaction {ratio}");
    assert!(drift < 0.01, "drifted {drift}");
    assert!(sd < 1e-3, "base height wobbles {sd}");
    assert_eq!(feet_min, 4, "Spot should stand on its four lower legs (foot spheres)");
    assert!((mean - 0.46).abs() < 0.05, "base height {mean} far from Menagerie's 0.46 m home");
    assert_eq!(w.narrowphase_errors().0, 0, "{:?}", w.narrowphase_errors().1);
}
