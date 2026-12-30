//! One leg of two links worked out by hand (RC2-13). The planted defects `nc-2894` and `nc-2895` must fail here.
#![forbid(unsafe_code)]

use frob_analyze::check::statics::{Ground, Stand, stand};
use frob_core::mechanism::{Effort, Link, Mechanism, Motion, Support};

const G: f64 = 9.80665;
const LIMIT_NM: f64 = 5.;

/// Four legs under a body of 8 kg: hips 0.3 m high, each knee 0.15 m high and 0.1 m from its hip, away from the
/// body's middle, each foot on the floor below its hip. Front and rear mirror each other, so all feet carry the same. A shank weighs 1 kg and has its middle halfway between knee and foot.
fn quadruped() -> Mechanism {
    let turn = |at| Motion::Turn {
        axis: [0., 1., 0.],
        at,
    };
    let link = |name: &str, parent, mass_kg, center, motion, effort| Link {
        name: name.into(),
        parent,
        mass_kg,
        center,
        inertia: [0.; 6],
        motion,
        effort,
        speed: None,
        friction: 0.,
        damping: 0.,
        rotor: 0.,
        stops: [false; 2],
    };
    let trunk = link(
        "trunk",
        None,
        8.,
        [0., 0., 0.3],
        Motion::Free,
        Effort::Passive,
    );
    let mut m = Mechanism {
        links: vec![trunk],
        supports: Vec::new(),
        overlaps: Vec::new(),
    };
    for (x, y) in [(0.2, 0.1), (0.2, -0.1), (-0.2, 0.1), (-0.2, -0.1)] {
        let out = if x > 0. { 0.1 } else { -0.1 };
        let (hip, knee, foot) = ([x, y, 0.3], [x + out, y, 0.15], [x, y, 0.]);
        let middle = [x + out / 2., y, 0.075];
        let drive = Effort::Limit(LIMIT_NM);
        m.links
            .push(link("thigh", Some(0), 0., hip, turn(hip), drive));
        let thigh = m.links.len() - 1;
        m.links
            .push(link("shank", Some(thigh), 1., middle, turn(knee), drive));
        m.supports.push(Support {
            link: thigh + 1,
            at: foot,
            normal: [0., 0., 1.],
            wheel_radius_m: None,
        });
    }
    m
}

/// The knee's torque on a level floor without friction, where every foot pushes straight up.
///
/// The floor turns the knee with 12 g / 4 * 0.1 m = 2.942 Nm. The shank's own weight turns it back with
/// 1 g * 0.05 m = 0.490 Nm. The drive holds the difference, 2.452 Nm. The hip holds the shank with 0.490 Nm.
const KNEE_NM: f64 = G * (12. / 4. * 0.1 - 0.05);

fn on_ice(m: &Mechanism) -> Stand {
    let ground = Ground {
        gravity_m_s2: G,
        slope_rad: 0.,
        uphill_rad: 0.,
        friction: 0.,
    };
    stand(m, &ground).expect("computed")
}

#[test]
fn the_weight_of_a_shank_relieves_its_knee() {
    let m = quadruped();
    let Stand::Holds { joints, .. } = on_ice(&m) else {
        panic!("it stands")
    };
    let of = |name: &str| -> Vec<f64> {
        let of_name = joints.iter().filter(|j| m.links[j.link].name == name);
        of_name.map(|j| j.torque.abs()).collect()
    };
    let (knees, hips) = (of("shank"), of("thigh"));
    assert_eq!((knees.len(), hips.len()), (4, 4));
    for torque in knees {
        assert!(
            (torque - KNEE_NM).abs() < 1e-6,
            "RC2-13 the knee holds {torque:.3} Nm where the hand calculation gives {KNEE_NM:.3} Nm"
        );
    }
    for torque in hips {
        let hand = G * 0.05;
        assert!((torque - hand).abs() < 1e-6, "hip {torque}, by hand {hand}");
    }
}

#[test]
fn a_knee_uses_its_torque_over_its_stated_limit() {
    let Stand::Holds { worst_share, .. } = on_ice(&quadruped()) else {
        panic!("it stands")
    };
    let share = worst_share.expect("every drive states a limit");
    let hand = KNEE_NM / LIMIT_NM;
    assert!(
        (share - hand).abs() < 1e-6,
        "RC2-13 the knee uses {share:.3} of its limit where the hand calculation gives {hand:.3}"
    );
}
