//! `World::point_effective_mass` (m_eff = 1 / (J M⁻¹ Jᵀ)) against hand computations: a hinged door leaf and a free
//! box, whose effective masses have closed forms; and a G1, whose hands must agree with each other at its mirror-
//! symmetric imported pose and must not exceed the robot's mass.

use std::collections::BTreeMap;

use fs_contact::multiccd::ColliderShape;
use frob_kitchen_world::{Shape, World, box_inertia};

const G: f64 = 9.80665;

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs()
}

/// A door's leaf turns about the hinge's z. A point at radius r from the axis, pushed along a direction at angle φ to
/// the radius, moves at r·sin φ per unit hinge rate, so it meets I_hinge / (r·sin φ)², with I_hinge the leaf's
/// inertia about the axis: the box's own about its centre plus the parallel-axis term.
#[test]
fn a_door_leaf_meets_its_hinge_inertia_over_the_lever_arm_squared() {
    let mut w = World::new(0.002, [0.0, 0.0, -G]);
    let (hinge, half, offset, mass) = ([1.0, 2.0, 0.0], [0.45, 0.02, 1.0], [0.47, 0.0, 1.02], 22.0);
    w.add_door("door", hinge, [1.0, 0.0, 0.0, 0.0], half, offset, mass, [-1.6, 1.6], [0.0, 0.0, 0.0], 0.5).expect("door");
    let s = [2.0 * half[0], 2.0 * half[1]];
    let i_hinge = mass / 12.0 * (s[0] * s[0] + s[1] * s[1]) + mass * (offset[0] * offset[0] + offset[1] * offset[1]);
    for (r, z, phi_deg) in [(0.80, 1.2, 90.0), (0.30, 0.4, 90.0), (0.80, 1.2, 30.0), (0.55, 1.9, 135.0)] {
        let phi = f64::to_radians(phi_deg);
        let p = [hinge[0] + r, hinge[1], hinge[2] + z];
        let u = [phi.cos(), phi.sin(), 0.0];
        let got = w.point_effective_mass("door", "door.leaf", p, u).expect("m_eff");
        let hand = i_hinge / (r * phi.sin()).powi(2);
        println!("door r={r} phi={phi_deg} m_eff={got:.9} hand={hand:.9}");
        assert!(close(got, hand, 1e-9), "door r={r} φ={phi_deg}: {got} vs {hand}");
    }
    // A push along the hinge axis cannot move the leaf: refused, not an infinite mass.
    assert!(w.point_effective_mass("door", "door.leaf", [hinge[0] + 0.5, hinge[1], 1.0], [0.0, 0.0, 1.0]).is_err());
}

/// A free rigid box: m_eff = 1 / (1/m + bᵀ I⁻¹ b), b = Rᵀ(r × u) in the box's frame, r from its centre to the point.
#[test]
fn a_free_box_meets_its_translational_and_rotational_inertia() {
    let mut w = World::new(0.002, [0.0, 0.0, -G]);
    let (mass, half) = (3.0, [0.2, 0.1, 0.05]);
    let yaw = f64::to_radians(30.0);
    let q = [(yaw / 2.0).cos(), 0.0, 0.0, (yaw / 2.0).sin()];
    let centre = [0.5, -0.3, 0.8];
    w.add_prop("box", mass, [0.0; 3], box_inertia(mass, half), Shape::Prim(ColliderShape::Box { half_extents: half }),
        centre, q, 0.5)
        .expect("box");
    let i = box_inertia(mass, half);
    let (c, s) = (yaw.cos(), yaw.sin());
    // Rᵀ for a yaw about z.
    let to_body = |v: [f64; 3]| [c * v[0] + s * v[1], -s * v[0] + c * v[1], v[2]];
    let cases: [([f64; 3], [f64; 3]); 4] = [
        ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ([0.2, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([0.2, 0.1, 0.05], [0.3, -0.8, 0.52]),
        ([-0.15, 0.08, -0.05], [0.0, 0.0, 1.0]),
    ];
    for (r_body, u) in cases {
        // The point in the world: centre + R·r_body.
        let r = [c * r_body[0] - s * r_body[1], s * r_body[0] + c * r_body[1], r_body[2]];
        let p = [centre[0] + r[0], centre[1] + r[1], centre[2] + r[2]];
        let n = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
        let un = [u[0] / n, u[1] / n, u[2] / n];
        let cross = [r[1] * un[2] - r[2] * un[1], r[2] * un[0] - r[0] * un[2], r[0] * un[1] - r[1] * un[0]];
        let b = to_body(cross);
        let hand = 1.0 / (1.0 / mass + b[0] * b[0] / i[0] + b[1] * b[1] / i[3] + b[2] * b[2] / i[5]);
        let got = w.point_effective_mass("box", "box", p, u).expect("m_eff");
        println!("box r={r_body:?} u={u:?} m_eff={got:.9} hand={hand:.9}");
        assert!(close(got, hand, 1e-9), "box r={r_body:?} u={u:?}: {got} vs {hand}");
    }
    // Through the centre the whole mass answers.
    assert!(close(w.point_effective_mass("box", "box", centre, [0.0, 1.0, 0.0]).expect("m_eff"), mass, 1e-12));
    assert!(w.point_effective_mass("box", "box", centre, [0.0, 0.0, 0.0]).is_err());
    assert!(w.point_effective_mass("box", "no-such-link", centre, [1.0, 0.0, 0.0]).is_err());
}

fn hulls(json: &str) -> BTreeMap<String, Vec<[f64; 3]>> {
    let mut out = BTreeMap::new();
    let mut rest = json.trim();
    while let Some(start) = rest.find('"') {
        let after = &rest[start + 1..];
        let end = after.find('"').expect("name end");
        let name = after[..end].to_owned();
        let body = &after[end..];
        let open = body.find("[[").expect("points");
        let close = body.find("]]").expect("points end");
        let pts = body[open + 2..close]
            .split("],[")
            .map(|t| {
                let v: Vec<f64> = t.split(',').map(|x| x.trim().parse().expect("number")).collect();
                [v[0], v[1], v[2]]
            })
            .collect();
        out.insert(name, pts);
        rest = &body[close + 2..];
    }
    out
}

/// The G1 (its last arm links: the importer fuses the fixed palms into them) at its imported (zero-joint) pose is mirror-symmetric about its sagittal plane, so a hand pushed along a
/// direction meets the same mass as the other hand pushed along the mirrored direction. A floating robot whose joints
/// are free can never present more than its whole mass, and a hand presents much less than the torso.
#[test]
fn a_g1_hand_meets_the_same_mass_as_its_mirror_and_less_than_the_robot() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let xml = std::fs::read_to_string(format!("{dir}/tests/fixtures/g1.urdf")).expect("urdf");
    let json = std::fs::read_to_string(format!("{dir}/tests/fixtures/g1.hulls.json")).expect("hulls");
    let mut w = World::new(0.002, [0.0, 0.0, -G]);
    w.add_robot_urdf("g1", &xml, &hulls(&json), [0.0, 0.0, 0.8], [1.0, 0.0, 0.0, 0.0], 0.9).expect("import");
    let total = w.owner_mass("g1").expect("mass");
    let names = w.link_names().expect("names");
    let range = w.owner_links("g1").expect("links");
    let poses = w.link_poses().expect("poses");
    let origin = |link: &str| {
        // The forest names a body's links `<body>/<link>`.
        let k = range.clone().find(|&k| names[k] == format!("g1/{link}")).expect("link");
        [poses[7 * k], poses[7 * k + 1], poses[7 * k + 2]]
    };
    let (left, right) = (origin("left_wrist_yaw_link"), origin("right_wrist_yaw_link"));
    // Unitree's URDF is mirrored to 10 µm (the shoulders sit at y = 0.10022 and -0.10021), hence the tolerances.
    assert!((left[1] + right[1]).abs() < 1e-4 && (left[0] - right[0]).abs() < 1e-4, "pose not mirror-symmetric");
    let mut report = Vec::new();
    for u in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.6, 0.8, 0.0]] {
        let l = w.point_effective_mass("g1", "left_wrist_yaw_link", left, u).expect("left");
        let r = w.point_effective_mass("g1", "right_wrist_yaw_link", right, [u[0], -u[1], u[2]]).expect("right");
        assert!(close(l, r, 1e-3), "mirror {u:?}: {l} vs {r}");
        assert!(l > 0.0 && l < total, "{u:?}: {l} of {total}");
        report.push((u, l));
    }
    let torso = w.point_effective_mass("g1", "torso_link", origin("torso_link"), [1.0, 0.0, 0.0]).expect("torso");
    assert!(torso < total && torso > report[0].1, "torso {torso} vs hand {}", report[0].1);
    println!("g1 total {total:.3} kg; torso origin along x {torso:.3} kg; hand {report:?}");
}
